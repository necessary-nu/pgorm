# Mitigating N+1 queries

pgorm has no lazy-loading relation proxies, so accessing a field on a model
never triggers a hidden SQL query. An application can still build an N+1 loop
explicitly — most often when loading top-N children per parent, combining a
root `LIMIT` with nested or multi-branch relations, looking up primary keys or
[`Linked`](crate::Linked) chains inside a loop, fanning out across service or
resolver boundaries, or awaiting independent reads one round trip at a time.

pgorm provides six composable tools for eliminating and catching N+1 patterns
while keeping every read on `&impl Connection` ([`ReadOnlyConnection`](crate::ReadOnlyConnection)
compatible), enforcing scopes, and honoring personal-data visibility rules.

## Choosing the right pattern

| Situation | Use | Queries / round trips |
| --- | --- | --- |
| Catch regressions in tests, staging, or request handlers | [`QueryBudget`](crate::metric::QueryBudget) / [`NPlusOneDetector`](crate::metric::NPlusOneDetector) | Observation / enforcement |
| Batch lookup by primary keys (optional input alignment) | [`Entity::find_by_ids`](crate::Entity::find_by_ids) | 1 query (`= ANY($1)` on PostgreSQL) |
| Batch load across a multi-hop [`Linked`](crate::Linked) chain | [`LoadRelated::load_linked`](crate::LoadRelated::load_linked) / `*_paired` | 1 query |
| Top-N children per parent (with per-parent `LIMIT` / `OFFSET`) | [`Select::limit_per_parent`](crate::Select::limit_per_parent) / [`offset_per_parent`](crate::Select::offset_per_parent) | 1 correlated `JOIN LATERAL` query |
| Nested or multi-branch tree with root `LIMIT` / `OFFSET` | [`SelectTree`](crate::SelectTree) (`Batched` default, or `LateralJson` single-query) | `<= 1 + E` queries (pipelined per depth) or 1 query |
| Fan-out across decoupled resolvers or async tasks in one request | [`BatchLoader`](crate::BatchLoader) | 1 query per `max_batch_size` chunk |
| Independent reads that would pay sequential network round trips | [`Connection::pipeline_reads`](crate::Connection::pipeline_reads) / [`ReadBatch`](crate::ReadBatch) | 1 round trip on PostgreSQL |

## Query budgets and N+1 detection

[`QueryBudget`](crate::metric::QueryBudget) tracks total query count and repeated query
shapes (grouped by [`QueryFingerprint`](crate::metric::QueryFingerprint) when
`metrics-fingerprint` is enabled, or exact SQL text otherwise) strictly within
one request, closure, or test. Wrap any connection or pool in
[`BudgetedConnection`](crate::metric::BudgetedConnection) or
[`BudgetedPool`](crate::metric::BudgetedPool) without keeping process-global state:

```rust
# use pgorm_guide_support::{bakery, cake};
# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let scratch = pgorm_guide_support::Scratch::bakery("n1_budget").await;
# let conn = scratch.pool.get().await?;
use pgorm::entity::prelude::*;
use pgorm::metric::{BudgetPolicy, BudgetedConnection, QueryBudget};
use pgorm::Error;

let budget = QueryBudget::new(Some(10), Some(2), BudgetPolicy::Error);
let db = BudgetedConnection::new(&conn, budget.clone());

// Two executions of the same query shape succeed; the third is refused
// before it reaches PostgreSQL.
let _ = cake::Entity::find_by_id(1).one(&db).await?;
let _ = cake::Entity::find_by_id(2).one(&db).await?;
let err = cake::Entity::find_by_id(3).one(&db).await.unwrap_err();
assert!(matches!(err, Error::QueryBudgetExceeded(_)));

// Verified bounded loops can raise the repeat limit for a narrow scope.
{
    let _guard = budget.allow_repeated(Some(4));
    let third = cake::Entity::find_by_id(3).one(&db).await?;
    assert_eq!(third.name, "Carrot Cake");
}

let report = budget.report();
assert_eq!(report.total_queries(), 3);
assert!(report.assert_within(Some(5), Some(3)).is_ok());
# drop(conn);
# scratch.finish().await;
# Ok(())
# }
```

## Batch primitives: `find_by_ids`, `load_linked` and paired loaders

[`Entity::find_by_ids`](crate::Entity::find_by_ids) compiles a unary primary-key
batch to `WHERE pk = ANY($1)` (reusing one prepared statement shape regardless
of batch size), short-circuits empty inputs with zero queries, and offers
positionally aligned [`all_aligned`](crate::SelectByIds::all_aligned) results.
[`LoadRelated::load_linked`](crate::LoadRelated::load_linked) batches multi-hop
[`Linked`](crate::Linked) chains in one query, and `*_paired` terminals return
`(parent, loaded)` pairs directly without zipping parallel vectors manually:

