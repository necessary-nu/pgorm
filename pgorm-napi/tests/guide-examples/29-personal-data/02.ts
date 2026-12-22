// Example 2 of guide/29-personal-data.md, written by tests/guide.test.ts: edit the
// chapter, then run the test with PGORM_GUIDE_WRITE=1 to write this again.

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

export default async function example(): Promise<void> {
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
}
