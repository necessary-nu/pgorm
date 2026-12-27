// Example 7 of guide/30-coming-from-drizzle.md, written by tests/guide.test.ts: edit the
// chapter, then run the test with PGORM_GUIDE_WRITE=1 to write this again.

import assert from "node:assert/strict";
import { ConstructionError, dec, prql, sql } from "@necessary/pgorm";
import { Cake } from "../../../guide/bakery.ts";
import type { GuideContext } from "../../../guide/context.ts";

export default async function example({ pool }: GuideContext): Promise<void> {
  const maxPrice = dec`4.00`;
  const cheap = await pool.query(
    sql`SELECT name, price FROM cake WHERE price < ${maxPrice} ORDER BY name`,
  );
  assert.deepEqual(cheap.map((r) => r.name), ["Carrot Cake", "Lemon Drizzle", "Vanilla Sponge"]);

  // Decode raw SQL or PRQL directly into a model's typed records.
  const records = await Cake.findByStatement(
    prql`from cake | filter price < ${maxPrice} | sort name`,
  ).all(pool);
  assert.equal(records[0]?.flavor, "carrot");

  // Grammar errors fail locally with a caret pointing at the token.
  assert.throws(() => sql`SELECT name FROM cake ORDER name`, ConstructionError);

  // Interpolated values are always bound parameters, never SQL syntax.
  const injection = "x'; DROP TABLE cake; --";
  assert.equal(await pool.optional(sql`SELECT id FROM cake WHERE name = ${injection}`), null);
}
