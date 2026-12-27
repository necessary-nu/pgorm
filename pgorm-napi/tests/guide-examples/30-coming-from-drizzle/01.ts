// Example 1 of guide/30-coming-from-drizzle.md, written by tests/guide.test.ts: edit the
// chapter, then run the test with PGORM_GUIDE_WRITE=1 to write this again.

import assert from "node:assert/strict";
import { connect, connectReadOnly, sql } from "@necessary/pgorm";
import type { GuideContext } from "../../../guide/context.ts";

export default async function example({ url }: GuideContext): Promise<void> {
  await using rw = await connect(url, { maxSize: 4 });
  await using ro = await connectReadOnly(url, { maxSize: 4 });

  const count = await ro.one(sql`SELECT count(*)::int AS n FROM cake`);
  assert.equal(count.n, 5);

  // Read-only pools omit write methods in TypeScript and refuse write SQL
  // before touching the server; every session is also read-only on PostgreSQL.
  await assert.rejects(
    // @ts-expect-error: execute does not exist on ReadOnlyPool
    async () => ro.execute("DELETE FROM cake"),
    TypeError,
  );
  await assert.rejects(ro.query(sql`DELETE FROM cake`), TypeError);
  assert.equal(await rw.one(sql`SELECT count(*)::int AS n FROM cake`).then((r) => r.n), 5);
}
