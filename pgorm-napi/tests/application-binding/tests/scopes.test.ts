// A registered scoped Rust entity stays scoped from JavaScript: every
// statement on it starts from a `For` form given a context holding its
// scopes, which Rust's own `_for` forms hold it to, and every statement built
// without one is refused before anything is sent.

import assert from "node:assert/strict";
import { after, before, beforeEach, test } from "node:test";

import {
  Conflict,
  ConstructionError,
  createDisjoint,
  DecodeError,
  disjointEntity,
  entity,
  every,
  fromEntity,
  graph,
  oneOfEntity,
  pipeline as pl,
  Pool,
  scope,
} from "../../../lib/index.js";
import { scratchDatabase } from "../../support.ts";

const CompanyId = scope("CompanyId");
const UserId = scope("UserId");
const Recipient = scope("Recipient");
const Company = entity("app.ScopedCompany");
const Message = entity("app.ScopedMessage");
const Note = entity("app.ScopedNote");
const Pin = entity("app.ScopedPin");
const Item = entity("app.ScopedItem");
const Doc = entity("app.ScopedDoc");
const Link = entity("app.ScopedLink");
const Entries = disjointEntity("app.ScopedEntries");
const Pinned = oneOfEntity("app.ScopedPinned");
const CompanyNotes = graph("app.ScopedCompanyNotes");
const NoteTuple = pl.sources("app.ScopedNotes");
const PairTuple = pl.sources("app.ScopedCompanyNoteTuple");
const ada = { company: CompanyId(1n), user: UserId(10n) };
const admin = { company: CompanyId(1n), users: every(UserId) };
const NO_CONTEXT = "`app.ScopedNote` is scoped by `CompanyId` and `UserId`, which a statement taking no context does not hold";

let database: { dsn: string; drop(): Promise<void> } | undefined;
let shared: Pool | undefined;

function pool(): Pool {
  if (!shared) throw new Error("the scratch database was not created");
  return shared;
}

before(async () => {
  database = await scratchDatabase("pgorm_napi_registered_scopes");
  shared = new Pool(database.dsn, { maxSize: 2 });
  await pool().execute("CREATE SCHEMA napi_scopes");
  for (const registered of [Company, Note, Message, Pin]) await pool().execute(fromEntity(registered).table);
  for (const ddl of createDisjoint(Entries)) await pool().execute(ddl);
});

beforeEach(async () => {
  await pool().execute("TRUNCATE napi_scopes.doc, napi_scopes.link, napi_scopes.item, napi_scopes.pin, napi_scopes.message, napi_scopes.note, napi_scopes.company");
  for (const [id, name] of [[1n, "Acme"], [2n, "Globex"]] as const) {
    await Company.insertFor(CompanyId(id), Company.active().set("name", name)).execute(pool());
  }
  for (const [id, company, author, body] of [[1n, 1n, 10n, "Ada's plan"], [2n, 1n, 11n, "Bo's draft"], [3n, 2n, 20n, "Cy's memo"]] as const) {
    const writer = { company: CompanyId(company), user: UserId(author) };
    await Note.insertFor(writer, Note.active().set("id", id).set("body", body)).execute(pool());
  }
});

after(async () => {
  await shared?.close();
  await database?.drop();
});

const bodies = (records: readonly { readonly [column: string]: unknown }[]) => records.map((record) => record.body).sort();

// [spec:pgorm:req:bindings.scopes-registered/test]    a registered scoped entity's forms taking no context are refused as they are built
test("forms taking no context are refused", async () => {
  assert.deepEqual(Note.scopes, ["CompanyId", "UserId"]);
  const row = Note.active().set("body", "x");
  for (const build of [() => Note.find(), () => Note.insert(row), () => Note.insertMany([row]), () => Note.update(row), () => Note.updateMany(), () => pl.from(Note)]) {
    assert.throws(build, (error: unknown) => error instanceof ConstructionError && error.message.startsWith(NO_CONTEXT));
  }
  await assert.rejects(row.insert(pool()), (error: unknown) => error instanceof ConstructionError && error.message.startsWith(NO_CONTEXT));
  assert.throws(() => Note.findFor(CompanyId(1n)), {
    message: "`app.ScopedNote` is scoped by `CompanyId` and `UserId`, which `CompanyId` does not hold",
  });
  // @ts-expect-error: no context
  assert.throws(() => Note.findFor(1), TypeError);
  assert.equal(await Note.findFor(ada).count(pool()), 1);
});

