# Typed PostgreSQL functions and `SECURITY DEFINER` doors

PostgreSQL applications that enforce tenant boundaries, ledger invariants, or
privileged state transitions in the database frequently expose hundreds of
`SECURITY DEFINER` doors and `SECURITY INVOKER` table or scalar functions.
Calling them through `pgorm::sql!` or `Connection::query_*` leaves parameter
arity, parameter types, return decoding, `Redacted<T>` scrubbing, read-only
safety, and `ScopeContext` enforcement unchecked until runtime.

This chapter specifies a typed function and door layer across Rust (`pgorm`
and `pgorm-codegen`), Python, and JavaScript. Every call honors
`read-only.traits` (`Connection` vs `ConnectionMut`), `scope.compile`
(compile-time `ScopeContext` binding for scoped arguments),
`personal.mask-errors` (`Redacted<T>` error and metric scrubbing),
`n-plus-one.budget` and `n-plus-one.wire-pipeline` (`QueryBudget` and
`ReadBatch` integration), and `turso.capabilities` (explicit native refusal).

## Declarative function and door bindings

> [spec:pgorm:def:db-fn.declare]
> pgorm MUST provide a declarative macro surface (`#[pgorm::function]` or
> `db_fn!`) for binding a PostgreSQL stored function or `SECURITY DEFINER`
> door as a typed Rust callable. A declaration MUST specify:
>
> - the SQL function name and optional schema qualifier (validated as SQL
>   identifiers and quoted safely on render, never concatenated from runtime
>   input);
> - the ordered, typed parameter list, accepting any PostgreSQL parameter type
>   implementing `ToSql + Sync` (or `Into<Value>`), `Redacted<T>` for
>   sensitive arguments, and `#[pgorm(scope)]` markers on parameters bound
>   from a `ScopeContext`;
> - the access mode (`reads` or `writes`), defaulting to `writes` when
>   omitted so an unannotated `VOLATILE` or `SECURITY DEFINER` door can never
>   accidentally execute on a read-only connection;
> - the return shape: `void` (returns `()`), `scalar<T>` (exactly one scalar
>   value), `opt_scalar<T>` (zero or one scalar value), `row<M>` (exactly one
>   row decoded via `FromQueryResult`), `opt_row<M>` (zero or one row decoded
>   via `FromQueryResult`), or `rows<M>` (zero or more rows decoded via
>   `FromQueryResult`).
>
> Generated or declared callables MUST carry no panicking unwraps in user-facing
> call paths (`no-panic`) and MUST expose compile-time arity and type checking
> for every parameter and return value.

## Execution, redaction, budgets and pipelining

> [spec:pgorm:sem:db-fn.execution]
> Calling a typed DB function MUST compile to a single parameterized
> PostgreSQL statement routed through the connection's prepared-statement
> cache:
>
> - `void`, `scalar<T>`, and `opt_scalar<T>` functions MUST emit
>   `SELECT <qualified_fn>($1, ...)` (with explicit parameter casts when
>   declared, e.g. for domain, enum, or overloaded function disambiguation);
> - `row<M>`, `opt_row<M>`, and `rows<M>` functions MUST emit
>   `SELECT <columns> FROM <qualified_fn>($1, ...)` projecting the columns
>   expected by `M: FromQueryResult` (or `*` when `M` projects by column name
>   from a `RETURNS TABLE(...)` / composite result).
>
> A `reads` function MUST accept any `C: Connection` (including
> `ReadOnlyConnection`, `ReadOnlyTransaction`, `ReadOnly<'_, C>`,
> `InstrumentedConnection`, and `BudgetedConnection`) and MUST be queueable
> on `ReadBatch` (`n-plus-one.wire-pipeline`) for single-round-trip wire
> pipelining alongside other reads. A `writes` function MUST require
> `C: ConnectionMut` (`read-only.traits`), failing at compile time on any
> read-only connection handle.
>
> Every execution MUST wrap the statement with `ScrubbedSql` so every
> `Redacted<T>` argument (and any redacted columns on returned models) is
> scrubbed from `Error` messages, `MetricsCollector` / `QueryContext`
> payloads, and `QueryBudget` violation reports (`personal.mask-errors`), and
> MUST count against any attached `QueryBudget` or `NPlusOneDetector`.

## Compile-time `ScopeContext` binding

