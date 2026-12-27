// Example 5 of guide/30-coming-from-drizzle.md, written by tests/guide.test.ts: edit the
// chapter, then run the test with PGORM_GUIDE_WRITE=1 to write this again.

import assert from "node:assert/strict";
import { Bakery, Cake, bakeryCakes } from "../../../guide/bakery.ts";
import type { GuideContext } from "../../../guide/context.ts";

export default async function example({ pool }: GuideContext): Promise<void> {
  // Strategy 1: one query for bakeries + one batched query for all their cakes.
  const bakeries = await Bakery.find().orderBy(Bakery.col("name").asc()).all(pool);
  const cakesByBakery = await bakeryCakes.load(pool, bakeries, {
    query: Cake.find().orderBy(Cake.col("price").asc()),
  });
  assert.deepEqual(
    bakeries.map((b, i) => [b.name, cakesByBakery[i]!.map((c) => c.name)]),
    [
      ["Moonlight", ["Vanilla Sponge", "Carrot Cake"]],
      ["Sunrise", ["Lemon Drizzle", "Chocolate Fudge", "Chocolate Torte"]],
    ],
  );

  // Strategy 2: a single joined graph query, grouped by root primary key.
  const grouped = await Bakery.graph()
    .joinMaybe(bakeryCakes)
    .orderBy(Bakery.col("name").asc(), Cake.col("price").asc())
    .allGrouped(pool);

  assert.deepEqual(
    grouped.map(([bakery, cakes]) => [bakery.name, cakes.length]),
    [
      ["Moonlight", 2],
      ["Sunrise", 3],
    ],
  );
}
