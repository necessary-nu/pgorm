// Example 1 of guide/29-personal-data.md, written by tests/guide.test.ts: edit the
// chapter, then run the test with PGORM_GUIDE_WRITE=1 to write this again.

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

export default async function example(): Promise<void> {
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
}
