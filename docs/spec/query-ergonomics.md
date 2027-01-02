# Query ergonomics: pipeline extensions, `DELETE ... RETURNING`, ad-hoc scoped joins, and FTS / `pg_trgm`

Production PostgreSQL workloads frequently drop out of typed query builders
into raw `sql!()` for four recurring reasons:

1. `pgorm::pipeline` (PRQL-backed) lacks scoped RHS joins (`join_for`),
   array-parameter membership (`= ANY($1)`), filtered aggregates
   (`FILTER (WHERE ...)`), `DISTINCT ON`, subquery predicates
   (`EXISTS` / `NOT EXISTS` / `IN (subquery)`), recursive queries
   (`loop` / `WITH RECURSIVE`), and row-level locking (`FOR UPDATE` /
   `FOR SHARE`).
2. `DeleteOne` and `DeleteMany` lack `RETURNING` model terminals matching
   `UpdateOne::exec_returning_model` and `UpdateMany::exec_returning_models`.
3. `Select<E>` has no ad-hoc scoped join for two entities without a
   pre-declared `#[derive(Relation)]` edge, unlike `UpdateMany::from_as_for`
   and `DeleteMany::using_as_for`.
4. `pgorm-query` lacks PostgreSQL full-text search excerpt/weight helpers
   (`ts_headline`, `setweight`, named text-search configs) and `pg_trgm`
   function helpers (`similarity`, `word_similarity`,
   `strict_word_similarity`, `show_trgm`) plus ergonomic `ExprTrait` methods
   for existing trigram operators (`%`, `<%`, `<<%`, `<->`, `<<->`, `<<<->`).

This chapter specifies all four additions across Rust, Python, and JavaScript
while preserving `read-only.traits`, `scope.compile`, `personal-data`
purpose/redaction gates, and explicit `turso.capabilities` boundaries.

## `pgorm::pipeline` extensions

### Scoped joins (`join_for`)

> [spec:pgorm:req:pipeline-ext.join-for]
> `Pipeline` MUST provide `join_for(&cx, side, entity, on)` and
> `join_for_with(&cx, side, entity, |binder| ...)` — plus aliased forms
> `join_as_for` and `join_as_for_with` — where `Cx: ScopeContext` and
> `E: ScopedIn<Cx>`. Calling `join_for*` MUST join `entity` directly without
> requiring callers to wrap the right-hand side in a sub-pipeline CTE, MUST
> AND `entity`'s active scope predicates from `cx` into the join `ON`
> condition, MUST record `PurposeCheck` and personal-data gate predicates for
> `entity` identically to `Pipeline::from_for`, and MUST propagate
> `ScopeError::Unpiped` when `cx` holds a value of a hand-written `ScopeOn`
> scope on `entity`.

### Array membership (`= ANY($1)`)

> [spec:pgorm:req:pipeline-ext.eq-any]
> `pipeline::ExprOps` MUST provide `eq_any(array_expr)` (and `ne_all(array_expr)`)
> emitting PostgreSQL `expr = ANY($N)` (and `expr <> ALL($N)`) over a single
> bound array parameter (`Binder::bind(Vec<T>)` or array expression) so
> variable-length batches reuse one prepared statement shape instead of
> expanding `IN ($1, ..., $N)`. Empty arrays MUST execute cleanly as a
> parameterized empty array (matching zero rows for `eq_any`, all non-null
> rows for `ne_all`), and enum/domain columns MUST apply the same comparison
> cast semantics as `ExprOps::in_array` (`entity.traits.column.enum-cast`).

### Filtered aggregates (`FILTER (WHERE ...)`)

> [spec:pgorm:req:pipeline-ext.agg-filter]
> `pipeline::funcs` MUST support conditional aggregation (`filter_agg(agg, predicate)`
> or `.filter(predicate)` on pipeline aggregate expressions) emitting
> PostgreSQL `<agg> FILTER (WHERE <predicate>)` inside `group().aggregate()`
> and `window()` stages. Column references and `$N` parameters inside both
> the aggregate argument and the filter predicate MUST resolve through
> `prqlc` and `Binder` with no raw SQL interpolation hole.

### `DISTINCT ON`

> [spec:pgorm:req:pipeline-ext.distinct-on]
> `Pipeline` MUST provide `distinct_on(keys)` emitting PostgreSQL
> `SELECT DISTINCT ON (<keys...>)` over the specified expressions/columns.
> Composing `sort(...)`, `take(...)`, `filter(...)`, or `select(...)` before
> or after `distinct_on(keys)` MUST preserve the declared ordering and
> per-key selection semantics (hoisting into a CTE binding where required so
> PostgreSQL's `ORDER BY` prefix rule is satisfied and outer `sort`/`take`
> apply to the deduplicated rows). Executing a pipeline containing
> `distinct_on` on a native Turso connection MUST refuse explicitly before
> execution with `Error::TursoUnsupported`.

### Subquery predicates (`EXISTS`, `NOT EXISTS`, `IN (subquery)`)

