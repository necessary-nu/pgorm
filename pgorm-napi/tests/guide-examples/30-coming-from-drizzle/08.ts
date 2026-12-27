// Example 8 of guide/30-coming-from-drizzle.md, written by tests/guide.test.ts: edit the
// chapter, then run the test with PGORM_GUIDE_WRITE=1 to write this again.

import assert from "node:assert/strict";
import { dec, ForeignKeyViolationError } from "@necessary/pgorm";
import { Order, OrderLine } from "../../../guide/bakery.ts";
import type { GuideContext } from "../../../guide/context.ts";

export default async function example({ pool }: GuideContext): Promise<void> {
  const placedAt = Temporal.Instant.from("2026-12-01T12:00:00Z");

  const result = await pool.transactionWithRetry(
    async (tx) => {
      const order = await Order.insert({ customerId: 1, bakeryId: 1, placedAt }).returning().one(tx);
      let rejected = false;
      try {
        await tx.transaction((sp) =>
          OrderLine.insert({ orderId: order.id, cakeId: 999, quantity: 1, price: dec`1.00` }).execute(sp)
        );
      } catch (err) {
        if (!(err instanceof ForeignKeyViolationError)) throw err;
        rejected = true;
      }
      await OrderLine.insert({ orderId: order.id, cakeId: 1, quantity: 1, price: dec`4.50` }).execute(tx);
      return { orderId: order.id, rejected };
    },
    { mode: "readWrite", isolation: "serializable", retries: 3 },
  );

  assert.equal(result.rejected, true);
  assert.equal(await OrderLine.find().where(OrderLine.col("orderId").eq(result.orderId)).count(pool), 1);
}
