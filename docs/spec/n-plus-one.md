# Mitigating N+1 queries

pgorm has no lazy-loading relation proxies, so an N+1 query cannot happen
implicitly on field access. An application can still produce one explicitly by
querying inside a loop — most often because it needs top-N children per parent,
a nested or multi-branch object graph alongside a root `LIMIT`, a batch lookup
by primary key or `Linked` chain, fan-out across service or resolver
boundaries, or several independent reads that would otherwise pay sequential
network round trips.

This chapter specifies six composable mitigations across Rust, Python and
JavaScript: query budgets and fingerprint-based N+1 detection, missing batch
primitives (`find_by_ids`, `load_linked` and paired loaders), per-parent
`LIMIT` and `OFFSET` on batched loaders, declarative nested and multi-branch
eager loading, request-scoped batch coalescing (`BatchLoader`), and high-level
wire pipelining. Every read surface in this chapter honors `read-only.traits`
(taking `Connection` rather than `ConnectionMut`), `scope.compile` (enforcing
scoped entities and contexts without silently bypassing them),
`personal-data` visibility and redaction rules, `metric.layer` observability,
and `turso.capabilities` explicit backend boundaries.

## Query budgets and N+1 detection

> [spec:pgorm:def:n-plus-one.budget]
> `QueryBudget` MUST define a request- or test-scoped limit on query execution
> parameterized by an optional maximum total query count (`max_queries`), an
> optional maximum executions per query fingerprint
> (`max_repeated_fingerprint`), and a `BudgetPolicy`:
>
> - `Warn`: emit a structured warning when a limit is exceeded and allow the
>   statement to run;
> - `Error`: refuse the offending statement before sending it to the server
>   with a typed `Error::QueryBudgetExceeded` variant carrying the violation
>   kind (`TotalQueries` or `RepeatedFingerprint`), observed count, configured
>   limit, operation kind and fingerprint (when available);
> - `Record`: record violations in the budget's `BudgetReport` without logging
>   or failing execution, for post-hoc inspection and test assertions.
>
> `BudgetedConnection<C>` and `BudgetedTransaction<C>` MUST wrap any
> `C: Connection` with a shared `QueryBudget` handle while preserving
> read-only capability typing (`read-only.traits`): wrapping a read-only
> connection or transaction implements `Connection` alone, and wrapping a
> `ConnectionMut` implements both `Connection` and `ConnectionMut`.
> `BudgetedPool` MUST wrap a `DatabasePool`, `ReadOnlyPool` or
> `InstrumentedPool` so connections acquired for a unit of work share one
> per-scope budget. An `NPlusOneDetector` implementing `MetricsCollector`
> (`metric.layer.collector`) MUST also be provided for observation-only
> detection on an existing `InstrumentedPool`. Test helpers MUST expose
> structured assertions over a `BudgetReport` (asserting total query bounds
> and maximum repeats per fingerprint) that format every offending
> fingerprint, normalized SQL (scrubbed of bind values) and execution count on
> failure.

> [spec:pgorm:sem:n-plus-one.budget.enforcement]
> A `QueryBudget` MUST be scoped to its explicit handle (one request,
> transaction, closure or test); pgorm MUST NOT keep a process-global mutable
> query counter that bleeds across concurrent requests sharing a pool. Every
> statement executed through a `BudgetedConnection` or `BudgetedTransaction` —
> including select, loader, graph, tree, pipeline, raw SQL, write, cursor and
> `batch_execute` calls — MUST increment the budget's total count and, when
> statement text is present, its per-fingerprint count.
>
> Grouping for `max_repeated_fingerprint` MUST use
> `QueryContext::fingerprint()` (`metric.fingerprint`) when pgorm is built
> with `metrics-fingerprint`. When `metrics-fingerprint` is disabled, total
> query limits MUST still be enforced in full and repeated-query grouping MUST
> fall back to exact statement SQL text rather than silently disabling
> detection. Under `BudgetPolicy::Error`, the budget check MUST run before
> dispatching the statement to the driver so the excess query never reaches
> the database; a refused statement MUST NOT corrupt connection or transaction
> state.
>
> `QueryBudget` MUST support an explicit scoped exemption (`allow_repeated` /
> `with_higher_budget`) for verified loops whose statement count is
> legitimately bounded by caller input, restoring the prior limit when the
> scope exits (including on early error or drop) without disabling unrelated
> checks. Warnings, `Error::QueryBudgetExceeded` diagnostics and
> `BudgetReport` summaries MUST NEVER include raw parameter bind values or
> unmasked personal-data literals (`personal.mask-errors`).

