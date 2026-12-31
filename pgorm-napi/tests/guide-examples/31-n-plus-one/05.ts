// Example 5 of guide/31-n-plus-one.md, written by tests/guide.test.ts: edit the
// chapter, then run the test with PGORM_GUIDE_WRITE=1 to write this again.

import assert from "node:assert/strict";
import { BatchLoader, QueryBudget } from "@necessary/pgorm";
import { Cake } from "../../../guide/bakery.ts";
import type { GuideContext } from "../../../guide/context.ts";

export default async function example({ pool }: GuideContext): Promise<void> {
  const budget = QueryBudget.record({ maxQueries: 5, maxRepeatedFingerprint: 5 });
  await budget.scope(pool, async (db) => {
    using loader = BatchLoader.byId(db, Cake);
    const [c1, c2, c1Again] = await Promise.all([
      loader.load(1),
      loader.load(2),
      loader.load(1),
    ]);
    assert.equal(c1?.name, "Chocolate Fudge");
    assert.equal(c2?.name, "Lemon Drizzle");
    assert.equal(c1Again?.name, "Chocolate Fudge");
  });
  assert.equal(budget.report().totalQueries, 1);
}
