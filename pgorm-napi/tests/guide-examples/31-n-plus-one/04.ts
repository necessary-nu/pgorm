// Example 4 of guide/31-n-plus-one.md, written by tests/guide.test.ts: edit the
// chapter, then run the test with PGORM_GUIDE_WRITE=1 to write this again.

import assert from "node:assert/strict";
import { QueryBudget } from "@necessary/pgorm";
import { Baker, Bakery, Cake, bakeryBakers, bakeryCakes } from "../../../guide/bakery.ts";
import type { GuideContext } from "../../../guide/context.ts";

export default async function example({ pool }: GuideContext): Promise<void> {
  function buildTree(strategy: "batched" | "lateral_json") {
    return Bakery.find()
      .orderBy(Bakery.col("id").asc())
      .limit(2)
      .include(
        {
          cakes: {
            relation: bakeryCakes,
            query: Cake.select("id", "name", "price", "bakeryId"),
            orderBy: Cake.col("price").asc(),
            limitPerParent: 2,
          },
          bakers: {
            relation: bakeryBakers,
            query: Baker.select("id", "name", "bakeryId"),
            orderBy: Baker.col("name").asc(),
          },
        },
        { strategy },
      );
  }

  const batched = await buildTree("batched").all(pool);
  const budget = QueryBudget.record({ maxQueries: 2, maxRepeatedFingerprint: 2 });
  const lateral = await budget.scope(pool, (db) => buildTree("lateral_json").all(db));
  assert.equal(budget.report().totalQueries, 1);
  assert.deepEqual(lateral, batched);
  assert.deepEqual(
    lateral[0]!.cakes.map((c: { name: string }) => c.name),
    ["Lemon Drizzle", "Chocolate Fudge"],
  );
}
