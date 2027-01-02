// Example 2 of guide/32-query-ergonomics.md, written by tests/guide.test.ts: edit the
// chapter, then run the test with PGORM_GUIDE_WRITE=1 to write this again.

import assert from "node:assert/strict";
import { pipeline as pl, Table } from "@necessary/pgorm";
import type { GuideContext } from "../../../guide/context.ts";

export default async function example({ pool }: GuideContext): Promise<void> {
  await pool.connection(async (conn) => {
    await conn.batchExecute(
      "CREATE TEMP TABLE js_qe_node (id integer PRIMARY KEY, parent_id integer);" +
        "INSERT INTO js_qe_node VALUES (1, NULL), (2, 1), (3, 2);",
    );
    const nodes = new Table("js_qe_node");
    const walked = await pl
      .from(nodes)
      .filter(pl.col("js_qe_node", "parent_id").isNull())
      .select(pl.col("js_qe_node", "id"), pl.col("js_qe_node", "parent_id"))
      .loopStep((step) =>
        step
          .join(
            pl.source(nodes).named("next_node"),
            pl.thisColumn("id").eq(pl.col("next_node", "parent_id")),
          )
          .select(pl.col("next_node", "id"), pl.col("next_node", "parent_id")),
      )
      .select(pl.alias("id"))
      .sort(pl.alias("id").asc())
      .all(conn);
    assert.deepEqual(
      walked.map((r) => r.id),
      [1, 2, 3],
    );
  });
}
