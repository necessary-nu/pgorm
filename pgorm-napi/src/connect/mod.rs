//! Pools, connections, transactions, row streams, COPY and listeners, which
//! JavaScript holds as boxed handles and releases explicitly.
//!
//! A pool's connections live on the runtime; a JavaScript `Connection` owns
//! one checked out of it until `close`, and every operation takes it out of
//! its slot for the operation's length, so a second operation on it while one
//! is running is refused rather than queued or raced. An operation whose
//! outcome becomes unknown — aborted by its caller, or cut off by the pool
//! closing — discards the connection instead of returning it to the pool.
//! Nothing here waits on garbage collection to release a connection: closing
//! a handle releases it, and a handle that is collected unclosed releases
//! what it holds only as a backstop.

mod batch;
mod config;
mod copy;
pub(crate) use config::DIALECT;
mod hooks;
pub(crate) mod job;
mod listen;
pub(crate) mod metrics;
mod migrations;
mod pools;
pub(crate) mod stream;
mod transaction;

pub(crate) use transaction::TransactionHandle;

use crate::errors::FailureJs as _;
use std::{
    future::Future,
    ops::Deref,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use neon::{prelude::*, types::Finalize};
use pgorm::{
    Connection, ConnectionMut,
    metric::{InstrumentedPool, QueryBudget},
    pgorm_query::Mask,
    types::ToSql,
};
use pgorm_bindings::personal::ScrubbedSql;
use tokio_util::sync::CancellationToken;

use crate::{
    codec::Codec,
    errors::{Failure, Redactions, failure},
    params::{self, Param},
    rows::{self, Decoded},
    settle, statements,
    values::read,
};

use pgorm_bindings::Built;
use pgorm_bindings::Metrics;

pub(crate) fn export(cx: &mut ModuleContext) -> NeonResult<()> {
    cx.export_function("abortToken", abort_token)?;
    cx.export_function("abort", abort)?;
    cx.export_function("poolClose", pool_close)?;
    cx.export_function("poolClosed", pool_closed)?;
    cx.export_function("queryFingerprint", metrics::query_fingerprint)?;
    cx.export_function("poolAcquire", pool_acquire)?;
    cx.export_function("poolRun", pool_run)?;
    cx.export_function("connectionRun", connection_run)?;
    cx.export_function("connectionPing", connection_ping)?;
    cx.export_function("connectionClose", connection_close)?;
    cx.export_function("connectionCloseNow", connection_close_now)?;
    cx.export_function("connectionDiscard", connection_discard)?;
    cx.export_function("connectionClosed", connection_closed)?;
    hooks::export(cx)?;
    pools::export(cx)?;
    transaction::export(cx)?;
    stream::export(cx)?;
    copy::export(cx)?;
    listen::export(cx)?;
    job::export(cx)?;
    batch::export(cx)?;
    migrations::export(cx)?;
    Ok(())
}

/// A cancellation the caller's `AbortSignal` fires.
// [spec:pgorm:req:napi.cancellation+2]
#[derive(Debug, Clone)]
pub(crate) struct Abort(CancellationToken);

impl Finalize for Abort {}

fn abort_token(mut cx: FunctionContext) -> JsResult<JsBox<Abort>> {
    Ok(cx.boxed(Abort(CancellationToken::new())))
}

fn abort(mut cx: FunctionContext) -> JsResult<JsUndefined> {
    cx.argument::<JsBox<Abort>>(0)?.0.cancel();
    Ok(cx.undefined())
}

/// The abort token at `index`, if the caller passed one.
pub(crate) fn abort_argument(cx: &mut FunctionContext, index: usize) -> NeonResult<Abort> {
    match cx.argument_opt(index) {
        Some(value) if !value.is_a::<JsUndefined, _>(cx) && !value.is_a::<JsNull, _>(cx) => {
            Ok((**value.downcast_or_throw::<JsBox<Abort>, _>(cx)?).clone())
        }
        _ => Ok(Abort(CancellationToken::new())),
    }
}

impl Abort {
    /// `work`, or `Cancelled` once the caller aborts.
    pub(crate) async fn guard<T>(
        &self,
        work: impl Future<Output = Result<T, Failure>>,
    ) -> Result<T, Failure> {
        tokio::select! {
            biased;
            () = self.0.cancelled() => Err(Failure::Cancelled),
            outcome = work => outcome,
        }
    }

    pub(crate) fn token(&self) -> &CancellationToken {
        &self.0
    }
}

/// What a statement's result becomes in JavaScript.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Terminal {
    /// The affected-row count.
    Execute,
    /// Every row.
    All,
    /// Exactly one row.
    One,
    /// At most one row.
    Optional,
}