> [spec:pgorm:sem:pipeline-ext.subquery-preds]
> `pipeline` MUST provide `exists(subpipeline)`, `not_exists(subpipeline)`,
> `ExprOps::in_subquery(subpipeline)`, and
> `ExprOps::not_in_subquery(subpipeline)` for both uncorrelated and
> correlated sub-pipelines (where a correlated sub-pipeline references outer
> pipeline columns by explicit entity/alias qualifier). Lowering MUST:
>
> - renumber `$N` bound parameters across outer and inner pipelines without
>   collision and preserve exact bind order;
> - hoist any CTE bindings belonging to the sub-pipeline cleanly so
>   PostgreSQL accepts the compiled SQL;
> - propagate `ScopeError` refusals, `PurposeCheck` requirements, and
>   personal-data gates from every nested sub-pipeline to the enclosing
>   pipeline so a scoped or gated sub-pipeline can never bypass checks.

### Recursive pipelines (`loop` / `WITH RECURSIVE`)

> [spec:pgorm:sem:pipeline-ext.recursive-loop]
> `Pipeline` MUST provide `loop_step` / `loop_step_with` lowering to PRQL's
> native `loop` transform (`WITH RECURSIVE`) through `src/pipeline/adapter.rs`.
> Bound `$N` parameters in both the anchor pipeline and the recursive step
> MUST be numbered without collision and bound in PostgreSQL execution order.
> `Scope` refusals and `PurposeCheck` requirements on any entity referenced
> in either the anchor or the recursive step MUST propagate to the outer
> pipeline. Invalid or empty recursive steps MUST fail at compile time or
> with a structured `PipelineError` rather than emitting invalid SQL.

### Row-level locking on `Pipeline`

> [spec:pgorm:req:pipeline-ext.row-locks]
> `Pipeline` MUST support PostgreSQL row-level locking (`lock_shared`,
> `lock_exclusive`, `lock_with(LockStrength, LockWait)`) via a lock
> type-state parameter (`Pipeline<Unlocked>` default → `Pipeline<Locked>`),
> mirroring `Select<E, Act, L>` (`read-only.locks`):
>
> - `Pipeline<Unlocked>` MUST remain executable on `&impl Connection`
>   (including `ReadOnlyConnection` and `ReadOnlyTransaction`);
> - `Pipeline<Locked>` MUST require `&impl ConnectionMut` at compile time
>   (refusing any read-only connection handle);
> - executing a locked pipeline on a native Turso connection MUST refuse
>   explicitly before execution with `Error::TursoUnsupported`;
> - appending a locking clause after `distinct`, `distinct_on`, `group`, or
>   set operations where PostgreSQL forbids `FOR UPDATE` MUST either wrap
>   safely or refuse deterministically with `PipelineError` rather than
>   silently dropping the lock clause.

### Pipeline extensions in Python and JavaScript bindings

> [spec:pgorm:req:pipeline-ext.bindings]
> Both `pgorm-python` and `pgorm-napi` MUST expose parity for the new
> pipeline capabilities: `join_for` / `joinFor`, `eq_any` / `eqAny` (and
> `ne_all` / `neAll`), `filter_agg` / `aggFilter`, `distinct_on` /
> `distinctOn`, `exists` / `not_exists` / `in_subquery` (`exists` /
> `notExists` / `inSubquery`), `loop_step` / `loopStep`, and `lock` /
> `lockShared` / `lockExclusive` (enforcing writable connections on locked
> pipelines and refusing execution on read-only pools, connections, and
> transactions).

## `DELETE ... RETURNING` terminals

> [spec:pgorm:sem:delete-returning.rust]
> `DeleteOne<A, Act>` and `DeleteMany<E, Act>` MUST carry the personal-data
> activity parameter `Act` (defaulting to `()`, matching `UpdateOne<A, Act>`
> and `UpdateMany<E, Act>`) and MUST expose `RETURNING` model terminals:
>
> - `DeleteOne::exec_returning_model(self, db: &C) -> Result<E::Model, Error>`
>   emitting `DELETE FROM ... RETURNING <entity columns>` and returning
>   `Error::RecordNotFound` when zero rows matched;
> - `DeleteOne::exec_returning_opt(self, db: &C) -> Result<Option<E::Model>, Error>`
>   returning `Ok(None)` when zero rows matched;
> - `DeleteMany::exec_returning_models(self, db: &C) -> Result<Vec<E::Model>, Error>`
>   emitting `DELETE FROM ... RETURNING <entity columns>` and decoding every
>   deleted row into `E::Model`.
>
> All three terminals MUST require `C: ConnectionMut` (`read-only.writes`),
> MUST enforce `E: PurposeAllowed<Act>` (`personal.purpose`), MUST honor any
> held scope refusal (`scope.write`), and MUST scrub `masked_columns::<E>()`
> via `ScrubbedSql` (`personal.mask-errors`) on every error and metric event.

