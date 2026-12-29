// Example 1 of guide/31-n-plus-one.md, written by tests/guide.test.ts: edit the
// chapter, then run the test with PGORM_GUIDE_WRITE=1 to write this again.

import assert from "node:assert/strict";
import { QueryBudget, QueryBudgetError } from "@necessary/pgorm";
import { Cake } from "../../../guide/bakery.ts";
import type { GuideContext } from "../../../guide/context.ts";

export default async function example({ pool }: GuideContext): Promise<void> {
  const budget = QueryBudget.error({ maxQueries: 10, maxRepeatedFingerprint: 2 });
  await budget.scope(pool, async (db) => {
    await Cake.findByKey({ id: 1 }).one(db);
    await Cake.findByKey({ id: 2 }).one(db);

    await assert.rejects(
      () => Cake.findByKey({ id: 3 }).one(db),
      (err: unknown) => err instanceof QueryBudgetError && err.kind === "repeated_fingerprint",
    );

    const third = await budget.allowRepeated(4, () => Cake.findByKey({ id: 3 }).one(db));
    assert.equal(third.name, "Carrot Cake");
  });

  const report = budget.report();
  assert.equal(report.totalQueries, 3);
  report.assertWithin({ maxQueries: 5, maxRepeatedFingerprint: 3 });
}