> [spec:pgorm:req:n-plus-one.budget.bindings]
> Both language bindings MUST expose `QueryBudget`, `BudgetPolicy`,
> `BudgetReport` and a dedicated `QueryBudgetError` subclass of the binding's
> base error class (`bindings.errors`), backed by shared logic in
> `pgorm-bindings` (`bindings.shared-runtime`) and declared in
> `docs/spec/bindings-surface.json` (`bindings.surface`).
>
> A budget MUST attach to a pool, read-only pool, connection or transaction
> for a scoped unit of work (including Python async context manager and
> JavaScript callback/disposable scoping) without mutating the underlying
> pool for unrelated callers. Because both bindings compile pgorm with
> `metrics-fingerprint` (`bindings.metrics`), repeated-query detection MUST
> group by `QueryFingerprint` by default. `allow_repeated` MUST be exposed as
> a scoped guard, `report()` MUST return total count, per-fingerprint counts
> and recorded violations, and `assert_within()` MUST raise `QueryBudgetError`
> with every offending fingerprint and count when a bound was exceeded.
> Invalid policies or non-positive/non-integer limits MUST be refused with
> `TypeError` or `ConstructionError` (`bindings.argument-errors`) before any
> query runs.

## Batch primitives

> [spec:pgorm:req:n-plus-one.find-by-ids]
> Every entity MUST offer `Entity::find_by_ids(ids)` (and
> `Entity::find_by_ids_for(&cx, ids)` for `ScopedEntity`, with unscoped
> `find_by_ids` rejected at compile time per `scope.compile`) as the batched
> counterpart to `find_by_id(id)` on `&impl Connection` (`read-only.traits`).
>
> For a unary primary key whose PostgreSQL type has an array codec,
> `find_by_ids` MUST compile to a single parameterized `WHERE pk = ANY($1)`
> predicate over the deduplicated key list so the prepared statement cache
> reuses one statement shape regardless of batch size. For a composite primary
> key, it MUST compile to a single parameterized tuple-membership query using
> `UNNEST` (or an equivalent parameterized tuple predicate when an element
> type lacks a PostgreSQL array codec or when targeting native Turso under
> `turso.capabilities`) without interpolating key literals into SQL.
>
> An empty `ids` input MUST short-circuit and return an empty result without
> sending a query to the database. `find_by_ids` MUST support both:
>
> - composable `Select<E>` execution (`all(&db)` returning `Vec<Model>` with
>   caller filters, ordering and projections preserved); and
> - positionally aligned execution (`all_aligned(&db)` returning
>   `Vec<Option<Model>>` of the exact same length and order as the caller's
>   `ids` input, duplicating the matched model when the same key appears more
>   than once in `ids` and yielding `None` for missing keys).
>
> Personal-data visibility and masking rules (`personal-data`) MUST apply
> identically to `find_by_id`.

