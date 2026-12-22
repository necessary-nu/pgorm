// Personal and classified data declarations, regimes (built-in and custom JS),
// gated statements and purpose limitation, inventory migration/verification/
// export/erasure/choices/disclosures/sweep/offboarding/reports, masking and
// error scrubbing, and TypeScript static checks.

import assert from "node:assert/strict";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, beforeEach, test } from "node:test";
import { inspect } from "node:util";

import {
  activity,
  allOf,
  anyOf,
  app,
  ccpa,
  classification,
  classifiedData,
  column,
  connect,
  ConstructionError,
  customer,
  disclosure,
  every,
  fromModel,
  gdpr,
  hold,
  InstrumentedPool,
  type MetricsCollector,
  model,
  personal,
  personalData,
  pipeline as pl,
  Pool,
  pseudonymKey,
  recipient,
  replace,
  retainFor,
  scope,
  subject,
  ukGdpr,
  UniqueViolationError,
  Uuid,
  via,
} from "../lib/index.js";
import { scratchDatabase } from "./support.ts";

// ---------------------------------------------------------------------------
// Shared privacy declarations for tests
// ---------------------------------------------------------------------------

const CompanyId = scope("CompanyId");
const CustomerId = subject("customer", { key: "i64", label: "Customers" });
const EducatorId = subject("educator", { key: "uuid", label: "Educators" });

const Level = classification("level", ["public", "internal", "confidential", "restricted"]);

const Hosting = recipient("hosting", {
  label: "Cloud Hosting",
  kind: "processor",
  countries: ["NO"],
  gdpr: gdpr.recipient(),
  ukGdpr: ukGdpr.recipient({ transfers: { NO: "adequacy" } }),
  ccpa: ccpa.recipient({ kind: "serviceProvider" }),
  app: app.recipient({ overseas: { NO: "reasonableSteps" } }),
});

const Mailer = recipient("mailer", {
  label: "Newsletter Mailer",
  kind: "processor",
  countries: ["IE"],
  gdpr: gdpr.recipient(),
  ukGdpr: ukGdpr.recipient({ transfers: { IE: "adequacy" } }),
  ccpa: ccpa.recipient({ kind: "serviceProvider" }),
  app: app.recipient({ overseas: { IE: "reasonableSteps" } }),
});

const Orders = activity("orders", {
  label: "Order fulfilment",
  purposes: ["taking and delivering orders"],
  recipients: [Hosting],
  gate: "none",
  automatedDecisions: [],
  whenRestricted: "stop",
  gdpr: gdpr.activity({ basis: "contract", directMarketing: false }),
  ukGdpr: ukGdpr.activity({ basis: "contract", directMarketing: false }),
  ccpa: ccpa.activity({ businessPurposes: ["performingServices"], sold: false, shared: false }),
  app: app.activity({ purpose: "primary", directMarketing: false }),
});

const Newsletter = activity("newsletter", {
  label: "Monthly newsletter",
  purposes: ["sending the monthly newsletter"],
  recipients: [Hosting, Mailer],
  gate: "optIn",
  automatedDecisions: [],
  whenRestricted: "stop",
  gdpr: gdpr.activity({ basis: "consent", directMarketing: true }),
  ukGdpr: ukGdpr.activity({ basis: "consent", directMarketing: true }),
  ccpa: ccpa.activity({ businessPurposes: ["performingServices"], sold: false, shared: false }),
  app: app.activity({ purpose: "consent", directMarketing: true }),
});

const Analytics = activity("analytics", {
  label: "Product analytics",
  purposes: ["measuring product usage"],
  recipients: [Hosting],
  gate: "optOut",
  automatedDecisions: [],
  whenRestricted: "stop",
  gdpr: gdpr.activity({ basis: "legitimateInterests", directMarketing: false }),
  ukGdpr: ukGdpr.activity({ basis: "legitimateInterests", directMarketing: false }),
  ccpa: ccpa.activity({ businessPurposes: ["internalResearch"], sold: false, shared: false }),
  app: app.activity({ purpose: { expected: "related" }, directMarketing: false }),
});

const ProcessorActivity = activity("hosted_crm", {
  label: "Hosted CRM",
  purposes: ["storing customer contacts on behalf of tenants"],
  recipients: [Hosting],
  gate: "none",
  automatedDecisions: [],
  processor: true,
  gdpr: gdpr.activity({ basis: "contract", directMarketing: false }),
});

const Bookkeeping = hold("bookkeeping", {
  label: "Bookkeeping Act",
  gdpr: gdpr.hold({ ground: "legalObligation" }),
  ukGdpr: ukGdpr.hold({ ground: "legalObligation" }),
  ccpa: ccpa.hold({ exception: "legalObligation" }),
  app: app.hold({ reason: "requiredByLaw" }),
});

const EvidenceHold = hold("accountability", {
  label: "Accountability evidence",
  gdpr: gdpr.hold({ ground: "legalObligation" }),
  ukGdpr: ukGdpr.hold({ ground: "legalObligation" }),
  ccpa: ccpa.hold({ exception: "legalObligation" }),
  app: app.hold({ reason: "requiredByLaw" }),
});

const Contact = personalData("contact", {
  label: "Contact name",
  activity: Orders,
  retain: "untilErasure",
  erase: replace("[erased]"),
  level: Level.confidential,
  gdpr: gdpr.category(),
  ukGdpr: ukGdpr.category(),
  ccpa: ccpa.category({ category: "identifiers", retentionCriteria: "While account is active" }),
  app: app.category(),
});

const Email = personalData("email", {
  label: "Email address",
  activity: [Orders, Newsletter, Analytics],
  retain: "untilErasure",
  erase: "pseudonymise",
  level: Level.confidential,
  gdpr: gdpr.category(),
  ukGdpr: ukGdpr.category(),
  ccpa: ccpa.category({ category: "identifiers", retentionCriteria: "While account is active" }),
  app: app.category(),
});

const InvoiceNote = personalData("invoice_note", {
  label: "Invoice line",
  activity: Orders,
  retain: retainFor({ years: 5, from: "issuedAt" }),
  erase: "null",
  hold: Bookkeeping,
  level: Level.confidential,
  gdpr: gdpr.category(),
  ukGdpr: ukGdpr.category(),
  ccpa: ccpa.category({ category: "commercial", retentionCriteria: "While account is active" }),
  app: app.category(),
});

