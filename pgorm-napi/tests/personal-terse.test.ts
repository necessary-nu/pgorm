// Personal and classified data declarations in the terse model form:
// Educator.key(), CvAnswer("text"), MessageBody("text", { of: "senderId" }),
// Note("text", { of: allOf("studentId", "teacherId") }), ApiToken("text"),
// retainFrom("timestamptz"), and third-argument noPersonalData / gated,
// lowering to the exact same shape, migration SQL, and refusals as the object form.
// [spec:pgorm:req:napi.personal-data-terse/test]

import assert from "node:assert/strict";
import { after, before, beforeEach, test } from "node:test";
import { inspect } from "node:util";

import {
  activity,
  allOf,
  anyOf,
  classification,
  classifiedData,
  ClassifiedCategory,
  column,
  ConstructionError,
  fromModel,
  gdpr,
  hold,
  type InsertOf,
  key,
  model,
  nullable,
  personal,
  PersonalCategory,
  personalData,
  type Pool,
  Pool as PoolClass,
  pseudonymKey,
  recipient,
  replace,
  retainFor,
  retainFrom,
  type RowOf,
  scope,
  scoped,
  subject,
  Subject,
  Uuid,
  varchar,
  via,
} from "../lib/index.js";
import { mistyped, scratchDatabase } from "./support.ts";

const CompanyId = scope("CompanyId");
const Educator = subject("educator", { key: "uuid", label: "Educators" });
const Student = subject("student", { key: "i64", label: "Students" });

const Level = classification("level", ["public", "internal", "confidential", "restricted"]);

const Hosting = recipient("hosting", {
  label: "Cloud Hosting",
  kind: "processor",
  countries: ["NO"],
  gdpr: gdpr.recipient(),
});

const Teaching = activity("teaching", {
  label: "Teaching",
  purposes: ["running courses and grading"],
  recipients: [Hosting],
  gate: "none",
  automatedDecisions: [],
  whenRestricted: "stop",
  gdpr: gdpr.activity({ basis: "contract", directMarketing: false }),
});

const Digest = activity("digest", {
  label: "Weekly digest",
  purposes: ["sending a weekly summary"],
  recipients: [Hosting],
  gate: "optIn",
  automatedDecisions: [],
  whenRestricted: "stop",
  gdpr: gdpr.activity({ basis: "consent", directMarketing: true }),
});

const ArchiveHold = hold("archive_law", {
  label: "Education archive",
  gdpr: gdpr.hold({ ground: "legalObligation" }),
});

const Evidence = hold("accountability", {
  label: "Accountability evidence",
  gdpr: gdpr.hold({ ground: "legalObligation" }),
});

const CvAnswer = personalData("cv_answer", {
  label: "CV Answer",
  activity: [Teaching, Digest],
  retain: "untilErasure",
  erase: replace("[erased]"),
  level: Level.confidential,
  gdpr: gdpr.category(),
});

const MessageBody = personalData("message_body", {
  label: "Message Body",
  activity: Teaching,
  retain: retainFor({ years: 5, from: "sentAt" }),
  erase: "null",
  hold: ArchiveHold,
  level: Level.confidential,
  gdpr: gdpr.category(),
});

const NoteLink = personalData("note_link", {
  label: "Shared Note Link",
  activity: Teaching,
  retain: "untilErasure",
  erase: "null",
  level: Level.internal,
  gdpr: gdpr.category(),
});

const Note = personalData("note", {
  label: "Shared Note",
  activity: Teaching,
  retain: "untilErasure",
  erase: "deleteRow",
  level: Level.confidential,
  gdpr: gdpr.category(),
});

const ApiToken = classifiedData("api_token", {
  label: "API Token",
  retain: "untilDeleted",
  erase: "null",
  level: Level.restricted,
});

