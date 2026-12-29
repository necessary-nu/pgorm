// Example 6 of guide/31-n-plus-one.md, written by tests/guide.test.ts: edit the
// chapter, then run the test with PGORM_GUIDE_WRITE=1 to write this again.

import assert from "node:assert/strict";
import { sql } from "@necessary/pgorm";
import { Baker, Bakery } from "../../../guide/bakery.ts";
import type { GuideContext } from "../../../guide/context.ts";

export default async function example({ pool }: GuideContext): Promise<void> {
  const [bakeries, cakeCount, bakers] = await pool.batch([
    Bakery.find().orderBy(Bakery.col("id").asc()),
    { query: sql`SELECT COUNT(*)::int AS total FROM cake`, mode: "one" },
    Baker.find().orderBy(Baker.col("name").asc()),
  ]);
  assert.equal((bakeries as unknown[]).length, 2);
  assert.equal((cakeCount as { total: number }).total, 5);
  assert.equal((bakers as unknown[]).length, 3);
}
