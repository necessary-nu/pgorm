// Example 3 of guide/32-query-ergonomics.md, written by tests/guide.test.ts: edit the
// chapter, then run the test with PGORM_GUIDE_WRITE=1 to write this again.

import assert from "node:assert/strict";
import { Bakery, Cake } from "../../../guide/bakery.ts";
import type { GuideContext } from "../../../guide/context.ts";

export default async function example({ pool }: GuideContext): Promise<void> {
  const rows = await Bakery.find()
    .innerJoinEntity(Cake, Bakery.col("id").eq(Cake.col("bakeryId")))
    .orderBy(Bakery.col("id").asc(), Cake.col("id").asc())
    .all(pool);
  assert.equal(rows.length, 5);
}
