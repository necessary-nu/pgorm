// Example 3 of guide/29-personal-data.md, written by tests/guide.test.ts: edit the
// chapter, then run the test with PGORM_GUIDE_WRITE=1 to write this again.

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
}
