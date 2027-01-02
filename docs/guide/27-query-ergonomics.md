# Query ergonomics

Real PostgreSQL workloads often reach beyond basic single-table CRUD into
multi-tenant analytical pipelines, `DELETE ... RETURNING` model reads, ad-hoc
scoped entity joins, and PostgreSQL full-text search with `pg_trgm` fuzzy
matching. This chapter covers all four additions without dropping to untyped
raw SQL.

## Pipeline extensions

[`pgorm::pipeline::Pipeline`](crate::pipeline::Pipeline) supports scoped direct
joins (`join_for`), parameterized array membership (`eq_any` / `ne_all`),
filtered aggregates (`filter_agg` / `.filter`), `DISTINCT ON`, correlated and
uncorrelated subquery predicates (`exists` / `not_exists` / `in_subquery`),
recursive queries (`loop_step` -> `WITH RECURSIVE`), and compile-time checked
row locking (`lock_shared` / `lock_exclusive` / `lock_with`).

### Direct scoped joins (`join_for`), `eq_any`, `FILTER (WHERE ...)` and `distinct_on`

[`Pipeline::join_for`](crate::pipeline::Pipeline::join_for) joins a scoped
entity directly without wrapping the right-hand side in a CTE, ANDing the
entity's active scope and personal-data gate predicates into `ON`.
[`ExprOps::eq_any`](crate::pipeline::ExprOps::eq_any) emits `= ANY($1)` over a
single bound array parameter so variable-length batches reuse one prepared
statement shape, [`filter_agg`](crate::pipeline::filter_agg) emits
`<agg> FILTER (WHERE ...)`, and
[`Pipeline::distinct_on`](crate::pipeline::Pipeline::distinct_on) emits
PostgreSQL `SELECT DISTINCT ON (...)`:

```rust
# use pgorm_guide_support::notes::{self, CompanyId, Member, UserId, company, note};
# use pgorm_guide_support::{bakery, cake};
# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let scratch = pgorm_guide_support::Scratch::notes("qe_pipeline_core").await;
# let db = scratch.pool.get().await?;
use pgorm::pipeline::{self as pl, ExprOps, JoinSide, Pipeline};

let cx = Member {
    company: CompanyId(1),
    user: UserId(10),
};

// Direct scoped join without wrapping note in a CTE.
let rows: Vec<(String, String)> = Pipeline::from_for(&cx, company::Entity)
    .join_for(
        &cx,
        JoinSide::Inner,
        note::Entity,
        company::Column::Id.eq(note::Column::CompanyId),
    )
    .filter_with(|b| note::Column::Id.eq_any(b.bind(vec![1_i64, 2, 3])))
    .select((company::Column::Name, note::Column::Body))
    .into_tuple()?
    .all(&db)
    .await?;
assert_eq!(rows.len(), 1);
assert_eq!(rows[0].0, "Acme");
# drop(db);
# scratch.finish().await;

# let b_scratch = pgorm_guide_support::Scratch::bakery("qe_pipeline_agg").await;
# let b_db = b_scratch.pool.get().await?;
// Filtered aggregates (FILTER (WHERE ...)) and DISTINCT ON.
let gf_count = pl::alias("gf_count");
let stats: Vec<(i32, i64)> = Pipeline::from(cake::Entity)
    .group([cake::Column::BakeryId])
    .aggregate([pl::filter_agg(
        pl::count_rows(),
        cake::Column::GlutenFree.eq(true),
    )
    .as_(gf_count)])
    .sort([cake::Column::BakeryId.asc()])
    .select((cake::Column::BakeryId, gf_count))
    .into_tuple()?
    .all(&b_db)
    .await?;
assert_eq!(stats, vec![(1, 2), (2, 1)]);

let top_per_bakery: Vec<(i32, String)> = Pipeline::from(cake::Entity)
    .sort([cake::Column::Price.desc()])
    .distinct_on([cake::Column::BakeryId])
    .select((cake::Column::BakeryId, cake::Column::Name))
    .sort([cake::Column::BakeryId.asc()])
    .into_tuple()?
    .all(&b_db)
    .await?;
assert_eq!(top_per_bakery, vec![(1, "Chocolate Torte".into()), (2, "Carrot Cake".into())]);
# drop(b_db);
# b_scratch.finish().await;
# Ok(())
# }
```

### Subquery predicates, recursive `loop_step` and row locks

