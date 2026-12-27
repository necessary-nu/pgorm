// Example 3 of guide/30-coming-from-drizzle.md, written by tests/guide.test.ts: edit the
// chapter, then run the test with PGORM_GUIDE_WRITE=1 to write this again.

import assert from "node:assert/strict";
import { dec, DecodeError } from "@necessary/pgorm";
import { Cake } from "../../../guide/bakery.ts";
import type { GuideContext } from "../../../guide/context.ts";

export default async function example({ pool }: GuideContext): Promise<void> {
  const cheapGlutenFree = await Cake.select("id", "name", "price")
    .where(Cake.col("glutenFree").eq(true).and(Cake.col("price").lt(dec`5.00`)))
    .orderBy(Cake.col("price").asc())
    .all(pool);

  assert.deepEqual(
    cheapGlutenFree.map((c) => [c.name, c.price.toString()]),
    [
      ["Vanilla Sponge", "2.90"],
      ["Lemon Drizzle", "3.20"],
    ],
  );

  // Primary-key lookup with strict cardinality: `one` requires exactly one row,
  // `optional` allows zero or one (and throws DecodeError on more than one).
  const lemon = await Cake.findByKey({ id: 2 }).one(pool);
  assert.equal(lemon.flavor, "lemon");
  assert.equal(await Cake.findByKey({ id: 999 }).optional(pool), null);
  await assert.rejects(Cake.findByKey({ id: 999 }).one(pool), DecodeError);
}