const GiftLink = personalData("gift_link", {
  label: "Gift party link",
  activity: Orders,
  retain: "untilErasure",
  erase: "null",
  level: Level.internal,
  gdpr: gdpr.category(),
  ukGdpr: ukGdpr.category(),
  ccpa: ccpa.category({ category: "commercial", retentionCriteria: "While account is active" }),
  app: app.category(),
});

const GiftMessage = personalData("gift_message", {
  label: "Gift message",
  activity: Orders,
  retain: "untilErasure",
  erase: "deleteRow",
  level: Level.confidential,
  gdpr: gdpr.category(),
  ukGdpr: ukGdpr.category(),
  ccpa: ccpa.category({ category: "commercial", retentionCriteria: "While account is active" }),
  app: app.category(),
});

const ThreadBody = personalData("thread_body", {
  label: "Support message",
  activity: Orders,
  retain: "untilErasure",
  erase: "deleteRow",
  level: Level.confidential,
  gdpr: gdpr.category(),
  ukGdpr: ukGdpr.category(),
  ccpa: ccpa.category({ category: "identifiers", retentionCriteria: "While account is active" }),
  app: app.category(),
});

const SharedNote = personalData("shared_note", {
  label: "Shared note",
  activity: Orders,
  retain: "untilErasure",
  erase: "null",
  level: Level.confidential,
  gdpr: gdpr.category(),
  ukGdpr: ukGdpr.category(),
  ccpa: ccpa.category({ category: "identifiers", retentionCriteria: "While account is active" }),
  app: app.category(),
});

const PaymentToken = classifiedData("payment_token", {
  label: "Payment token",
  retain: "untilDeleted",
  erase: "null",
  level: Level.restricted,
});

// ---------------------------------------------------------------------------
// Unscoped models
// ---------------------------------------------------------------------------

const CustomerModel = model("customer", {
  schema: "napi_personal",
  columns: {
    id: column("i64", { primaryKey: true, subject: CustomerId }),
    name: column("text", { personal: Contact, personalLabel: "Full name" }),
    email: column("text", { personal: Email }),
    token: column("text", { nullable: true, classified: PaymentToken }),
  },
  uniqueKeys: [{ fields: ["email"], name: "customer_email_uniq" }],
});

const InvoiceModel = model("invoice", {
  schema: "napi_personal",
  columns: {
    id: column("i64", { primaryKey: true, generated: "byDefault" }),
    customerId: column("i64", { name: "customer_id", subject: CustomerId }),
    issuedAt: column("timestamptz", { name: "issued_at", retainFrom: true }),
    summary: column("text", { nullable: true, personal: InvoiceNote }),
  },
  gated: true,
});

const GiftModel = model("gift", {
  schema: "napi_personal",
  columns: {
    id: column("i64", { primaryKey: true, generated: "byDefault" }),
    giverId: column("i64", { name: "giver_id", nullable: true, subject: CustomerId, personal: GiftLink, of: "giverId" }),
    receiverId: column("i64", {
      name: "receiver_id",
      nullable: true,
      subject: CustomerId,
      personal: GiftLink,
      of: "receiverId",
    }),
    note: column("text", { personal: GiftMessage, of: allOf("giverId", "receiverId") }),
  },
  gated: true,
});

const NoteModel = model("shared_note", {
  schema: "napi_personal",
  columns: {
    id: column("i64", { primaryKey: true, generated: "byDefault" }),
    ownerId: column("i64", { name: "owner_id", subject: CustomerId }),
    editorId: column("i64", { name: "editor_id", subject: CustomerId }),
    text: column("text", { nullable: true, personal: SharedNote, of: anyOf("ownerId", "editorId") }),
  },
  gated: true,
});

const ThreadModel = model("thread", {
  schema: "napi_personal",
  columns: {
    id: column("i64", { primaryKey: true, generated: "byDefault" }),
    customerId: column("i64", { name: "customer_id", subject: CustomerId }),
  },
  noPersonalData: true,
});

const MessageModel = model("message", {
  schema: "napi_personal",
  columns: {
    id: column("i64", { primaryKey: true, generated: "byDefault" }),
    threadId: column("i64", { name: "thread_id" }),
    body: column("text", { personal: ThreadBody, of: via(ThreadModel) }),
  },
  gated: true,
});
MessageModel.belongsTo(ThreadModel, { from: "threadId", to: "id" });

// Gated model (explicitly gated and with opt-in / opt-out / stop-on-restriction activities)
const SubscriberModel = model("subscriber", {
  schema: "napi_personal",
  columns: {
    id: column("i64", { primaryKey: true, subject: CustomerId }),
    name: column("text", { personal: Contact }),
    email: column("text", { personal: Email }),
    token: column("text", { nullable: true, classified: PaymentToken }),
  },
  gated: true,
});

// ---------------------------------------------------------------------------
// Scoped models (multi-tenant company scope)
// ---------------------------------------------------------------------------

const ScopedCustomer = model("scoped_customer", {
  schema: "napi_personal_scoped",
  columns: {
    id: column("i64", { primaryKey: true, subject: CustomerId }),
    companyId: column("i64", { name: "company_id", scope: CompanyId }),
    name: column("text", { personal: Contact }),
    email: column("text", { personal: Email }),
  },
  gated: true,
});

// ---------------------------------------------------------------------------
// Processor-role model
// ---------------------------------------------------------------------------

const TenantContactCategory = personalData("tenant_contact", {
  label: "Tenant contact",
  activity: ProcessorActivity,
  retain: "untilErasure",
  erase: "deleteRow",
  level: Level.confidential,
  gdpr: gdpr.category(),
});

const TenantContactModel = model("tenant_contact", {
  schema: "napi_personal_proc",
  columns: {
    id: column("i64", { primaryKey: true, subject: CustomerId }),
    companyId: column("i64", { name: "company_id", scope: CompanyId }),
    email: column("text", { personal: TenantContactCategory }),
  },
});

function refused(fn: () => unknown, pattern: string | RegExp) {
  assert.throws(fn, (err: unknown) => {
    assert.ok(err instanceof ConstructionError, `expected ConstructionError, got ${err}`);
    if (typeof pattern === "string") {
      assert.ok(err.message.includes(pattern), `expected ${JSON.stringify(err.message)} to include ${JSON.stringify(pattern)}`);
    } else {
      assert.match(err.message, pattern);
    }
    return true;
  });
}