[`exists`](crate::pipeline::exists), [`not_exists`](crate::pipeline::not_exists),
[`ExprOps::in_subquery`](crate::pipeline::ExprOps::in_subquery), and
[`Pipeline::loop_step`](crate::pipeline::Pipeline::loop_step) compose nested
and recursive queries with automatic `$N` parameter renumbering and scope
propagation. Calling [`lock_exclusive`](crate::pipeline::Pipeline::lock_exclusive),
[`lock_shared`](crate::pipeline::Pipeline::lock_shared), or
[`lock_with`](crate::pipeline::Pipeline::lock_with) transitions
`Pipeline<Unlocked>` to `Pipeline<Locked>`, which requires `&impl ConnectionMut`
at compile time:

```rust
# use pgorm_guide_support::{bakery, cake};
# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let scratch = pgorm_guide_support::Scratch::bakery("qe_pipeline_subq_lock").await;
# let db = scratch.pool.get().await?;
use pgorm::entity::prelude::*;
use pgorm::pipeline::{self as pl, ExprOps, IntoSource, JoinSide, LockStrength, LockWait, Pipeline};

// Correlated EXISTS and IN (subquery).
let has_gf = Pipeline::from(cake::Entity)
    .filter(cake::Column::BakeryId.eq(bakery::Column::Id))
    .filter(cake::Column::GlutenFree.eq(true));
let gf_bakeries: Vec<(String,)> = Pipeline::from(bakery::Entity)
    .filter(pl::exists(has_gf))
    .sort([bakery::Column::Id.asc()])
    .select([bakery::Column::Name])
    .into_tuple()?
    .all(&db)
    .await?;
assert_eq!(
    gf_bakeries,
    vec![("Sunrise".to_owned(),), ("Moonlight".to_owned(),)]
);

// Recursive WITH RECURSIVE via loop_step.
mod tree_node {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, Entity)]
    #[pgorm(table_name = "tree_node")]
    pub struct Model {
        #[pgorm(primary_key, auto_increment = false)]
        pub id: i32,
        pub parent_id: Option<i32>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

db.batch_execute(
    "CREATE TABLE tree_node (id integer PRIMARY KEY, parent_id integer);
     INSERT INTO tree_node VALUES (1, NULL), (2, 1), (3, 2);",
)
.await?;
let walked: Vec<(i32,)> = Pipeline::from(tree_node::Entity)
    .filter(tree_node::Column::ParentId.eq(pl::null()))
    .select((tree_node::Column::Id, tree_node::Column::ParentId))
    .loop_step(|step| {
        let next = pl::alias("next_node");
        step.join(
            JoinSide::Inner,
            tree_node::Entity.named(next),
            pl::this(tree_node::Column::Id).eq(pl::col(next, tree_node::Column::ParentId)),
        )
        .select((
            pl::col(next, tree_node::Column::Id),
            pl::col(next, tree_node::Column::ParentId),
        ))
    })
    .select([pl::this(tree_node::Column::Id)])
    .sort([pl::this(tree_node::Column::Id).asc()])
    .into_tuple()?
    .all(&db)
    .await?;
assert_eq!(walked, vec![(1,), (2,), (3,)]);

// Row-level locks require a writable handle (`ConnectionMut`).
let mut db = db;
let locked: Vec<bakery::Model> = db
    .transaction(async |tx| {
        Pipeline::from(bakery::Entity)
            .filter_with(|b| bakery::Column::Id.eq(b.bind(1_i32)))
            .lock_with(LockStrength::Update, LockWait::SkipLocked)
            .into_model::<bakery::Model>()?
            .all(tx)
            .await
    })
    .await?;
assert_eq!(locked.len(), 1);
# drop(db);
# scratch.finish().await;
# Ok(())
# }
```

## `DELETE ... RETURNING` model terminals

[`DeleteOne::exec_returning_model`](crate::DeleteOne::exec_returning_model),
[`DeleteOne::exec_returning_opt`](crate::DeleteOne::exec_returning_opt), and
[`DeleteMany::exec_returning_models`](crate::DeleteMany::exec_returning_models)
return the deleted entity rows directly via `DELETE ... RETURNING`, requiring
`C: ConnectionMut`, enforcing `PurposeAllowed<Act>`, and scrubbing masked
columns:

```rust
# use pgorm_guide_support::{bakery, cake};
# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let scratch = pgorm_guide_support::Scratch::bakery("qe_delete_returning").await;
# let db = scratch.pool.get().await?;
use pgorm::entity::prelude::*;

// Delete a single model and get it back in one round trip.
let torte = cake::Entity::find_by_id(5).one(&db).await?;
let one = Delete::one(torte.clone())?
    .exec_returning_model(&db)
    .await?;
assert_eq!(one.name, "Chocolate Torte");
assert!(Delete::one(torte)?.exec_returning_opt(&db).await?.is_none());

// Delete many rows matching a filter and decode every deleted model.
let many = Delete::many(cake::Entity)
    .filter(cake::Column::Name.eq("Vanilla Sponge"))
    .exec_returning_models(&db)
    .await?;
assert_eq!(many.len(), 1);
# drop(db);
# scratch.finish().await;
# Ok(())
# }
```