```rust
# use pgorm_guide_support::{bakery, cake, customer, order, order_line};
# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let scratch = pgorm_guide_support::Scratch::bakery("n1_batch_primitives").await;
# let db = scratch.pool.get().await?;
use pgorm::entity::prelude::*;

// Positionally aligned batch lookup: duplicates repeat, missing keys are None.
let aligned = cake::Entity::find_by_ids([2, 999, 1, 2])
    .all_aligned(&db)
    .await?;
let names: Vec<Option<&str>> = aligned
    .iter()
    .map(|row| row.as_ref().map(|c| c.name.as_str()))
    .collect();
assert_eq!(names, [Some("Lemon Drizzle"), None, Some("Chocolate Fudge"), Some("Lemon Drizzle")]);

// Paired loading removes manual zipping while preserving order.
let bakeries = bakery::Entity::find()
    .order_by_asc(bakery::Column::Id)
    .all(&db)
    .await?;
let paired = bakeries
    .load_many_paired(cake::Entity::find().order_by_asc(cake::Column::Id), &db)
    .await?;
assert_eq!(paired[0].0.name, "Sunrise");
assert_eq!(paired[0].1.len(), 3);
assert_eq!(paired[1].0.name, "Moonlight");
assert_eq!(paired[1].1.len(), 2);

// Batched Linked chain: Customer -> Order -> OrderLine in one query.
struct CustomerLines;
impl Linked for CustomerLines {
    type FromEntity = customer::Entity;
    type ToEntity = order_line::Entity;
    fn link(&self) -> Vec<RelationDef> {
        vec![
            customer::Relation::Order.def(),
            order::Relation::OrderLine.def(),
        ]
    }
}

let customers = customer::Entity::find()
    .order_by_asc(customer::Column::Id)
    .all(&db)
    .await?;
let lines_per_customer = customers.load_linked(CustomerLines, &db).await?;
assert_eq!(lines_per_customer[0].len(), 2);
assert_eq!(lines_per_customer[1].len(), 1);
# drop(db);
# scratch.finish().await;
# Ok(())
# }
```

## Per-parent `LIMIT` and `OFFSET`

Calling [`limit_per_parent`](crate::Select::limit_per_parent) or
[`offset_per_parent`](crate::Select::offset_per_parent) on a to-many loader
compiles on PostgreSQL into a correlated `INNER JOIN LATERAL` against the
deduplicated parent keys, keeping `ORDER BY`, `LIMIT`, and `OFFSET` inside the
lateral subquery. Combining per-parent slicing with whole-batch `.limit()` or
`.offset()` is refused before any SQL runs, and `limit_per_parent(0)`
short-circuits with zero queries:

```rust
# use pgorm_guide_support::{bakery, cake};
# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let scratch = pgorm_guide_support::Scratch::bakery("n1_per_parent").await;
# let db = scratch.pool.get().await?;
use pgorm::entity::prelude::*;

let bakeries = bakery::Entity::find()
    .order_by_asc(bakery::Column::Id)
    .all(&db)
    .await?;

let top_two = bakeries
    .load_many(
        cake::Entity::find()
            .order_by_asc(cake::Column::Price)
            .limit_per_parent(2),
        &db,
    )
    .await?;

let sunrise_top: Vec<&str> = top_two[0].iter().map(|c| c.name.as_str()).collect();
let moonlight_top: Vec<&str> = top_two[1].iter().map(|c| c.name.as_str()).collect();
assert_eq!(sunrise_top, ["Lemon Drizzle", "Chocolate Fudge"]);
assert_eq!(moonlight_top, ["Vanilla Sponge", "Carrot Cake"]);
# drop(db);
# scratch.finish().await;
# Ok(())
# }
```

## Declarative eager-load trees (`SelectTree`)

[`SelectTree`](crate::SelectTree) lifts `SelectGraph`'s restriction against
combining a root `LIMIT` / `OFFSET` with grouped child loading, supports
multiple sibling `has_many` branches without Cartesian multiplication, and
nests to arbitrary depth. The default [`TreeStrategy::Batched`](crate::TreeStrategy::Batched)
executes breadth-first (`<= 1 + E` queries, pipelining sibling edges at each
depth over one connection). Opting into [`TreeStrategy::LateralJson`](crate::TreeStrategy::LateralJson)
compiles the entire tree into one PostgreSQL `SELECT` using `LEFT JOIN LATERAL`
and `jsonb_agg`, refusing non-lossless binary or masked personal-data columns
before execution:

