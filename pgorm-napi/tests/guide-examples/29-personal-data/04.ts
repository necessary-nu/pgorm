// Example 4 of guide/29-personal-data.md, written by tests/guide.test.ts: edit the
// chapter, then run the test with PGORM_GUIDE_WRITE=1 to write this again.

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

export default async function example(): Promise<void> {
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
}
