// Example 2 of guide/31-n-plus-one.md, written by tests/guide.test.ts: edit the
// chapter, then run the test with PGORM_GUIDE_WRITE=1 to write this again.

import assert from "node:assert/strict";
import { Bakery, Cake, Customer, OrderLine, bakeryCakes, customerOrders, orderLines } from "../../../guide/bakery.ts";
import type { GuideContext } from "../../../guide/context.ts";

export default async function example({ pool }: GuideContext): Promise<void> {
  const aligned = await Cake.findByIds(pool, [2, 999, 1, 2], { aligned: true });
  assert.deepEqual(
    aligned.map((c) => c?.name ?? null),
    ["Lemon Drizzle", null, "Chocolate Fudge", "Lemon Drizzle"],
  );

  const bakeries = await Bakery.find().orderBy(Bakery.col("id").asc()).all(pool);
  const attached = await bakeryCakes.attach(pool, bakeries, "cakes", {
    query: Cake.find().orderBy(Cake.col("id").asc()),
  });
  assert.deepEqual(attached.map((b) => b.cakes.length), [3, 2]);
  assert.ok(bakeries.every((b) => !Object.hasOwn(b, "cakes")));

  const customerLines = Customer.linked(customerOrders, orderLines);
  const customers = await Customer.find().orderBy(Customer.col("id").asc()).all(pool);
  const paired = await customerLines.loadPaired(pool, customers, {
    query: OrderLine.find().orderBy(OrderLine.col("id").asc()),
  });
  assert.deepEqual(
    paired.map(([c, ls]) => [c.name, ls.length]),
    [["Kim", 2], ["Lee", 1]],
  );
}