> [spec:pgorm:sem:n-plus-one.load-linked]
> `LoadRelated` MUST provide `load_linked::<L>(&self, db)` and
> `load_linked_with::<L>(&self, query, db)` — plus scoped `_for` forms when
> any hop or the target is a `ScopedEntity` — as the batched counterpart to
> `Model::find_linked` over `&[M]` and `Vec<M>` on `&impl Connection`.
>
> The loader MUST walk the `Linked` chain backwards from `L::ToEntity` to the
> starting model in one SQL query, preserving the `r{i}` hop aliases
> (`LinkedAlias::hop` and `last_hop_alias`), each hop's `on_condition` and
> `condition_type`, and any filters or ordering on the caller-supplied
> `Select<L::ToEntity>`. It MUST project the starting model's primary key from
> the last hop, filter that hop to the deduplicated non-null primary keys of
> the input slice, and regroup rows into `Vec<Vec<L::ToModel>>` positionally
> aligned with `&self` under the same ordering, duplicate-parent and
> unmatched-key semantics as `query.loader.regroup`.
>
> An empty input slice or a slice whose starting primary keys are all NULL
> MUST short-circuit with zero database queries and return a `Vec` of empty
> buckets matching the input length. Scopes MUST be applied to every scoped
> intermediate hop and the target entity, without re-scoping the already
> loaded starting rows.

> [spec:pgorm:req:n-plus-one.paired-loaders]
> `LoadRelated` MUST provide paired convenience terminals — `load_one_paired`,
> `load_many_paired`, `load_many_via_paired` and `load_linked_paired` (along
> with their `_with` and scoped `_for` forms) — that consume `Vec<M>` (or take
> an iterator/slice of owned parents) and return `Vec<(M, Option<R>)>` for
> to-one loaders and `Vec<(M, Vec<R>)>` for to-many and linked loaders.
>
> Pairing MUST preserve input order and establish the equal-length invariant
> structurally inside pgorm without index panics (`[dec:pgorm:no-panic]`),
> removing the need for callers to zip parallel `Vec`s manually.

> [spec:pgorm:req:n-plus-one.batch-primitives.bindings]
> Both language bindings MUST expose, in `pgorm-bindings` and
> `docs/spec/bindings-surface.json`:
>
> - `model.find_by_ids(db, ids, ...)` supporting both filtered list and
>   input-aligned (`aligned=True` / `{ aligned: true }`) results, empty-input
>   short-circuiting, unary and composite keys, and scoped model enforcement;
> - `linked.load(db, rows, query=None)` on `model.linked(relations)`
>   (`bindings.linked`) delegating directly to pgorm's batched `load_linked`
>   execution (`bindings.delegation`); and
> - paired loading (`load_paired` or `attach`) returning `(parent, loaded)`
>   pairs or shallow-copied records with the loaded attribute attached,
>   without mutating the caller's input records in place.

## Per-parent limits on batched loaders

> [spec:pgorm:req:n-plus-one.per-parent-limit]
> Batched to-many loaders (`load_many`, `load_many_via`, `load_linked`, their
> `_with` / `_for` / `_paired` forms, and declarative tree branches) MUST
> support per-parent slicing via `limit_per_parent(n)` and
> `offset_per_parent(m)`.
>
> Per-parent slicing is distinct from whole-batch `.limit()` and `.offset()`
> on the target query. Supplying both a whole-batch `.limit()` or `.offset()`
> and a `limit_per_parent` or `offset_per_parent` on the same loader MUST be
> refused as a construction error before any SQL is sent — never silently
> overridden or merged. `limit_per_parent(0)` MUST return an empty bucket for
> every parent without querying the database.
>
> Per-parent slicing MUST preserve the caller's `ORDER BY` within each
> parent's slice, every relation `on_condition` and `condition_type`, caller
> `WHERE` predicates, scopes (`scope.compile`), read-only `Connection`
> typing (`read-only.traits`), and personal-data visibility/masking rules.