impl Terminal {
    fn read(cx: &mut FunctionContext, index: usize) -> NeonResult<Self> {
        let name = cx.argument::<JsString>(index)?.value(cx);
        match name.as_str() {
            "execute" => Ok(Self::Execute),
            "all" => Ok(Self::All),
            "one" => Ok(Self::One),
            "optional" => Ok(Self::Optional),
            _ => cx.throw_type_error("unknown result terminal"),
        }
    }
}

/// A statement and its bound parameters, ready to run anywhere, and whether
/// its rows read as tagged values.
#[derive(Debug)]
pub(crate) struct Statement {
    pub(crate) terminal: Terminal,
    sql: String,
    params: Vec<Param>,
    tagged: bool,
    masked_columns: Vec<(String, Mask)>,
}

/// Optional masked columns `[[columnName, "personal" | "classified" | "redacted"], ...]`
/// at argument `index`, for scrubbing PostgreSQL errors and metrics hooks
/// (`[spec:pgorm:req:bindings.personal-masking]`).
fn masks_argument(cx: &mut FunctionContext, index: usize) -> NeonResult<Vec<(String, Mask)>> {
    let Some(val) = cx.argument_opt(index) else {
        return Ok(Vec::new());
    };
    if val.is_a::<JsUndefined, _>(cx) || val.is_a::<JsNull, _>(cx) {
        return Ok(Vec::new());
    }
    let arr = val.downcast_or_throw::<JsArray, _>(cx)?;
    let mut out = Vec::with_capacity(arr.len(cx) as usize);
    for entry in arr.to_vec(cx)? {
        let pair = entry.downcast_or_throw::<JsArray, _>(cx)?;
        let col = pair.get::<JsString, _, _>(cx, 0)?.value(cx);
        let kind = pair.get::<JsString, _, _>(cx, 1)?.value(cx);
        let mask = match kind.as_str() {
            "personal" => Mask::Personal,
            "classified" => Mask::Classified,
            "redacted" => Mask::Redacted,
            _ => return cx.throw_type_error("unknown mask kind"),
        };
        out.push((col, mask));
    }
    Ok(out)
}

impl Statement {
    /// The terminal, statement text, parameters and `tagged` at `index`
    /// onwards, with no masked columns.
    pub(crate) fn read(cx: &mut FunctionContext, index: usize) -> NeonResult<Self> {
        Self::read_with_masks(cx, index, usize::MAX)
    }

    /// The terminal, statement text, parameters and `tagged` at `index`
    /// onwards, plus optional masked columns at `masks_index`.
    pub(crate) fn read_with_masks(
        cx: &mut FunctionContext,
        index: usize,
        masks_index: usize,
    ) -> NeonResult<Self> {
        let terminal = Terminal::read(cx, index)?;
        let (sql, params) = sql_and_params(cx, index + 1)?;
        let tagged = cx.argument::<JsBoolean>(index + 3)?.value(cx);
        let masked_columns = masks_argument(cx, masks_index)?;
        Ok(Self {
            terminal,
            sql,
            params,
            tagged,
            masked_columns,
        })
    }

