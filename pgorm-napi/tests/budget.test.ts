// QueryBudget, BudgetPolicy, BudgetReport, and QueryBudgetError across
// Pool, ReadOnlyPool, Connection, and Transaction.

import assert from "node:assert/strict";
import { after, before, test } from "node:test";

import {
  BudgetPolicy,
  BudgetReport,
  ConstructionError,
  LifecycleError,
  PgormError,
  Pool,
  QueryBudget,
  QueryBudgetError,
  QueryFingerprint,
  ReadOnlyPool,
  sql,
} from "../lib/index.js";
import { scratchDatabase } from "./support.ts";

let database: { dsn: string; drop(): Promise<void> } | undefined;
let shared: Pool | undefined;
let roShared: ReadOnlyPool | undefined;

before(async () => {
  database = await scratchDatabase("pgorm_napi_budget");
  shared = new Pool(database.dsn, { maxSize: 2 });
  roShared = new ReadOnlyPool(database.dsn, { maxSize: 2 });
});

after(async () => {
  await roShared?.close();
  await shared?.close();
  await database?.drop();
});

// [spec:pgorm:req:n-plus-one.budget.bindings/test]
test("QueryBudget validates policy and limits before any query runs", () => {
  assert.ok(QueryBudgetError.prototype instanceof PgormError);
  assert.throws(() => new QueryBudget({ policy: 123 as never }), TypeError);
  assert.throws(() => new QueryBudget({ policy: "ignore" as never }), ConstructionError);
  assert.throws(() => new QueryBudget({ maxQueries: 1.5 }), TypeError);
  assert.throws(() => new QueryBudget({ maxQueries: "2" as never }), TypeError);
  assert.throws(() => new QueryBudget({ maxQueries: 0 }), ConstructionError);
  assert.throws(() => new QueryBudget({ maxRepeatedFingerprint: -2 }), ConstructionError);

  const budget = QueryBudget.record({ maxQueries: 5, maxRepeatedFingerprint: 2 });
  assert.throws(() => budget.attach("nope" as never), TypeError);
  assert.throws(() => budget.allowRepeated(0), ConstructionError);
  assert.throws(() => budget.allowRepeated(1.2), TypeError);
});

// [spec:pgorm:req:n-plus-one.budget.bindings/test]
test("QueryBudget enforces fingerprints, exemptions, and scoped handles on Pool, ReadOnlyPool, Connection, and Transaction", async () => {
  if (!shared || !roShared) throw new Error("pools not initialized");

  const errBudget = QueryBudget.error({ maxQueries: 10, maxRepeatedFingerprint: 2 });
  let leakedScoped: Pool | undefined;
  await errBudget.scope(shared, async (db) => {
    leakedScoped = db;
    await db.one("SELECT $1::int AS n", [1]);
    await db.one("SELECT $1::int AS n", [2]);

    await assert.rejects(
      () => db.one("SELECT $1::int AS n", [3]),
      (err: unknown) => {
        assert.ok(err instanceof QueryBudgetError);
        assert.equal(err.kind, "repeated_fingerprint");
        assert.equal(err.observed, 3);
        assert.equal(err.limit, 2);
        assert.ok(err.fingerprint instanceof QueryFingerprint);
        return true;
      },
    );

    // Callback-scoped allowRepeated temporarily lifts limit and restores it on settle.
    const row = await errBudget.allowRepeated(5, () => db.one("SELECT $1::int AS n", [4]));
    assert.equal(row.n, 4);

    // Disposable guard also works.
    {
      using _guard = errBudget.allowRepeated(6);
      const row2 = await db.one("SELECT $1::int AS n", [5]);
      assert.equal(row2.n, 5);
    }

    // Limit restored to 2 after both guards exit.
    await assert.rejects(() => db.one("SELECT $1::int AS n", [6]), QueryBudgetError);
  });

  // Scoped pool is detached after scope exit; underlying pool remains open and unbudgeted.
  assert.ok(leakedScoped);
  await assert.rejects(() => leakedScoped!.one("SELECT 1"), LifecycleError);
  const plain = await shared.one("SELECT 42 AS v");
  assert.equal(plain.v, 42);
  assert.equal(errBudget.report().totalQueries, 4);

  // ReadOnlyPool preserves read-only guarantees and records violations + report assertions.
  const roBudget = QueryBudget.record({ maxQueries: 3, maxRepeatedFingerprint: 1 });
  {
    await using roDb = roBudget.attach(roShared);
    await roDb.one(sql`SELECT ${10}::int AS v`);
    await roDb.one(sql`SELECT ${20}::int AS v`);
    await assert.rejects(() => roDb.one("SELECT 1" as never), TypeError);
  }
  const roReport = roBudget.report();
  assert.ok(roReport instanceof BudgetReport);
  assert.equal(roReport.totalQueries, 2);
  assert.equal(roReport.fingerprints.length, 1);
  assert.equal(roReport.fingerprints[0]?.count, 2);
  assert.ok(roReport.fingerprints[0]?.fingerprint instanceof QueryFingerprint);
  assert.equal(roReport.violations.length, 1);
  assert.throws(
    () => roReport.assertWithin({ maxQueries: 3, maxRepeatedFingerprint: 1 }),
    (err: unknown) => {
      assert.ok(err instanceof QueryBudgetError);
      assert.match(err.message, /count=2/);
      return true;
    },
  );

  // Connection and Transaction scoping; pre-dispatch budget error keeps transaction healthy.
  const txBudget = new QueryBudget({
    policy: BudgetPolicy.error,
    maxQueries: 4,
    maxRepeatedFingerprint: 2,
  });
  await shared.connection(async (conn) => {
    const val = await txBudget.scope(conn, (c) => c.one("SELECT 7 AS v FROM (VALUES (1)) AS t(k)"));
    assert.equal(val.v, 7);
    await conn.transaction(async (tx) => {
      await txBudget.scope(tx, async (btx) => {
        await btx.one("SELECT $1::int AS x", [1]);
        await btx.one("SELECT $1::int AS x", [2]);
        await assert.rejects(() => btx.one("SELECT $1::int AS x", [3]), QueryBudgetError);
      });
      const stillOk = await tx.one("SELECT 99 AS y");
      assert.equal(stillOk.y, 99);
    });
  });
  txBudget.assertWithin({ maxQueries: 4, maxRepeatedFingerprint: 2 });
});