function buildObjectModels(schema: string) {
  const EducatorProfile = model("educator_profile", {
    schema,
    columns: {
      id: column("uuid", { primaryKey: true, subject: Educator }),
      cvAnswer: column("text", { name: "cv_answer", personal: CvAnswer }),
      bio: column("text", { nullable: true, personal: CvAnswer }),
      apiToken: column("text", { name: "api_token", nullable: true, classified: ApiToken }),
    },
    gated: true,
  });

  const Thread = model("thread", {
    schema,
    columns: {
      id: column("i64", { primaryKey: true, autoIncrement: true }),
      educatorId: column("uuid", { name: "educator_id", subject: Educator }),
    },
    noPersonalData: true,
  });

  const Message = model("message", {
    schema,
    columns: {
      id: column("i64", { primaryKey: true, autoIncrement: true }),
      threadId: column("i64", { name: "thread_id" }),
      senderId: column("uuid", { name: "sender_id", subject: Educator }),
      sentAt: column("timestamptz", { name: "sent_at", retainFrom: true }),
      body: column("text", { nullable: true, personal: MessageBody, of: "senderId" }),
      threadCopy: column("text", { name: "thread_copy", nullable: true, personal: MessageBody, of: via(Thread) }),
    },
    gated: true,
  });
  Message.belongsTo(Thread, { from: "threadId", to: "id" });

  const SharedNote = model("shared_note", {
    schema,
    columns: {
      id: column("i64", { primaryKey: true, autoIncrement: true }),
      studentId: column("i64", { name: "student_id", nullable: true, subject: Student, personal: NoteLink, of: "studentId" }),
      teacherId: column("uuid", { name: "teacher_id", nullable: true, subject: Educator, personal: NoteLink, of: "teacherId" }),
      content: column("text", { personal: Note, of: allOf("studentId", "teacherId") }),
      alert: column("text", { nullable: true, personal: CvAnswer, of: anyOf("studentId", "teacherId") }),
    },
  });

  return { EducatorProfile, Thread, Message, SharedNote };
}

function buildTerseModels(schema: string) {
  const EducatorProfile = model("educator_profile", {
    id: Educator.key({ primaryKey: true }),
    cvAnswer: CvAnswer("text"),
    bio: nullable(CvAnswer("text")),
    apiToken: nullable(ApiToken("text")),
  }, { schema, gated: true });

  const Thread = model("thread", {
    id: key("i64"),
    educatorId: Educator.key(),
  }, { schema, noPersonalData: true });

  const Message = model("message", {
    id: key("i64"),
    threadId: "i64",
    senderId: Educator.key(),
    sentAt: retainFrom("timestamptz"),
    body: nullable(MessageBody("text", { of: "senderId" })),
    threadCopy: MessageBody(nullable("text"), { of: via(Thread) }),
  }, { schema, gated: true });
  Message.belongsTo(Thread, { from: "threadId", to: "id" });

  const SharedNote = model("shared_note", {
    id: key("i64"),
    studentId: nullable(NoteLink(Student.key(), { of: "studentId" })),
    teacherId: nullable(NoteLink(Educator.key(), { of: "teacherId" })),
    content: Note("text", { of: allOf("studentId", "teacherId") }),
    alert: nullable(CvAnswer("text", { of: anyOf("studentId", "teacherId") })),
  }, { schema });

  return { EducatorProfile, Thread, Message, SharedNote };
}