    /// Run on `db`, a connection or a transaction, and decode the result.
    /// A cardinality the terminal does not admit is a `DecodeError`, decided
    /// after the query and never in place of a database or decode failure.
    // [spec:pgorm:req:bindings.results+3]
    // [spec:pgorm:req:bindings.personal-masking]
    pub(crate) async fn run<C>(self, db: &C, secrets: &Redactions) -> Result<Outcome, Failure>
    where
        C: ConnectionMut + ?Sized,
    {
        #[cfg(feature = "turso")]
        let base_sql = pgorm::ValueSql::mapped(&self.sql, &self.params, Param::native_value);
        #[cfg(feature = "turso")]
        let sql_ref = &base_sql;
        #[cfg(not(feature = "turso"))]
        let sql_ref = &self.sql;
        let bound: Vec<&(dyn ToSql + Sync)> = self
            .params
            .iter()
            .map(|param| param as &(dyn ToSql + Sync))
            .collect();
        let redacted_params: Vec<pgorm::ValueHolder> = self
            .params
            .iter()
            .filter_map(|param| match param {
                Param::Value(holder) if holder.0.contains_redacted() => {
                    Some(pgorm::ValueHolder(holder.0.clone()))
                }
                _ => None,
            })
            .collect();
        let needs_scrub = !redacted_params.is_empty() || !self.masked_columns.is_empty();
        if self.terminal == Terminal::Execute {
            let res = if needs_scrub {
                let scrubbed = ScrubbedSql::new(sql_ref, &redacted_params, &self.masked_columns);
                db.execute(&scrubbed, &bound).await
            } else {
                db.execute(sql_ref, &bound).await
            };
            return res
                .map(Outcome::Count)
                .map_err(|error| failure(&error, secrets));
        }
        let rows = if needs_scrub {
            let scrubbed = ScrubbedSql::new(sql_ref, &redacted_params, &self.masked_columns);
            db.query_all(&scrubbed, &bound).await
        } else {
            db.query_all(sql_ref, &bound).await
        }
        .map_err(|error| failure(&error, secrets))?;
        let expected = match self.terminal {
            // [spec:pgorm:req:bindings.row-count]
            Terminal::One if rows.len() != 1 => "exactly one row",
            Terminal::Optional if rows.len() > 1 => "at most one row",
            _ => "",
        };
        if !expected.is_empty() {
            return Err(Failure::Decode(format!(
                "expected {expected}, received {}",
                rows.len()
            )));
        }
        rows::decode(&rows, self.tagged).map(Outcome::Rows)
    }
}

/// The statement at `index` and its parameters at `index + 1`: SQL text and
/// the values it binds, or a statement JavaScript built, which carries its
/// own and is built here exactly as `inspect()` builds it.
// [spec:pgorm:req:bindings.statements]
pub(crate) fn sql_and_params(
    cx: &mut FunctionContext,
    index: usize,
) -> NeonResult<(String, Vec<Param>)> {
    let sql = cx.argument::<JsValue>(index)?;
    if let Ok(node) = sql.downcast::<JsBox<statements::Node>, _>(cx) {
        let (sql, values) = statements::compile(cx, &node)?;
        if sql.contains('\0') {
            return read::refuse(cx, "statement text cannot contain NUL");
        }
        let params = values
            .0
            .into_iter()
            .map(|value| Param::Value(pgorm::ValueHolder(value)))
            .collect();
        return Ok((sql, params));
    }
    let sql = read::sql(cx, sql)?;
    let values = cx.argument::<JsArray>(index + 1)?;
    let codec = Codec::get(cx)?;
    let params = params::read(cx, codec, values)?;
    Ok((sql, params))
}

/// A statement's result: a count, or decoded rows.
#[derive(Debug)]
pub(crate) enum Outcome {
    Count(u64),
    Rows(Decoded),
}

impl Outcome {
    /// `execute`'s count as a number, exact; the rows as `rows::to_js` gives
    /// them.
    pub(crate) fn into_js<'cx>(self, cx: &mut Cx<'cx>) -> JsResult<'cx, JsValue> {
        match self {
            Self::Count(count) => {
                #[allow(clippy::cast_precision_loss)]
                if count > (1 << 53) - 1 {
                    let error = Failure::Decode(format!(
                        "{count} rows is past the integers a number holds exactly"
                    ))
                    .into_js(cx)?;
                    return cx.throw(error);
                }
                #[allow(clippy::cast_precision_loss)]
                Ok(cx.number(count as f64).upcast())
            }
            Self::Rows(decoded) => rows::to_js(cx, decoded),
        }
    }
}