> [spec:pgorm:sem:db-fn.scoped]
> A declared DB function carrying one or more `#[pgorm(scope)]` parameters
> (whose types implement `Scope`, e.g. `CompanyId` or `UserId`) MUST enforce
> scope discipline at compile time (`scope.compile`):
>
> - unscoped `call(db, ...)` MUST NOT be callable (compile-time error);
> - `call_for(db, &cx, ...)` MUST require `Cx: ScopeContext` covering every
>   declared scope parameter on the function, extracting each scope value
>   from `&cx` automatically rather than taking it as a raw caller argument;
> - when a context lifts a scope via `Every<S>` (`scope.every`), a non-optional
>   `#[pgorm(scope)]` scalar parameter MUST be refused with `ScopeError`
>   before any query reaches the server, whereas an `Option<S>` scope parameter
>   MUST bind SQL `NULL` when lifted via `Every<S>`.

## Native Turso boundary

> [spec:pgorm:req:db-fn.turso]
> Native Turso connections have no PostgreSQL stored function or
> `SECURITY DEFINER` runtime. Executing any typed DB function against a
> native Turso connection MUST fail explicitly before execution with
> `Error::TursoUnsupported` naming PostgreSQL stored functions (with no
> invented SQLSTATE and no silent fallback).

## DDL code generation (`functions_from_sql`)

> [spec:pgorm:def:db-fn.codegen]
> `pgorm-codegen` MUST provide a DDL-driven generator (`functions_from_sql`
> and `FunctionWriterContext`) that parses `CREATE [OR REPLACE] FUNCTION ...`
> statements from SQL DDL text through `pgsql-syntax` and returns formatted
> Rust modules as `WriterOutput` without touching the filesystem.
>
> The generator MUST:
>
> - infer schema qualification, function name, parameter names and SQL types
>   (mapped through the same PostgreSQL type bridge as `entities_from_sql`),
>   `SECURITY DEFINER` vs `SECURITY INVOKER` metadata, and return shapes
>   (`VOID`, scalar, `RETURNS TABLE(...)` with a generated `FromQueryResult`
>   row struct, and `RETURNS SETOF <type>`);
> - classify `IMMUTABLE` and `STABLE` functions as `reads` and `VOLATILE`
>   functions as `writes` by default, while supporting an explicit
>   `read_only_functions` allow-list in `FunctionWriterContext` for
>   `SECURITY DEFINER` read doors whose DDL omits `STABLE`;
> - support configuring parameter-level `scope` and `redacted` mappings by
>   `(function, param)` or type/name rule in `FunctionWriterContext`;
> - refuse unsupported constructs explicitly with `TransformError` naming the
>   function (including `OUT` / `INOUT` / `VARIADIC` parameters, polymorphic
>   pseudo-types such as `anyelement`, and overloaded same-name functions
>   without explicit disambiguation) rather than emitting broken Rust.

## Python and JavaScript bindings

> [spec:pgorm:req:db-fn.bindings]
> Both `pgorm-python` and `pgorm-napi` MUST expose a typed DB function
> descriptor (`pgorm.db_function` / `dbFunction`) supporting schema and
> function names, typed parameter declarations (including `Redacted` and
> `Scope` parameters), `reads` vs `writes` mode (defaulting to `writes`), and
> return modes (`void`, `scalar`, `opt_scalar`, `row`, `opt_row`, `rows`).
>
> Both bindings MUST enforce:
>
> - read-only handles (`ReadOnlyPool`, `ReadOnlyConnection`,
>   `ReadOnlyTransaction`) refuse `writes` functions before any SQL is sent,
>   while `reads` functions execute on all read-capable handles and compose
>   with `batch(...)` wire pipelining (`n-plus-one.wire-pipeline.bindings`)
>   and `QueryBudget` (`n-plus-one.budget.bindings`);
> - scoped functions require `call_for(db, cx, ...)` / `callFor(db, cx, ...)`
>   and refuse unscoped `call(...)`;
> - `Redacted` arguments are scrubbed from errors and metrics;
> - `functions_from_sql` / `functionsFromSql` codegen emits typed Python and
>   TypeScript wrappers from PostgreSQL `CREATE FUNCTION` DDL.

## Documentation

> [spec:pgorm:req:db-fn.docs]
> The Rust, Python, and JavaScript user guides MUST document typed DB
> functions and `SECURITY DEFINER` doors with executable examples verified
> against live PostgreSQL 19 covering `reads` vs `writes` enforcement,
> `Redacted<T>` parameter scrubbing, `ScopeContext` (`call_for`),
> `RETURNS TABLE(...)` row decoding, `ReadBatch` / `batch` pipelining, and
> `functions_from_sql` codegen. `docs/turso.md` and
> `docs/turso-compatibility.md` MUST document the explicit native Turso
> refusal for stored functions.
