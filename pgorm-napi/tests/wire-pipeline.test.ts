// Tests for single-connection pipelined batch(operations) in pgorm-napi.

import assert from "node:assert/strict";
import { after, before, test } from "node:test";

import {
  DatabaseError,
  LifecycleError,
  Pool,
  QueryBudget,
  ReadOnlyPool,
  Table,
  column,
  insert,
  model,
  sql,
} from "../lib/index.js";
import { scratchDatabase } from "./support.ts";

let database: { dsn: string; drop(): Promise<void> } | undefined;
let pool: Pool | undefined;
let roPool: ReadOnlyPool | undefined;

before(async () => {
  database = await scratchDatabase("pgorm_napi_pipeline");
  pool = new Pool(database.dsn, { maxSize: 2 });
  roPool = new ReadOnlyPool(database.dsn, { maxSize: 2 });
  await pool.batchExecute(`
    CREATE TABLE items (id INT PRIMARY KEY, label TEXT NOT NULL);
    INSERT INTO items VALUES (1, 'a'), (2, 'b'), (3, 'c');
  `);
});

after(async () => {
  await roPool?.close();
  await pool?.close();
  await database?.drop();
});

// [spec:pgorm:req:n-plus-one.wire-pipeline.bindings/test]
test("batch pipelines reads over one connection, enforces read-only, budget, single slot, and primary errors", async () => {
  if (!pool || !roPool) throw new Error("pools not initialized");

  const Item = model("items", {
    columns: { id: column("i32", { primaryKey: true }), label: column("text") },
  });

  // 1. ReadOnlyPool + QueryBudget: empty short-circuit, submission order, per-statement count.
  const budget = QueryBudget.record({ maxQueries: 20, maxRepeatedFingerprint: 10 });
  await budget.scope(roPool, async (roDb) => {
    assert.deepEqual(await roDb.batch([]), []);
    assert.equal(budget.report().totalQueries, 0);

    const results = await roDb.batch([
      Item.find().where(Item.col("id").eq(1)),
      { query: sql`SELECT ${10}::int AS x`, mode: "one" },
      { query: sql`SELECT id FROM items WHERE id = 999`, mode: "optional" },
    ]);
    assert.deepEqual((results[0] as { label: string }[]).map((r) => r.label), ["a"]);
    assert.equal((results[1] as { x: number }).x, 10);
    assert.equal(results[2], null);
    assert.equal(budget.report().totalQueries, 3);

    // Read-only handles refuse writes before any SQL runs.
    const beforeRefusal = budget.report().totalQueries;
    await assert.rejects(
      () => roDb.batch([sql`SELECT 1 AS ok`, { query: sql`SELECT 2 AS ok`, mode: "execute" } as never]),
      TypeError,
    );
    await assert.rejects(
      () => roDb.batch([insert(new Table("items")).columns("id", "label").values(4, "d") as never]),
      TypeError,
    );
    assert.equal(budget.report().totalQueries, beforeRefusal);
  });

  // 2. Connection single active operation slot + transaction primary error precedence.
  await pool.connection(async (conn) => {
    const res = await conn.batch([
      { sql: "SELECT 1 AS v", mode: "one" },
      { sql: "SELECT 2 AS v", mode: "one" },
    ]);
    assert.deepEqual(res.map((r) => (r as { v: number }).v), [1, 2]);

    // Concurrent call on same Connection while batch holds slot -> LifecycleError.
    const slow = conn.batch([{ sql: "SELECT 1 AS v FROM pg_sleep(0.15)", mode: "one" }]);
    await new Promise((resolve) => setTimeout(resolve, 20));
    await assert.rejects(() => conn.one("SELECT 1 AS v"), LifecycleError);
    await slow;

    // Inside transaction, primary 22012 error is not masked by downstream 25P02.
    await assert.rejects(
      () =>
        conn.transaction(async (tx) => {
          await tx.batch([
            { sql: "SELECT 1 / 0 AS boom", mode: "one" },
            { sql: "SELECT 2 AS after_boom", mode: "one" },
          ]);
        }),
      (err: unknown) => {
        assert.ok(err instanceof DatabaseError);
        assert.equal(err.sqlstate, "22012");
        return true;
      },
    );
  });

  // 3. ReadOnlyConnection & ReadOnlyTransaction + pre-aborted AbortSignal.
  await roPool.connection(async (roConn) => {
    await roConn.transaction(async (roTx) => {
      const txRes = await roTx.batch([
        { query: sql`SELECT 7 AS a`, mode: "one" },
        { query: sql`SELECT 8 AS b`, mode: "one" },
      ]);
      assert.deepEqual([(txRes[0] as { a: number }).a, (txRes[1] as { b: number }).b], [7, 8]);
    });
    const controller = new AbortController();
    controller.abort();
    await assert.rejects(
      () => roConn.batch([sql`SELECT 1 AS v`], { signal: controller.signal }),
      (err: unknown) => err instanceof Error && err.name === "AbortError",
    );
  });
});