/// A pool, shared by the JavaScript `Pool` and every connection it lent.
pub(crate) type PoolState = pgorm_bindings::PoolState;
/// One connection a pool lent.
pub(crate) type ConnectionState = pgorm_bindings::ConnectionState;
/// A connection taken out of its slot for one operation.
pub(crate) type Operation = pgorm_bindings::Operation;
pub(crate) use pgorm_bindings::Held;

/// A pool as a JavaScript `Pool` holds it: its state, which every
/// instrumented pool wrapping it shares, and for an instrumented pool,
/// pgorm's wrapper around it, which every connection it lends is checked out
/// through.
#[derive(Debug, Clone)]
pub(crate) struct Lender {
    pub(crate) state: Arc<PoolState>,
    pub(crate) metered: Option<InstrumentedPool<Metrics>>,
    pub(crate) budget: Option<QueryBudget>,
    pub(crate) detached: Arc<AtomicBool>,
}

impl Deref for Lender {
    type Target = PoolState;

    fn deref(&self) -> &PoolState {
        &self.state
    }
}

impl Lender {
    /// The pool `built` holds, lending its connections plain.
    fn new(built: Built) -> Self {
        Self {
            state: PoolState::new(built, (), config::DIALECT),
            metered: None,
            budget: None,
            detached: Arc::new(AtomicBool::new(false)),
        }
    }

    pub(crate) fn ensure_attached(&self) -> Result<(), Failure> {
        if self.detached.load(Ordering::SeqCst) {
            Err(Failure::Lifecycle(
                "the budgeted pool scope is closed".to_owned(),
            ))
        } else {
            Ok(())
        }
    }

    /// A connection, within the acquire budget, unless the pool closes
    /// first.
    async fn get(&self) -> Result<Held, Failure> {
        self.ensure_attached()?;
        self.state.acquire(self.metered.as_ref()).await
    }
}

/// The JavaScript `Pool`'s native half.
#[derive(Debug)]
pub(crate) struct PoolHandle(pub(crate) Lender);

impl Finalize for PoolHandle {}

/// The JavaScript `Connection`'s native half. Collected unclosed, it
/// returns its connection to the pool if the connection is idle, and leaves
/// alone one an operation still holds, which goes back when that operation's
/// last reference to it is gone: collection never cuts work short.
#[derive(Debug)]
pub(crate) struct ConnectionHandle {
    pub(crate) state: Arc<ConnectionState>,
    pub(crate) budget: Option<QueryBudget>,
    pub(crate) detached: Arc<AtomicBool>,
    pub(crate) owned: bool,
}

impl ConnectionHandle {
    pub(crate) fn new(state: Arc<ConnectionState>, budget: Option<QueryBudget>) -> Self {
        Self {
            state,
            budget,
            detached: Arc::new(AtomicBool::new(false)),
            owned: true,
        }
    }

    pub(crate) fn budgeted(state: Arc<ConnectionState>, budget: QueryBudget) -> Self {
        Self {
            state,
            budget: Some(budget),
            detached: Arc::new(AtomicBool::new(false)),
            owned: false,
        }
    }

    pub(crate) fn ensure_attached(&self) -> Result<(), Failure> {
        if self.detached.load(Ordering::SeqCst) {
            Err(Failure::Lifecycle(
                "the budgeted connection scope is closed".to_owned(),
            ))
        } else {
            Ok(())
        }
    }
}

impl Finalize for ConnectionHandle {}

impl Drop for ConnectionHandle {
    fn drop(&mut self) {
        if self.owned {
            self.state.abandon();
        }
    }
}

fn pool<'cx>(cx: &mut FunctionContext<'cx>) -> NeonResult<Lender> {
    Ok(cx.argument::<JsBox<PoolHandle>>(0)?.0.clone())
}

type ConnHandleParts = (
    Arc<ConnectionState>,
    Option<QueryBudget>,
    Result<(), Failure>,
);

