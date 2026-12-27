// Example 6 of guide/30-coming-from-drizzle.md, written by tests/guide.test.ts: edit the
// chapter, then run the test with PGORM_GUIDE_WRITE=1 to write this again.

import assert from "node:assert/strict";
import { Cake } from "../../../guide/bakery.ts";
import type { GuideContext } from "../../../guide/context.ts";

export default async function example({ pool }: GuideContext): Promise<void> {
  // Keyset cursor ordered by (price, id) for a deterministic tiebreak.
  const firstTwo = await Cake.find().cursor("price", "id").asc().first(2).all(pool);
  assert.deepEqual(firstTwo.map((c) => c.name), ["Vanilla Sponge", "Lemon Drizzle"]);

  const last = firstTwo[firstTwo.length - 1]!;
  const nextTwo = await Cake.find()
    .cursor("price", "id")
    .asc()
    .after(last.price, last.id)
    .first(2)
    .all(pool);
  assert.deepEqual(nextTwo.map((c) => c.name), ["Carrot Cake", "Chocolate Fudge"]);

  // Async-iterable streaming with batched native pulls.
  const streamed: string[] = [];
  for await (const cake of Cake.find().orderBy(Cake.col("id").asc()).stream(pool)) {
    streamed.push(cake.name);
  }
  assert.equal(streamed.length, 5);
}
