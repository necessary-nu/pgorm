# Typed DB functions and SECURITY DEFINER doors

Applications that enforce tenant boundaries, ledger invariants, or privileged
state transitions inside PostgreSQL often expose dozens or hundreds of
`SECURITY DEFINER` doors alongside `SECURITY INVOKER` scalar and table
functions. Calling them with raw SQL leaves parameter count, parameter types,
return decoding, `Redacted<T>` scrubbing, read-only safety, and `ScopeContext`
enforcement unchecked until runtime.

pgorm provides the [`function`](crate::function) attribute macro
(`#[pgorm::function]`), [`db_fn`](crate::db_fn) (`pgorm::db_fn!`), and
[`pgorm_codegen::functions_from_sql`] so every stored function or door has
compile-time parameter/return checking and integrates with `Connection` vs
`ConnectionMut`, `ScopeContext`, `Redacted<T>`, `QueryBudget`, and `ReadBatch`.

## Declaring and calling typed functions (`reads`, `writes`, `Redacted<T>`, `ScopeContext`, `RETURNS TABLE`)

Access defaults to `writes` (`C: ConnectionMut`), so an unannotated `VOLATILE`
or `SECURITY DEFINER` door can never run on a read-only handle. Mark read-only
functions `reads` to accept any `C: Connection` (including
[`ReadOnlyConnection`](crate::ReadOnlyConnection)) and compose with
[`ReadBatch::call_function`](crate::ReadBatch::call_function):

```rust
# use pgorm_guide_support::notes::{CompanyId, Member, UserId};
# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let scratch = pgorm_guide_support::Scratch::empty("dbfn_doors").await;
# let db = scratch.pool.get().await?;
use pgorm::entity::prelude::*;
use pgorm::Redacted;

db.batch_execute(
    "CREATE FUNCTION guide_add(a integer, b integer) RETURNS integer
       LANGUAGE sql IMMUTABLE AS $$ SELECT a + b $$;
     CREATE FUNCTION guide_rotate_secret(
       p_company_id bigint, p_user_id bigint, p_secret text
     ) RETURNS text LANGUAGE plpgsql SECURITY DEFINER AS $$
     BEGIN
       IF p_secret = 'bad-secret-value' THEN
         RAISE EXCEPTION 'rejected secret %', p_secret;
       END IF;
       RETURN p_company_id::text || ':' || COALESCE(p_user_id::text, 'all');
     END; $$;
     CREATE FUNCTION guide_items(p_company_id bigint)
       RETURNS TABLE(id integer, label text) LANGUAGE sql STABLE AS $$
       SELECT 1::integer AS id, ('item-' || p_company_id::text) AS label
     $$;",
)
.await?;

#[derive(Debug, PartialEq, pgorm::FromQueryResult)]
struct ItemRow {
    id: i32,
    label: String,
}

#[pgorm::function(name = "guide_add", reads, returns = "scalar")]
fn guide_add(a: i32, b: i32) -> i32 {}

#[pgorm::function(name = "guide_rotate_secret", returns = "scalar")]
fn guide_rotate_secret(
    #[pgorm(scope)] company_id: CompanyId,
    #[pgorm(scope)] user_id: Option<UserId>,
    secret: Redacted<String>,
) -> String {}

#[pgorm::function(name = "guide_items", reads, returns = "rows")]
fn guide_items(#[pgorm(scope)] company_id: CompanyId) -> Vec<ItemRow> {}

// Read-only functions accept `ReadOnlyConnection` handles.
let ro = db.read_only();
assert_eq!(guide_add::call(&ro, 20, 22).await?, 42);

// Scoped functions expose only `call_for` / `prepare_for`.
let cx = Member {
    company: CompanyId(7),
    user: UserId(10),
};
let ok = guide_rotate_secret::call_for(
    &db,
    &cx,
    Redacted::new("good-secret".to_owned()),
)
.await?;
assert_eq!(ok, "7:10");

// `Redacted<T>` arguments are scrubbed from errors and metrics.
let err = guide_rotate_secret::call_for(
    &db,
    &cx,
    Redacted::new("bad-secret-value".to_owned()),
)
.await
.unwrap_err();
assert!(!err.to_string().contains("bad-secret-value"));

// `RETURNS TABLE(...)` rows decode directly into `FromQueryResult` structs.
let items = guide_items::call_for(&ro, &cx).await?;
assert_eq!(
    items,
    vec![ItemRow {
        id: 1,
        label: "item-7".to_owned()
    }]
);

// Wire-pipelined `ReadBatch` batches `reads` functions in one round trip.
let (mut results, (sum_h, items_h)) = ro
    .pipeline_reads(|batch| {
        let a = batch.call_function(guide_add::prepare(3, 4));
        let b = batch.call_function(guide_items::prepare_for(&cx));
        (a, b)
    })
    .await?;
assert_eq!(results.take(sum_h)?, 7);
assert_eq!(results.take(items_h)?.len(), 1);
# drop(db);
# scratch.finish().await;
# Ok(())
# }
```

## Generating bindings from DDL (`functions_from_sql`)

`pgorm_codegen::functions_from_sql` parses `CREATE [OR REPLACE] FUNCTION`
statements with `pgsql-syntax` and emits formatted Rust modules with
`#[pgorm::function(...)]` bindings and `FromQueryResult` row structs.
`IMMUTABLE` and `STABLE` functions become `reads`; `VOLATILE` functions become
`writes` unless listed in `FunctionWriterContext::allow_read_only`:

```rust
use pgorm_codegen::{FunctionWriterContext, functions_from_sql};

const DDL: &str = r#"
CREATE FUNCTION app.fetch_balance(p_company_id bigint, p_token text)
RETURNS TABLE(account_id bigint, balance bigint)
LANGUAGE sql
SECURITY DEFINER
AS $$ SELECT 1::bigint, 100::bigint $$;
"#;

let ctx = FunctionWriterContext::new()
    .allow_read_only("app.fetch_balance")
    .scope_param("app.fetch_balance", "p_company_id", "CompanyId")
    .redact_param("app.fetch_balance", "p_token");

let output = functions_from_sql(DDL, &ctx)?;
let code = &output.files[0].content;
assert!(code.contains("struct AppFetchBalanceRow"));
assert!(code.contains("reads"));
assert!(code.contains("Redacted"));
# Ok::<_, pgorm_codegen::Error>(())
```

## Native Turso boundary

Native Turso has no PostgreSQL stored function or `SECURITY DEFINER` runtime.
Executing any typed DB function (`#[pgorm::function]` / `db_fn!` /
`DbFunctionCall`) against a native Turso connection refuses explicitly before
execution rather than falling back or inventing a SQLSTATE. See
[`docs/turso.md`](../../turso.md) and
[`docs/turso-compatibility.md`](../../turso-compatibility.md).
