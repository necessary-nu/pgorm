# Mitigating N+1 queries

pgorm has no lazy-loading relation proxies, so reading a property on a record
never triggers a hidden SQL query. An application can still produce an N+1 loop
explicitly — when loading top-N children per parent, combining a root `limit`
with nested or multi-branch relations, fetching rows by primary key or a
`Linked` chain inside a loop, fanning out across concurrent resolvers, or
awaiting independent reads one round trip at a time.

This chapter is the JavaScript dialect of the
[Rust guide's chapter](../../docs/guide/26-n-plus-one.md) of the same name and
teaches all six mitigations.

## Choosing the right pattern

| Situation | Use | Queries / round trips |
| --- | --- | --- |
| Catch regressions in tests, staging, or request handlers | `QueryBudget` (`BudgetPolicy.warn` / `error` / `record`) | Observation / enforcement |
| Batch lookup by primary keys (optional input alignment) | `Model.findByIds` / `Model.findByIdsFor` | 1 query (`= ANY($1)`) |
| Batch load across a multi-hop `Linked` chain or pair/attach results | `Linked.load`, `loadPaired`, `attach` | 1 query |
| Top-N children per parent (with per-parent `limit` / `offset`) | `limitPerParent` / `offsetPerParent` on `load` | 1 correlated `JOIN LATERAL` query |
| Nested or multi-branch tree with root `limit` / `offset` | `ModelQuery.include(..., { strategy: "batched" \| "lateral_json" })` | `<= 1 + E` queries (pipelined) or 1 query |
| Fan-out across decoupled `Promise.all` callers in one request | `BatchLoader` | 1 query per `maxBatchSize` chunk |
| Independent reads that would pay sequential round trips | `pool.batch(...)` / `conn.batch(...)` / `tx.batch(...)` | 1 round trip on PostgreSQL |

## Query budgets and N+1 detection

`QueryBudget` tracks total query count and repeated query shapes (grouped by
`QueryFingerprint`) for a scoped unit of work without mutating the underlying
pool for other callers. Attach it via `budget.scope(pool, async (db) => ...)`
or `await using db = budget.attach(pool)`, and use `budget.allowRepeated(n, fn)`
for verified bounded loops:

```ts
import assert from "node:assert/strict";
import { QueryBudget, QueryBudgetError } from "@necessary/pgorm";

const budget = QueryBudget.error({ maxQueries: 10, maxRepeatedFingerprint: 2 });
await budget.scope(pool, async (db) => {
  await Cake.findByKey({ id: 1 }).one(db);
  await Cake.findByKey({ id: 2 }).one(db);

  await assert.rejects(
    () => Cake.findByKey({ id: 3 }).one(db),
    (err: unknown) => err instanceof QueryBudgetError && err.kind === "repeated_fingerprint",
  );

  const third = await budget.allowRepeated(4, () => Cake.findByKey({ id: 3 }).one(db));
  assert.equal(third.name, "Carrot Cake");
});

const report = budget.report();
assert.equal(report.totalQueries, 3);
report.assertWithin({ maxQueries: 5, maxRepeatedFingerprint: 3 });
```

## Batch primitives: `findByIds`, `Linked.load`, `loadPaired` and `attach`

`Model.findByIds` fetches multiple primary keys in one parameterized
`= ANY($1)` query, short-circuits empty inputs with zero queries, and accepts
`{ aligned: true }` to preserve input order, duplicates, and `null` for missing
keys. `Linked.load` batches a multi-hop chain in one query, and `loadPaired` /
`attach` return `[parent, loaded]` tuples or shallow-copied objects without
mutating the input records:

```ts
import assert from "node:assert/strict";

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
```

## Per-parent `limitPerParent` and `offsetPerParent`

Passing `limitPerParent` or `offsetPerParent` to `Relation.load`,
`Related.load`, or `Linked.load` compiles to a correlated PostgreSQL
`INNER JOIN LATERAL` subquery so each parent receives its own ordered top-N
slice in one query:

```ts
import assert from "node:assert/strict";

const bakeries = await Bakery.find().orderBy(Bakery.col("id").asc()).all(pool);
const topTwo = await bakeryCakes.load(pool, bakeries, {
  query: Cake.find().orderBy(Cake.col("price").asc()),
  limitPerParent: 2,
});
assert.deepEqual(
  topTwo.map((bucket) => bucket.map((c) => c.name)),
  [["Lemon Drizzle", "Chocolate Fudge"], ["Vanilla Sponge", "Carrot Cake"]],
);
```

## Declarative eager-load trees (`ModelQuery.include`)

`ModelQuery.include(...)` combines a root `limit` / `offset` with multiple
sibling and nested child branches without Cartesian multiplication. Default
`strategy: "batched"` pipelines sibling edges per depth in `<= 1 + E` queries;
`strategy: "lateral_json"` compiles the entire tree into one PostgreSQL
`SELECT` using `LEFT JOIN LATERAL` and `jsonb_agg`:

```ts
import assert from "node:assert/strict";
import { QueryBudget } from "@necessary/pgorm";

function buildTree(strategy: "batched" | "lateral_json") {
  return Bakery.find()
    .orderBy(Bakery.col("id").asc())
    .limit(2)
    .include(
      {
        cakes: {
          relation: bakeryCakes,
          query: Cake.select("id", "name", "price", "bakeryId"),
          orderBy: Cake.col("price").asc(),
          limitPerParent: 2,
        },
        bakers: {
          relation: bakeryBakers,
          query: Baker.select("id", "name", "bakeryId"),
          orderBy: Baker.col("name").asc(),
        },
      },
      { strategy },
    );
}

const batched = await buildTree("batched").all(pool);
const budget = QueryBudget.record({ maxQueries: 2, maxRepeatedFingerprint: 2 });
const lateral = await budget.scope(pool, (db) => buildTree("lateral_json").all(db));
assert.equal(budget.report().totalQueries, 1);
assert.deepEqual(lateral, batched);
assert.deepEqual(
  lateral[0]!.cakes.map((c: { name: string }) => c.name),
  ["Lemon Drizzle", "Chocolate Fudge"],
);
```

## Request-scoped batch coalescing (`BatchLoader`)

`BatchLoader` coalesces concurrent `Promise.all(...)` lookups within one
microtask turn into chunked batched queries, caches results strictly for the
loader's lifetime, and closes cleanly with `using` or `close()`:

```ts
import assert from "node:assert/strict";
import { BatchLoader, QueryBudget } from "@necessary/pgorm";

const budget = QueryBudget.record({ maxQueries: 5, maxRepeatedFingerprint: 5 });
await budget.scope(pool, async (db) => {
  using loader = BatchLoader.byId(db, Cake);
  const [c1, c2, c1Again] = await Promise.all([
    loader.load(1),
    loader.load(2),
    loader.load(1),
  ]);
  assert.equal(c1?.name, "Chocolate Fudge");
  assert.equal(c2?.name, "Lemon Drizzle");
  assert.equal(c1Again?.name, "Chocolate Fudge");
});
assert.equal(budget.report().totalQueries, 1);
```

## Wire pipelining (`batch`)

`batch(operations)` runs multiple independent statements over a single
connection or transaction via pgorm's wire pipelining, returning results in
submission order without checking out extra pool connections:

```ts
import assert from "node:assert/strict";
import { sql } from "@necessary/pgorm";

const [bakeries, cakeCount, bakers] = await pool.batch([
  Bakery.find().orderBy(Bakery.col("id").asc()),
  { query: sql`SELECT COUNT(*)::int AS total FROM cake`, mode: "one" },
  Baker.find().orderBy(Baker.col("name").asc()),
]);
assert.equal((bakeries as unknown[]).length, 2);
assert.equal((cakeCount as { total: number }).total, 5);
assert.equal((bakers as unknown[]).length, 3);
```