// [spec:pgorm:req:napi.personal-data-terse/test]
test("terse personal-data declarations lower byte-for-byte identically to the object form", () => {
  assert.ok(Educator instanceof Subject);
  assert.ok(CvAnswer instanceof PersonalCategory);
  assert.ok(ApiToken instanceof ClassifiedCategory);
  assert.equal(CvAnswer.name, "cv_answer");
  assert.equal(ApiToken.name, "api_token");
  assert.equal(CvAnswer.label, "CV Answer");
  assert.equal(ApiToken.level, Level.restricted);
  assert.ok(Object.isFrozen(CvAnswer));
  assert.ok(Object.isFrozen(ApiToken));

  const obj = buildObjectModels("pd_parity");
  const terse = buildTerseModels("pd_parity");

  for (const name of ["EducatorProfile", "Thread", "Message", "SharedNote"] as const) {
    assert.deepStrictEqual(terse[name].describe(), obj[name].describe(), `${name}.describe()`);
    assert.equal(
      fromModel(terse[name]).table.inspect().sql,
      fromModel(obj[name]).table.inspect().sql,
      `${name} DDL`,
    );
  }

  const invObj = personal.inventory([obj.EducatorProfile, obj.Thread, obj.Message, obj.SharedNote], {
    regimes: [gdpr.regime],
    functions: "invoker",
    evidence: { years: 6, hold: Evidence },
    restrictable: true,
    accessRecord: "pgorm_audit",
  });
  const invTerse = personal.inventory([terse.EducatorProfile, terse.Thread, terse.Message, terse.SharedNote], {
    regimes: [gdpr.regime],
    functions: "invoker",
    evidence: { years: 6, hold: Evidence },
    restrictable: true,
    accessRecord: "pgorm_audit",
  });

  assert.deepStrictEqual(invTerse.completeness(), []);
  assert.deepStrictEqual(invTerse.completeness(), invObj.completeness());
  assert.equal(invTerse.migrationFile("001_pd").text, invObj.migrationFile("001_pd").text);
  assert.equal(invTerse.accessRecordFile("002_audit").text, invObj.accessRecordFile("002_audit").text);
  assert.equal(invTerse.report().toString(), invObj.report().toString());
  assert.equal(gdpr.records(invTerse).toString(), gdpr.records(invObj).toString());

  // Category called on an existing Column (such as varchar(n)) preserves columnType.
  const VarcharPersonal = model("vp", {
    id: Educator.key({ primaryKey: true }),
    headline: CvAnswer(varchar(80)),
  });
  assert.equal(
    fromModel(VarcharPersonal).table.inspect().sql,
    `CREATE TABLE "vp" ( "id" uuid NOT NULL, "headline" varchar(80) NOT NULL, PRIMARY KEY ("id") )`,
  );
});

// [spec:pgorm:req:napi.personal-data-terse/test]
test("terse personal-data declarations produce the same refusals as the object form", () => {
  // Classified column cannot take `of`
  assert.throws(
    () => model("bad_classified_of", { id: Educator.key({ primaryKey: true }), tok: ApiToken("text", { of: "id" }) }),
    (error: unknown) => error instanceof ConstructionError && error.message.includes("cannot take `of`"),
  );

  // Non-nullable `allOf` link refused identically to the object form
  assert.throws(
    () =>
      model("non_null_all_of", {
        id: key("i64"),
        studentId: Student.key(),
        teacherId: Educator.key(),
        content: Note("text", { of: allOf("studentId", "teacherId") }),
      }),
    (error: unknown) => error instanceof ConstructionError && error.message.includes("not nullable"),
  );

  // Column cannot be both personal and classified
  assert.throws(
    () => model("both_cats", { id: Educator.key({ primaryKey: true }), x: CvAnswer("text", { classified: ApiToken }) }),
    (error: unknown) => error instanceof ConstructionError && error.message.includes("both `personal` and `classified`"),
  );

  // Unreviewed subject table (missing noPersonalData: true) surfaces in completeness()
  const Unreviewed = model("unreviewed", { id: key("i64"), educatorId: Educator.key() });
  const inv = personal.inventory([Unreviewed], {
    functions: "invoker",
    evidence: { years: 3, hold: Evidence },
  });
  const gaps = inv.completeness();
  assert.equal(gaps.length, 1);
  assert.equal(gaps[0]?.kind, "unreviewed");

  // Helper argument validation
  assert.throws(() => Educator.key({ subject: Student }), ConstructionError);
  assert.throws(() => Educator.key("bad" as never), mistyped(/options are an object/));
  assert.throws(() => CvAnswer("text", { personal: Note }), ConstructionError);
  assert.throws(() => ApiToken("text", { classified: classifiedData("other", { retain: "untilDeleted", erase: "null" }) }), ConstructionError);
  assert.throws(() => retainFrom("timestamptz", { retainFrom: false }), ConstructionError);
  assert.throws(() => CvAnswer(42 as never), TypeError);

  // Gated terse model refuses ungated reads and purpose mismatches
  const { EducatorProfile } = buildTerseModels("pd_gate_refusal");
  assert.throws(
    () => EducatorProfile.find(),
    (error: unknown) => error instanceof ConstructionError && error.message.includes("findFor"),
  );
  const TeachingOnly = model("teaching_only", {
    id: Educator.key({ primaryKey: true }),
    note: Note("text"),
  }, { gated: true });
  assert.throws(
    () => TeachingOnly.findFor(Digest),
    (error: unknown) => error instanceof ConstructionError && error.message.includes("digest"),
  );
});

