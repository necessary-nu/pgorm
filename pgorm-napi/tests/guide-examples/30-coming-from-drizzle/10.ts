// Example 10 of guide/30-coming-from-drizzle.md, written by tests/guide.test.ts: edit the
// chapter, then run the test with PGORM_GUIDE_WRITE=1 to write this again.

import assert from "node:assert/strict";
import { ConstructionError, fromModel, key, model, redacted, scope, scoped } from "@necessary/pgorm";
import type { GuideContext } from "../../../guide/context.ts";

export default async function example({ pool }: GuideContext): Promise<void> {
  const TenantId = scope<"TenantId", bigint>("TenantId");

  const ApiKey = model("api_key", {
    id: key("i64"),
    tenantId: scoped(TenantId, "i64"),
    label: "text",
    secret: redacted("text"),
  });

  await pool.execute(fromModel(ApiKey).table);

  const tenantA = TenantId(1n);
  const tenantB = TenantId(2n);

  await ApiKey.insertFor(tenantA, { label: "prod", secret: "sk_live_secret_a" }).execute(pool);
  await ApiKey.insertFor(tenantB, { label: "prod", secret: "sk_live_secret_b" }).execute(pool);

  // Unscoped reads are refused by TypeScript and at run time.
  // @ts-expect-error: ApiKey is scoped by TenantId
  assert.throws(() => ApiKey.find());

  const rowsA = await ApiKey.findFor(tenantA).all(pool);
  assert.equal(rowsA.length, 1);
  assert.equal(String(rowsA[0]!.secret), "<redacted>");
  assert.throws(() => JSON.stringify({ label: rowsA[0]!.label, secret: rowsA[0]!.secret }), ConstructionError);
  assert.equal(rowsA[0]!.secret.expose(), "sk_live_secret_a");
}
