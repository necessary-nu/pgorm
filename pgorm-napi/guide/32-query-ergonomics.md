# Query ergonomics

This chapter is the JavaScript dialect of the Rust guide's
[Query ergonomics](../../docs/guide/27-query-ergonomics.md) chapter covering
pipeline extensions, ad-hoc scoped joins on `ModelQuery`, and PostgreSQL
full-text search plus `pg_trgm` helpers.

## Pipeline extensions

`pipeline` provides direct scoped joins (`joinFor` / `joinForWith`),
parameterized array membership (`eqAny` / `neAll`), conditional aggregates
(`aggFilter` / `.filter`), `distinctOn`, subquery predicates (`exists` /
`notExists` / `inSubquery`), recursive `loopStep` (`WITH RECURSIVE`), and
row-level locking (`lock` / `lockShared` / `lockExclusive`), which refuses
read-only pools, connections, and transactions before sending SQL:

```ts
import assert from "node:assert/strict";
import { pipeline as pl } from "@necessary/pgorm";

// eqAny (= ANY($1)) and aggFilter (FILTER (WHERE ...))
const filtered = await pl
  .from(Cake)
  .filter(pl.col(Cake, "id").eqAny([1, 2, 3]))
  .group(pl.col(Cake, "bakeryId"))
  .aggregate(
    pl.aggFilter(pl.countRows(), pl.col(Cake, "glutenFree").eq(true)).as("gf_count"),
  )
  .sort(pl.col(Cake, "bakeryId").asc())
  .all(pool);
assert.deepEqual(
  filtered.map((r) => Number(r.gf_count)),
  [1, 0],
);

// distinctOn
const top = await pl
  .from(Cake)
  .sort(pl.col(Cake, "price").desc())
  .distinctOn(pl.col(Cake, "bakeryId"))
  .select(pl.col(Cake, "bakeryId").as("bakery_id"), pl.col(Cake, "name").as("name"))
  .sort(pl.alias("bakery_id").asc())
  .all(pool);
assert.deepEqual(
  top.map((r) => r.name),
  ["Chocolate Torte", "Carrot Cake"],
);

// Correlated EXISTS subquery predicate
const sub = pl
  .from(Cake)
  .filter(pl.col(Cake, "bakeryId").eq(pl.col(Bakery, "id")).and(pl.col(Cake, "glutenFree").eq(true)));
const bakeries = await pl
  .from(Bakery)
  .filter(pl.exists(sub))
  .sort(pl.col(Bakery, "id").asc())
  .select(pl.col(Bakery, "name").as("name"))
  .all(pool);
assert.deepEqual(
  bakeries.map((r) => r.name),
  ["Sunrise", "Moonlight"],
);

// Row locks require a writable handle and refuse ReadOnlyPool
const locked = pl.from(Bakery).filter(pl.col(Bakery, "id").eq(1)).lock("update", { wait: "skipLocked" });
await pool.transaction(async (tx) => {
  const rows = await locked.all(tx);
  assert.equal(rows.length, 1);
});
await assert.rejects(() => locked.all(pool.readOnly()), TypeError);
```

### Recursive `loopStep` (`WITH RECURSIVE`)

`Pipeline.loopStep` passes a blank step pipeline to its callback and compiles
to PostgreSQL `WITH RECURSIVE`:

```ts
import assert from "node:assert/strict";
import { pipeline as pl, Table } from "@necessary/pgorm";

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
```

## Ad-hoc scoped entity joins (`innerJoinEntity`)

`ModelQuery.innerJoinEntity`, `leftJoinEntity`, and `rightJoinEntity` join any
declared `Model` without pre-declaring a `Relation`, enforcing scopes and
personal-data gates under the query's `ScopeContext`:

```ts
import assert from "node:assert/strict";

const rows = await Bakery.find()
  .innerJoinEntity(Cake, Bakery.col("id").eq(Cake.col("bakeryId")))
  .orderBy(Bakery.col("id").asc(), Cake.col("id").asc())
  .all(pool);
assert.equal(rows.length, 5);
```

## Full-text search and `pg_trgm` helpers

Top-level `tsHeadline`, `setweight`, `similarity`, `wordSimilarity`,
`strictWordSimilarity`, and `showTrgm` compose with `select` alongside
`Expr.similarity(...)` and `Expr.similarityDistance(...)`:

```ts
import assert from "node:assert/strict";
import { bind, call, select, similarity, tsHeadline } from "@necessary/pgorm";

await pool.batchExecute("CREATE EXTENSION IF NOT EXISTS pg_trgm");
const doc = bind("PostgreSQL full text search with JavaScript and pgorm");
const tsq = call("websearch_to_tsquery", "english", "javascript postgresql");
const stmt = select(
  tsHeadline(doc, tsq, { config: "english", options: "StartSel=[, StopSel=]" }).as("excerpt"),
  similarity("postgresql", "postgre").as("sim"),
);
const row = await pool.one(stmt);
assert.ok(String(row.excerpt).includes("[PostgreSQL]"));
assert.ok(Number(row.sim) > 0.5);
```