// ---------------------------------------------------------------------------
// 1. Declarations, values, and immediate refusals
// ---------------------------------------------------------------------------

const deno = "Deno" in globalThis;

// [spec:pgorm:req:napi.personal-data/test]
// [spec:pgorm:req:bindings.personal-data/test]
test("declarations, classification ranks, and immediate Rust refusals", () => {
  assert.equal(CustomerId.subjectName, "customer");
  assert.equal(CustomerId.label, "Customers");
  assert.equal(CustomerId.layer, "pgorm_personal");
  assert.equal(EducatorId.subjectName, "educator");

  const uid = new Uuid("11111111-2222-3333-4444-555555555555");
  const ed = EducatorId(uid);
  assert.equal(ed.subject, EducatorId);
  assert.equal(inspect(ed), "educator(<personal>)");

  assert.equal(Level.public.rank, 0);
  assert.equal(Level.internal.rank, 1);
  assert.equal(Level.confidential.rank, 2);
  assert.equal(Level.restricted.rank, 3);

  assert.equal(Hosting.kind, "processor");
  assert.deepEqual(Hosting.countries, ["NO"]);
  assert.equal(Newsletter.gate, "optIn");
  assert.equal(Orders.whenRestricted, "stop");

  // gdpr.authorisedByLaw helper & ukGdpr.regime token
  const law = gdpr.authorisedByLaw("Statutory Act s.10");
  assert.equal(law.authorisedByLaw, "Statutory Act s.10");
  assert.equal(ukGdpr.regime.name, "uk_gdpr");
  assert.equal(gdpr.ukRegime.name, "uk_gdpr");
  const criminalAct = activity("criminal_checks", {
    purposes: ["background checks"],
    recipients: [Hosting],
    gate: "none",
    gdpr: gdpr.activity({ basis: "legalObligation", criminal: law, directMarketing: false }),
  });
  assert.equal(criminalAct.name, "criminal_checks");

  // accessRecordFile + checkFrozenAccessRecord + drift detection
  const auditInv = personal.inventory([CustomerModel], {
    functions: "invoker",
    evidence: { years: 1, hold: EvidenceHold },
    accessRecord: "audit_reader",
  });
  const auditMig = auditInv.accessRecordFile("001_access_record");
  assert.ok(auditMig.text.includes("audit_reader"));
  if (!deno) {
    const auditDir = mkdtempSync(join(tmpdir(), "pgorm-audit-"));
    try {
      auditMig.freeze(auditDir);
      auditInv.checkFrozenAccessRecord(auditDir);
      // Tampering with frozen file triggers drift ConstructionError
      writeFileSync(
        join(auditDir, "001_access_record.sql"),
        auditMig.text.replace(/[0-9a-f]{64}/, "0".repeat(64)),
      );
      refused(() => auditInv.checkFrozenAccessRecord(auditDir), /drift|digest|changed|mismatch|freeze/i);
    } finally {
      rmSync(auditDir, { recursive: true, force: true });
    }
  }

  // Immediate declaration refusals (Rust wording)
  refused(() => recipient("bad_cc", { kind: "processor", countries: ["NOR"] }), /country/i);
  refused(() => recipient("bad_kind", { kind: "bogus" as never, countries: ["NO"] }), /kind is one of/i);
  refused(() => activity("empty_p", { purposes: [], gate: "none" }), /purpose/i);
  refused(() => activity("bad_gate", { purposes: ["p"], gate: "always" as never }), /gate/i);
  refused(
    () => personalData("bad_ret", { activity: Orders, retain: "untilDeleted" as never, erase: "null" }),
    /retain|until/i,
  );
  refused(
    () => classifiedData("bad_ret", { retain: "untilErasure" as never, erase: "null" }),
    /retain|until/i,
  );
  refused(() => retainFor({}), /period|days|months|years/i);
  refused(() => pseudonymKey(new Uint8Array(0)), /key|empty|bytes/i);
  refused(
    () => gdpr.activity({ basis: "notABasis" as never, directMarketing: false }),
    /basis/i,
  );

  // Column & model declaration refusals
  refused(
    () =>
      model("both_cats", {
        columns: {
          id: column("i64", { primaryKey: true, subject: CustomerId }),
          x: column("text", { personal: Contact, classified: PaymentToken }),
        },
      }),
    /personal|classified/i,
  );
  refused(
    () =>
      model("of_without_personal", {
        columns: {
          id: column("i64", { primaryKey: true, subject: CustomerId }),
          x: column("text", { of: "id" }),
        },
      }),
    /of|personal/i,
  );
  refused(
    () =>
      model("wrong_subject_kind", {
        columns: {
          id: column("text", { primaryKey: true, subject: CustomerId }),
        },
      }),
    /subject|type|kind|bigint|i64/i,
  );
  refused(
    () =>
      model("no_pd_contradiction", {
        columns: {
          id: column("i64", { primaryKey: true, subject: CustomerId }),
          name: column("text", { personal: Contact }),
        },
        noPersonalData: true,
      }),
    /no_personal_data|noPersonalData|personal/i,
  );

  // via() without a belongsTo relation is refused when building an inventory
  const OrphanMsg = model("orphan_msg", {
    schema: "napi_personal",
    columns: {
      id: column("i64", { primaryKey: true }),
      threadId: column("i64", { name: "thread_id" }),
      body: column("text", { personal: ThreadBody, of: via(ThreadModel) }),
    },
  });
  refused(
    () =>
      personal.inventory([ThreadModel, OrphanMsg], {
        functions: "invoker",
        evidence: { years: 1, hold: EvidenceHold },
      }),
    /via|relation|thread/i,
  );
});

// ---------------------------------------------------------------------------
// 2. Built-in regimes & custom JavaScript host regime
// ---------------------------------------------------------------------------