// [spec:pgorm:req:napi.personal-data-terse/test]
function checkTersePersonalTypes() {
  const Good = model("good_terse_pd", {
    id: key("i64"),
    senderId: Educator.key(),
    studentId: Student.key(),
    sentAt: retainFrom("timestamptz"),
    answer: CvAnswer("text", { of: "senderId" }),
    optAnswer: nullable(CvAnswer("text", { of: "senderId" })),
    shared: Note("text", { of: allOf("studentId", "senderId") }),
    either: CvAnswer("text", { of: anyOf("studentId", "senderId") }),
    secret: nullable(ApiToken("text")),
  }, { schema: "typed_pd" });

  const row = null as unknown as RowOf<typeof Good>;
  const sender: Uuid = row.senderId;
  const student: bigint = row.studentId;
  const sentAt: Temporal.Instant = row.sentAt;
  const answer: string = row.answer;
  const optAnswer: string | null = row.optAnswer;
  const secret: string | null = row.secret;

  const ins: InsertOf<typeof Good> = {
    senderId: new Uuid("01900000-0000-7000-8000-000000000001"),
    studentId: 1n,
    sentAt: Temporal.Now.instant().round("microsecond"),
    answer: "a",
    shared: "s",
    either: "e",
  };

  // @ts-expect-error: Educator.key() has kind "uuid", refusing a number
  const wrongSubjectType: InsertOf<typeof Good> = { ...ins, senderId: 123 };

  // @ts-expect-error: `of` names a field not on the terse model
  model("bad_terse_of", {
    id: Educator.key({ primaryKey: true }),
    body: MessageBody("text", { of: "missingSender" }),
  });

  // @ts-expect-error: `of` inside nullable(Category(...)) still validates field names
  model("bad_terse_nullable_of", {
    id: Educator.key({ primaryKey: true }),
    body: nullable(MessageBody("text", { of: "missingSender" })),
  });

  // @ts-expect-error: `allOf` naming a missing field on a terse model
  model("bad_terse_all_of", {
    id: key("i64"),
    senderId: Educator.key(),
    note: Note("text", { of: allOf("senderId", "noSuchField") }),
  });

  // @ts-expect-error: `anyOf` naming a missing field on a terse model
  model("bad_terse_any_of", {
    id: key("i64"),
    senderId: Educator.key(),
    note: CvAnswer("text", { of: anyOf("senderId", "noSuchField") }),
  });

  return [sender, student, sentAt, answer, optAnswer, secret, wrongSubjectType];
}

// [spec:pgorm:req:napi.personal-data-terse/test]
test("TypeScript validates Educator.key() types and of/anyOf/allOf links in terse models", () => {
  assert.equal(typeof checkTersePersonalTypes, "function");
});

// ---------------------------------------------------------------------------
// Live PostgreSQL 19 end-to-end lifecycle with terse personal-data models
// ---------------------------------------------------------------------------

let database: { pool: Pool; drop(): Promise<void> } | undefined;

function pool(): Pool {
  if (!database) throw new Error("scratch database not initialized");
  return database.pool;
}

const live = buildTerseModels("pd_terse_live");
const liveInv = personal.inventory([live.EducatorProfile, live.Thread, live.Message, live.SharedNote], {
  regimes: [gdpr.regime],
  functions: "invoker",
  evidence: { years: 6, hold: Evidence },
  restrictable: true,
});

before(async () => {
  const scratch = await scratchDatabase("pgorm_napi_personal_terse");
  const p = new PoolClass(scratch.dsn, { maxSize: 2 });
  await p.batchExecute("CREATE EXTENSION IF NOT EXISTS pgcrypto; CREATE SCHEMA pd_terse_live;");
  for (const m of [live.EducatorProfile, live.Thread, live.Message, live.SharedNote]) {
    await p.execute(fromModel(m).table.inspect().sql);
  }
  await p.batchExecute(liveInv.migrationFile("001_terse_pd").text);
  database = {
    pool: p,
    async drop() {
      await p.close();
      await scratch.drop();
    },
  };
});