> [spec:pgorm:sem:n-plus-one.per-parent-lateral]
> On PostgreSQL, a batched loader with `limit_per_parent` or
> `offset_per_parent` MUST compile to a correlated `LATERAL` subquery joined
> against the deduplicated parent-key source (`pgorm_loader_src`): the
> relation join predicate (and junction or `Linked` hops for `load_many_via`
> and `load_linked`), `on_condition`, caller filters, `ORDER BY`, `LIMIT` and
> `OFFSET` MUST reside inside the `LATERAL` subquery so PostgreSQL can plan an
> indexed top-N lookup per parent key rather than scanning and ranking the
> entire child table.
>
> The outer query MUST project the parent key from `pgorm_loader_src` beside
> the child columns and regroup rows under `query.loader.regroup`: each parent
> receives at most `n` rows starting after `m` skipped rows in the specified
> order, parents with fewer than `m` matching children receive an empty `Vec`,
> and duplicate parent keys in the caller's input slice are deduplicated in
> `pgorm_loader_src` and distributed identically to every matching parent
> position without multiplying child rows.

> [spec:pgorm:req:n-plus-one.per-parent-turso]
> When executing a per-parent `LIMIT` or `OFFSET` loader against a native
> Turso connection (`turso.capabilities`), pgorm MUST NOT silently degrade to
> a global `LIMIT`/`OFFSET`. If the pinned native Turso revision supports an
> equivalent verified SQL plan (either correlated `JOIN LATERAL` or a
> `ROW_NUMBER() OVER (PARTITION BY ... ORDER BY ...)` plan verified against
> PostgreSQL in live compatibility tests for identical ordering, ties,
> `offset_per_parent`, empty buckets and duplicate parents), pgorm MAY select
> that plan on native connections; otherwise it MUST refuse execution before
> running the statement with an actionable unsupported-operation error and
> record the status in the native Turso compatibility matrix (`docs/turso.md`).

> [spec:pgorm:req:n-plus-one.per-parent-limit.bindings]
> Both language bindings MUST accept `limit_per_parent` and
> `offset_per_parent` options on `Relation.load`, `Related.load` and
> `Linked.load` (and their paired variants), validating non-negative integer
> bounds (`TypeError` for wrong type, `ConstructionError` for negative values
> or conflict with a whole-batch `limit`/`offset` on `query`) and delegating
> SQL compilation directly to pgorm (`bindings.delegation`,
> `bindings.shared-runtime`, `bindings.surface`).

## Declarative nested and multi-branch eager loading

> [spec:pgorm:def:n-plus-one.tree]
> pgorm MUST provide a declarative eager-load tree API (`SelectTree` /
> `Include` in Rust; `include` in neutral binding spelling) rooted at a
> `Select<Root>` query that MAY carry `.filter(...)`, `.order_by(...)`,
> `.limit(...)`, `.offset(...)` and scopes — lifting `query.graph.slice`'s
> restriction against combining a root `LIMIT` with grouped child loading.
>
> A tree declares zero or more child branches at each node over `has_one`,
> `belongs_to`, `has_many`, `Related` (via junction) or `Linked` relations.
> Multiple sibling `has_many` branches at the same level MUST be supported
> without Cartesian row multiplication. Each branch MAY independently specify
> a filter, ordering, `limit_per_parent`, `offset_per_parent`, and nested
> child branches to arbitrary finite depth. A branch referencing an
> incompatible source entity or a cyclic/duplicate conflicting branch name
> MUST be refused at compile time in Rust (where statically typed) or at
> construction time in dynamic builders (`ConstructionError`).

> [spec:pgorm:sem:n-plus-one.tree.batched]
> The default execution strategy for `SelectTree` MUST be batched breadth-first
> loading executing at most `1 + E` queries, where `E` is the total number of
> declared relation edges in the tree, independent of the number of returned
> rows `N`:
>
> 1. Execute the root `Select<Root>` query (including any root `LIMIT` and
>    `OFFSET`).
> 2. At each depth `d`, for every declared edge whose parent set from depth
>    `d - 1` is non-empty, execute one batched loader query (using
>    `n-plus-one.per-parent-lateral` when the branch carries
>    `limit_per_parent` or `offset_per_parent`) over the distinct parent keys
>    and attach results to their matching parent nodes.
> 3. If the parent set at depth `d - 1` is empty, every edge rooted below it
>    MUST short-circuit and execute zero queries.
>
> Independent sibling edges at the same depth MAY be dispatched together over
> the single connection via `n-plus-one.wire-pipeline` so a wide tree of `B`
> sibling branches completes in one network round trip per depth level on
> PostgreSQL without checking out extra pool connections. Every level MUST
> execute on `&impl Connection` (`read-only.traits`), enforce `scope.compile`
> for every scoped entity in the tree, apply `personal-data` visibility and
> masking rules, and report each query to `MetricsCollector` and `QueryBudget`.

