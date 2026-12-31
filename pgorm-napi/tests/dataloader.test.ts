// Tests for request-scoped BatchLoader coalescing, chunking, memoization,
// AbortSignal cancellation isolation, and lifecycle in pgorm-napi.

import assert from "node:assert/strict";
import { after, before, test } from "node:test";

import {
  BatchLoader,
  ConstructionError,
  DecodeError,
  LifecycleError,
  Pool,
  QueryBudget,
  ReadOnlyPool,
  column,
  model,
  scope,
} from "../lib/index.js";
import { scratchDatabase } from "./support.ts";

let database: { dsn: string; drop(): Promise<void> } | undefined;
let pool: Pool | undefined;
let roPool: ReadOnlyPool | undefined;

before(async () => {
  database = await scratchDatabase("pgorm_napi_loader");
  pool = new Pool(database.dsn, { maxSize: 4 });
  roPool = new ReadOnlyPool(database.dsn, { maxSize: 4 });
  await pool.batchExecute(`
    CREATE TABLE orgs (id INT PRIMARY KEY, tenant_id INT NOT NULL, name TEXT NOT NULL);
    CREATE TABLE posts (id INT PRIMARY KEY, org_id INT NOT NULL, title TEXT NOT NULL);
    INSERT INTO orgs VALUES (1, 10, 'Alpha'), (2, 10, 'Beta'), (3, 10, 'Gamma'), (4, 20, 'Other');
    INSERT INTO posts VALUES (10, 1, 'p1'), (11, 1, 'p2'), (12, 2, 'p3');
  `);
});

after(async () => {
  await roPool?.close();
  await pool?.close();
  await database?.drop();
});

// [spec:pgorm:req:n-plus-one.dataloader.bindings/test]
test("BatchLoader coalesces Promise.all across one microtask, isolates AbortSignal, and enforces close lifecycle", async () => {
  if (!roPool) throw new Error("pool not initialized");
  const TenantId = scope<"TenantId", number>("TenantId");

  const Org = model("orgs", {
    columns: {
      id: column("i32", { primaryKey: true }),
      tenantId: column("i32", { name: "tenant_id", scope: TenantId }),
      name: column("text"),
    },
  });
  const Post = model("posts", {
    columns: {
      id: column("i32", { primaryKey: true }),
      orgId: column("i32", { name: "org_id" }),
      title: column("text"),
    },
  });
  const orgPosts = Org.hasMany(Post, { from: "id", to: "orgId" });

  // Config validation before any query.
  assert.throws(() => BatchLoader.custom(async (ks) => ks, { maxBatchSize: 1.5 }), TypeError);
  assert.throws(() => BatchLoader.custom(async (ks) => ks, { maxBatchSize: 0 }), ConstructionError);
  const ro = roPool;
  assert.throws(() => BatchLoader.byId(ro, Org), ConstructionError);

  const cx10 = TenantId(10);
  const budget = QueryBudget.record({ maxQueries: 20, maxRepeatedFingerprint: 10 });
  await budget.scope(roPool, async (db) => {
    let closedLoader: BatchLoader<unknown, any>;
    {
      using loader = BatchLoader.byIdFor(db, Org, cx10, { maxBatchSize: 2 });
      closedLoader = loader;
      // 4 distinct keys + 1 duplicate -> 2 chunks of 2 queries.
      const res = await Promise.all([
        loader.load(1),
        loader.load(2),
        loader.load(1),
        loader.load(3),
        loader.load(4),
      ]);
      assert.deepEqual(res.map((r) => r?.name ?? null), ["Alpha", "Beta", "Alpha", "Gamma", null]);
      assert.equal(budget.report().totalQueries, 2);

      // Subsequent calls hit instance cache (0 extra queries).
      const cached = await loader.loadMany([2, 1]);
      assert.deepEqual(cached.map((r) => r?.name ?? null), ["Beta", "Alpha"]);
      assert.equal(budget.report().totalQueries, 2);

      // prime / clear / clearAll act per instance.
      loader.prime(99, { id: 99, tenantId: 10, name: "Primed" });
      assert.equal((await loader.load(99))?.name, "Primed");
      loader.clear(1);
      await loader.load(1);
      assert.equal(budget.report().totalQueries, 3);
      loader.clearAll();
      await loader.load(2);
      assert.equal(budget.report().totalQueries, 4);
    }

    // Closed loader refuses further calls with LifecycleError.
    await assert.rejects(() => closedLoader.load(1), LifecycleError);
    assert.throws(() => closedLoader.prime(1, null), LifecycleError);

    // forRelation coalescing.
    const orgs = await Org.findFor(cx10).orderBy(Org.col("id").asc()).all(db);
    const beforeRel = budget.report().totalQueries;
    {
      using relLoader = BatchLoader.forRelation(db, orgPosts, {
        query: Post.find().orderBy(Post.col("id").asc()),
      });
      const loaded = await Promise.all(orgs.map((o) => relLoader.load(o)));
      assert.deepEqual(
        loaded.map((bucket) => bucket.map((r) => r.title)),
        [["p1", "p2"], ["p3"], []],
      );
    }
    assert.equal(budget.report().totalQueries, beforeRel + 1);
  });

  // AbortSignal cancellation isolation & non-poisoning errors on custom loader.
  using custom = BatchLoader.custom<number, number>(async (keys) => {
    await new Promise((resolve) => setTimeout(resolve, 40));
    if (keys.includes(999)) throw new Error("transient batch failure");
    return keys.map((k) => k * 10);
  });

  const controller = new AbortController();
  const p1 = custom.load(1, { signal: controller.signal });
  const p2 = custom.load(2);
  setTimeout(() => controller.abort(), 10);
  await assert.rejects(
    () => p1,
    (err: unknown) => err instanceof Error && err.name === "AbortError",
  );
  // Sibling waiter in the same batch still succeeds!
  assert.equal(await p2, 20);

  // Failed batch does not poison subsequent independent batches.
  await assert.rejects(() => custom.load(999), /transient batch failure/);
  assert.equal(await custom.load(3), 30);

  // Mismatched custom output length rejects with DecodeError.
  using bad = BatchLoader.custom<number, number>(async () => []);
  await assert.rejects(() => bad.load(1), DecodeError);
});
