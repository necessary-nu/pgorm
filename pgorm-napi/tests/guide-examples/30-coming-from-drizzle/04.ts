// Example 4 of guide/30-coming-from-drizzle.md, written by tests/guide.test.ts: edit the
// chapter, then run the test with PGORM_GUIDE_WRITE=1 to write this again.

import assert from "node:assert/strict";
import { Conflict, ConstructionError, dec } from "@necessary/pgorm";
import { Cake, Customer } from "../../../guide/bakery.ts";
import type { GuideContext } from "../../../guide/context.ts";

export default async function example({ pool }: GuideContext): Promise<void> {
  // An unguarded update or delete is refused before anything is sent.
  await assert.rejects(Cake.delete().execute(pool), ConstructionError);

  // PostgreSQL 19 RETURNING OLD/NEW in one statement.
  const change = await Cake.update({ price: dec`5.00` })
    .where(Cake.key({ id: 1 }))
    .returningChange(pool);
  assert.equal(change.old.price.toString(), "4.50");
  assert.equal(change.new.price.toString(), "5.00");

  // Upsert that reports whether each row was inserted or updated.
  const upsert = (name: string, email: string) =>
    Customer.insert({ name, email })
      .onConflict(Conflict.on("email").update("name"))
      .returningUpsert(pool);

  const updatedKim = await upsert("Kimberly", "kim@example.com");
  assert.equal(updatedKim?.kind, "updated");
  if (updatedKim?.kind === "updated") {
    assert.equal(updatedKim.old.name, "Kim");
    assert.equal(updatedKim.new.name, "Kimberly");
  }

  const insertedMo = await upsert("Mo", "mo@example.com");
  assert.equal(insertedMo?.kind, "inserted");
  assert.equal(insertedMo?.new.name, "Mo");
}
