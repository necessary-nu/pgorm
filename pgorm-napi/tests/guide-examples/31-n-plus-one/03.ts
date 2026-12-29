// Example 3 of guide/31-n-plus-one.md, written by tests/guide.test.ts: edit the
// chapter, then run the test with PGORM_GUIDE_WRITE=1 to write this again.

import assert from "node:assert/strict";
import { Bakery, Cake, bakeryCakes } from "../../../guide/bakery.ts";
import type { GuideContext } from "../../../guide/context.ts";

export default async function example({ pool }: GuideContext): Promise<void> {
  const bakeries = await Bakery.find().orderBy(Bakery.col("id").asc()).all(pool);
  const topTwo = await bakeryCakes.load(pool, bakeries, {
    query: Cake.find().orderBy(Cake.col("price").asc()),
    limitPerParent: 2,
  });
  assert.deepEqual(
    topTwo.map((bucket) => bucket.map((c) => c.name)),
    [["Lemon Drizzle", "Chocolate Fudge"], ["Vanilla Sponge", "Carrot Cake"]],
  );
}
