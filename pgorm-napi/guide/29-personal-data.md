# Personal data

Some of what a program stores is about a person: a customer's name, the
message they wrote, the invoice they were sent. Some is data an organisation
guards whoever it is about, such as the token a card is charged by. pgorm
supplies an *inventory* of that data, declared once in the program, and the
mechanics to act on it: it finds every row about one person, exports it,
erases it as each kind of data says, and compiles the same declarations into
the database, so an engineer in `psql` exporting or erasing someone calls the
functions the program calls.

What pgorm does not supply is a judgement. Whether a field is personal, whose
it is, why it is kept and for how long are the program's declarations, and
pgorm checks that they are complete and consistent, not that they are right.
Whether an application meets a law or a standard is the application's, and
nothing in this chapter makes an application compliant with one. [What stays
outside pgorm](#what-stays-outside-pgorm) lists what the inventory does not
reach.

This chapter is the JavaScript dialect of the Rust guide's
[Personal data](../../docs/guide/25-personal-data.md) chapter. Every closed
choice is a camelCase string, every asynchronous operation returns a
`Promise`, and every context-bearing form carries the `For` suffix.

## The privacy module

A program keeps its privacy declarations in one module and imports them into
every model that holds personal or classified data:

- A **subject** is whose data it is: `subject(name, { key, label?, layer? })`.
  Calling the returned `Subject` produces a frozen subject value,
  `CustomerId(id)`, just as a scope does.
- A **classification scheme** is the organisation's sensitivity levels in rank
  order, lowest first: `classification(name, levels)`. Each level is a
  property of the scheme, `Level.restricted`.
- A **recipient** is where data goes, a processor hosting it or a party it is
  disclosed to, with the ISO 3166-1 alpha-2 country codes it holds it in:
  `recipient(name, { kind, countries, label?, .. })`.
- An **activity** is why data is processed: its `purposes`, its `recipients`,
  its `gate` (`"none"`, `"optOut"`, or `"optIn"`), its `automatedDecisions`,
  and optionally `whenRestricted` (`"stop"` or `"continue"`) and `processor`.
- A **hold** is a reason a field is kept past erasure until its retention
  period ends: `hold(name, { label?, .. })`.
- A **personal category** is a kind of personal data:
  `personalData(name, { activity, retain, erase, level?, label?, source?, hold?, anon?, .. })`.
  `retain` is `"untilErasure"` or `retainFor({ days | months | years, from? })`,
  and `erase` is `"null"`, `replace(value)`, `"pseudonymise"`, or
  `"deleteRow"`.
- A **classified category** is sensitive data relating to no person:
  `classifiedData(name, { retain, erase, level?, label?, anon? })`, where
  `retain` is `"untilDeleted"` or `retainFor(..)`.

Each of `activity`, `retain`, and `erase`, and an activity's `gate`, is
required: each is a choice about the data, and pgorm refuses to guess one.

```ts
import assert from "node:assert/strict";
import {
  activity,
  classification,
  classifiedData,
  hold,
  personalData,
  recipient,
  replace,
  retainFor,
  subject,
} from "@necessary/pgorm";

const CustomerId = subject("customer", { key: "i64", label: "Customers" });

const Level = classification("level", ["public", "internal", "confidential", "restricted"]);

const Hosting = recipient("hosting", {
  kind: "processor",
  countries: ["NO"],
});

const Mailer = recipient("mailer", {
  label: "Newsletter service",
  kind: "processor",
  countries: ["IE"],
});

const Orders = activity("orders", {
  purposes: ["taking, baking and delivering orders"],
  recipients: [Hosting],
  gate: "none",
  automatedDecisions: [],
});

const Newsletter = activity("newsletter", {
  purposes: ["sending the monthly newsletter"],
  recipients: [Hosting, Mailer],
  gate: "optIn",
  automatedDecisions: [],
});

const Bookkeeping = hold("bookkeeping", { label: "Bookkeeping law" });

const Contact = personalData("contact", {
  label: "Contact details",
  activity: Orders,
  retain: "untilErasure",
  erase: replace("[erased]"),
  level: Level.confidential,
});

const Email = personalData("email", {
  label: "Email address",
  activity: [Orders, Newsletter],
  retain: "untilErasure",
  erase: "pseudonymise",
  level: Level.confidential,
});

const Invoice = personalData("invoice", {
  label: "Invoice",
  activity: Orders,
  retain: retainFor({ years: 5, from: "issuedAt" }),
  erase: "null",
  hold: Bookkeeping,
  level: Level.confidential,
});

const PaymentToken = classifiedData("payment_token", {
  label: "Payment token",
  retain: "untilDeleted",
  erase: "null",
  level: Level.restricted,
});

assert.equal(CustomerId.subjectName, "customer");
assert.equal(Newsletter.gate, "optIn");
assert.equal(Email.erase, "pseudonymise");
assert.equal(Invoice.hold?.label, "Bookkeeping law");
assert.equal(Contact.level, Level.confidential);
assert.equal(PaymentToken.level, Level.restricted);
```

`pseudonymise` replaces a value with `pseudonym:` and its HMAC-SHA-256 under a
key supplied at erasure time, computed inside PostgreSQL via `pgcrypto`. Equal
values produce equal pseudonyms so distinct counts survive erasure, while the
erasure report records the field as `pseudonymised` rather than `erased`.

## Fields and models

A model column declares its personal-data role directly in `column(..)`:

- `subject: CustomerId` marks a column whose value identifies a subject.
- `personal: Contact` names a personal category. Its subject is the model's
  sole subject column unless `of` says otherwise:
  - `of: "senderId"` names one of the model's subject fields;
  - `of: anyOf("studentId", "teacherId")` links the field to any of several
    links, erasing it when any linked subject is erased;
  - `of: allOf("giverId", "receiverId")` links the field to every named
    subject on the row, erasing it only once the last linked subject is erased;
  - `of: via(Thread)` follows a `belongsTo(Thread, ..)` relation to the
    target model's subject.
- `classified: PaymentToken` names a classified category (unrelated to a
  person).
- `retainFrom: true` marks a `timestamptz` column as the row's retention clock.
- Model options take `noPersonalData: true` (for a table that holds a subject
  link and no personal fields, recording that it was reviewed) and
  `gated: true` (requiring an activity context on statements).

TypeScript checks these declarations statically: passing a classified category
to `personal`, a personal category to `classified`, or an `of` / `anyOf` /
`allOf` field name that does not exist on the model is a compile-time error.

```ts
import assert from "node:assert/strict";
import {
  activity,
  allOf,
  classifiedData,
  column,
  hold,
  model,
  personal,
  personalData,
  recipient,
  retainFor,
  subject,
  via,
} from "@necessary/pgorm";

const CustomerId = subject("customer", { key: "i64" });
const Hosting = recipient("hosting", { kind: "processor", countries: ["NO"] });
const Orders = activity("orders", { purposes: ["order fulfilment"], recipients: [Hosting], gate: "none" });
const Bookkeeping = hold("bookkeeping", { label: "Bookkeeping" });
const Evidence = hold("evidence", { label: "Accountability" });

const Contact = personalData("contact", { activity: Orders, retain: "untilErasure", erase: "null" });
const InvoiceNote = personalData("invoice_note", {
  activity: Orders,
  retain: retainFor({ years: 5, from: "issuedAt" }),
  erase: "null",
  hold: Bookkeeping,
});
const GiftLink = personalData("gift_link", { activity: Orders, retain: "untilErasure", erase: "null" });
const GiftNote = personalData("gift_note", { activity: Orders, retain: "untilErasure", erase: "deleteRow" });
const SupportBody = personalData("support_body", { activity: Orders, retain: "untilErasure", erase: "deleteRow" });
const ApiToken = classifiedData("api_token", { retain: "untilDeleted", erase: "null" });

const Customer = model("customer", {
  schema: "guide_pd",
  columns: {
    id: column("i64", { primaryKey: true, subject: CustomerId }),
    name: column("text", { nullable: true, personal: Contact }),
    token: column("text", { nullable: true, classified: ApiToken }),
  },
});

const Invoice = model("invoice", {
  schema: "guide_pd",
  columns: {
    id: column("i64", { primaryKey: true, generated: "byDefault" }),
    customerId: column("i64", { name: "customer_id", subject: CustomerId }),
    issuedAt: column("timestamptz", { name: "issued_at", retainFrom: true }),
    summary: column("text", { nullable: true, personal: InvoiceNote }),
  },
});

const Gift = model("gift", {
  schema: "guide_pd",
  columns: {
    id: column("i64", { primaryKey: true, generated: "byDefault" }),
    giverId: column("i64", { name: "giver_id", nullable: true, subject: CustomerId, personal: GiftLink, of: "giverId" }),
    receiverId: column("i64", { name: "receiver_id", nullable: true, subject: CustomerId, personal: GiftLink, of: "receiverId" }),
    note: column("text", { personal: GiftNote, of: allOf("giverId", "receiverId") }),
  },
});

const Thread = model("thread", {
  schema: "guide_pd",
  columns: {
    id: column("i64", { primaryKey: true, generated: "byDefault" }),
    customerId: column("i64", { name: "customer_id", subject: CustomerId }),
  },
  noPersonalData: true,
});

const Message = model("message", {
  schema: "guide_pd",
  columns: {
    id: column("i64", { primaryKey: true, generated: "byDefault" }),
    threadId: column("i64", { name: "thread_id" }),
    body: column("text", { personal: SupportBody, of: via(Thread) }),
  },
});
Message.belongsTo(Thread, { from: "threadId", to: "id" });

const inv = personal.inventory([Customer, Invoice, Gift, Thread, Message], {
  functions: "invoker",
  evidence: { years: 6, hold: Evidence },
});

assert.deepEqual(inv.completeness(), []);
```

In the lighter model form — fields at the top level and model options in the
third argument, with camelCase fields named as `snake_case` columns by
default — the same declarations read shorter and lower to the exact same table
shape, migration SQL, and refusals:

- `CustomerId.key()` declares a column of the subject's key kind holding that
  subject (taking column options such as `{ primaryKey: true }` or wrapped in
  `nullable(..)`).
- Calling a personal or classified category on a kind declares a column of
  that category: `Contact("text")`, `InvoiceNote("text")`,
  `GiftNote("text", { of: allOf("giverId", "receiverId") })`,
  `SupportBody("text", { of: via(Thread) })`, `ApiToken("text")`, or wrapped
  in `nullable(..)`.
- `retainFrom("timestamptz")` marks a column as the row's retention clock.
- The model's third argument takes `noPersonalData: true` and `gated: true`.

```ts
import assert from "node:assert/strict";
import {
  activity,
  allOf,
  classifiedData,
  hold,
  key,
  model,
  nullable,
  personal,
  personalData,
  recipient,
  retainFor,
  retainFrom,
  subject,
  via,
} from "@necessary/pgorm";

const CustomerId = subject("customer", { key: "i64" });
const Hosting = recipient("hosting", { kind: "processor", countries: ["NO"] });
const Orders = activity("orders", { purposes: ["order fulfilment"], recipients: [Hosting], gate: "none" });
const Bookkeeping = hold("bookkeeping", { label: "Bookkeeping" });
const Evidence = hold("evidence", { label: "Accountability" });

const Contact = personalData("contact", { activity: Orders, retain: "untilErasure", erase: "null" });
const InvoiceNote = personalData("invoice_note", {
  activity: Orders,
  retain: retainFor({ years: 5, from: "issuedAt" }),
  erase: "null",
  hold: Bookkeeping,
});
const GiftLink = personalData("gift_link", { activity: Orders, retain: "untilErasure", erase: "null" });
const GiftNote = personalData("gift_note", { activity: Orders, retain: "untilErasure", erase: "deleteRow" });
const SupportBody = personalData("support_body", { activity: Orders, retain: "untilErasure", erase: "deleteRow" });
const ApiToken = classifiedData("api_token", { retain: "untilDeleted", erase: "null" });

const Customer = model("customer", {
  id: CustomerId.key({ primaryKey: true }),
  name: nullable(Contact("text")),
  token: nullable(ApiToken("text")),
}, { schema: "guide_pd" });

const Invoice = model("invoice", {
  id: key("i64", { generated: "byDefault" }),
  customerId: CustomerId.key(),
  issuedAt: retainFrom("timestamptz"),
  summary: nullable(InvoiceNote("text")),
}, { schema: "guide_pd" });

const Gift = model("gift", {
  id: key("i64", { generated: "byDefault" }),
  giverId: nullable(GiftLink(CustomerId.key(), { of: "giverId" })),
  receiverId: nullable(GiftLink(CustomerId.key(), { of: "receiverId" })),
  note: GiftNote("text", { of: allOf("giverId", "receiverId") }),
}, { schema: "guide_pd" });

const Thread = model("thread", {
  id: key("i64", { generated: "byDefault" }),
  customerId: CustomerId.key(),
}, { schema: "guide_pd", noPersonalData: true });

const Message = model("message", {
  id: key("i64", { generated: "byDefault" }),
  threadId: "i64",
  body: SupportBody("text", { of: via(Thread) }),
}, { schema: "guide_pd" });
Message.belongsTo(Thread, { from: "threadId", to: "id" });

const inv = personal.inventory([Customer, Invoice, Gift, Thread, Message], {
  functions: "invoker",
  evidence: { years: 6, hold: Evidence },
});

assert.deepEqual(inv.completeness(), []);
```

## Regimes and reports

A program can attach facts for pgorm's built-in regimes — `gdpr`, `ukGdpr`,
`ccpa`, and `app` (Australian Privacy Principles) — directly on `recipient`,
`activity`, `personalData`, and `hold` declarations using each namespace's
constructors, and pass `[gdpr.regime, gdpr.ukRegime, ccpa.regime, app.regime]`
to `personal.inventory(..)`. Every closed choice is a camelCase string.

A custom regime written in JavaScript is a plain object `{ name, readFacts, check }`
whose facts declarations pass under `facts: { <name>: { .. } }`.

Every report (`inv.report()`, `inv.processorReport(customers)`,
`gdpr.records(inv)`, `gdpr.processorRecords(inv, customers)`,
`ccpa.disclosures(inv)`, `app.policyFacts(inv)`) returns a typed object whose
`toString()` formats the Markdown report.

```ts
import assert from "node:assert/strict";
import {
  activity,
  app,
  ccpa,
  column,
  gdpr,
  hold,
  model,
  personal,
  personalData,
  recipient,
  subject,
  ukGdpr,
} from "@necessary/pgorm";

const CustomerId = subject("customer", { key: "i64", label: "Customers" });

const lgpd = {
  name: "lgpd",
  readFacts(decl: { readonly kind: string; readonly name: string }, facts: Record<string, unknown>) {
    if (decl.kind === "activity" && typeof facts.legalBasis !== "string") {
      throw new Error(`lgpd activity ${decl.name} requires legalBasis`);
    }
    return facts;
  },
  check() {},
};

const Hosting = recipient("hosting", {
  kind: "processor",
  countries: ["NO"],
  gdpr: gdpr.recipient(),
  ukGdpr: ukGdpr.recipient({ transfers: { NO: "adequacy" } }),
  ccpa: ccpa.recipient({ kind: "serviceProvider" }),
  app: app.recipient({ overseas: { NO: "reasonableSteps" } }),
  facts: { lgpd: { role: "operador" } },
});

const Orders = activity("orders", {
  purposes: ["taking and delivering orders"],
  recipients: [Hosting],
  gate: "none",
  automatedDecisions: [],
  gdpr: gdpr.activity({ basis: "contract", directMarketing: false }),
  ukGdpr: ukGdpr.activity({ basis: "contract", directMarketing: false }),
  ccpa: ccpa.activity({ businessPurposes: ["performingServices"], sold: false, shared: false }),
  app: app.activity({ purpose: "primary", directMarketing: false }),
  facts: { lgpd: { legalBasis: "execucao_contrato" } },
});

const Accountability = hold("accountability", {
  label: "Accountability evidence",
  gdpr: gdpr.hold({ ground: "legalObligation" }),
  ukGdpr: ukGdpr.hold({ ground: "legalObligation" }),
  ccpa: ccpa.hold({ exception: "legalObligation" }),
  app: app.hold({ reason: "requiredByLaw" }),
  facts: { lgpd: { article: "16-I" } },
});

const Email = personalData("email", {
  label: "Email address",
  activity: Orders,
  retain: "untilErasure",
  erase: "pseudonymise",
  gdpr: gdpr.category(),
  ukGdpr: ukGdpr.category(),
  ccpa: ccpa.category({ category: "identifiers", retentionCriteria: "While the account is open" }),
  app: app.category(),
  facts: { lgpd: { sensitive: false } },
});

const Customer = model("customer", {
  schema: "guide_regimes",
  columns: {
    id: column("i64", { primaryKey: true, subject: CustomerId }),
    email: column("text", { personal: Email }),
  },
});

const inv = personal.inventory([Customer], {
  regimes: [gdpr.regime, ukGdpr.regime, ccpa.regime, app.regime, lgpd],
  functions: "invoker",
  evidence: { years: 6, hold: Accountability },
});

const rop = gdpr.records(inv);
const notice = ccpa.disclosures(inv);
const policy = app.policyFacts(inv);

assert.equal(rop.regimes[0]?.activities[0]?.basis, "Contract");
assert.equal(notice.categories[0]?.category, "Identifiers");
assert.ok(policy.purposes.includes("taking and delivering orders"));
assert.ok(rop.toString().includes("orders"));
```

## Freezing the layer, exporting, choices, disclosures, erasing, and sweeping

`personal.inventory(tables, options)` builds the inventory over declared models
and registered Rust entities. `functions` (`"invoker"` or `"definer"`) and
`evidence` (`{ days | months | years, hold }`) are required.

- `inv.migrationFile(name)` produces a `MigrationFile` that creates the
  `pgorm_personal` schema, its choice/disclosure/digest tables, and its export,
  erasure, and sweep functions. `inv.checkFrozen(dir)` checks that the frozen
  file on disk matches the current declarations.
- `inv.anonymizerFile(name)` and `inv.checkFrozenAnonymizer(dir)` do the same
  for PostgreSQL Anonymizer security labels, and `inv.accessRecordFile(name)`
  / `inv.checkFrozenAccessRecord(dir)` for pgaudit access recording.
- `await inv.verify(pool)` checks the live database against the declarations
  and reports any `Gap`s (missing layer, digest drift, unlisted FK tables,
  missing columns, or `pgcrypto` mismatches).
- `await inv.export(pool, CustomerId(id))` exports one person's data, and
  `gdpr.portable(exported)` narrows an export to GDPR Article 20 portable
  activities.
- `await inv.choice(statement, by).optIn(pool, CustomerId(id), Newsletter)`,
  `optOut`, `restrict`, and `unrestrict` record choices in the evidence log.
- `await inv.disclose(pool, CustomerId(id), disclosure({ .. }))` records a
  disclosure and `await inv.recipients(pool, CustomerId(id))` returns both
  declared and disclosed recipients.
- `await inv.key(pseudonymKey(bytes)).erase(pool, CustomerId(id))` erases and
  pseudonymises a person's data while respecting holds, and `sweep(pool, batch)`
  erases rows whose retention period has expired.

<!-- example: empty -->
```ts
import assert from "node:assert/strict";
import { inspect } from "node:util";
import {
  activity,
  column,
  disclosure,
  fromModel,
  gdpr,
  hold,
  model,
  personal,
  personalData,
  pseudonymKey,
  recipient,
  replace,
  retainFor,
  subject,
} from "@necessary/pgorm";

const CustomerId = subject("customer", { key: "i64", label: "Customers" });
const Hosting = recipient("hosting", {
  kind: "processor",
  countries: ["NO"],
  gdpr: gdpr.recipient(),
});
const Orders = activity("orders", {
  purposes: ["order fulfilment"],
  recipients: [Hosting],
  gate: "none",
  automatedDecisions: [],
  whenRestricted: "stop",
  gdpr: gdpr.activity({ basis: "contract", directMarketing: false }),
});
const Newsletter = activity("newsletter", {
  purposes: ["sending the monthly newsletter"],
  recipients: [Hosting],
  gate: "optIn",
  automatedDecisions: [],
  whenRestricted: "stop",
  gdpr: gdpr.activity({ basis: "consent", directMarketing: true }),
});
const Bookkeeping = hold("bookkeeping", {
  label: "Bookkeeping law",
  gdpr: gdpr.hold({ ground: "legalObligation" }),
});
const Evidence = hold("evidence", {
  label: "Accountability evidence",
  gdpr: gdpr.hold({ ground: "legalObligation" }),
});

const Contact = personalData("contact", {
  activity: Orders,
  retain: "untilErasure",
  erase: replace("[erased]"),
  gdpr: gdpr.category(),
});
const Email = personalData("email", {
  activity: [Orders, Newsletter],
  retain: "untilErasure",
  erase: "pseudonymise",
  gdpr: gdpr.category(),
});
const InvoiceNote = personalData("invoice_note", {
  activity: Orders,
  retain: retainFor({ years: 5, from: "issuedAt" }),
  erase: "null",
  hold: Bookkeeping,
  gdpr: gdpr.category(),
});

const Customer = model("customer", {
  schema: "guide_life",
  columns: {
    id: column("i64", { primaryKey: true, subject: CustomerId }),
    name: column("text", { personal: Contact }),
    email: column("text", { personal: Email }),
  },
  gated: true,
});

const Invoice = model("invoice", {
  schema: "guide_life",
  columns: {
    id: column("i64", { primaryKey: true, generated: "byDefault" }),
    customerId: column("i64", { name: "customer_id", subject: CustomerId }),
    issuedAt: column("timestamptz", { name: "issued_at", retainFrom: true }),
    summary: column("text", { nullable: true, personal: InvoiceNote }),
  },
  gated: true,
});

const inv = personal.inventory([Customer, Invoice], {
  regimes: [gdpr.regime],
  functions: "invoker",
  evidence: { years: 6, hold: Evidence },
  restrictable: true,
});

await pool.batchExecute("CREATE EXTENSION IF NOT EXISTS pgcrypto; CREATE SCHEMA guide_life;");
for (const m of [Customer, Invoice]) {
  await pool.execute(fromModel(m).table.inspect().sql);
}
await pool.batchExecute(inv.migrationFile("001_personal_layer").text);
assert.deepEqual(await inv.verify(pool), []);

await Customer.insertFor(Orders, { id: 1n, name: "Ada Lovelace", email: "ada@example.com" }).execute(pool);
await Invoice.insertFor(Orders, {
  customerId: 1n,
  issuedAt: Temporal.Now.instant().round("microsecond"),
  summary: "Order #1001",
}).execute(pool);

// Gated query: Newsletter requires opt-in, and only sees fields Newsletter covers (`email`).
assert.deepEqual(await Customer.selectFor(Newsletter, "id", "email").all(pool), []);

await inv.choice("signup form v1", "self").optIn(pool, CustomerId(1n), Newsletter);
const subscribers = await Customer.selectFor(Newsletter, "id", "email").all(pool);
assert.equal(subscribers.length, 1);
assert.equal(subscribers[0]!.email, "ada@example.com");

// Record inspection masks personal fields while property access stays plain.
assert.ok(inspect(subscribers[0]).includes("email: <personal>"));
assert.ok(!inspect(subscribers[0]).includes("ada@example.com"));

// Record a disclosure and read declared + disclosed recipients.
await inv.disclose(
  pool,
  CustomerId(1n),
  disclosure({ activity: Orders, recipient: Hosting, categories: [Email] }),
);
const recipients = await inv.recipients(pool, CustomerId(1n));
assert.equal(recipients.disclosed.length, 1);

// Export and narrow to GDPR Art. 20 portable data.
const exported = await inv.export(pool, CustomerId(1n));
const portable = gdpr.portable(exported);
assert.equal(portable.subject.name, "customer");
assert.ok(exported.tables.some((t) => t.table === "customer"));

// Erase with a pseudonymisation key: name replaced, email pseudonymised, recent invoice held.
const key = pseudonymKey(new Uint8Array(32).fill(42));
const erased = await inv.key(key).erase(pool, CustomerId(1n));
const custErased = erased.tables.find((t) => t.table === "customer");
const invErased = erased.tables.find((t) => t.table === "invoice");
assert.ok(custErased?.erased.some((e) => e.column === "name"));
assert.ok(custErased?.pseudonymised.some((p) => p.column === "email"));
assert.ok(invErased?.held.some((h) => h.hold === "bookkeeping"));
```

## Under a context, offboarding, and processor reports

When a multi-tenant application scopes its tables by a scope such as
`CompanyId`, pass `context: CompanyId` to `personal.inventory(..)`. Every
subject call then uses its `For` form (`exportFor`, `eraseFor`, `optInFor`,
`optOutFor`, `restrictFor`, `unrestrictFor`, `discloseFor`, `recipientsFor`,
`sweepFor`), and gated statements carry the activity beside the scope in a
plain context object: `{ company: CompanyId(7n), activity: Newsletter }`.

Offboarding an entire tenant calls `inv.exportScope(pool, CompanyId(7n))` and
`inv.key(key).disposeScope(pool, CompanyId(7n))`. When an activity is marked
`processor: true`, `inv.processorReport(customers)` and
`gdpr.processorRecords(inv, customers)` produce the processor records naming
each `customer({ name, contact, context })`.

<!-- example: empty -->
```ts
import assert from "node:assert/strict";
import {
  activity,
  column,
  customer,
  fromModel,
  gdpr,
  hold,
  model,
  personal,
  personalData,
  recipient,
  scope,
  subject,
} from "@necessary/pgorm";

const CompanyId = scope("CompanyId");
const CustomerId = subject("customer", { key: "i64" });

const Hosting = recipient("hosting", {
  kind: "processor",
  countries: ["NO"],
  gdpr: gdpr.recipient(),
});

const HostedCrm = activity("hosted_crm", {
  purposes: ["storing customer contacts for tenants"],
  recipients: [Hosting],
  gate: "none",
  automatedDecisions: [],
  processor: true,
  gdpr: gdpr.activity({ basis: "contract", directMarketing: false }),
});

const Evidence = hold("evidence", {
  label: "Accountability",
  gdpr: gdpr.hold({ ground: "legalObligation" }),
});

const ContactEmail = personalData("contact_email", {
  activity: HostedCrm,
  retain: "untilErasure",
  erase: "pseudonymise",
  gdpr: gdpr.category(),
});

const TenantContact = model("tenant_contact", {
  schema: "guide_scoped",
  columns: {
    id: column("i64", { primaryKey: true, subject: CustomerId }),
    companyId: column("i64", { name: "company_id", scope: CompanyId }),
    email: column("text", { personal: ContactEmail }),
  },
  gated: true,
});

const inv = personal.inventory([TenantContact], {
  regimes: [gdpr.regime],
  context: CompanyId,
  functions: "invoker",
  evidence: { years: 3, hold: Evidence },
});

await pool.batchExecute("CREATE EXTENSION IF NOT EXISTS pgcrypto; CREATE SCHEMA guide_scoped;");
await pool.execute(fromModel(TenantContact).table.inspect().sql);
await pool.batchExecute(inv.migrationFile("001_scoped").text);

const acme = CompanyId(7n);
await TenantContact.insertFor({ company: acme, activity: HostedCrm }, { id: 1n, email: "alice@acme.example" }).execute(pool);

const rows = await TenantContact.findFor({ company: acme, activity: HostedCrm }).all(pool);
assert.equal(rows.length, 1);

const scopeExport = await inv.exportScope(pool, acme);
assert.equal(scopeExport.tables[0]?.rows.length, 1);

const disposed = await inv.disposeScope(pool, acme);
assert.ok(disposed.tables.some((t) => t.table === "tenant_contact" && t.deleted === 1));

const procRecords = gdpr.processorRecords(inv, [
  customer({ name: "Acme Corp", contact: "dpo@acme.example", context: "company=7" }),
]);
assert.equal(procRecords.regimes[0]?.sections[0]?.customer.name, "Acme Corp");
```

## Masking

pgorm applies three layers of masking automatically once personal or classified
columns are declared:

- **Record inspection**: `util.inspect(record)` (and Deno's `Deno.inspect`)
  prints personal fields as `<personal>` and classified fields as
  `<classified>`, while property access (`record.email`) and `JSON.stringify`
  stay plain. `SubjectExport` and `ScopeExport` mask subject IDs and field
  values in inspection the same way.
- **Pseudonymisation keys**: `util.inspect(key)` and `String(key)` print
  `PseudonymKey(<redacted>)`, and `JSON.stringify(key)` throws a
  `ConstructionError` so a key is never serialized accidentally.
- **Database errors and metrics**: PostgreSQL error messages and `detail`
  lines on declared models and registered entities are scrubbed before being
  thrown or handed to `MetricsCollector.recordQueryError`, replacing personal
  or classified values in constraint details and dropping `Failing row contains`
  tails.

## What stays outside pgorm

pgorm supplies an inventory of personal data and the mechanics to act on it,
and does not make an application compliant with any law or standard; the Rust
chapter's [What stays outside
pgorm](../../docs/guide/25-personal-data.md#what-stays-outside-pgorm) holds
for every binding.