fn connection_handle<'cx>(cx: &mut FunctionContext<'cx>) -> NeonResult<ConnHandleParts> {
    let handle = cx.argument::<JsBox<ConnectionHandle>>(0)?;
    Ok((
        handle.state.clone(),
        handle.budget.clone(),
        handle.ensure_attached(),
    ))
}

fn connection<'cx>(cx: &mut FunctionContext<'cx>) -> NeonResult<Arc<ConnectionState>> {
    Ok(cx.argument::<JsBox<ConnectionHandle>>(0)?.state.clone())
}

/// `poolClose(pool)`: refuse new work, cancel what runs, and resolve once
/// every lent connection is released.
// [spec:pgorm:req:bindings.connections+5]
fn pool_close(mut cx: FunctionContext) -> JsResult<JsPromise> {
    let closed = pool(&mut cx)?.close_now();
    settle::promise(
        &mut cx,
        async move {
            closed.released().await;
            Ok(())
        },
        |cx, ()| Ok(cx.undefined().upcast()),
    )
}

fn pool_closed(mut cx: FunctionContext) -> JsResult<JsBoolean> {
    let lender = pool(&mut cx)?;
    let closed = lender.detached.load(Ordering::SeqCst) || lender.closed.is_cancelled();
    Ok(cx.boolean(closed))
}

/// `poolAcquire(pool, abort)`: a connection of the caller's own, until it
/// closes it.
// [spec:pgorm:req:bindings.connections+5]
fn pool_acquire(mut cx: FunctionContext) -> JsResult<JsPromise> {
    let state = pool(&mut cx)?;
    if let Err(failure) = state.ensure_attached() {
        return settle::rejected(&mut cx, failure);
    }
    let abort = abort_argument(&mut cx, 1)?;
    let budget = state.budget.clone();
    let work = async move { abort.guard(state.state.lend(state.metered.as_ref())).await };
    settle::promise(&mut cx, work, move |cx, lent| {
        Ok(cx.boxed(ConnectionHandle::new(lent, budget)).upcast())
    })
}

/// `poolRun(pool, terminal, sql, params, tagged, abort)`: a statement on a
/// connection the pool lends for it alone. Aborted, or cut off by the pool
/// closing, the connection is discarded rather than returned.
// [spec:pgorm:req:bindings.connections+5]
fn pool_run(mut cx: FunctionContext) -> JsResult<JsPromise> {
    let state = pool(&mut cx)?;
    if let Err(failure) = state.ensure_attached() {
        return settle::rejected(&mut cx, failure);
    }
    let statement = Statement::read_with_masks(&mut cx, 1, 6)?;
    let abort = abort_argument(&mut cx, 5)?;
    let budget = state.budget.clone();
    let work = async move {
        on_pool(&state, &abort, async |db| {
            let base = db.database();
            let exec = match &budget {
                Some(b) => pgorm_bindings::Database::Budgeted(&base, b),
                None => base,
            };
            statement.run(&exec, &state.secrets).await
        })
        .await
    };
    settle::promise(&mut cx, work, |cx, outcome| outcome.into_js(cx))
}

/// Run `work` on a connection the pool lends for it alone, returned to the
/// pool once `work` finishes. Aborted, or cut off by the pool closing, the
/// connection is discarded rather than returned, its state unknown.
pub(crate) async fn on_pool<T, W>(pool: &Lender, abort: &Abort, work: W) -> Result<T, Failure>
where
    W: AsyncFnOnce(&mut Held) -> Result<T, Failure>,
{
    pool.ensure_attached()?;
    pool.state
        .run(pool.metered.as_ref(), abort.token(), work)
        .await
}

/// Run `work` on the connection `operation` took from its slot — taken on
/// the JavaScript thread as the operation was called, so operations are
/// refused in the order JavaScript started them — failing when the
/// connection or pool closes or the caller aborts, in which case the
/// connection is discarded.
pub(crate) async fn on_connection<T, W>(
    operation: Operation,
    abort: &Abort,
    work: W,
) -> Result<T, Failure>
where
    W: AsyncFnOnce(&mut Held) -> Result<T, Failure>,
{
    ConnectionState::run(operation, abort.token(), work).await
}

