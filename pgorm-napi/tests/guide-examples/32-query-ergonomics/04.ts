// Example 4 of guide/32-query-ergonomics.md, written by tests/guide.test.ts: edit the
// chapter, then run the test with PGORM_GUIDE_WRITE=1 to write this again.

import assert from "node:assert/strict";
import { bind, func, select, similarity, tsHeadline } from "@necessary/pgorm";
import type { GuideContext } from "../../../guide/context.ts";

export default async function example({ pool }: GuideContext): Promise<void> {
  await pool.batchExecute("CREATE EXTENSION IF NOT EXISTS pg_trgm");
  const doc = bind("PostgreSQL full text search with JavaScript and pgorm");
  const tsq = func("websearch_to_tsquery", bind("english"), bind("javascript postgresql"));
  const stmt = select(
    tsHeadline(doc, tsq, { config: bind("english"), options: bind("StartSel=[, StopSel=]") }).as("excerpt"),
    similarity(bind("postgresql"), bind("postgre")).as("sim"),
  );
  const row = await pool.one(stmt);
  assert.ok(String(row.excerpt).includes("[PostgreSQL]"));
  assert.ok(Number(row.sim) > 0.5);
}