// [spec:pgorm:req:bindings.scopes-registered/test]    reads, joins and pipelines carry the scopes Rust's _for forms write
test("reads carry the scopes", async () => {
  assert.equal(
    Note.findFor(ada).inspect().sql,
    `SELECT "note"."id", "note"."company_id", "note"."author_id", "note"."body" FROM "napi_scopes"."note" ` +
      `WHERE "note"."company_id" = $1 AND "note"."author_id" = $2`,
  );
  assert.deepEqual(bodies(await Note.findFor(ada).all(pool())), ["Ada's plan"]);
  assert.deepEqual(bodies(await Note.findFor(admin).all(pool())), ["Ada's plan", "Bo's draft"]);
  const notes = Company.relation("Note");
  assert.throws(() => Company.findFor(ada).join(notes), /join it with a form taking the statement's context, such as `joinFor`/);
  const joined = Company.findFor(ada).joinFor(ada, notes);
  assert.ok(joined.inspect().sql.includes(`"note"."company_id" = $`));
  assert.deepEqual((await joined.all(pool())).map((company) => company.name), ["Acme"]);
  assert.deepEqual(bodies(await pl.fromFor(ada, Note).intoModel((row) => row).all(pool())), ["Ada's plan"]);
});

// [spec:pgorm:req:bindings.scopes-registered/test]    inserts fill or refuse, and updates and deletes reach only the rows the context holds
test("writes carry the scopes", async () => {
  const written = await Note.insertFor(ada, Note.active().set("id", 4n).set("body", "Ada's next")).returningModel(pool());
  assert.deepEqual([written.company_id, written.author_id], [1n, 10n]);
  await assert.rejects(
    Note.insertFor(ada, Note.active().set("id", 5n).set("company_id", 2n).set("body", "for Globex")).execute(pool()),
    /to a value outside the context's `CompanyId`/,
  );
  await assert.rejects(Note.insertFor(admin, Note.active().set("id", 6n).set("body", "whose?")).execute(pool()), /the context holds every `UserId`/);
  const edit = Note.active().set("id", 2n).set("body", "reviewed");
  await assert.rejects(edit.updateFor(ada, pool()), DecodeError);
  assert.equal((await edit.updateFor(admin, pool())).body, "reviewed");
  const changed = await Note.updateManyFor(ada).set("body", "all mine").allRows().returningChanges(pool());
  assert.deepEqual(changed.map((change) => change.new.id).sort(), [1n, 4n]);
  assert.equal(await Note.active().set("id", 2n).deleteFor(ada, pool()), 0);
  assert.equal(await Note.active().set("id", 2n).deleteFor(admin, pool()), 1);
  const handed = Note.active().set("id", 1n).set("author_id", 11n);
  assert.throws(
    () => Note.updateFor(admin, handed),
    /is written when its row is inserted and never changed/,
  );
  assert.throws(
    () => Note.updateManyFor(admin).set("author_id", 11n),
    /is written when its row is inserted and never changed/,
  );
  assert.throws(
    () => Company.updateManyFor(ada).set("id", 99n),
    /is written when its row is inserted and never changed/,
  );
  assert.throws(
    () =>
      Note.insertFor(admin, Note.active().set("id", 9n).set("author_id", 10n).set("body", "x")).onConflict(
        Conflict.on("id").update("author_id"),
      ),
    /is written when its row is inserted and never changed/,
  );
  await assert.rejects(
    handed.updateFor(admin, pool()),
    /is written when its row is inserted and never changed/,
  );
});

test("written scope holds all statements", async () => {
  assert.deepEqual(Message.scopes, ["Recipient"]);
  const row = Message.active().set("id", 1n).set("company_id", 1n).set("recipient_id", 11n).set("body", "hi");
  for (const build of [() => Message.find(), () => Message.insert(row), () => Message.update(row), () => Message.updateMany(), () => pl.from(Message)]) {
    assert.throws(build, ConstructionError);
  }
  assert.throws(() => Message.findFor(UserId(10n)), ConstructionError);

  const m1 = await Message.insertFor(Recipient(10n), row).returningModel(pool());
  assert.equal(m1.sender_id, 10n);
  const spoofed = Message.active().set("id", 2n).set("company_id", 1n).set("sender_id", 11n).set("recipient_id", 20n).set("body", "bo to cy");
  await assert.rejects(Message.insertFor(Recipient(10n), spoofed).execute(pool()), /a message is sent by the user writing it/);
  await Message.insertFor(every(Recipient), spoofed).execute(pool());

  assert.ok(Message.findFor(Recipient(10n)).inspect().sql.includes(`"message"."sender_id" = $1 OR "message"."recipient_id" = $2`));
  assert.deepEqual(bodies(await Message.findFor(Recipient(10n)).all(pool())), ["hi"]);
  assert.deepEqual(bodies(await Message.findFor(Recipient(11n)).all(pool())), ["bo to cy", "hi"]);
  assert.deepEqual(bodies(await Message.findFor(Recipient(20n)).all(pool())), ["bo to cy"]);
  assert.deepEqual(bodies(await Message.findFor(every(Recipient)).all(pool())), ["bo to cy", "hi"]);

  const messages = Company.relation("Message");
  assert.throws(() => Company.findFor(CompanyId(1n)).join(messages), ConstructionError);
  assert.throws(() => Company.findFor(CompanyId(1n)).joinFor(CompanyId(1n), messages), ConstructionError);
  const mailCx = { company: CompanyId(1n), recipient: Recipient(10n) };
  const joined = Company.findFor(mailCx).joinFor(mailCx, messages);
  assert.ok(joined.inspect().sql.includes(`"message"."sender_id" = $`));
  assert.deepEqual((await joined.all(pool())).map((company) => company.name), ["Acme"]);

  assert.throws(() => Message.updateFor(Recipient(10n), Message.active().set("id", 1n).set("sender_id", 99n)), ConstructionError);
  assert.throws(() => Message.updateManyFor(Recipient(10n)).set("sender_id", 99n), ConstructionError);
  const reassigned = await Message.updateFor(Recipient(10n), Message.active().set("id", 1n).set("recipient_id", 12n)).returningChange(pool());
  assert.equal(reassigned.new.recipient_id, 12n);
  await assert.rejects(Message.active().set("id", 1n).set("body", "nope").updateFor(Recipient(20n), pool()), DecodeError);
  assert.equal(await Message.active().set("id", 1n).deleteFor(Recipient(20n), pool()), 0);
  assert.equal(await Message.active().set("id", 1n).deleteFor(Recipient(12n), pool()), 1);

  assert.throws(() => pl.fromFor(Recipient(10n), Message).inspect(), /pgorm-query condition/);
  assert.deepEqual(bodies(await pl.fromFor(every(Recipient), Message).intoModel((r) => r).all(pool())), ["bo to cy"]);
});

test("compound scoped registrations hold their scopes", async () => {
  // 1. Registered scoped graph (`graph_for`).
  assert.deepEqual(CompanyNotes.scopes, ["CompanyId", "UserId"]);
  assert.throws(() => CompanyNotes.find(), ConstructionError);
  assert.throws(() => CompanyNotes.findFor(CompanyId(1n)), ConstructionError);
  const adaRows = await CompanyNotes.findFor(ada).all(pool()) as [Record<string, unknown>, Record<string, unknown> | null][];
  assert.deepEqual(adaRows.map(([c, n]) => [c.name, n?.body ?? null]), [["Acme", "Ada's plan"]]);
  const grouped = await CompanyNotes.findFor(admin).allGrouped(pool());
  assert.equal(grouped.length, 1);
  assert.deepEqual(bodies(grouped[0]![1]), ["Ada's plan", "Bo's draft"]);
  const cursorRows = await CompanyNotes.findFor(admin).cursor("id").all(pool());
  assert.equal(cursorRows.length, 2);

  // 2. Registered scoped source tuples (`sources`).
  assert.deepEqual(NoteTuple.scopes, ["CompanyId", "UserId"]);
  assert.deepEqual(PairTuple.scopes, ["CompanyId", "UserId"]);
  const singleRows = await pl.fromFor(ada, Note).selectSources(NoteTuple).all(pool());
  assert.deepEqual(singleRows.map((r) => r[0]?.body), ["Ada's plan"]);
  const joinedPipe = pl.fromFor(admin, Company).join(
    pl.source(pl.fromFor(admin, Note)).named("n"),
    pl.col("company", "id").eq(pl.col("n", "company_id")),
    { kind: "left" },
  );
  const pairRows = await joinedPipe.selectSources(PairTuple, { qualifiers: ["company", "n"] }).all(pool());
  assert.deepEqual(pairRows.map(([, n]) => n?.body).sort(), ["Ada's plan", "Bo's draft"]);

  // 3. Registered scoped disjoint enum (`DisjointEntity`).
  assert.deepEqual(Entries.scopes, ["CompanyId"]);
  for (const build of [
    () => Entries.find(),
    () => Entries.findByKey({ id: 10n }),
    () => Entries.insert(Item.active().set("id", 10n).set("title", "x"), "blank"),
    () => Entries.update(Item.active().set("id", 10n).set("title", "x"), "blank"),
    () => Entries.changeKind({ id: 10n }, "blank"),
    () => Entries.findFor(UserId(1n)),
  ]) {
    assert.throws(build, ConstructionError);
  }
  const written1 = await Entries.insertFor(
    CompanyId(1n),
    Item.active().set("id", 10n).set("title", "Acme Spec"),
    "doc",
    Doc.active().set("body", "hello"),
  ).returningModel(pool());
  assert.deepEqual([written1[0].company_id, written1[1], written1[2]?.body], [1n, "doc", "hello"]);
  assert.throws(
    () => Entries.insertFor(CompanyId(1n), Item.active().set("id", 11n).set("company_id", 2n).set("title", "Wrong"), "blank"),
    ConstructionError,
  );
  await Entries.insertFor(CompanyId(2n), Item.active().set("id", 20n).set("title", "Globex Blank"), "blank").returningModel(pool());
  assert.deepEqual((await Entries.findFor(CompanyId(1n)).all(pool())).map((r) => r[0].id), [10n]);
  await assert.rejects(Entries.findByKeyFor(CompanyId(2n), { id: 10n }).one(pool()), DecodeError);
  assert.throws(
    () => Entries.updateFor(CompanyId(1n), Item.active().set("id", 10n).set("company_id", 2n), "doc"),
    ConstructionError,
  );
  await assert.rejects(
    Entries.updateFor(CompanyId(2n), Item.active().set("id", 10n).set("title", "Hacked"), "doc").returningModel(pool()),
    DecodeError,
  );
  const updated = await Entries.updateFor(
    CompanyId(1n),
    Item.active().set("id", 10n).set("title", "Acme Spec v2"),
    "doc",
    Doc.active().set("body", "updated"),
  ).returningModel(pool());
  assert.deepEqual([updated[0].title, updated[2]?.body], ["Acme Spec v2", "updated"]);
  await assert.rejects(
    Entries.changeKindFor(CompanyId(2n), { id: 10n }, "link", Link.active().set("url", "https://x")).returningModel(pool()),
    DecodeError,
  );
  const changed = await Entries.changeKindFor(
    CompanyId(1n),
    { id: 10n },
    "link",
    Link.active().set("url", "https://acme.example"),
  ).returningModel(pool());
  assert.deepEqual([changed[1], changed[2]?.url], ["link", "https://acme.example"]);

  // 4. Registered scoped one-of enum (`OneOfEntity`).
  assert.deepEqual(Pinned.scopes, ["CompanyId", "UserId"]);
  await assert.rejects(Pinned.load(pool(), []), ConstructionError);
  await assert.rejects(Pinned.loadFor(CompanyId(1n), pool(), []), ConstructionError);
  for (const [pid, nid] of [[1n, 1n], [2n, 2n], [3n, null]] as const) {
    let row = Pin.active().set("id", pid);
    row = Pinned.set(row, nid === null ? null : "note", nid);
    await Pin.insert(row).execute(pool());
  }
  const pins = await Pin.find().orderBy(Pin.col("id").asc()).all(pool());
  const loadedAda = await Pinned.loadFor(ada, pool(), [pins[0]!, pins[2]!]);
  assert.equal(loadedAda[0]?.[1].body, "Ada's plan");
  assert.equal(loadedAda[1], null);
  await assert.rejects(Pinned.loadFor(ada, pool(), [pins[1]!]), DecodeError);
  const loadedAdmin = await Pinned.loadFor(admin, pool(), pins);
  assert.deepEqual(
    loadedAdmin.map((item) => item === null ? null : item[1].body),
    ["Ada's plan", "Bo's draft", null],
  );
});