// [spec:pgorm:req:napi.personal-data/test]
// [spec:pgorm:req:bindings.personal-regimes/test]
test("custom JavaScript host regime reads facts, runs check, and surfaces in report", () => {
  const seenDecls: string[] = [];
  const lgpd = {
    name: "lgpd",
    readFacts(decl: { readonly kind: string; readonly name: string }, facts: Record<string, unknown>) {
      seenDecls.push(`${decl.kind}:${decl.name}`);
      if (decl.kind === "activity" && typeof facts.legalBasis !== "string") {
        throw new Error("lgpd activity requires a string legalBasis");
      }
      return facts;
    },
    check(report: { readonly activities: readonly { readonly name: string; readonly facts: Record<string, unknown> }[] }) {
      for (const act of report.activities) {
        if (!act.facts.lgpd) throw new Error(`activity ${act.name} missing lgpd facts`);
      }
    },
  };

  const LgpdHost = recipient("lgpd_host", {
    kind: "processor",
    countries: ["BR"],
    facts: { lgpd: { role: "operador" } },
  });
  const LgpdAct = activity("lgpd_act", {
    purposes: ["order fulfilment"],
    recipients: [LgpdHost],
    gate: "none",
    facts: { lgpd: { legalBasis: "execucao_contrato" } },
  });
  const LgpdHold = hold("lgpd_hold", {
    label: "LGPD statutory hold",
    facts: { lgpd: { article: "16-I" } },
  });
  const LgpdName = personalData("lgpd_name", {
    activity: LgpdAct,
    retain: "untilErasure",
    erase: "null",
    facts: { lgpd: { sensitive: false } },
  });
  const LgpdUser = model("lgpd_user", {
    schema: "napi_lgpd",
    columns: {
      id: column("i64", { primaryKey: true, subject: CustomerId }),
      name: column("text", { nullable: true, personal: LgpdName }),
    },
  });

  const inv = personal.inventory([LgpdUser], {
    regimes: [lgpd],
    functions: "invoker",
    evidence: { years: 2, hold: LgpdHold },
  });
  assert.deepEqual(inv.regimes, ["lgpd"]);
  assert.ok(seenDecls.includes("activity:lgpd_act"));
  assert.ok(seenDecls.includes("recipient:lgpd_host"));
  assert.ok(seenDecls.includes("category:lgpd_name"));
  assert.ok(seenDecls.includes("hold:lgpd_hold"));

  const rep = inv.report();
  const actEntry = rep.activities.find((a) => a.name === "lgpd_act");
  assert.ok(actEntry);
  assert.deepEqual(actEntry.facts.lgpd, { legalBasis: "execucao_contrato" });

  // Bad facts rejected by readFacts -> ConstructionError
  const BadAct = activity("lgpd_bad_act", {
    purposes: ["broken"],
    recipients: [LgpdHost],
    gate: "none",
    facts: { lgpd: { legalBasis: 123 } },
  });
  const BadCat = personalData("lgpd_bad_cat", {
    activity: BadAct,
    retain: "untilErasure",
    erase: "null",
    facts: { lgpd: { sensitive: false } },
  });
  const BadModel = model("lgpd_bad", {
    schema: "napi_lgpd",
    columns: {
      id: column("i64", { primaryKey: true, subject: CustomerId }),
      x: column("text", { nullable: true, personal: BadCat }),
    },
  });
  refused(
    () =>
      personal.inventory([BadModel], {
        regimes: [lgpd],
        functions: "invoker",
        evidence: { years: 2, hold: LgpdHold },
      }),
    /legalBasis/,
  );

  // check() returning error strings -> ConstructionError
  const StrictRegime = {
    name: "strict",
    readFacts(_decl: unknown, facts: Record<string, unknown>) {
      return facts;
    },
    check() {
      return ["custom check failed: missing DPO"];
    },
  };
  const StrictHost = recipient("strict_host", {
    kind: "processor",
    countries: ["BR"],
    facts: { strict: { ok: true } },
  });
  const StrictAct = activity("strict_act", {
    purposes: ["billing"],
    recipients: [StrictHost],
    gate: "none",
    facts: { strict: { ok: true } },
  });
  const StrictHold = hold("strict_hold", { facts: { strict: { ok: true } } });
  const StrictName = personalData("strict_name", {
    activity: StrictAct,
    retain: "untilErasure",
    erase: "null",
    facts: { strict: { ok: true } },
  });
  const StrictUser = model("strict_user", {
    schema: "napi_strict",
    columns: {
      id: column("i64", { primaryKey: true, subject: CustomerId }),
      name: column("text", { nullable: true, personal: StrictName }),
    },
  });
  refused(
    () =>
      personal.inventory([StrictUser], {
        regimes: [StrictRegime],
        functions: "invoker",
        evidence: { years: 2, hold: StrictHold },
      }),
    /missing DPO/,
  );

  // Missing built-in GDPR facts refused at inventory build
  const PlainAct = activity("plain_act", { purposes: ["plain"], gate: "none" });
  const PlainCat = personalData("plain_cat", { activity: PlainAct, retain: "untilErasure", erase: "null" });
  const PlainModel = model("plain_user", {
    schema: "napi_plain",
    columns: {
      id: column("i64", { primaryKey: true, subject: CustomerId }),
      v: column("text", { nullable: true, personal: PlainCat }),
    },
  });
  refused(
    () =>
      personal.inventory([PlainModel], {
        regimes: [gdpr.regime],
        functions: "invoker",
        evidence: { years: 1, hold: EvidenceHold },
      }),
    /gdpr/i,
  );
});

// ---------------------------------------------------------------------------
// 3. Gated statements, purpose limitation, and SQL construction
// ---------------------------------------------------------------------------