## Ad-hoc scoped entity joins on `Select`

When joining two entities without a pre-declared `#[derive(Relation)]` edge,
[`Select::inner_join_entity_for`](crate::Select::inner_join_entity_for) (and
`left_join_entity_for` / `right_join_entity_for` plus `*_as_for` aliased forms)
keeps compile-time `ScopeContext` and personal-data checks enforced on both
sides of the join:

```rust
# use pgorm_guide_support::notes::{CompanyId, Member, UserId, company, note};
# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let scratch = pgorm_guide_support::Scratch::notes("qe_adhoc_join").await;
# let db = scratch.pool.get().await?;
use pgorm::entity::prelude::*;

let cx = Member {
    company: CompanyId(1),
    user: UserId(10),
};

let rows: Vec<(String, String)> = company::Entity::find_for(&cx)
    .inner_join_entity_for(
        &cx,
        note::Entity,
        Expr::col((company::Entity, company::Column::Id))
            .equals((note::Entity, note::Column::CompanyId)),
    )
    .select_only()
    .column(company::Column::Name)
    .column(note::Column::Body)
    .into_tuple()
    .all(&db)
    .await?;
assert_eq!(rows.len(), 1);
assert_eq!(rows[0].0, "Acme");
# drop(db);
# scratch.finish().await;
# Ok(())
# }
```

## Full-text search and `pg_trgm` helpers

`pgorm-query` exposes typed PostgreSQL full-text search builders
([`Func::ts_headline`](pgorm_query::Func::ts_headline),
[`Func::setweight`](pgorm_query::Func::setweight) with closed
[`TsWeight`](pgorm_query::TsWeight), and named-config `to_tsvector_config` /
`websearch_to_tsquery_config`) plus `pg_trgm` functions
([`Func::similarity`](pgorm_query::Func::similarity),
[`Func::word_similarity`](pgorm_query::Func::word_similarity),
[`Func::strict_word_similarity`](pgorm_query::Func::strict_word_similarity),
[`Func::show_trgm`](pgorm_query::Func::show_trgm)) and `ExprTrait` operator
methods (`%`, `<%`, `<<%`, `<->`, `<<->`, `<<<->`):

```rust
# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let scratch = pgorm_guide_support::Scratch::empty("qe_fts_trgm").await;
# let db = scratch.pool.get().await?;
use pgorm::entity::prelude::*;
use pgorm::SelectorRaw;
use pgorm_query::{Func, Query, TsWeight};

db.batch_execute("CREATE EXTENSION IF NOT EXISTS pg_trgm").await?;

let doc = Expr::val("PostgreSQL full text search with Rust and pgorm");
let query = Func::websearch_to_tsquery_config(Expr::val("english"), Expr::val("rust postgresql"));
let headline = Func::ts_headline(
    Some(Expr::val("english").into()),
    doc.clone(),
    query.clone(),
    Some(Expr::val("StartSel=[, StopSel=]").into()),
);
let weighted = Func::setweight(
    Func::to_tsvector_config(Expr::val("english"), doc),
    TsWeight::A,
);
let rank = Func::ts_rank(weighted, query);
let sim = Func::similarity(Expr::val("postgresql"), Expr::val("postgre"));

let (sql, values) = Query::select()
    .expr(headline)
    .expr(rank)
    .expr(sim)
    .build();

let (excerpt, score, trigram): (String, f32, f32) =
    SelectorRaw::<pgorm::SelectGetableTuple<(String, f32, f32)>>::into_tuple(&sql, values)
        .one(&db)
        .await?;
assert!(excerpt.contains("[PostgreSQL]"));
assert!(score > 0.0);
assert!(trigram > 0.5);
# drop(db);
# scratch.finish().await;
# Ok(())
# }
```

## Native Turso boundary

Native Turso connections do not implement PostgreSQL `DISTINCT ON`, row-level
locks (`FOR UPDATE` / `FOR SHARE`), or PostgreSQL FTS / `pg_trgm`. Executing a
pipeline with `distinct_on` or a row lock on a native Turso connection refuses
explicitly before sending SQL. See [`docs/turso.md`](../../turso.md) and
[`docs/turso-compatibility.md`](../../turso-compatibility.md).
