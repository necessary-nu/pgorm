// Example 4 of guide/29-personal-data.md, written by tests/guide.test.ts: edit the
// chapter, then run the test with PGORM_GUIDE_WRITE=1 to write this again.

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
import type { GuideContext } from "../../../guide/context.ts";

export default async function example({ pool }: GuideContext): Promise<void> {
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
}