## Ad-hoc scoped entity joins on `Select<E>`

> [spec:pgorm:sem:adhoc-scoped-join.rust]
> `Select<E, Act, L>` MUST provide ad-hoc entity joins that do not require a
> `#[derive(Relation)]` edge between `E` and `R`:
>
> - unscoped forms `inner_join_entity`, `left_join_entity`,
>   `right_join_entity`, and aliased `*_as` forms requiring
>   `R: Entity + ScopedIn<NoContext>` and taking `on: impl IntoCondition`;
> - scoped forms `inner_join_entity_for`, `left_join_entity_for`,
>   `right_join_entity_for`, and aliased `*_as_for` forms taking `cx: &Cx`,
>   `entity: R` (where `Cx: ScopeContext`, `R: ScopedIn<Cx>`), optional
>   alias, and `on: impl IntoCondition`.
>
> Every ad-hoc entity join MUST AND `R`'s active scope predicates (both
> column scopes and hand-written `ScopeOn<R>` conditions, qualified under
> the table or explicit alias) into the join's `ON` clause, MUST enforce
> `R: PurposeAllowed<Act>` and any personal-data visibility gates on `R`, and
> MUST fail to compile when an unscoped form is called with a scoped entity
> `R` (`scope.compile`), mirroring `UpdateMany::from_as_for` and
> `DeleteMany::using_as_for`.

> [spec:pgorm:req:adhoc-scoped-join.bindings]
> Both `pgorm-python` and `pgorm-napi` MUST expose ad-hoc entity joins on
> `ModelQuery` (`inner_join_entity` / `innerJoinEntity`, `left_join_entity` /
> `leftJoinEntity`, `right_join_entity` / `rightJoinEntity`, with optional
> alias and explicit `on` predicate) enforcing scopes and personal-data
> visibility gates on the joined model under the query's `ScopeContext` and
> refusing unscoped joins of scoped models before any SQL is sent.

## Full-text search and `pg_trgm` helpers in `pgorm-query`

> [spec:pgorm:def:fts-trgm.query]
> `pgorm-query` MUST expose typed PostgreSQL full-text search and `pg_trgm`
> helpers:
>
> - `Func::ts_headline(regconfig: Option<SimpleExpr>, document, query, options: Option<SimpleExpr>)`
>   rendering `TS_HEADLINE([config, ]document, query[, options])`;
> - `Func::setweight(vector, weight: TsWeight)` using a closed `TsWeight`
>   enum (`A`, `B`, `C`, `D`) so invalid weight characters are unrepresentable;
> - named-configuration FTS constructors `Func::to_tsvector_config`,
>   `Func::plainto_tsquery_config`, `Func::phraseto_tsquery_config`, and
>   `Func::websearch_to_tsquery_config` accepting a `regconfig` expression
>   (such as `'english'`, `'swedish'`, or `'simple'`) alongside the existing
>   `Option<u32>` OID constructors;
> - `pg_trgm` function constructors `Func::similarity`,
>   `Func::word_similarity`, `Func::strict_word_similarity`, and
>   `Func::show_trgm`;
> - `ExprTrait` helper methods for the existing `pg_trgm` binary operators
>   (`BinOper::{Similarity, WordSimilarity, StrictWordSimilarity, SimilarityDistance, WordSimilarityDistance, StrictWordSimilarityDistance}`
>   rendering `%`, `<%`, `<<%`, `<->`, `<<->`, `<<<->`).
>
> All helpers MUST render deterministic, parenthesization-safe PostgreSQL SQL
> through `PostgresQueryBuilder` with no raw string interpolation holes.

> [spec:pgorm:req:fts-trgm.bindings]
> Both `pgorm-python` and `pgorm-napi` MUST expose the FTS and `pg_trgm`
> builders (`ts_headline` / `tsHeadline`, `setweight`, `similarity`,
> `word_similarity` / `wordSimilarity`, `strict_word_similarity` /
> `strictWordSimilarity`, named-config `to_tsvector` /
> `websearch_to_tsquery`, and `%` / `<%` / `<<%` / `<->` expression helpers)
> with strict type definitions and live PostgreSQL 19 verification.

## Documentation

> [spec:pgorm:req:query-ergonomics.docs]
> The Rust, Python, and JavaScript user guides MUST document all four query
> ergonomics additions with executable examples verified against live
> PostgreSQL 19: pipeline `join_for`, `eq_any`, `FILTER (WHERE ...)`,
> `distinct_on`, subquery predicates, recursive `loop`, and row locks;
> `DeleteOne::exec_returning_model` and `DeleteMany::exec_returning_models`;
> ad-hoc scoped joins on `Select`; and FTS (`ts_headline`, `setweight`) and
> `pg_trgm` helpers. `docs/turso.md` and `docs/turso-compatibility.md` MUST
> document the explicit native Turso refusals for `Pipeline::distinct_on`,
> locked pipelines, and PostgreSQL FTS / `pg_trgm`.
