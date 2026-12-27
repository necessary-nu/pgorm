// Example 9 of guide/30-coming-from-drizzle.md, written by tests/guide.test.ts: edit the
// chapter, then run the test with PGORM_GUIDE_WRITE=1 to write this again.

import assert from "node:assert/strict";
import { UniqueViolationError } from "@necessary/pgorm";
import { Customer } from "../../../guide/bakery.ts";
import type { GuideContext } from "../../../guide/context.ts";

export default async function example({ pool }: GuideContext): Promise<void> {
  await assert.rejects(
    Customer.insert({ name: "Duplicate", email: "kim@example.com" }).execute(pool),
    (err) => err instanceof UniqueViolationError && err.sqlstate === "23505" && err.table === "customer",
  );
}
