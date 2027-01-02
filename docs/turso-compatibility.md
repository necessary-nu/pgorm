# Experimental native Turso compatibility

The `turso` feature uses Turso's embedded API from the
[`necessary-nu/turso`](https://github.com/necessary-nu/turso)
(`replace-chrono-with-jiff`) fork at
`0c314b28e5ce63b6a8d579356a0b6a798aeccf0a` (`0.9.0-pre.10`). PostgreSQL remains
the reference implementation. Backend identity comes from the connection
constructor; the driver does not inspect a server banner. The evidence below
applies to this exact native revision, independently of Turso's pgwire frontend.

See the [setup guide](turso.md) for connection examples and build choices, and
the [performance report](performance/turso-results.md) for measured costs.

## Operation matrix

“Supported” means the stated cases are exercised, not that all PostgreSQL
semantics are established. A driver gap is a missing integration; an engine gap
is a native refusal that a different client cannot repair. A mismatch is an
observed difference despite successful execution. Unverified behavior has no
compatibility claim.

| Operation | Status | Boundary and evidence |
| --- | --- | --- |
| Prepared queries, parameter inference, binary wire codecs and owned rows | Supported subset | Core scalars (`bool`, `int2`, `int4`, `int8`, finite `float4`/`float8`, `text`/`varchar`/`bpchar`, `bytea`) use a direct fast path; rich PostgreSQL types (`numeric`, `uuid`, `json`, `jsonb`, temporal types, `inet`/`cidr`/`macaddr`, arrays, ranges, multiranges, enums, `name`, `"char"`, `oid`, `regclass`) use native PostgreSQL `typreceive`/`typsend` binary I/O. [Native codec tests](../crates/pgorm-driver/tests/native_types.rs), [execution tests](../crates/pgorm-driver/tests/native_execution.rs), [ORM tests](../tests/turso_execution_tests.rs) and [paired compatibility tests](../tests/turso_compatibility_tests.rs) exercise it. |
| Pooling and statement reuse | Supported subset | File and memory pools and hooks are covered by [pool tests](../tests/turso_pool_tests.rs); typed cache keys and invalidation by [ORM execution tests](../tests/turso_execution_tests.rs). |
| Transactions and savepoints | Supported subset | Default snapshot isolation, explicit `REPEATABLE READ`, and explicit `READ ONLY` / `READ WRITE` access modes (writes in `READ ONLY` fail with SQLSTATE `25006`); `READ UNCOMMITTED`, `READ COMMITTED`, `SERIALIZABLE`, `DEFERRABLE`, and `Snapshot` are refused before `BEGIN`. See [driver](../crates/pgorm-driver/tests/native_transactions.rs) and [ORM](../src/database/turso_transaction_tests.rs) tests and the transaction notes below. |
| Cancellation | Supported subset | `cancel_token().cancel_query(NoTls)` requests native cancellation; dropped work and streams use native cleanup. [Lifecycle](../crates/pgorm-driver/tests/native_lifecycle.rs) and [execution](../crates/pgorm-driver/tests/native_execution.rs) tests cover reuse and cancellation under backpressure. Cancellation does not promise to interrupt synchronous kernel I/O. |
| Network cancellation, portals and simple-query messages | Driver gap | These wire-specific APIs refuse locally. Use native cancellation, ordinary queries or `batch_execute` as appropriate. [Refusal tests](../crates/pgorm-driver/tests/native_unsupported.rs). |
| Streaming COPY and connection-backed COPY column/row helpers | Driver gap | Dedicated APIs refuse before SQL preparation or catalog work, preserving a usable connection and transaction. The native frontend exposes `CopyOut` rows, but the driver has no COPY transport integration. Standalone COPY codecs remain independent of the backend. [Public capability tests](../tests/turso_capability_tests.rs). |
| COPY through generic query/execute | Refused | The ORM's existing COPY guard returns `Error::CopyStatement`, including before any part of a script runs. Direct driver preparation refuses native `CopyOut` before stepping; a direct driver batch retains effects of earlier completed statements. [Driver](../crates/pgorm-driver/tests/native_unsupported.rs) and [public](../tests/turso_capability_tests.rs) tests. |
| Filesystem COPY via direct native SQL | Unverified | Acceptance of a native `Command` does not establish file-copy effects, format fidelity or affected-row counts. The ORM's generic COPY guard still applies. |
| Notifications | Engine and driver gaps | Native `LISTEN`, `NOTIFY`, `UNLISTEN`, and `pg_notify` return `0A000` (`FEATURE_NOT_SUPPORTED`). The pool refuses listener construction and notification cache configuration locally. [Native probes](../crates/pgorm-driver/tests/native_capabilities.rs) and [public tests](../tests/turso_capability_tests.rs). |
| MERGE | Engine gap | The tested matched-update/unmatched-insert form returns `0A000` without changing the target. [Native probe](../crates/pgorm-driver/tests/native_capabilities.rs). |
| Selected `pg_catalog` queries | Supported subset | The fixture's `pg_class(relname,relkind)`, `pg_attribute(attname,attnum)` (`attnum` is `int2`) and `pg_type(typname,typtype)` decode natively through the driver (`name`, `"char"`, `int2`) without requiring `::text` casts. This is not general catalog parity. [Native probes](../crates/pgorm-driver/tests/native_capabilities.rs). |
| `information_schema.tables` / `.columns` and `to_regclass` | Supported subset | The tested qualified queries, `to_regclass` existence/adoption probes, and the migrator checksum-column query succeed natively and through the driver. [Native probes](../crates/pgorm-driver/tests/native_capabilities.rs). |
| `pg_advisory_xact_lock` | Engine gap | Tested literal and parameterized forms return `0A000` (`FEATURE_NOT_SUPPORTED`) during native preparation. Explicit parameter types do not repair this unsupported function. [Native probes](../crates/pgorm-driver/tests/native_capabilities.rs). |
| LOCK TABLE | Supported subset (validation only) | Outside a transaction, `LOCK TABLE` returns `25P01` (`NO_ACTIVE_SQL_TRANSACTION`); inside a transaction, missing relations return `42P01` and existing relations succeed as a `Command`. Full PostgreSQL lock-mode conflict semantics are unverified. [Native probe](../crates/pgorm-driver/tests/native_capabilities.rs). |
| pgorm migrations | Partial (`status` works; `up` engine gap) | Fresh `Migrator::status` succeeds via `to_regclass` and reports pending migrations without creating a ledger table. `Migrator::up` returns `0A000` on `pg_advisory_xact_lock` before creating a ledger or running a migration body. [Public migration probes](../tests/turso_capability_tests.rs). |
| `Entity::find_by_ids` / `SelectByIds` | Supported | Native connections compile `find_by_ids` to a parameterized `IN (...)` predicate instead of PostgreSQL's `= ANY($1)`, preserving empty-input short-circuiting and `all_aligned` semantics. Covered by [batch primitive tests](../tests/n_plus_one_batch_primitives_tests.rs). |
| `ReadBatch` / `Connection::pipeline_reads` | Supported (sequential) | Native connections execute queued read operations sequentially in submission order over the single native connection handle with identical return types and budget/metrics accounting (no concurrent wire pipelining claimed). Covered by [wire pipeline tests](../tests/n_plus_one_wire_pipeline_tests.rs). |
| `limit_per_parent` / `offset_per_parent` (`JOIN LATERAL`) | Refused | Refused explicitly before execution with an unsupported-operation error rather than silently degrading to a global `LIMIT`/`OFFSET`. Covered by [per-parent limit tests](../tests/n_plus_one_per_parent_limit_tests.rs). |
| `SelectTree` (`Batched` vs `LateralJson`) | Partial (`Batched` supported; `LateralJson` refused) | Default `TreeStrategy::Batched` runs breadth-first over native connections; opt-in `TreeStrategy::LateralJson` refuses explicitly before execution rather than silently falling back. Covered by [tree eager-loading tests](../tests/n_plus_one_tree_tests.rs). |
| `Pipeline::distinct_on` | Refused | Native Turso has no PostgreSQL `SELECT DISTINCT ON (...)`; executing a pipeline containing `distinct_on` refuses explicitly before execution. |
| Locked pipelines (`Pipeline::lock_shared`, `lock_exclusive`, `lock_with`) | Refused | Native Turso has no PostgreSQL `FOR UPDATE` / `FOR SHARE` row locking; executing a `Pipeline<Locked>` refuses explicitly before execution. |
| PostgreSQL FTS (`ts_headline`, `setweight`) and `pg_trgm` (`similarity`, `%`, `<->`) | Engine gap | PostgreSQL full-text search functions and the `pg_trgm` extension are PostgreSQL-only and unavailable on native Turso. |
| Typed stored functions and `SECURITY DEFINER` doors (`#[pgorm::function]`, `db_fn!`, `DbFunctionCall`) | Refused | Native Turso has no PostgreSQL stored-function or `SECURITY DEFINER` runtime; executing any typed DB function refuses explicitly before execution with no invented SQLSTATE. Covered by [DB function tests](../tests/db_function_tests.rs). |
| Code generation | Offline generation; native runtime unverified | `pgorm-codegen` consumes DDL and generates Rust models without connecting to a database. Its existing [DDL fixtures](../pgorm-codegen/tests/sql) do not establish that every emitted type or query works natively. Generated models are subject to the same type and SQL limits above. |

Driver refusals carry no invented SQLSTATE. Engine errors retain their native
SQLSTATE and diagnostics. Command statements expose no internal placeholder
columns or rows; native serial/identity prerequisites may change their compiled
program while executing, after which the prepared handle is invalidated.
There is no SQL translation layer and no emulated successful unsupported call.

The [paired compatibility corpus](../tests/turso_compatibility_tests.rs) runs
equivalent operations against real PostgreSQL, a fresh native file and isolated
native memory. It checks scalar values, rich PostgreSQL types (`numeric`,
`uuid`, `json`, `jsonb`, `date`, `integer[]`, `text[]`), parameter inference,
metadata, counts, transactions (including `READ ONLY`), cancellation and
concurrent pool borrowers. Run it with a PostgreSQL `DATABASE_URL` configured:

```sh
cargo test -p pgorm --features turso --test it -- turso_compatibility_tests::
```

The [experimental CI lane](../.github/workflows/turso.yml) runs the existing
PostgreSQL suite in both feature states and the native suite with `turso` enabled.
The native [worker tests](../crates/pgorm-driver/src/native/worker/tests.rs)
also check row and byte backpressure, including oversized rows.

## Opening a pool

The existing Rust entry points accept a driver `Config` parsed from a
PostgreSQL connection string, a file path or `:memory:`:

```rust,no_run
use pgorm::Connection;

# async fn example() -> Result<(), Box<dyn std::error::Error>> {
let pool = pgorm::connect("./app.db".parse()?);
let connection = pool.get().await?;
let row = connection.query_one("SELECT 1", &[]).await?;
assert_eq!(row.get::<_, i32>(0), 1);
# Ok(())
# }
```

File opening requires the experimental `turso` Cargo feature. Parsing and pool
construction do no I/O; first acquisition opens the database, creates a client
and runs its creation hooks. Opening failures are acquisition errors. All
connections in one pool share the native database, including `:memory:`.
Separately constructed memory pools are isolated, including when their configs
were cloned. Repeated direct `Config::connect` calls on one retained native
config share its database; cloning that config copies settings and creates an
independent database owner. A cloned file configuration still names the same
file; an in-memory clone starts with its own empty database when opened.

`connect_with(config, NoTls, manager, build)` uses the existing `ManagerConfig`
and builder closure for tags, hooks, timeouts and statement-cache sizing.
PostgreSQL Clean recycling and notification-based cache invalidation are refused
before opening. Zero-capacity pools retain the ordinary lazy builder semantics.
A final native creation hook check refuses an open transaction, a closed client
or retained active work before lending the connection. Native
`pool.listener(...)` is explicitly unsupported.

PostgreSQL URLs and libpq key/value strings retain their parsing rules. Malformed
recognized PostgreSQL strings never fall back to creating a file. Explicit
relative (`./app.db`) and absolute paths can contain spaces or `=`; use a path
prefix when a filename resembles a libpq setting. `:memory:` selects an
independent in-memory target, with no file. Feature-disabled builds recognize
native targets and refuse them before opening.

Rust pool close rejects new borrowers and discards idle connections. Already
checked-out Rust connections remain usable until released. Python and JavaScript
pool close also cancels checked-out work and closes lent connections under the
bindings' lifecycle. Native worker destruction follows the driver lifecycle.

## Value codecs

| PostgreSQL type family | Parameter path | Result path |
| --- | --- | --- |
| `BOOL`, `INT2`, `INT4`, `INT8`, finite `FLOAT4`/`FLOAT8`, `TEXT`/`VARCHAR`/`BPCHAR`, `BYTEA` | Direct `ScalarCodec` -> `turso_core::Value` | Direct `ScalarCodec` -> PostgreSQL wire binary |
| `NUMERIC`, `UUID`, `JSON`, `JSONB`, `DATE`, `TIME`, `TIMETZ`, `TIMESTAMP`, `TIMESTAMPTZ`, `INTERVAL`, `INET`, `CIDR`, `MACADDR`, arrays, ranges, multiranges, enums, `NAME`, `"char"`, `OID`, `REGCLASS`, composites | PostgreSQL wire binary -> `Statement::bind_binary_at` (`typreceive`) | `turso_pg::value_binary` (`typsend`) -> PostgreSQL wire binary |
| Typed null of any supported type | `Value::Null` | Null with the prepared column's type |
| Domains (parameter), `UNKNOWN`, pseudo-types (`void`), pgvector `vector`, nonfinite floats (`NaN`/`Infinity`) | Explicitly refused before execution | Domains describe as their base type and typmod (matching PostgreSQL `RowDescription`); `UNKNOWN`, pseudo-types and untyped engine columns are refused |

The driver uses the shared binary `ToSql` and `FromSql` representations. Custom
codecs work when they accept a supported type and supply its binary format.
Text-format codecs, malformed payloads, out-of-range integers, nonfinite floats,
and conversions that would lose precision are refused. Nulls do not bypass type
validation, and empty text or bytes remain distinct from null.

## Metadata differences

At `0.9.0-pre.10`, Turso's PostgreSQL typer attaches a PostgreSQL `DialectType`
(`pg_type` OID and `typmod`) to every typed result column and infers parameter
types via `turso_pg::TextType::of_parameters`. Column types and type modifiers
(`Column::type_modifier`) match PostgreSQL's `RowDescription` across table
columns, casts, arithmetic (`1 + 2`, `i + 1`), aggregates (`count`, `sum`),
untyped `NULL` (`text`, matching PostgreSQL 10+), `pg_catalog`, and
`information_schema`.

Table OIDs and column attribute numbers (`Column::table_oid`,
`Column::column_id`) are not yet populated by Turso's embedded API and report
`None`. Native SQLSTATE and diagnostic fields are preserved where the engine
supplies them (`NOT NULL` violations report `table` and `column` without a
synthetic constraint name, matching PostgreSQL). Driver conversion and
unsupported-operation errors carry no fabricated SQLSTATE.

Rows own their binary payload and retain their prepared metadata. They remain
readable after the next native step, statement release or connection shutdown.
Native results do not fabricate pgwire messages or select a backend on each
cell read.

Prepared metadata is tied to the native compiler context. A schema or context
change invalidates the handle; `Error::is_statement_invalidated()` identifies
this refusal without a fabricated SQLSTATE. Discard that cached statement and
prepare it again for a later call. Invalidation can be detected after an engine
step, so this error does not prove that the operation had no effects and does
not authorize automatic retry.

Before a fresh prepare in autocommit mode, the driver synchronizes differing
local/shared schema handles with a native `SELECT 1`. This uses the ordinary
worker cancellation and cleanup path, runs only for that schema mismatch, and
does not add a query or reparse on cache hits.

## Parameters and execution

Native preparation supports both PostgreSQL contextual parameter inference
(through `prepare`, `query`, `execute`) and explicit declared parameter types
(through `prepare_typed`, `query_typed`, `execute_typed` backed by
`PgConnection::prepare_with_types`). Out-of-order parameter references
(`$2, $1`) map to their numbered slots during preparation. ORM-built queries
retain supported `Value` variants until native preparation, including typed
nulls, and use the existing connection-local cache keyed by SQL and ordered
parameter types. PostgreSQL does not resolve these hints or allocate their type
vector.

ORM integer hints are `INT2` for `TinyInt`/`SmallInt`, `INT4` for `Int`, and
`INT8` for `BigInt`/`Unsigned`/`BigUnsigned`. Values outside the selected
representation still fail the ordinary checked codec; a `u64` above `i64::MAX`
is refused. `String`/`Char` use `TEXT`, `Bytes` uses `BYTEA`, `Float`/`Double`
use `FLOAT4`/`FLOAT8`, `Json` uses `JSONB`, `Decimal` uses `NUMERIC`, `Uuid`
uses `UUID`, temporal variants use `DATE`/`TIME`/`TIMESTAMP`/`TIMESTAMPTZ`/
`INTERVAL`, `IpNetwork` uses `INET`, `MacAddress` uses `MACADDR`, and arrays,
ranges, and multiranges map to their corresponding PostgreSQL types. Unsupported
variants (`Vector` / `ArrayType::Vector`) fail with the parameter position
before execution.

Prepared calls accept one command. `batch_execute` runs a trusted script and
stops at failure; outside an explicit transaction, preceding completed
statements may remain committed. It does not provide PostgreSQL's implicit
script transaction. `execute` reports completed command counts, including the
returned row count for `SELECT` and `RETURNING` statements.

The pool cache discards a known-invalid native handle before using it again.
An invalidation delivered while polling a stream marks the shared statement,
so its next cache lookup prepares afresh. The failed operation is not replayed
automatically. Native SQLSTATE `0A000` is a server refusal, not evidence that
PostgreSQL's cached-plan retry is safe. A conversion or cardinality error after
stepping likewise does not prove that a write had no effects.

## Transactions and reuse

Default native transactions use the engine's snapshot isolation. The driver
builder and ORM also accept explicit `REPEATABLE READ` isolation and explicit
`READ ONLY` / `READ WRITE` access modes (writes inside a `READ ONLY`
transaction fail with SQLSTATE `25006`). `READ UNCOMMITTED`, `READ COMMITTED`,
`SERIALIZABLE`, `DEFERRABLE`, and `TransactionMode::Snapshot` are refused
before beginning a transaction.

Transactions and nested savepoints use the existing APIs. Commit and rollback
await native completion. A statement error can leave the native transaction
aborted even when the closure catches it: committing that closure rolls back
and reports `TransactionAborted`. An aborted savepoint rolls back to its
boundary, allowing the outer transaction to continue. The original refusal
and any additional rollback failure remain available to the caller.

Dropping a transaction queues rollback behind its preceding work. If the queue
cannot accept cleanup, cleanup fails, or a transaction end is abandoned with
an unknown outcome, the native client becomes unusable. Native Fast recycling
checks completed work and idle state without a query. A connection returned
with unfinished work, a retained active stream or an open transaction is
disposed rather than handed to another borrower. Verified recycling also
performs a native health operation; PostgreSQL's Clean session reset is
unsupported.

`ROLLBACK TO` changes the native preparation context even without DDL. The
worker marks affected prepared handles before returning the rollback result. If
drop cleanup is still queued, the ORM cache prepares the requested key after it
in FIFO order. Ordinary commits retain healthy cached statements, and no
executed write is retried to repair the cache.

Native SQLSTATEs remain diagnostic evidence. A cleanup failure prevents
transaction retry even if its primary error carries `40001` or `40P01`.