> [spec:pgorm:sem:n-plus-one.tree.lateral-json]
> `SelectTree` MUST also support an explicit opt-in single-query PostgreSQL
> strategy (`TreeStrategy::LateralJson`) that compiles the entire tree —
> including root `LIMIT`/`OFFSET`, sibling `has_many` branches, nested
> descendants and per-parent `LIMIT`/`OFFSET` — into one `SELECT` using
> correlated `LEFT JOIN LATERAL` subqueries aggregated with
> `COALESCE(jsonb_agg(...), '[]'::jsonb)` (for to-many branches) and
> `to_jsonb(...)` (for to-one branches), preserving each branch's ordering
> inside the aggregation.
>
> Compilation MUST validate that every projected column in a JSON-aggregated
> branch has a lossless JSONB-to-model decode path; any column whose binary
> representation would lose fidelity through JSONB (such as raw `BYTEA`,
> unsupported custom binary codecs, or masked/restricted personal-data columns
> that cannot be projected unmasked into JSONB) MUST be refused explicitly
> before execution rather than silently coercing or dropping data. When a
> caller explicitly requests `LateralJson` on a native Turso connection whose
> pinned revision lacks `LATERAL` or `jsonb_agg` support, pgorm MUST refuse
> with an actionable unsupported-operation error (`turso.capabilities`) rather
> than silently falling back to multiple queries.

> [spec:pgorm:req:n-plus-one.tree.bindings]
> Both language bindings MUST expose declarative tree eager loading via
> `include(...)` on model select queries (declared in
> `docs/spec/bindings-surface.json` and lowered through `pgorm-bindings`),
> returning nested records with each declared branch attached under its branch
> name (a list for to-many/linked branches, a record or null for to-one
> branches).
>
> Each branch option MUST accept `relation` (or `related`/`linked`), optional
> `where`/`filter`, `order_by`, `limit_per_parent`, `offset_per_parent`, and
> recursive nested `include`. Callers MUST be able to select the execution
> strategy (`"batched"`, the default, or `"lateral_json"`), with invalid
> strategy names, unknown relations, mismatched model targets or conflicting
> branch names refused with `TypeError` or `ConstructionError`
> (`bindings.argument-errors`) before any query runs. Scopes, `ReadOnlyPool`,
> personal-data masking and `QueryBudget` MUST apply across every branch.

## Request-scoped batch coalescing

> [spec:pgorm:def:n-plus-one.dataloader]
> pgorm MUST provide an explicitly request-scoped `BatchLoader<K, V>` (with
> built-in constructors `BatchLoader::by_id`, `BatchLoader::for_relation`,
> `BatchLoader::for_linked` and `BatchLoader::custom`) bound to a connection
> source (pool or shared connection) and, for scoped entities, a fixed
> `ScopeContext`.
>
> A `BatchLoader` MUST NOT store state in any process-global or static cache;
> its memoization table and pending queue MUST live strictly for the lifetime
> of the `BatchLoader` instance. `BatchConfig` MUST configure `max_batch_size`
> (defaulting to a safe bounded chunk size, rejecting `0`), `batch_window`
> (defaulting to one async scheduling yield/tick, optionally a bounded
> duration), and `cache_enabled` (defaulting to `true`). The handle MUST
> provide `load(key)`, `load_many(keys)`, `prime(key, value)`, `clear(key)`
> and `clear_all()`.