// [spec:pgorm:req:napi.personal-data/test]
// [spec:pgorm:req:bindings.personal-gates/test]
test("gated models require an activity context and enforce purpose limitation", () => {
  // Missing activity context refused on gated model
  refused(() => SubscriberModel.find(), /gated|activity|choice gates/i);
  refused(() => SubscriberModel.select("email"), /gated|activity|choice gates/i);
  refused(() => SubscriberModel.findByKey({ id: 1n }), /gated|activity|choice gates/i);
  refused(() => SubscriberModel.insert({ id: 1n, name: "x", email: "x@e", token: null }), /gated|activity|choice gates/i);
  refused(() => SubscriberModel.update({ name: "x" }), /gated|activity|choice gates/i);
  refused(() => SubscriberModel.delete(), /gated|activity|choice gates/i);
  refused(() => SubscriberModel.graph(), /gated|activity|choice gates/i);
  refused(() => pl.from(SubscriberModel), /gated|activity|choice gates/i);

  // Purpose limitation: Newsletter covers `email`, NOT `name` (which is only under Orders)!
  refused(() => SubscriberModel.findFor(Newsletter), /purpose|name|contact|newsletter/i);
  refused(() => SubscriberModel.selectFor(Newsletter, "name"), /purpose|name|contact|newsletter/i);
  refused(() => SubscriberModel.updateFor(Newsletter, { name: "x" }).allRows(), /purpose|name|contact|newsletter/i);

  // Selecting only `id` and `email` under Newsletter succeeds and adds consent + restriction gate!
  const nlInsp = SubscriberModel.selectFor(Newsletter, "id", "email").inspect();
  const nlVals = nlInsp.values.map((v) => v.value);
  assert.ok(nlInsp.sql.includes("pgorm_personal"), nlInsp.sql);
  assert.ok(nlVals.includes("opt_in"), inspect(nlVals));
  assert.ok(nlVals.includes("restrict"), inspect(nlVals));

  // Orders covers both `name` and `email`, so full findFor(Orders) succeeds (restriction check only)
  const ordInsp = SubscriberModel.findFor(Orders).inspect();
  const ordVals = ordInsp.values.map((v) => v.value);
  assert.ok(ordInsp.sql.includes("pgorm_personal"), ordInsp.sql);
  assert.ok(ordVals.includes("restrict"), inspect(ordVals));

  // Analytics is optOut: predicate excludes opt_out and restrict
  const anInsp = SubscriberModel.selectFor(Analytics, "id", "email").inspect();
  const anVals = anInsp.values.map((v) => v.value);
  assert.ok(anVals.includes("opt_out"), inspect(anVals));
  assert.ok(anVals.includes("restrict"), inspect(anVals));

  // Scoped + gated model requires BOTH CompanyId AND an activity
  refused(() => ScopedCustomer.findFor(CompanyId(1n)), /gated|activity/i);
  refused(() => ScopedCustomer.findFor(Orders as never), /CompanyId/);
  const scopedSql = ScopedCustomer.selectFor({ company: CompanyId(7n), activity: Newsletter }, "id", "email").inspect().sql;
  assert.ok(scopedSql.includes(`"scoped_customer"."company_id" = $1`), scopedSql);
  assert.ok(scopedSql.includes("pgorm_personal"), scopedSql);

  // Pipeline on gated model enforces activity + purpose limitation
  const pipeSql = pl.fromFor(Orders, SubscriberModel).inspect().sql;
  assert.ok(pipeSql.includes("pgorm_personal"), pipeSql);
  refused(() => pl.fromFor(Newsletter, SubscriberModel).inspect(), /purpose|name|contact|newsletter/i);
  const nlPipeSql = pl
    .fromFor(Newsletter, SubscriberModel)
    .select(pl.col(SubscriberModel, "id"), pl.col(SubscriberModel, "email"))
    .inspect().sql;
  assert.ok(nlPipeSql.includes("pgorm_personal"), nlPipeSql);

  // Join onto a gated model without context refused; joinFor with activity succeeds
  const OrderRow = model("order_row", {
    schema: "napi_personal",
    columns: { id: column("i64", { primaryKey: true }), subId: column("i64", { name: "sub_id" }) },
    noPersonalData: true,
  });
  const orderSub = OrderRow.belongsTo(SubscriberModel, { from: "subId", to: "id" });
  refused(() => OrderRow.find().join(orderSub), /joinFor|gated|activity/i);
  const joinSql = OrderRow.find().joinFor(Orders, orderSub).inspect().sql;
  assert.ok(joinSql.includes("pgorm_personal"), joinSql);
});

// ---------------------------------------------------------------------------
// 4. Masking of PseudonymKey (offline unit checks)
// ---------------------------------------------------------------------------

// [spec:pgorm:req:napi.personal-data/test]
// [spec:pgorm:req:bindings.personal-masking/test]
test("PseudonymKey masks bytes in inspect/toString and refuses JSON.stringify", () => {
  refused(() => pseudonymKey(new Uint8Array(16)), /32 bytes/i);
  const secretBytes = new Uint8Array(32).fill(7);
  const key = pseudonymKey(secretBytes);
  assert.equal(inspect(key), "PseudonymKey(<redacted>)");
  assert.equal(String(key), "PseudonymKey(<redacted>)");
  refused(() => JSON.stringify(key), /pseudonym|json|seriali/i);
});

// ---------------------------------------------------------------------------
// 5. Reports (neutral + GDPR + UK GDPR + CCPA + APP + processor)
// ---------------------------------------------------------------------------

// [spec:pgorm:req:napi.personal-data/test]
// [spec:pgorm:req:bindings.personal-regimes/test]
test("all regime reports and neutral reports have typed fields and Markdown toString()", () => {
  const inv = personal.inventory([CustomerModel, InvoiceModel, GiftModel, ThreadModel, MessageModel], {
    regimes: [gdpr.regime, gdpr.ukRegime, ccpa.regime, app.regime],
    functions: "invoker",
    evidence: { years: 6, hold: EvidenceHold },
    restrictable: true,
  });
  assert.deepEqual(inv.regimes, ["gdpr", "uk_gdpr", "ccpa", "app"]);
  assert.equal(inv.completeness().length, 0);

  const neutral = inv.report();
  assert.deepEqual(neutral.regimes, inv.regimes);
  assert.ok(neutral.subjects.some((s) => s.name === "customer"));
  assert.ok(neutral.categories.some((c) => c.columns.some((col) => col.table === "customer")));
  assert.ok(neutral.toString().includes("#"), "neutral report Markdown");

  const gdprRec = gdpr.records(inv);
  assert.ok(gdprRec.regimes[0]!.activities.some((a) => a.name === "orders" && a.basis === "Contract"));
  assert.ok(gdprRec.toString().includes("orders"));

  const ccpaDisc = ccpa.disclosures(inv);
  assert.ok(ccpaDisc.categories.some((c) => c.category === "Identifiers"));
  assert.ok(ccpaDisc.toString().length > 0);

  const appFacts = app.policyFacts(inv);
  assert.ok(appFacts.categories.length > 0);
  assert.ok(appFacts.purposes.length > 0);
  assert.ok(appFacts.toString().length > 0);

  // Processor inventory & GDPR Art. 30(2) processor records
  const procInv = personal.inventory([TenantContactModel], {
    regimes: [gdpr.regime],
    context: CompanyId,
    functions: "invoker",
    evidence: { years: 3, hold: EvidenceHold },
  });
  const cust = customer({ name: "Acme Corp", contact: "dpo@acme.example", context: "company=7" });
  const procReport = procInv.processorReport([cust]);
  assert.equal(procReport.sections.length, 1);
  assert.equal(procReport.sections[0]!.customer.name, "Acme Corp");
  assert.ok(procReport.toString().includes("Acme Corp"));

  const gdprProc = gdpr.processorRecords(procInv, [cust]);
  assert.equal(gdprProc.regimes[0]!.sections.length, 1);
  assert.ok(gdprProc.toString().includes("Acme Corp"));

  // Completeness gap detection on unreviewed table
  const Unreviewed = model("unreviewed", {
    schema: "napi_personal",
    columns: {
      id: column("i64", { primaryKey: true }),
      customerId: column("i64", { name: "customer_id", subject: CustomerId }),
      misc: column("text"),
    },
  });
  const gapInv = personal.inventory([CustomerModel, Unreviewed], {
    functions: "invoker",
    evidence: { years: 1, hold: EvidenceHold },
  });
  const gaps = gapInv.completeness();
  assert.ok(gaps.some((g) => g.kind === "unreviewed" && g.table.includes("unreviewed")));
  assert.ok(gaps[0]!.toString().length > 0);
});