beforeEach(async () => {
  await pool().execute(
    "TRUNCATE pd_terse_live.shared_note, pd_terse_live.message, pd_terse_live.thread, pd_terse_live.educator_profile RESTART IDENTITY CASCADE",
  );
});

after(async () => {
  await database?.drop();
});

// [spec:pgorm:req:napi.personal-data-terse/test]
test("live PG 19 lifecycle on terse personal-data models: verify, gates, masking, export, erase", async () => {
  assert.deepStrictEqual(await liveInv.verify(pool()), []);

  const adaId = new Uuid("01900000-0000-7000-8000-000000000001");
  await live.EducatorProfile.insertFor(Teaching, {
    id: adaId,
    cvAnswer: "10 years teaching mathematics",
    bio: "Loves proofs",
    apiToken: "sk-live-secret",
  }).execute(pool());

  const thread = await live.Thread.insert({ educatorId: adaId }).returning().one(pool());
  await live.Message.insertFor(Teaching, {
    threadId: thread.id,
    senderId: adaId,
    sentAt: Temporal.Now.instant().round("microsecond"),
    body: "See syllabus attached",
  }).execute(pool());

  // Digest requires opt-in before rows appear
  assert.deepStrictEqual(await live.EducatorProfile.selectFor(Digest, "id", "cvAnswer").all(pool()), []);
  await liveInv.choice("digest opt-in", "self").optIn(pool(), Educator(adaId), Digest);
  const digestRows = await live.EducatorProfile.selectFor(Digest, "id", "cvAnswer").all(pool());
  assert.equal(digestRows.length, 1);
  assert.equal(digestRows[0]?.cvAnswer, "10 years teaching mathematics");

  // Masking hides personal and classified values in inspect() while property access stays plain
  const profile = await live.EducatorProfile.findFor(Teaching).one(pool());
  assert.ok(inspect(profile).includes("cvAnswer: <personal>"));
  assert.ok(inspect(profile).includes("apiToken: <classified>"));
  assert.ok(!inspect(profile).includes("sk-live-secret"));

  const exported = await liveInv.export(pool(), Educator(adaId));
  assert.ok(exported.tables.some((t) => t.table === "educator_profile" && t.rows.length === 1));
  assert.ok(exported.tables.some((t) => t.table === "message" && t.rows.length === 1));

  const erased = await liveInv.key(pseudonymKey(new Uint8Array(32).fill(7))).erase(pool(), Educator(adaId));
  const profErased = erased.tables.find((t) => t.table === "educator_profile");
  const msgErased = erased.tables.find((t) => t.table === "message");
  assert.ok(profErased?.erased.some((e) => e.column === "cv_answer"));
  assert.ok(msgErased?.held.some((h) => h.hold === "archive_law"));
});

// [spec:pgorm:req:napi.personal-data-terse/test]
test("terse personal-data model composes with scoped(CompanyId) cleanly", () => {
  const TenantProfile = model("tenant_profile", {
    id: Educator.key({ primaryKey: true }),
    companyId: scoped(CompanyId),
    cvAnswer: CvAnswer("text"),
  }, { schema: "pd_scoped_terse", gated: true });

  const TenantProfileObj = model("tenant_profile", {
    schema: "pd_scoped_terse",
    columns: {
      id: column("uuid", { primaryKey: true, subject: Educator }),
      companyId: column("i64", { name: "company_id", scope: CompanyId }),
      cvAnswer: column("text", { name: "cv_answer", personal: CvAnswer }),
    },
    gated: true,
  });

  const invA = personal.inventory([TenantProfile], {
    regimes: [gdpr.regime],
    context: CompanyId,
    functions: "invoker",
    evidence: { years: 3, hold: Evidence },
  });
  const invB = personal.inventory([TenantProfileObj], {
    regimes: [gdpr.regime],
    context: CompanyId,
    functions: "invoker",
    evidence: { years: 3, hold: Evidence },
  });
  assert.equal(invA.migrationFile("001_scoped").text, invB.migrationFile("001_scoped").text);
});