> [spec:pgorm:sem:n-plus-one.dataloader.coalesce]
> Concurrent `load(key)` and `load_many(keys)` calls arriving within one
> `batch_window` MUST coalesce into batched database queries chunked to at
> most `max_batch_size` distinct keys per query, delegating built-in loaders
> to `find_by_ids` or `LoadRelated` (`n-plus-one.find-by-ids`,
> `n-plus-one.load-linked`, `query.loader.batching`).
>
> When `cache_enabled` is `true`, duplicate keys requested concurrently within
> the same batch or sequentially within the same `BatchLoader` lifetime MUST
> issue at most one database lookup and share the resolved value across all
> waiters (until `clear(key)` or `clear_all()` is called). Missing keys MUST
> resolve to `Ok(None)` (for `by_id` and to-one loaders) or `Ok(Vec::new())`
> (for to-many and linked loaders) and MUST NOT fail sibling keys in the same
> batch.

> [spec:pgorm:sem:n-plus-one.dataloader.isolation]
> A `BatchLoader` MUST isolate errors, cancellation, scopes and concurrency:
>
> - If a dispatched batch query fails, every waiter in that batch MUST receive
>   a structured error; the failed keys MUST NOT be cached as successful
>   results and MUST NOT poison subsequent independent batches.
> - Dropping or cancelling one waiter's future MUST NOT cancel or corrupt
>   sibling waiters sharing the same in-flight batch, and MUST NOT leave an
>   uncleaned connection or open transaction behind (`conn.tx`,
>   `turso.cleanup`).
> - A `BatchLoader` bound to a `ScopeContext` MUST enforce that scope on every
>   dispatched batch and MUST NOT serve cached entries across different scope
>   contexts.
> - Built-in read loaders MUST run on `&impl Connection` / `ReadOnlyPool`
>   (`read-only.traits`), and every dispatched batch query MUST report to
>   `MetricsCollector` and count as one query against any active `QueryBudget`.
> - A `BatchLoader::custom` callback whose output cannot be matched to the
>   requested keys MUST return a typed error to affected waiters and MUST NOT
>   panic (`[dec:pgorm:no-panic]`).

> [spec:pgorm:req:n-plus-one.dataloader.bindings]
> Both language bindings MUST expose a request-scoped `BatchLoader` (built
> from a model's primary key, a relation, a `Related` path, a `Linked` chain
> or a custom batch callback, declared in `docs/spec/bindings-surface.json`
> with shared batch execution in `pgorm-bindings`).
>
> Concurrent `asyncio.gather(...)` calls in Python MUST coalesce across one
> event-loop turn and concurrent `Promise.all(...)` calls in JavaScript MUST
> coalesce across one microtask turn into a single native batched query per
> `max_batch_size` chunk. Each binding MUST expose `load`, `load_many`,
> `prime`, `clear`, `clear_all` and explicit `close`, isolate waiter
> cancellation (`asyncio.CancelledError` / `AbortSignal`) from sibling
> waiters, refuse use after close with `LifecycleError` (`bindings.errors`),
> and never keep global cross-request state.

## High-level wire pipelining

> [spec:pgorm:def:n-plus-one.wire-pipeline]
> pgorm MUST provide a high-level pipelined read batch API (`ReadBatch` /
> `Connection::pipeline_reads`) that accepts `K` independent read operations
> (covering `Select`, `find_by_ids`, `LoadRelated`, `SelectGraph`, `sql!`
> read statements and counts) and executes them over a single connection
> borrow `&impl Connection` (`read-only.traits`), returning their decoded
> results in submission order.
>
> `ReadBatch` MUST accept only read operations (`SqlText<Reads>` and typed
> read builders) so it runs on `DatabaseConnection`, `DatabaseTransaction`,
> `ReadOnlyConnection`, `ReadOnlyTransaction`, `InstrumentedConnection` and
> `BudgetedConnection` without requiring `ConnectionMut`. No extra pool
> connection MUST be checked out to execute the batch.