// ---------------------------------------------------------------------------
// 6. Live PostgreSQL integration: migration, verify, frozen drift, gates,
//    export/portable, choices, disclosures, erase/pseudonymise/hold/allOf/via,
//    sweep, scoped lifecycle, masking & error scrubbing
// ---------------------------------------------------------------------------

let database: { dsn: string; drop(): Promise<void> };
let pool: Pool;

before(async () => {
  database = await scratchDatabase("personal");
  pool = await connect(database.dsn);
  await pool.batchExecute("CREATE EXTENSION IF NOT EXISTS pgcrypto");
});

after(async () => {
  await pool.close();
  await database.drop();
});

beforeEach(async () => {
  await pool.batchExecute(`
    DROP SCHEMA IF EXISTS pgorm_personal CASCADE;
    DROP SCHEMA IF EXISTS napi_personal CASCADE;
    DROP SCHEMA IF EXISTS napi_personal_scoped CASCADE;
  `);
});

// [spec:pgorm:req:napi.personal-data/test]
// [spec:pgorm:req:bindings.personal-inventory/test]
// [spec:pgorm:req:bindings.personal-masking/test]
test("live unscoped lifecycle: migration, verify, checkFrozen, gates, export, portable, disclosures, erase, sweep, masking", async () => {
  const inv = personal.inventory(
    [CustomerModel, InvoiceModel, GiftModel, NoteModel, ThreadModel, MessageModel],
    {
      regimes: [gdpr.regime, ccpa.regime, app.regime],
      functions: "invoker",
      evidence: { years: 6, hold: EvidenceHold },
      restrictable: true,
    },
  );

  // Create schema & tables from models, plus foreign keys for via(Thread)
  await pool.batchExecute("CREATE SCHEMA napi_personal");
  for (const m of [CustomerModel, InvoiceModel, GiftModel, NoteModel, ThreadModel, MessageModel]) {
    const schema = fromModel(m);
    for (const ddl of [...schema.enums, schema.table, ...schema.indexes, ...schema.comments]) {
      await pool.execute(ddl.inspect().sql);
    }
  }
  await pool.execute(
    `ALTER TABLE "napi_personal"."message" ADD CONSTRAINT "message_thread_fk" FOREIGN KEY ("thread_id") REFERENCES "napi_personal"."thread" ("id")`,
  );

  // Freeze migration & anonymizer into a temp directory and verify checkFrozen + drift
  const mig = inv.migrationFile("001_personal_layer");
  const anon = inv.anonymizerFile("002_anonymizer");
  assert.ok(anon.text.includes("SECURITY LABEL"));
  if (!deno) {
    const dir = mkdtempSync(join(tmpdir(), "pgorm-personal-"));
    try {
      mig.freeze(dir);
      inv.checkFrozen(dir);
      anon.freeze(dir);
      inv.checkFrozenAnonymizer(dir);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  }
  // Apply the generated personal layer SQL
  await pool.batchExecute(mig.text);

  // Verify database matches declarations cleanly
  const verified = await inv.verify(pool);
  assert.deepEqual(verified, []);

  // Seed data for Ada (1) and Bob (2)
  await CustomerModel.insertFor(Orders, { id: 1n, name: "Ada Lovelace", email: "ada@example.com", token: "tok_secret_ada" }).execute(pool);
  await CustomerModel.insertFor(Orders, { id: 2n, name: "Bob Builder", email: "bob@example.com", token: "tok_secret_bob" }).execute(pool);

  // Record masking: util.inspect hides personal/classified, property & JSON stay plain
  const loadedAda = await CustomerModel.findByKeyFor(Orders, { id: 1n }).one(pool);
  assert.equal(loadedAda.name, "Ada Lovelace");
  assert.equal(loadedAda.email, "ada@example.com");
  assert.equal(loadedAda.token, "tok_secret_ada");
  const inspectedAda = inspect(loadedAda);
  assert.ok(inspectedAda.includes("name: <personal>"), inspectedAda);
  assert.ok(inspectedAda.includes("email: <personal>"), inspectedAda);
  assert.ok(inspectedAda.includes("token: <classified>"), inspectedAda);
  assert.ok(!inspectedAda.includes("Ada Lovelace"), inspectedAda);
  assert.ok(!inspectedAda.includes("tok_secret_ada"), inspectedAda);
  assert.ok(
    JSON.stringify(loadedAda, (_k, v) => (typeof v === "bigint" ? v.toString() : v)).includes("ada@example.com"),
  );

  // Error scrubbing on unique constraint violation + InstrumentedPool metrics hook
  const recordedErrors: string[] = [];
  const collector: MetricsCollector = {
    recordConnectionAcquired() {},
    recordConnectionError() {},
    recordQuerySuccess() {},
    recordQueryError(_ctx, _duration, err) {
      recordedErrors.push(err.message);
    },
    recordTransactionBegin() {},
    recordTransactionCommit() {},
    recordTransactionRollback() {},
  };
  const metered = new InstrumentedPool(pool, collector);
  await assert.rejects(
    () => CustomerModel.insertFor(Orders, { id: 99n, name: "Dup", email: "ada@example.com", token: null }).execute(metered),
    (err: unknown) => {
      assert.ok(err instanceof UniqueViolationError, `expected UniqueViolationError, got ${err}`);
      assert.ok(!err.message.includes("ada@example.com"), `error leaked personal email: ${err.message}`);
      assert.ok(!(err.detail ?? "").includes("ada@example.com"), `detail leaked personal email: ${err.detail}`);
      return true;
    },
  );
  assert.ok(recordedErrors.length > 0);
  assert.ok(recordedErrors.every((e) => !e.includes("ada@example.com")), `metrics leaked email: ${recordedErrors}`);

  // Invoices: one recent (held by Bookkeeping for 5y), one old (expired 6y ago for sweep)
  const now = Temporal.Now.instant().round("microsecond");
  const sixYearsAgo = Temporal.Instant.from("2018-01-01T00:00:00Z");
  await InvoiceModel.insertFor(Orders, { customerId: 1n, issuedAt: now, summary: "Fresh invoice" }).execute(pool);
  await InvoiceModel.insertFor(Orders, { customerId: 2n, issuedAt: sixYearsAgo, summary: "Old invoice" }).execute(pool);

  // Gift between Ada (1) and Bob (2) using allOf("giverId", "receiverId")
  await GiftModel.insertFor(Orders, { giverId: 1n, receiverId: 2n, note: "Happy birthday Bob!" }).execute(pool);
  // Shared note between Ada (1) and Bob (2) using anyOf("ownerId", "editorId")
  await NoteModel.insertFor(Orders, { ownerId: 1n, editorId: 2n, text: "Joint memo" }).execute(pool);

  // Thread + message via(Thread)
  const thread = await ThreadModel.insert({ customerId: 1n }).returning().one(pool);
  await MessageModel.insertFor(Orders, { threadId: thread.id, body: "Please check my order" }).execute(pool);

  // Gated queries: optIn, optOut, restrict, unrestrict
  assert.deepEqual(await CustomerModel.selectFor(Newsletter, "id", "email").all(pool), []);
  const optInReport = await inv.choice("checkbox v1", "self").optIn(pool, CustomerId(1n), Newsletter);
  assert.equal(optInReport.entry.kind, "opt_in");
  assert.equal(optInReport.entry.statement, "checkbox v1");
  assert.ok(!inspect(optInReport).includes("self"), inspect(optInReport));

  const nlAfterOptIn = await CustomerModel.selectFor(Newsletter, "id", "email").all(pool);
  assert.equal(nlAfterOptIn.length, 1);
  assert.equal(nlAfterOptIn[0]!.id, 1n);

  // Analytics is optOut -> both Ada and Bob visible until Ada opts out
  assert.equal((await CustomerModel.selectFor(Analytics, "id", "email").all(pool)).length, 2);
  await inv.optOut(pool, CustomerId(1n), Analytics);
  const anAfterOptOut = await CustomerModel.selectFor(Analytics, "id", "email").all(pool);
  assert.equal(anAfterOptOut.length, 1);
  assert.equal(anAfterOptOut[0]!.id, 2n);

  // Restrict excludes Ada even from Orders (whenRestricted: "stop")
  await inv.restrict(pool, CustomerId(1n));
  const ordRestricted = await CustomerModel.findFor(Orders).all(pool);
  assert.equal(ordRestricted.length, 1);
  assert.equal(ordRestricted[0]!.id, 2n);
  await inv.unrestrict(pool, CustomerId(1n));
  assert.equal((await CustomerModel.findFor(Orders).all(pool)).length, 2);

  // Disclosure & recipients
  const disc = await inv.disclose(
    pool,
    CustomerId(1n),
    disclosure({ activity: Orders, recipient: Hosting, categories: [Email], source: "support", authority: "ticket-42" }),
  );
  assert.equal(disc.recipient, "hosting");
  assert.deepEqual(disc.categories, ["email"]);

  const recips = await inv.recipients(pool, CustomerId(1n));
  assert.ok(recips.declared.some((r) => r.name === "hosting"));
  assert.ok(recips.disclosed.some((d) => d.recipient === "hosting"));

  // Export + masking + GDPR Art. 20 portable view
  const exported = await inv.export(pool, CustomerId(1n));
  assert.equal(exported.subject.name, "customer");
  assert.equal(exported.subject.id, 1);
  const exportedCustomer = exported.tables.find((t) => t.table === "customer");
  assert.ok(exportedCustomer && exportedCustomer.rows.length === 1);
  assert.equal(exportedCustomer.rows[0]!.fields.find((f) => f.field === "name")?.label, "Full name");
  assert.ok(exported.tables.some((t) => t.table === "message" && t.rows.length === 1));
  assert.ok(exported.choices.length >= 4);
  assert.equal(exported.disclosures.length, 1);

  const inspectedExport = inspect(exported, { depth: 6 });
  assert.ok(!inspectedExport.includes("ada@example.com"), inspectedExport);
  assert.ok(!inspectedExport.includes("Please check my order"), inspectedExport);
  assert.ok(JSON.stringify(exported).includes("ada@example.com"));

  const portable = gdpr.portable(exported);
  assert.equal(portable.subject.name, "customer");
  assert.ok(portable.tables.some((t) => t.table === "customer"));

  // Erase Ada with pseudonymisation key
  const key = pseudonymKey(new Uint8Array(32).fill(7));
  const erasedAda = await inv.key(key).erase(pool, CustomerId(1n));
  const custErased = erasedAda.tables.find((t) => t.table === "customer");
  const invErased = erasedAda.tables.find((t) => t.table === "invoice");
  const msgErased = erasedAda.tables.find((t) => t.table === "message");
  assert.ok(custErased?.pseudonymised.some((p) => p.column === "email"));
  assert.ok(custErased?.erased.some((e) => e.column === "name"));
  assert.ok(invErased?.held.some((h) => h.column === "summary" && h.hold === "bookkeeping"));
  assert.equal(msgErased?.deleted, 1);

  // Verify database state after Ada's erasure
  const adaRow = await CustomerModel.findByKeyFor(Orders, { id: 1n }).one(pool);
  assert.equal(adaRow.name, "[erased]");
  assert.ok(adaRow.email.startsWith("pseudonym:"), adaRow.email);

  // Gift row still exists because Bob (2) has not been erased yet, while Ada's giver_id is nulled
  const giftsAfterAda = await GiftModel.findFor(Orders).all(pool);
  assert.equal(giftsAfterAda.length, 1);
  assert.equal(giftsAfterAda[0]!.giverId, null);
  assert.equal(giftsAfterAda[0]!.receiverId, 2n);

  // Shared note uses anyOf("ownerId", "editorId"), so erasing Ada immediately nulls `text`
  const notesAfterAda = await NoteModel.findFor(Orders).all(pool);
  assert.equal(notesAfterAda.length, 1);
  assert.equal(notesAfterAda[0]!.text, null);

  // Sweep erases Bob's expired 2018 invoice while leaving Ada's fresh invoice held
  const swept = await inv.key(key).sweep(pool, 100);
  const sweptInv = swept.tables.find((t) => t.table === "invoice");
  assert.ok(sweptInv?.categories.some((c) => c.category === "invoice_note" && c.rows === 1));
  const invoices = await InvoiceModel.findFor(Orders).all(pool);
  assert.equal(invoices.find((i) => i.customerId === 2n)?.summary, null);
  assert.equal(invoices.find((i) => i.customerId === 1n)?.summary, "Fresh invoice");

  // Erasing Bob deletes the gift row (allOf satisfied!)
  await inv.key(key).erase(pool, CustomerId(2n));
  assert.equal((await GiftModel.findFor(Orders).all(pool)).length, 0);
});

// [spec:pgorm:req:napi.personal-data/test]
// [spec:pgorm:req:bindings.personal-inventory/test]
test("live scoped inventory lifecycle: For forms, exportScope, and disposeScope", async () => {
  const inv = personal.inventory([ScopedCustomer], {
    regimes: [gdpr.regime],
    context: CompanyId,
    functions: "invoker",
    evidence: { years: 3, hold: EvidenceHold },
    restrictable: true,
  });

  await pool.batchExecute("CREATE SCHEMA napi_personal_scoped");
  await pool.execute(fromModel(ScopedCustomer).table.inspect().sql);
  await pool.batchExecute(inv.migrationFile("001_scoped_layer").text);
  assert.deepEqual(await inv.verify(pool), []);

  const tenant7 = CompanyId(7n);
  const tenant8 = CompanyId(8n);
  await ScopedCustomer.insertFor({ company: tenant7, activity: Orders }, { id: 10n, name: "Seven User", email: "seven@example.com" }).execute(pool);
  await ScopedCustomer.insertFor({ company: tenant8, activity: Orders }, { id: 20n, name: "Eight User", email: "eight@example.com" }).execute(pool);

  // Unscoped export on a scoped inventory is refused
  await assert.rejects(() => inv.export(pool, CustomerId(10n)), ConstructionError);

  // Scoped optIn / exportFor / discloseFor / recipientsFor
  await inv.optInFor(pool, tenant7, CustomerId(10n), Newsletter);
  const exp7 = await inv.exportFor(pool, tenant7, CustomerId(10n));
  assert.equal(exp7.tables[0]!.rows.length, 1);
  assert.ok(JSON.stringify(exp7).includes("seven@example.com"));
  assert.ok(!JSON.stringify(exp7).includes("eight@example.com"));

  await inv.discloseFor(
    pool,
    tenant7,
    CustomerId(10n),
    disclosure({ activity: Orders, recipient: Hosting, categories: [Email] }),
  );
  const r7 = await inv.recipientsFor(pool, tenant7, CustomerId(10n));
  assert.equal(r7.disclosed.length, 1);

  // Offboarding: exportScope & disposeScope for tenant 7 leaves tenant 8 untouched
  const scopeExp = await inv.exportScope(pool, tenant7);
  assert.equal(scopeExp.tables[0]!.rows.length, 1);
  assert.ok(!inspect(scopeExp, { depth: 6 }).includes("seven@example.com"));

  const key = pseudonymKey(new Uint8Array(32).fill(9));
  const disposed = await inv.key(key).disposeScope(pool, tenant7);
  assert.ok(
    disposed.tables.some((t) => t.erased.length > 0 || t.pseudonymised.length > 0 || t.deleted > 0),
  );

  // Tenant 8's row is completely untouched
  const still8 = await ScopedCustomer.findFor({ company: tenant8, activity: Orders }).all(pool);
  assert.equal(still8.length, 1);
  assert.equal(still8[0]!.email, "eight@example.com");

  // Also test every(CompanyId) sweepFor
  const sw = await inv.key(key).sweepFor(pool, every(CompanyId), 50);
  assert.ok(Array.isArray(sw.tables));
});

// ---------------------------------------------------------------------------
// 7. TypeScript static type tests (checked by `deno check` via @ts-expect-error)
// ---------------------------------------------------------------------------

// [spec:pgorm:req:napi.personal-data/test]
function checkPersonalDataTypes() {
  // @ts-expect-error: personal option refuses a ClassifiedCategory
  column("text", { personal: PaymentToken });

  // @ts-expect-error: classified option refuses a PersonalCategory
  column("text", { classified: Contact });

  // @ts-expect-error: `of` naming a field that does not exist on the model
  model("bad_of_field", {
    columns: {
      id: column("i64", { primaryKey: true, subject: CustomerId }),
      body: column("text", { personal: Contact, of: "noSuchField" }),
    },
  });

  // @ts-expect-error: `anyOf` containing a field that does not exist on the model
  model("bad_any_of_field", {
    columns: {
      id: column("i64", { primaryKey: true, subject: CustomerId }),
      body: column("text", { personal: Contact, of: anyOf("id", "noSuchField") }),
    },
  });

  // @ts-expect-error: `allOf` containing a field that does not exist on the model
  model("bad_all_of_field", {
    columns: {
      id: column("i64", { primaryKey: true, subject: CustomerId }),
      body: column("text", { personal: Contact, of: allOf("id", "noSuchField") }),
    },
  });

  // Valid links compile cleanly
  model("good_links", {
    columns: {
      id: column("i64", { primaryKey: true }),
      a: column("i64", { subject: CustomerId }),
      b: column("i64", { subject: CustomerId }),
      x: column("text", { personal: Contact, of: "a" }),
      y: column("text", { personal: Contact, of: anyOf("a", "b") }),
      z: column("text", { personal: Contact, of: allOf("a", "b") }),
      w: column("text", { personal: Contact, of: anyOf("a", via(ThreadModel)) }),
    },
  });
}

// [spec:pgorm:req:napi.personal-data/test]
test("TypeScript refuses mismatched category kinds and invalid of/anyOf/allOf field names", () => {
  assert.equal(typeof checkPersonalDataTypes, "function");
});