/// `connectionRun(connection, terminal, sql, params, tagged, abort)`.
// [spec:pgorm:req:bindings.connections+5]
fn connection_run(mut cx: FunctionContext) -> JsResult<JsPromise> {
    let (state, budget, attached) = connection_handle(&mut cx)?;
    if let Err(failure) = attached {
        return settle::rejected(&mut cx, failure);
    }
    let statement = Statement::read_with_masks(&mut cx, 1, 6)?;
    let abort = abort_argument(&mut cx, 5)?;
    let secrets = state.pool.secrets.clone();
    let operation = match Operation::begin(state) {
        Ok(operation) => operation,
        Err(failure) => return settle::rejected(&mut cx, failure),
    };
    let work = async move {
        on_connection(operation, &abort, async |db| {
            let base = db.database();
            let exec = match &budget {
                Some(b) => pgorm_bindings::Database::Budgeted(&base, b),
                None => base,
            };
            statement.run(&exec, &secrets).await
        })
        .await
    };
    settle::promise(&mut cx, work, |cx, outcome| outcome.into_js(cx))
}

/// `connectionPing(connection, abort)`: whether the server answers.
fn connection_ping(mut cx: FunctionContext) -> JsResult<JsPromise> {
    let (state, budget, attached) = connection_handle(&mut cx)?;
    if let Err(failure) = attached {
        return settle::rejected(&mut cx, failure);
    }
    let abort = abort_argument(&mut cx, 1)?;
    let secrets = state.pool.secrets.clone();
    let operation = match Operation::begin(state) {
        Ok(operation) => operation,
        Err(failure) => return settle::rejected(&mut cx, failure),
    };
    let work = async move {
        on_connection(operation, &abort, async |db| {
            let base = db.database();
            let exec = match &budget {
                Some(b) => pgorm_bindings::Database::Budgeted(&base, b),
                None => base,
            };
            let row = exec
                .query_one("SELECT TRUE", &[])
                .await
                .map_err(|error| failure(&error, &secrets))?;
            row.try_get::<_, bool>(0)
                .map_err(|error| failure(&pgorm::Error::Postgres(error), &secrets))
        })
        .await
    };
    settle::promise(&mut cx, work, |cx, alive| Ok(cx.boolean(alive).upcast()))
}

/// `connectionClose(connection)`: return the connection to the pool, or, if
/// a transaction or stream holds it, end that and discard it; resolves once
/// it is released.
// [spec:pgorm:req:bindings.connections+5]
// [spec:pgorm:req:napi.lifecycle+3]
fn connection_close(mut cx: FunctionContext) -> JsResult<JsPromise> {
    let state = connection(&mut cx)?;
    state.close_now();
    settle::promise(
        &mut cx,
        async move {
            state.released().await;
            Ok(())
        },
        |cx, ()| Ok(cx.undefined().upcast()),
    )
}

/// `connectionCloseNow(connection)`: close the connection, returning it to
/// its pool on this thread if no operation holds it, and say whether it did;
/// `connectionClose` waits for one an operation holds.
// [spec:pgorm:req:bindings.streams+3]
fn connection_close_now(mut cx: FunctionContext) -> JsResult<JsBoolean> {
    let released = connection(&mut cx)?.close_now();
    Ok(cx.boolean(released))
}

/// `connectionDiscard(connection)`: close the connection and discard it, as
/// `DatabaseConnection::discard` does, so the pool opens a fresh one in its
/// place; resolves once it is released.
// [spec:pgorm:req:bindings.connections+5]
fn connection_discard(mut cx: FunctionContext) -> JsResult<JsPromise> {
    let state = connection(&mut cx)?;
    state.discard_now();
    settle::promise(
        &mut cx,
        async move {
            state.discarded().await;
            Ok(())
        },
        |cx, ()| Ok(cx.undefined().upcast()),
    )
}

fn connection_closed(mut cx: FunctionContext) -> JsResult<JsBoolean> {
    let handle = cx.argument::<JsBox<ConnectionHandle>>(0)?;
    let closed = handle.detached.load(Ordering::SeqCst) || handle.state.is_closed();
    Ok(cx.boolean(closed))
}
