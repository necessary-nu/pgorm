# Coming from Drizzle

*JavaScript only.* The Rust guide has no counterpart of this chapter.

[Drizzle ORM](https://orm.drizzle.team) and `@necessary/pgorm` solve a similar
problem in TypeScript — typed schemas, SQL-shaped queries, raw SQL tagged
templates and zero code-generation required to run — but they sit on different
foundations. Drizzle is a pure-JavaScript SQL builder layered over `pg` or
`postgres.js`, across several SQL dialects. `@necessary/pgorm` is pgorm's own
Rust PostgreSQL driver, connection pool, statement cache, query builder, PRQL
compiler and PostgreSQL 19 grammar checker loaded into Node.js or Deno through
a Node-API addon.

This chapter maps Drizzle's API to `@necessary/pgorm` side by side, shows what
pgorm adds for PostgreSQL-native workloads and privacy governance, summarises
the idle-host benchmark report, and states plainly where Drizzle remains the
better fit. Code blocks fenced `typescript` and starting with `// Drizzle` are
comparison sketches; every `ts` block runs against PostgreSQL 19 in both Node.js
and Deno as part of the package's test suite.

## Contents

- [Quick reference](#quick-reference)
- [Architecture and runtime](#architecture-and-runtime)
- [Connecting, pooling and read-only pools](#connecting-pooling-and-read-only-pools)
- [Declaring schemas and models](#declaring-schemas-and-models)
- [Reading rows and automatic statement caching](#reading-rows-and-automatic-statement-caching)
- [Writing rows, RETURNING OLD/NEW and upserts](#writing-rows-returning-oldnew-and-upserts)
- [Relations, batched loading and graphs](#relations-batched-loading-and-graphs)
- [Pagination, cursors and streaming](#pagination-cursors-and-streaming)
- [Raw SQL and checked tagged templates](#raw-sql-and-checked-tagged-templates)
- [Transactions, savepoints and retries](#transactions-savepoints-and-retries)
- [Values and types](#values-and-types)
- [Errors](#errors)
- [Migrations and schema generation](#migrations-and-schema-generation)
- [What pgorm adds beyond Drizzle](#what-pgorm-adds-beyond-drizzle)
- [Performance against Drizzle](#performance-against-drizzle)
- [When Drizzle is the better fit](#when-drizzle-is-the-better-fit)

## Quick reference

| Drizzle ORM (`drizzle-orm/pg-core`) | `@necessary/pgorm` |
| --- | --- |
| `drizzle(pool)` over `pg` or `postgres` | `await connect(dsn, options)` or `new Pool(dsn, options)` |
| no read-only pool type | `await connectReadOnly(dsn)` / `pool.readOnly()` (`ReadOnlyPool`) |
| `pgTable("cake", { id: serial().primaryKey(), ... })` | `model("cake", { id: key(), ... })` or verbose `column(..)` |
| `typeof cake.$inferSelect` / `$inferInsert` | `RowOf<typeof Cake>` / `InsertOf<typeof Cake>` / `UpdateOf<typeof Cake>` |
| `db.select().from(cake).where(eq(cake.id, 1))` | `Cake.find().where(Cake.col("id").eq(1)).all(pool)` or `Cake.findByKey({ id: 1 }).one(pool)` |
| `db.select({ id: cake.id, name: cake.name }).from(cake)` | `Cake.select("id", "name").all(pool)` |
| `.prepare("name")` + `sql.placeholder("id")` | automatic per-connection statement cache (128 statements by default) |
| `db.insert(cake).values(row).returning()` | `Cake.insert(row).returning().one(pool)` |
| `db.insert(cake).values(rows).onConflictDoUpdate(...)` | `Cake.insertMany(rows).onConflict(Conflict.on(...).update(...)).returningUpserts(pool)` |
| `db.update(cake).set(...).where(...)` | `Cake.update(...).where(...).execute(pool)` or `.returningChange(pool)` |
| `db.delete(cake).where(...)` | `Cake.delete().where(...).execute(pool)` (`allRows()` required to affect every row) |
| `relations(...)` + `db.query.bakery.findMany({ with })` | `Bakery.hasMany(Cake, ...)` + `bakeryCakes.load(pool, rows)` or `Bakery.graph().joinMaybe(bakeryCakes).allGrouped(pool)` |
| ``db.execute(sql`SELECT ... ${val}`)`` | ``pool.query(sql`SELECT ... ${val}`)`` (checked once against PG 19's grammar) |
| no PG row stream | `pool.stream(...)` / `Cake.find().stream(pool)` (batched native pulls) |
| `db.transaction(async (tx) => ...)` | `pool.transaction(async (tx) => ...)` (deferred `START TRANSACTION`, nested `tx.transaction` savepoints, `transactionWithRetry`) |
| `numeric` -> `string`, `timestamptz` -> `Date`, `uuid` -> `string` | `Decimal`, `Temporal.Instant`, `Uuid`, `bigint`, `Range`, `Multirange`, `Interval`, `Redacted<T>` |
| `drizzle-kit generate` / `migrate` | `fromModel(M)` DDL builders + forward-only `MigrationFile` / `SqlMigration` / `Migrations` |
| raw `pg` / driver error | `DatabaseError` subclasses (`UniqueViolationError`, `ForeignKeyViolationError`, ...), `DecodeError`, `ConstructionError` |

## Architecture and runtime

Drizzle compiles a typed TypeScript AST into SQL text and parameters in
JavaScript, then hands them to whichever PostgreSQL driver you install
(`node-postgres` or `postgres.js`). It runs on older Node.js releases, Bun,
Deno and serverless HTTP drivers without native binaries.

`@necessary/pgorm` bundles pgorm's Rust stack into a prebuilt Node-API addon:

- **Driver and pool:** `pgorm-driver` (a vendored `tokio-postgres` fork) and
  `deadpool`, executing I/O on Tokio worker threads and verifying TLS by
  default (`verify-full`) unless `sslmode=disable` is set.
- **PostgreSQL 19 target:** SQL builders, statement checking (`pgsql-syntax`),
  `RETURNING OLD`/`NEW`, `ON CONFLICT ... DO SELECT`, `COPY ... FORMAT json`
  and virtual generated columns target PostgreSQL 19 directly rather than a
  lowest-common-denominator dialect.
- **Runtime requirement:** a runtime with `Temporal` as a global — Node.js 26
  or later, or Deno 2.9.5 or later ([Getting started](01-getting-started.md)).
- **Optional embedded Turso:** an addon built with `--turso` accepts a file
  path or `:memory:` through the same `connect` / `Pool` API for local or
  embedded workloads ([DISTRIBUTION.md](../DISTRIBUTION.md#experimental-native-turso)).

## Connecting, pooling and read-only pools

Drizzle wraps an existing driver pool and leaves lifecycle, TLS defaults and
connection checkout to that driver:

```typescript
// Drizzle
import { Pool } from "pg";
import { drizzle } from "drizzle-orm/node-postgres";

const pgPool = new Pool({ connectionString: url, max: 10 });
const db = drizzle(pgPool);
const rows = await db.select().from(cake);
await pgPool.end();
```

pgorm manages the pool directly, supports `await using` cleanup
([Promises, cancellation and cleanup](02-promises.md)), separates pools from
checked-out connections (`pool.acquire()`), and offers a first-class read-only
pool whose write methods do not exist in TypeScript, throw `TypeError` if
bypassed in JavaScript, and open every PostgreSQL session with
`default_transaction_read_only=on`:

```ts
import assert from "node:assert/strict";
import { connect, connectReadOnly, sql } from "@necessary/pgorm";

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
```

## Declaring schemas and models

Drizzle declares tables with `pgTable` and per-type column helpers, mapping
property names to SQL column names explicitly on each column:

```typescript
// Drizzle
import { pgTable, serial, varchar, numeric, boolean, integer, timestamp } from "drizzle-orm/pg-core";

export const cake = pgTable("cake", {
  id: serial("id").primaryKey(),
  name: varchar("name").notNull(),
  price: numeric("price", { precision: 10, scale: 2 }).notNull(),
  glutenFree: boolean("gluten_free").notNull(),
  bakeryId: integer("bakery_id").notNull(),
  createdAt: timestamp("created_at", { withTimezone: true }).defaultNow().notNull(),
});

type CakeRow = typeof cake.$inferSelect;
type NewCake = typeof cake.$inferInsert;
```

pgorm accepts two equivalent declaration forms ([Entities](03-entities.md)):
a **terse form** `model(name, fields, options?)` — where bare kind strings
(`"text"`, `"bool"`, `"i32"`, `"timestamptz"`) declare non-null columns,
helpers like `key()`, `varchar()`, `numeric(10, 2)`, `nullable(...)`,
`immutable(...)`, `redacted(...)` and `scoped(...)` add options, and camelCase
fields map to `snake_case` SQL columns by default — and an explicit object form
`model(name, { columns: { ... }, renameAll: "snake_case" })`.

Type helpers `RowOf<typeof M>`, `InsertOf<typeof M>`, `UpdateOf<typeof M>` and
`KeyOf<typeof M>` derive exact TypeScript types directly from the model,
excluding `generated: "always"`, `immutable` and `scope` fields from updates
automatically ([TypeScript](26-typescript.md)):

```ts
import assert from "node:assert/strict";
import {
  currentTimestamp,
  fromModel,
  immutable,
  type InsertOf,
  key,
  model,
  nullable,
  numeric,
  redacted,
  type RowOf,
  type UpdateOf,
  varchar,
} from "@necessary/pgorm";

const MenuItem = model("menu_item", {
  id: key(),
  name: varchar(),
  price: numeric(10, 2),
  glutenFree: "bool",
  notes: nullable("text"),
  internalCostCode: redacted("text"),
  createdAt: immutable("timestamptz", { defaultExpr: currentTimestamp() }),
});

type MenuRow = RowOf<typeof MenuItem>;
type NewMenuItem = InsertOf<typeof MenuItem>;
type PatchMenuItem = UpdateOf<typeof MenuItem>;

const fields = MenuItem.describe().fields;
assert.equal(fields.glutenFree?.column, "gluten_free");
assert.equal(fields.internalCostCode?.column, "internal_cost_code");
assert.equal(fields.createdAt?.column, "created_at");

// TypeScript and runtime both refuse updating an immutable column.
const patch: PatchMenuItem = { name: "Glazed Lemon" };
assert.equal(patch.name, "Glazed Lemon");
assert.throws(
  // @ts-expect-error: createdAt is immutable
  () => MenuItem.update({ createdAt: Temporal.Now.instant() }),
  /immutable|never changed/,
);

// `fromModel` builds the CREATE TABLE statement directly from the model.
const ddl = fromModel(MenuItem).table.inspect().sql;
assert.match(ddl, /CREATE TABLE "menu_item"/);
assert.match(ddl, /"gluten_free" bool NOT NULL/);
const _checkTypes: [MenuRow | null, NewMenuItem | null] = [null, null];
assert.equal(_checkTypes.length, 2);
```

Unlike Drizzle, pgorm checks every column option when the module loads: an
unknown option key is a `TypeError`, and an impossible combination (such as a
nullable primary key) is a `ConstructionError`.

## Reading rows and automatic statement caching

In Drizzle, queries are built with standalone operators (`eq`, `lt`, `and`,
`asc`) and remain **unprepared** unless you hoist each query out with
`sql.placeholder(...)` and `.prepare("name")`:

```typescript
// Drizzle
import { and, asc, eq, lt, sql } from "drizzle-orm";

const cheapGlutenFree = db
  .select({ id: cake.id, name: cake.name, price: cake.price })
  .from(cake)
  .where(and(eq(cake.glutenFree, true), lt(cake.price, sql.placeholder("max"))))
  .orderBy(asc(cake.price))
  .prepare("cheap_gluten_free");

const rows = await cheapGlutenFree.execute({ max: "5.00" });
```

In pgorm, column expressions are methods on `Model.col(field)`, values are
checked against the column's declared kind (`Decimal` for `price`, `"lemon"`
for the `flavor` enum), and **every statement is prepared and cached
automatically per connection** (128 statements by default — no `.prepare()`
boilerplate, no placeholder objects, and no accidental unprepared queries):

```ts
import assert from "node:assert/strict";
import { dec, DecodeError } from "@necessary/pgorm";

const cheapGlutenFree = await Cake.select("id", "name", "price")
  .where(Cake.col("glutenFree").eq(true).and(Cake.col("price").lt(dec`5.00`)))
  .orderBy(Cake.col("price").asc())
  .all(pool);

assert.deepEqual(
  cheapGlutenFree.map((c) => [c.name, c.price.toString()]),
  [
    ["Vanilla Sponge", "2.90"],
    ["Lemon Drizzle", "3.20"],
  ],
);

// Primary-key lookup with strict cardinality: `one` requires exactly one row,
// `optional` allows zero or one (and throws DecodeError on more than one).
const lemon = await Cake.findByKey({ id: 2 }).one(pool);
assert.equal(lemon.flavor, "lemon");
assert.equal(await Cake.findByKey({ id: 999 }).optional(pool), null);
await assert.rejects(Cake.findByKey({ id: 999 }).one(pool), DecodeError);
```

Notice `one` vs `optional`: Drizzle returns arrays (`rows[0]`), whereas pgorm
makes cardinality explicit on the terminal (`all`, `one`, `optional`, `count`,
`stream`).

## Writing rows, RETURNING OLD/NEW and upserts

Drizzle's writes return arrays from `.returning()`, and `db.update(t).set(...)`
or `db.delete(t)` without `.where(...)` silently affects the whole table:

```typescript
// Drizzle
const [inserted] = await db.insert(customer).values({ name: "Mo", email: "mo@example.com" }).returning();
const updated = await db
  .update(cake)
  .set({ price: "5.00" })
  .where(eq(cake.id, 1))
  .returning();
```

pgorm refuses an unguarded `update` or `delete` unless you write `.where(...)`
or opt in explicitly with `.allRows()`. Because it targets PostgreSQL 19, it
also exposes `RETURNING OLD`/`NEW` directly through `returningChange` /
`returningChanges` (giving `{ old, new }` in one round trip) and
`returningUpsert` / `returningUpserts` (telling `{ kind: "inserted", new }`
apart from `{ kind: "updated", old, new }`):

```ts
import assert from "node:assert/strict";
import { Conflict, ConstructionError, dec } from "@necessary/pgorm";

// An unguarded update or delete is refused before anything is sent.
await assert.rejects(Cake.delete().execute(pool), ConstructionError);

// PostgreSQL 19 RETURNING OLD/NEW in one statement.
const change = await Cake.update({ price: dec`5.00` })
  .where(Cake.key({ id: 1 }))
  .returningChange(pool);
assert.equal(change.old.price.toString(), "4.50");
assert.equal(change.new.price.toString(), "5.00");

// Upsert that reports whether each row was inserted or updated.
const upsert = (name: string, email: string) =>
  Customer.insert({ name, email })
    .onConflict(Conflict.on("email").update("name"))
    .returningUpsert(pool);

const updatedKim = await upsert("Kimberly", "kim@example.com");
assert.equal(updatedKim?.kind, "updated");
if (updatedKim?.kind === "updated") {
  assert.equal(updatedKim.old.name, "Kim");
  assert.equal(updatedKim.new.name, "Kimberly");
}

const insertedMo = await upsert("Mo", "mo@example.com");
assert.equal(insertedMo?.kind, "inserted");
assert.equal(insertedMo?.new.name, "Mo");
```

pgorm also supports `MERGE` ([Writing rows](04-writing.md#merge)),
PostgreSQL 19's `ON CONFLICT ... DO SELECT` (`Conflict.on(..).doSelect()`),
and optional `ActiveModel` hooks (`beforeSave`, `afterSave`, `beforeDelete`,
`afterDelete`) through `Model.active(...)`.

## Relations, batched loading and graphs

Drizzle pairs `pgTable` with `relations(...)` and its relational query API
`db.query.bakery.findMany({ with: { cakes: true } })`:

```typescript
// Drizzle
const bakeries = await db.query.bakery.findMany({
  with: { cakes: true },
  orderBy: (bakery, { asc }) => [asc(bakery.name)],
});
```

pgorm declares relations directly between models (`belongsTo`, `hasOne`,
`hasMany`, many-to-many `related(..., { via })`, and multi-hop `linked(...)`)
and gives you two explicit execution strategies ([Relations](07-relations.md)):

- **Batched loading (`relation.load(db, rows)`)** — one `IN`/`JOIN` query per
  relation level, avoiding N+1 and avoiding row multiplication when loading
  several `hasMany` children.
- **Single-query graphs (`Model.graph().joinMaybe(..).allGrouped(db)`)** — one
  typed SQL join where every joined slot's nullability matches its join kind
  (`joinOne` -> `Row`, `joinMaybe` -> `Row | null`, `allGrouped` -> `[Parent, Child[]][]`):

```ts
import assert from "node:assert/strict";

// Strategy 1: one query for bakeries + one batched query for all their cakes.
const bakeries = await Bakery.find().orderBy(Bakery.col("name").asc()).all(pool);
const cakesByBakery = await bakeryCakes.load(pool, bakeries, {
  query: Cake.find().orderBy(Cake.col("price").asc()),
});
assert.deepEqual(
  bakeries.map((b, i) => [b.name, cakesByBakery[i]!.map((c) => c.name)]),
  [
    ["Moonlight", ["Vanilla Sponge", "Carrot Cake"]],
    ["Sunrise", ["Lemon Drizzle", "Chocolate Fudge", "Chocolate Torte"]],
  ],
);

// Strategy 2: a single joined graph query, grouped by root primary key.
const grouped = await Bakery.graph()
  .joinMaybe(bakeryCakes)
  .orderBy(Bakery.col("name").asc(), Cake.col("price").asc())
  .allGrouped(pool);

assert.deepEqual(
  grouped.map(([bakery, cakes]) => [bakery.name, cakes.length]),
  [
    ["Moonlight", 2],
    ["Sunrise", 3],
  ],
);
```

## Pagination, cursors and streaming

Drizzle provides `.limit()` and `.offset()`, leaving keyset pagination to
manual `WHERE (col, id) > ($1, $2)` clauses, and has no PostgreSQL row stream.

pgorm provides all three natively ([Pages, cursors and
streams](06-pagination.md)): offset `paginate(pageSize)`, keyset
`cursor(...fields)` (over any tuple of columns on a model, or automatically
adding primary-key tiebreaks on a `Graph`), and native batched `stream()` that
pulls rows across the addon in batches without buffering the entire result set
in memory:

```ts
import assert from "node:assert/strict";

// Keyset cursor ordered by (price, id) for a deterministic tiebreak.
const firstTwo = await Cake.find().cursor("price", "id").asc().first(2).all(pool);
assert.deepEqual(firstTwo.map((c) => c.name), ["Vanilla Sponge", "Lemon Drizzle"]);

const last = firstTwo[firstTwo.length - 1]!;
const nextTwo = await Cake.find()
  .cursor("price", "id")
  .asc()
  .after(last.price, last.id)
  .first(2)
  .all(pool);
assert.deepEqual(nextTwo.map((c) => c.name), ["Carrot Cake", "Chocolate Fudge"]);

// Async-iterable streaming with batched native pulls.
const streamed: string[] = [];
for await (const cake of Cake.find().orderBy(Cake.col("id").asc()).stream(pool)) {
  streamed.push(cake.name);
}
assert.equal(streamed.length, 5);
```

## Raw SQL and checked tagged templates

Drizzle's ``sql`...` `` template tag builds a parameterized SQL fragment and
hands it directly to the server:

```typescript
// Drizzle
import { sql } from "drizzle-orm";

const rows = await db.execute(
  sql`SELECT name, price FROM cake WHERE price < ${"4.00"} ORDER BY name`,
);
```

pgorm's ``sql`...` `` and ``prql`...` `` tagged templates bind every `${...}`
as a positional `$n` parameter (never interpolating into SQL text) **and**
validate the template once per call site (cached by `TemplateStringsArray` in a
`WeakMap`) against PostgreSQL 19's real grammar (`pgsql-syntax`). Syntax errors,
interpolating a parameter inside quotes or table-name positions, or passing a
write statement to a `ReadOnlyPool` fail immediately as `ConstructionError` or
`TypeError` before a query reaches the server ([Raw SQL](10-raw-sql.md)):

```ts
import assert from "node:assert/strict";
import { ConstructionError, dec, prql, sql } from "@necessary/pgorm";

const maxPrice = dec`4.00`;
const cheap = await pool.query(
  sql`SELECT name, price FROM cake WHERE price < ${maxPrice} ORDER BY name`,
);
assert.deepEqual(cheap.map((r) => r.name), ["Carrot Cake", "Lemon Drizzle", "Vanilla Sponge"]);

// Decode raw SQL or PRQL directly into a model's typed records.
const records = await Cake.findByStatement(
  prql`from cake | filter price < ${maxPrice} | sort name`,
).all(pool);
assert.equal(records[0]?.flavor, "carrot");

// Grammar errors fail locally with a caret pointing at the token.
assert.throws(() => sql`SELECT name FROM cake ORDER name`, ConstructionError);

// Interpolated values are always bound parameters, never SQL syntax.
const injection = "x'; DROP TABLE cake; --";
assert.equal(await pool.optional(sql`SELECT id FROM cake WHERE name = ${injection}`), null);
```

## Transactions, savepoints and retries

Drizzle runs transactions in a callback (`db.transaction(async (tx) => ...)`),
with nested `tx.transaction(...)` for savepoints, and always sends `BEGIN` as
its own round trip:

```typescript
// Drizzle
await db.transaction(async (tx) => {
  const [order] = await tx.insert(orders).values({ ... }).returning();
  await tx.insert(orderLines).values({ orderId: order.id, ... });
});
```

pgorm's `transaction` has the same callback shape, with four PostgreSQL-specific
differences ([Transactions](08-transactions.md)):

1. **Deferred `START TRANSACTION`:** `START TRANSACTION` travels in the same
   network round trip as the first statement, saving one full round trip per
   transaction (21–22% faster in the transaction benchmark).
2. **Caught-error detection:** PostgreSQL aborts a transaction after any failed
   statement; if your callback catches that error and still returns normally,
   pgorm rejects instead of silently reporting a commit that actually rolled
   back. Use a nested `tx.transaction(...)` savepoint to recover cleanly.
3. **Built-in retry loop:** `transactionWithRetry(fn, { isolation: "serializable", retries: 3 })`
   reruns the callback on serialization failures (`40001`) and deadlocks (`40P01`).
4. **Read-only & deferrable snapshots:** `mode: "readOnly"` and
   `mode: "deferrable"` (`SERIALIZABLE READ ONLY DEFERRABLE`), plus
   `ReadOnlyPool.transaction` which gives a `ReadOnlyTransaction`.

```ts
import assert from "node:assert/strict";
import { dec, ForeignKeyViolationError } from "@necessary/pgorm";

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
```

## Values and types

Drizzle inherits `pg` / `postgres.js` decoding defaults — `numeric`, `date` and
`uuid` come back as `string`, `timestamptz` as `Date` (millisecond precision,
mutable), and `bigint` requires `mode: "bigint"` to avoid strings.

pgorm decodes every PostgreSQL type into an exact JavaScript representation
([Values and types](13-values.md)):

| PostgreSQL type | Drizzle default (`pg`) | `@necessary/pgorm` |
| --- | --- | --- |
| `int8` / `bigint` | `string` (or `bigint` with `mode: "bigint"`) | `bigint` |
| `numeric` | `string` | `Decimal` (exact, scale-preserving, `dec\`19.99\``) |
| `timestamptz` | `Date` (ms) | `Temporal.Instant` (microsecond exact) |
| `timestamp` | `Date` or `string` | `Temporal.PlainDateTime` |
| `date` / `time` | `string` | `Temporal.PlainDate` / `Temporal.PlainTime` |
| `interval` | `string` / driver object | `Interval` (independently signed months/days/µs) |
| `uuid` | `string` | `Uuid` (validated, lower-case canonical) |
| `bytea` | `Buffer` | `Uint8Array` |
| ranges / multiranges | `string` | `Range<T>` / `Multirange<T>` (built-in & custom) |
| `json` / `jsonb` | parsed JSON (`number`) | parsed JSON (integers > 2⁵³ decoded as `bigint`) |
| `redacted: true` column | none | `Redacted<T>` (never leaks in logs or `JSON.stringify`) |

## Errors

Drizzle rethrows raw driver errors (`err.code === "23505"` on `pg`, sometimes
wrapped in `err.cause`). pgorm maps every error into a typed hierarchy rooted
at `PgormError` ([Errors](09-errors.md)):

- `DatabaseError` carries `sqlstate`, `severity`, `schema`, `table`, `column`,
  `datatype`, `constraint`, `detail`, `hint` and `isRetryable`, with dedicated
  subclasses `UniqueViolationError` (`23505`), `ForeignKeyViolationError`
  (`23503`), `CheckViolationError` (`23514`), `NotNullViolationError` (`23502`)
  and `ExclusionViolationError` (`23P01`).
- `ConstructionError` (invalid query/value before sending), `DecodeError`
  (wrong cardinality or column/type mismatch), `LifecycleError` (closed or busy
  handle), `ConnectionError` and `TimeoutError`.

```ts
import assert from "node:assert/strict";
import { UniqueViolationError } from "@necessary/pgorm";

await assert.rejects(
  Customer.insert({ name: "Duplicate", email: "kim@example.com" }).execute(pool),
  (err) => err instanceof UniqueViolationError && err.sqlstate === "23505" && err.table === "customer",
);
```

## Migrations and schema generation

Drizzle pairs the ORM with `drizzle-kit` (`generate`, `push`, `migrate`,
`introspect`, Drizzle Studio), which diffs your TypeScript `pgTable` files
against snapshots to emit SQL migrations.

pgorm takes a different approach ([Schema generation](14-schema.md),
[Migrations](22-migrations.md), [Generating entities](23-codegen.md)):

- **DDL builders:** `fromModel(M)` generates `CREATE TABLE`, enum types,
  indexes and comments; `createTable`, `alterTable`, `createIndex` and friends
  compose explicit DDL statements.
- **Forward-only migrations:** `Migrations` runs ordered `Migration` objects or
  frozen `.sql` files (`SqlMigration.readDir(dir)`), tracks them in
  `pgorm_migrations`, notifies `STATEMENT_CACHE_CHANNEL` after applying a batch
  so running pools clear cached plans automatically, and deliberately omits
  `down` rollbacks.
- **Introspection / codegen:** `modelsFromSql(ddl)` generates model
  declarations from SQL schema files.

If you rely heavily on automated schema diffing (`drizzle-kit push` /
`drizzle-kit generate`) or a bundled GUI (Drizzle Studio), note that pgorm
does not ship a schema differ or visual browser — migrations are authored or
frozen explicitly.

## What pgorm adds beyond Drizzle

Beyond matching day-to-day ORM reads and writes, `@necessary/pgorm` brings
capabilities that Drizzle does not provide out of the box:

- **Multi-tenant `scope` isolation ([Entities § Scopes](03-entities.md#scopes)):**
  declare `scope("TenantId")` on a column and every unscoped `find()`,
  `update()`, `delete()`, `insert()` or `join()` becomes both a TypeScript
  compile error and a runtime error until you pass a `ScopeContext` via
  `findFor(cx)` / `insertFor(cx, ...)` / `updateFor(cx, ...)` / `joinFor(cx, ...)`.
  Cross-tenant reads require an explicit `every(TenantId)` opt-out.
- **`Redacted<T>` secrets and `immutable` columns:** `redacted("text")` wraps
  decoded values in `Redacted<string>` whose `toString()` / `util.inspect`
  return `"<redacted>"`, whose `JSON.stringify` throws `ConstructionError`, and
  whose bound parameters are scrubbed from PostgreSQL errors and metrics hooks.
  `immutable(...)` refuses updates and upserts to that column at type-check and
  construction time.
- **Personal data inventory for GDPR, UK GDPR, CCPA and APP ([Personal
  data](29-personal-data.md)):** declare subjects, recipients, processing
  activities, retention clocks, holds and erasure strategies once on your
  models. pgorm checks completeness across your schema, compiles the same
  declarations into `pgorm_personal` PostgreSQL functions (with frozen-SQL
  drift tests), and runs subject exports, GDPR Art. 20 portable exports, Art. 30
  controller/processor records, opt-in/opt-out consent gates, disclosure logs,
  erasure, HMAC pseudonymisation, retention-hold sweeps and masking. As that
  chapter states, pgorm supplies the inventory and mechanics — never a legal
  judgement, and nothing in pgorm makes an application compliant on its own.
- **Typed `COPY IN` / `COPY OUT` ([COPY](17-copy.md)):** bulk-load and export
  CSV, text, PostgreSQL 19 `FORMAT json` (`FORCE_ARRAY`, `HEADER n`,
  `ON_ERROR set_null`), and typed binary rows (`copyInRows` / `copyOutRows`)
  straight through the native driver.
- **Dedicated `LISTEN` / `NOTIFY` ([LISTEN and NOTIFY](18-listen-notify.md)):**
  managed listener connections with `AsyncIterable` delivery, plus
  `STATEMENT_CACHE_CHANNEL` invalidation.
- **PRQL pipelines, `disjoint` enums, `oneOf` references and registered Rust
  entities:** compose relational queries with `pipeline`
  ([The pipeline](12-pipeline.md)), model sum types across tables
  ([Disjoint enums](15-disjoint.md)) or polymorphic foreign keys
  ([One-of references](16-one-of.md)), or share Rust entities and hooks with a
  Node.js/Deno service ([Registered Rust entities](24-registered-entities.md)).

Here is multi-tenant scoping and redaction together in one small model:

<!-- example: empty -->
```ts
import assert from "node:assert/strict";
import { ConstructionError, fromModel, key, model, redacted, scope, scoped } from "@necessary/pgorm";

const TenantId = scope<"TenantId", bigint>("TenantId");

const ApiKey = model("api_key", {
  id: key("i64"),
  tenantId: scoped(TenantId, "i64"),
  label: "text",
  secret: redacted("text"),
});

await pool.execute(fromModel(ApiKey).table);

const tenantA = TenantId(1n);
const tenantB = TenantId(2n);

await ApiKey.insertFor(tenantA, { label: "prod", secret: "sk_live_secret_a" }).execute(pool);
await ApiKey.insertFor(tenantB, { label: "prod", secret: "sk_live_secret_b" }).execute(pool);

// Unscoped reads are refused by TypeScript and at run time.
// @ts-expect-error: ApiKey is scoped by TenantId
assert.throws(() => ApiKey.find());

const rowsA = await ApiKey.findFor(tenantA).all(pool);
assert.equal(rowsA.length, 1);
assert.equal(String(rowsA[0]!.secret), "<redacted>");
assert.throws(() => JSON.stringify({ label: rowsA[0]!.label, secret: rowsA[0]!.secret }), ConstructionError);
assert.equal(rowsA[0]!.secret.expose(), "sk_live_secret_a");
```

## Performance against Drizzle

The repository benchmarks `@necessary/pgorm` against Drizzle ORM (`0.45.4`),
`pg` (`8.23.1`) and `postgres.js` (`4.2.0`) on the same PostgreSQL 19 server
and Node.js 26 process. The full methodology, hardware details and per-column
attribution are in
[`docs/performance/drizzle-results.md`](../../docs/performance/drizzle-results.md)
(recorded 2026-12-24 on an idle Apple M5 Pro host, 627,000 checked ops, median
p50 across 3 rounds of 1,000 ops):

| Workload | `pgorm/raw` | `pgorm/orm` | Drizzle (`pg`, prepared) | Drizzle (`postgres`, prepared) | Drizzle (`pg` / `postgres`, unprepared) |
| --- | ---: | ---: | ---: | ---: | ---: |
| `scalar` (1 row) | 88.9 µs | — | — | — | 89.7 / 85.8 µs |
| `params16` (16 bound params) | **87.5 µs** | — | — | — | 126.5 / 107.7 µs |
| `model_lookup` (PK lookup) | 98.1 µs | 98.3 µs | 88.9 µs | **82.2 µs** | 124.2 / 187.0 µs |
| `transaction` (`BEGIN`, scalar, `COMMIT`) | **168.2 µs** | — | — | — | 234.4 / 228.5 µs |
| `rows_all` (128 narrow rows) | **120.0 µs** | 127.7 µs | 140.4 µs | 129.7 µs | 170.4 / 162.0 µs |
| `rows_stream` (128 streamed rows) | **216.9 µs** | 220.7 µs | n/a | n/a | n/a (`pg` 315.3 / `postgres` 248.0 µs) |
| `wide_all` (128 rows, 7 mixed types) | 254.6 µs | 262.7 µs | 269.7 µs | **244.7 µs** | 310.1 / 288.3 µs |
| `concurrent_pool` (4 workers, pool 4) | 153.7 µs (25.3k/s) | — | — | — | 146.1 / 146.0 µs (26.3k/s) |

What those numbers mean in practice:

- **Automatic preparing pays off immediately:** unprepared Drizzle queries pay
  25–90% more on `model_lookup` (124.2–187.0 µs vs pgorm's 98.3 µs) and 19–31%
  more on `params16` (107.7–126.5 µs vs 87.5 µs). With pgorm you never have to
  hoist queries into `.prepare("name")` to get prepared-statement performance.
- **Transactions and streaming lead both Drizzle and the raw drivers:**
  deferred `START TRANSACTION` makes a transaction 26–28% faster than Drizzle
  (and 21–22% faster than raw `pg` and `postgres.js`). Batched native streaming
  beats both `pg-query-stream` (315.3 µs) and `postgres.js` `.cursor(100)`
  (248.0 µs), while Drizzle has no PostgreSQL row stream.
- **Multi-row reads decode richer types at parity:** `pgorm/orm` beats both
  prepared Drizzle sides on 128 narrow rows (`127.7 µs` vs `129.7–140.4 µs`)
  and beats prepared Drizzle over `pg` on 128 wide mixed-type rows (`262.7 µs`
  vs `269.7 µs`), even while constructing `Decimal`, `Temporal.Instant`,
  `Uuid` and `bigint` values rather than returning raw strings and `Date`s.
- **Where Drizzle prepared wins:** on single-statement round trips (`scalar`,
  `model_lookup`), prepared Drizzle over `pg` or `postgres.js` saves ~10–16 µs
  because pure-JavaScript drivers poll sockets directly on the V8 event loop
  thread, whereas pgorm crosses the Node-API boundary to a Tokio worker and
  back.

## When Drizzle is the better fit

Choose Drizzle over `@necessary/pgorm` when your project depends on:

- **Multiple SQL databases or serverless HTTP drivers:** Drizzle supports
  MySQL, SQLite/LibSQL, D1, Neon HTTP, PlanetScale and Cloudflare Workers.
  `@necessary/pgorm` is PostgreSQL 19 over TCP/Unix sockets (plus optional
  embedded Turso).
- **Pure JavaScript / older Node.js runtimes:** Drizzle has no native addon
  binary and does not require Node.js 26+ / Deno 2.9.5+ with global `Temporal`.
- **Automated schema diffing and Drizzle Studio:** if your workflow centres on
  `drizzle-kit push`, auto-generated schema-diff migrations, or Drizzle Studio,
  pgorm's explicit DDL and forward-only migrations are intentionally more
  manual.
- **Broad third-party ecosystem integrations:** frameworks and auth adapters
  (Better Auth, Auth.js, tRPC templates) often ship pre-built Drizzle adapters.

Choose `@necessary/pgorm` when you are building on PostgreSQL 19 in Node.js 26+
or Deno and want automatic statement caching, typed `Temporal`/`Decimal`/`Uuid`/
`Range` values, faster transactions and streaming, static + runtime read-only
and multi-tenant scope enforcement, `Redacted<T>` secrets, native `COPY` and
`LISTEN`/`NOTIFY`, or a built-in personal-data inventory for GDPR, UK GDPR, CCPA
and APP.