```rust
# use pgorm_guide_support::{baker, bakery, cake};
# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let scratch = pgorm_guide_support::Scratch::bakery("n1_tree").await;
# let conn = scratch.pool.get().await?;
use pgorm::entity::prelude::*;
use pgorm::metric::{BudgetPolicy, BudgetedConnection, QueryBudget};
use pgorm::{Include, SelectTree, TreeStrategy};

let budget = QueryBudget::record(Some(10), Some(5));
let db = BudgetedConnection::new(&conn, budget.clone());

let tree = SelectTree::new(
    bakery::Entity::find()
        .order_by_asc(bakery::Column::Id)
        .limit(2),
)
.include(
    Include::has_many::<cake::Entity>("cakes")
        .order_by_asc(cake::Column::Price)
        .limit_per_parent(2),
)
.include(
    Include::has_many::<baker::Entity>("bakers")
        .order_by_asc(baker::Column::Name),
);

let batched = tree.all(&db).await?;
assert_eq!(batched.len(), 2);
assert_eq!(batched[0].many::<cake::Entity>("cakes")?.len(), 2);
assert_eq!(batched[0].many::<baker::Entity>("bakers")?.len(), 2);

// Single-query PostgreSQL LateralJson strategy produces identical trees.
let lat_budget = QueryBudget::new(Some(2), Some(2), BudgetPolicy::Error);
let lat_db = BudgetedConnection::new(&conn, lat_budget.clone());
let single = SelectTree::new(
    bakery::Entity::find()
        .order_by_asc(bakery::Column::Id)
        .limit(2),
)
.strategy(TreeStrategy::LateralJson)
.include(
    Include::has_many::<baker::Entity>("bakers")
        .order_by_asc(baker::Column::Name)
        .limit_per_parent(2),
)
.all(&lat_db)
.await?;
assert_eq!(lat_budget.report().total_queries(), 1);
assert_eq!(single[0].many::<baker::Entity>("bakers")?.len(), 2);
# drop(conn);
# scratch.finish().await;
# Ok(())
# }
```

## Request-scoped batch coalescing (`BatchLoader`)

When independent async tasks or GraphQL/RPC resolvers each ask for one key at
a time within the same request, a request-scoped [`BatchLoader`](crate::BatchLoader)
coalesces concurrent `load` calls into chunked batched queries, memoizes results
for the lifetime of that loader instance (never globally), and isolates waiter
cancellation and errors:

```rust
# use pgorm_guide_support::cake;
# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let scratch = pgorm_guide_support::Scratch::bakery("n1_dataloader").await;
use pgorm::metric::{BudgetedPool, QueryBudget};
use pgorm::{BatchConfig, BatchLoader};

let budget = QueryBudget::record(Some(10), Some(5));
let budgeted_pool = BudgetedPool::new(scratch.pool.clone(), budget.clone());
let loader = BatchLoader::<i32, Option<cake::Model>>::by_id::<cake::Entity, _>(
    budgeted_pool,
    BatchConfig::default(),
);

let (c1, c2, c1_again) = tokio::try_join!(
    loader.load(1),
    loader.load(2),
    loader.load(1),
)?;
assert_eq!(c1.unwrap().name, "Chocolate Fudge");
assert_eq!(c2.unwrap().name, "Lemon Drizzle");
assert_eq!(c1_again.unwrap().name, "Chocolate Fudge");
assert_eq!(budget.report().total_queries(), 1);
# scratch.finish().await;
# Ok(())
# }
```

## Wire pipelining (`pipeline_reads` / `ReadBatch`)

When a handler needs several independent read queries (for example, a page of
rows, a summary count, and a lookup table), [`Connection::pipeline_reads`](crate::Connection::pipeline_reads)
dispatches all of them concurrently over the single connection so PostgreSQL
pipelines their frames in one network round trip without checking out extra
pool connections. Every statement still counts individually against
`QueryBudget` and `MetricsCollector`:

```rust
# use pgorm_guide_support::{baker, bakery, cake};
# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let scratch = pgorm_guide_support::Scratch::bakery("n1_pipeline").await;
# let db = scratch.pool.get().await?;
use pgorm::entity::prelude::*;

let (mut results, (bakeries_h, cake_count_h, bakers_h)) = db
    .pipeline_reads(|batch| {
        let bakeries = batch.select_all(bakery::Entity::find().order_by_asc(bakery::Column::Id));
        let cake_count = batch.select_count(cake::Entity::find());
        let bakers = batch.select_all(baker::Entity::find().order_by_asc(baker::Column::Name));
        (bakeries, cake_count, bakers)
    })
    .await?;

assert_eq!(results.take(bakeries_h)?.len(), 2);
assert_eq!(results.take(cake_count_h)?, 5);
assert_eq!(results.take(bakers_h)?.len(), 3);
# drop(db);
# scratch.finish().await;
# Ok(())
# }
```

## Native Turso support

When running with the experimental `turso` feature, see the
[native Turso compatibility matrix](../turso-compatibility.md):
`find_by_ids` uses parameterized `IN (...)`, `ReadBatch` executes sequentially
on the single native connection with identical semantics, and PostgreSQL-specific
`limit_per_parent` / `offset_per_parent` (`JOIN LATERAL`) and
`TreeStrategy::LateralJson` refuse explicitly before execution rather than
silently degrading.