> [spec:pgorm:sem:n-plus-one.wire-pipeline.execution]
> On PostgreSQL, `ReadBatch` MUST dispatch all `K` statements concurrently on
> the single underlying `pgorm_driver::Client` so their extended-protocol
> `Parse`/`Bind`/`Execute` frames pipeline on the wire and complete in one
> network round trip (for already-prepared statements) rather than `K`
> sequential round trips.
>
> An empty batch MUST short-circuit immediately with zero driver calls and
> zero network I/O. Each statement in a pipelined batch MUST report
> individually to `MetricsCollector` (`metric.layer`) and count individually
> against `QueryBudget` (`n-plus-one.budget.enforcement`) so wire pipelining
> improves latency without obscuring query counts or N+1 patterns.
>
> On a native Turso connection (`turso.capabilities`), where each connection
> serializes operations on its native handle, `ReadBatch` MUST execute the `K`
> statements sequentially in submission order on that connection with
> identical return types and semantics, without claiming concurrent execution,
> and record this behavior in `docs/turso.md`.

> [spec:pgorm:sem:n-plus-one.wire-pipeline.errors]
> Error handling and cancellation on a pipelined batch MUST preserve protocol
> and transaction integrity:
>
> - Outside an explicit transaction, a failure in statement `i` MUST return
>   that error cleanly without leaving unread wire messages for subsequent
>   operations on the same connection; if remaining pipelined responses cannot
>   be drained cleanly, the connection MUST be marked unusable and discarded
>   by the pool.
> - Inside an explicit transaction (`DatabaseTransaction` or
>   `ReadOnlyTransaction`), a server error in statement `i` puts the
>   PostgreSQL transaction in the aborted state (`25P02`, `conn.tx`); the
>   batch MUST surface the primary failing statement's error rather than
>   masking it behind a downstream `25P02` from statement `j > i`.
> - Dropping or cancelling an in-flight pipelined batch MUST obey pgorm's
>   connection cleanup and disposal guarantees (`conn.tx`, `turso.cleanup`) so
>   no later borrower observes stale pipelined responses.

> [spec:pgorm:req:n-plus-one.wire-pipeline.bindings]
> Both language bindings MUST expose `batch(operations)` on `Pool`,
> `ReadOnlyPool`, `Connection`, `ReadOnlyConnection`, `Transaction` and
> `ReadOnlyTransaction` (declared in `docs/spec/bindings-surface.json` and
> implemented once in `pgorm-bindings` per `bindings.shared-runtime`).
>
> Calling `batch` on a `Connection` or `Transaction` MUST acquire the handle's
> single active operation slot once for the duration of the batch (preserving
> `LifecycleError` refusal for concurrent calls from the host language) and
> execute all operations in `pgorm-bindings` over the single Rust connection
> via `n-plus-one.wire-pipeline.execution`, returning results in submission
> order. On `ReadOnlyPool`, `ReadOnlyConnection` and `ReadOnlyTransaction`,
> passing any write operation in `batch` MUST be refused with `TypeError`
> before any statement runs (matching `read-only` binding rules). `batch` MUST
> honor `AbortSignal` / `asyncio.CancelledError`, `InstrumentedPool` metrics
> and `QueryBudget`.

## Documentation

> [spec:pgorm:req:n-plus-one.documentation]
> User documentation across Rust, Python and JavaScript MUST document all six
> N+1 mitigations — query budgets and N+1 detection, `find_by_ids` /
> `load_linked` / paired loaders, per-parent `LIMIT`/`OFFSET`, declarative
> `SelectTree` / `include` eager loading (both batched and `lateral_json`),
> request-scoped `BatchLoader`, and wire pipelining — with executable guide
> examples verified in each language's test suite and clear guidance on when
> to choose each pattern, plus updated native Turso capability notes in
> `docs/turso.md`.
