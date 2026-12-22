// Example 5 of guide/29-personal-data.md, written by tests/guide.test.ts: edit the
// chapter, then run the test with PGORM_GUIDE_WRITE=1 to write this again.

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
import type { GuideContext } from "../../../guide/context.ts";

export default async function example({ pool }: GuideContext): Promise<void> {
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
}
