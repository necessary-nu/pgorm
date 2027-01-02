// Example 1 of guide/32-query-ergonomics.md, written by tests/guide.test.ts: edit the
// chapter, then run the test with PGORM_GUIDE_WRITE=1 to write this again.

import assert from "node:assert/strict";
import { pipeline as pl } from "@necessary/pgorm";
import { Bakery, Cake } from "../../../guide/bakery.ts";
import type { GuideContext } from "../../../guide/context.ts";

export default async function example({ pool }: GuideContext): Promise<void> {
  // eqAny (= ANY($1)) and aggFilter (FILTER (WHERE ...))
  const filtered = await pl
    .from(Cake)
    .filter(pl.col(Cake, "id").eqAny([1, 2, 3]))
    .group(pl.col(Cake, "bakeryId"))
    .aggregate(
      pl.aggFilter(pl.countRows(), pl.col(Cake, "glutenFree").eq(true)).as("gf_count"),
    )
    .sort(pl.col(Cake, "bakeryId").asc())
    .all(pool);
  assert.deepEqual(
    filtered.map((r) => Number(r.gf_count)),
    [1, 0],
  );

  // distinctOn
  const top = await pl
    .from(Cake)
    .sort(pl.col(Cake, "price").desc())
    .distinctOn(pl.col(Cake, "bakeryId"))
    .select(pl.col(Cake, "bakeryId").as("bakery_id"), pl.col(Cake, "name").as("name"))
    .sort(pl.alias("bakery_id").asc())
    .all(pool);
  assert.deepEqual(
    top.map((r) => r.name),
    ["Chocolate Torte", "Carrot Cake"],
  );

  // Correlated EXISTS subquery predicate
  const sub = pl
    .from(Cake)
    .filter(pl.col(Cake, "bakeryId").eq(pl.col(Bakery, "id")).and(pl.col(Cake, "glutenFree").eq(true)));
  const bakeries = await pl
    .from(Bakery)
    .filter(pl.exists(sub))
    .select(pl.col(Bakery, "name").as("name"))
    .sort(pl.col(Bakery, "id").asc())
    .all(pool);
  assert.deepEqual(
    bakeries.map((r) => r.name),
    ["Sunrise", "Moonlight"],
  );

  // Row locks require a writable handle and refuse ReadOnlyPool
  const locked = pl.from(Bakery).filter(pl.col(Bakery, "id").eq(1)).lock("update", { wait: "skipLocked" });
  await pool.transaction(async (tx) => {
    const rows = await locked.all(tx);
    assert.equal(rows.length, 1);
  });
  await assert.rejects(() => locked.all(pool.readOnly()), TypeError);
}
