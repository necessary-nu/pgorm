use std::{collections::BTreeMap, sync::Arc};

use super::connection::private::Sealed;
use super::{
    copy::refuse_copy_statement,
    drive, rolled_back,
    sealed::{Close, Handle, OpenReadOnly, ReadOnlyMode, TOKEN},
};
use crate::{
    Connection, ConnectionMut, ReadOnlyTransaction, RetryableError, RunsOn, SqlText,
    TransactionError, error::*,
};
use deadpool::Status;
use pgorm_driver::{
    IsolationLevel, RowStream,
    error::SqlState,
    types::{BorrowToSql, ToSql},
};
use pgorm_pool::{Object, Pool, Transaction};

// [spec:pgorm:req:turso.parameters] native types are resolved once and retained as the cache key
// [spec:pgorm:req:conn.pool.statement-cache.invalidate+6] native invalidation never replays the operation
#[cfg(feature = "turso")]
macro_rules! cached_native {
    ($owner:expr, $statement:expr, $sql:expr, |$prepared:ident| $call:expr) => {
        if $owner.is_turso() {
            let types = Sealed::native_parameter_types($statement)?;
            let cached = $owner.prepare_typed_cached($sql, &types).await?;
            let outcome = {
                let $prepared = &cached;
                $call
            };
            if let Err(error) = &outcome
                && error.is_statement_invalidated()
            {
                $owner.statement_cache.remove_invalidated($sql, &types);
            }
            // Native invalidation may be detected after an engine step. An
            // eviction does not establish that replaying a write is safe.
            return outcome
                .map_err(|error| Sealed::scrub_error($statement, Error::Postgres(error)));
        }
    };
}

/// Run a statement against the connection's statement cache, re-preparing it
/// and running it again once if PostgreSQL rejects the cached plan.
///
/// `$owner` is the pooled client holding the cache. Every statement carries its
/// SQL text (`conn.sql-text`), so every one is resolved through the cache and
/// each SQL/type key is parsed once per connection rather than once per call.
///
/// `$call` is expanded twice, once per attempt, so it must be replayable: only
/// the methods whose parameters are a reusable `&[&dyn ToSql]` slice can use
/// this macro, and only outside a transaction — see [`cached_evict`] for why an
/// open transaction takes the other one.
// [spec:pgorm:req:conn.pool.statement-cache.invalidate+6]    evict, re-prepare, retry once
macro_rules! cached_retry {
    ($owner:expr, $statement:expr, |$prepared:ident| $call:expr) => {{
        let owner = $owner;
        let sql = $statement.sql_text();
        refuse_copy_statement(sql)?;
        #[cfg(feature = "turso")]
        cached_native!(owner, $statement, sql, |$prepared| $call);
        let cached = owner
            .prepare_cached(sql)
            .await
            .map_err(|error| Sealed::scrub_error($statement, Error::Postgres(error)))?;
        let outcome = {
            let $prepared = &cached;
            $call
        };

        match outcome {
            Err(error) if is_stale_cached_plan(&error) => {
                drop(owner.statement_cache.remove(sql, &[]));
                let reprepared = owner
                    .prepare_cached(sql)
                    .await
                    .map_err(|error| Sealed::scrub_error($statement, Error::Postgres(error)))?;
                let $prepared = &reprepared;
                $call.map_err(|error| Sealed::scrub_error($statement, Error::Postgres(error)))
            }
            outcome => {
                outcome.map_err(|error| Sealed::scrub_error($statement, Error::Postgres(error)))
            }
        }
    }};
}

/// [`cached_retry`] without the second attempt: a rejected plan is evicted, so
/// the next call re-prepares, and the error is returned exactly as it came.
///
/// Two callers need this, for unrelated reasons.
///
/// `execute_raw` and `query_raw` take an `IntoIterator` consumed by the first
/// attempt, which is not `Clone` and cannot be held across a retry without a
/// `Send` bound `Connection` does not carry, so the recovery is one call
/// later rather than absent.
///
/// Every method on a [`DatabaseTransaction`] needs it because the rejected plan
/// has already aborted the transaction. The re-prepare would fail with `25P02`,
/// *current transaction is aborted*, and returning that would replace the
/// caller's actionable error with a consequence of pgorm's own retry. Recovery
/// inside a transaction belongs to whoever owns the transaction's boundary: the
/// eviction guarantees their next attempt prepares afresh.
// [spec:pgorm:req:conn.pool.statement-cache.invalidate+6]    evict without a retry
macro_rules! cached_evict {
    ($owner:expr, $statement:expr, |$prepared:ident| $call:expr) => {{
        let owner = $owner;
        let sql = $statement.sql_text();
        refuse_copy_statement(sql)?;
        #[cfg(feature = "turso")]
        cached_native!(owner, $statement, sql, |$prepared| $call);
        let cached = owner
            .prepare_cached(sql)
            .await
            .map_err(|error| Sealed::scrub_error($statement, Error::Postgres(error)))?;
        let outcome = {
            let $prepared = &cached;
            $call
        };

        if let Err(error) = &outcome
            && is_stale_cached_plan(error)
        {
            drop(owner.statement_cache.remove(sql, &[]));
            tracing::debug!(sql, "cached plan rejected; evicted without a retry");
        }

        outcome.map_err(|error| Sealed::scrub_error($statement, Error::Postgres(error)))
    }};
}

/// Whether PostgreSQL refused to run a plan because the statement it was built
/// for no longer produces the result it was described as producing.
///
/// The server reports it as SQLSTATE `0A000`, which is also its generic
/// *feature not supported*. Nothing distinguishes the two but the message text,
/// which is localized, so a statement rejected on its own merits is treated the
/// same way: outside a transaction it is retried once and fails identically, at
/// the cost of one round trip on a call that was already failing, and inside
/// one it costs an eviction that makes the next call parse the text again.
// [spec:pgorm:req:conn.pool.statement-cache.invalidate+6]    the SQLSTATE that means "re-prepare"
fn is_stale_cached_plan(error: &pgorm_driver::Error) -> bool {
    error.code() == Some(&SqlState::FEATURE_NOT_SUPPORTED)
}

/// Handle a database connection depending on the backend enabled by the feature
/// flags. This creates a database pool.
// [spec:pgorm:req:conn.pool.no-conn-trait+1]
#[derive(Debug, Clone)]
#[repr(transparent)]
#[doc(alias = "DbConn")]
pub struct DatabasePool(pub(crate) Pool);

/// A set of [`DatabasePool`]s keyed by their tags, as built by
/// [`connect_multi_with_builder`](crate::connect_multi_with_builder).
///
/// Which pool a statement runs on is the caller's choice, made by tag:
/// nothing here balances load across the pools or falls back from one to
/// another.
// [spec:pgorm:sem:conn.pool.multi+5]    tag-keyed accessor surface
#[derive(Debug, Clone)]
pub struct DatabaseMultiPool(pub(crate) BTreeMap<String, DatabasePool>);

impl DatabaseMultiPool {
    /// The pool tagged `tag`, or `None` if no pool carries that tag.
    pub fn get(&self, tag: &str) -> Option<&DatabasePool> {
        self.0.get(tag)
    }

    /// Every pool with its tag, in the tags' order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &DatabasePool)> {
        self.0.iter().map(|(tag, pool)| (tag.as_str(), pool))
    }

    /// The current [`Status`] of every pool, keyed by tag.
    pub fn status(&self) -> BTreeMap<&str, Status> {
        self.iter()
            .map(|(tag, pool)| (tag, pool.status()))
            .collect()
    }

    /// [`DatabasePool::close`] every pool.
    pub fn close(&self) {
        self.0.values().for_each(DatabasePool::close);
    }
}

// [spec:pgorm:sem:conn.pool.get+1]
impl DatabasePool {
    /// Take a connection from the pool, waiting for one to become available.
    pub async fn get(&self) -> Result<DatabaseConnection, Error> {
        let conn = Pool::get(&self.0).await?;
        Ok(DatabaseConnection(conn))
    }

    /// The tag this pool was built with, or its generated `default-N` tag.
    pub fn tag(&self) -> Arc<String> {
        self.0.manager().tag()
    }

    /// A snapshot of the pool's size and how many connections are in use.
    pub fn status(&self) -> Status {
        self.0.status()
    }
}

/// A connection checked out of a [`DatabasePool`], returned to the pool on drop.
#[derive(Debug)]
pub struct DatabaseConnection(pub(crate) Object);

/// How [`DatabaseConnection::transaction_with`] opens its transaction: one
/// `START TRANSACTION` carrying the clauses the mode selects.
///
/// The closure's handle is a [`DatabaseTransaction`] in every mode, so under
/// [`ReadOnly`](Self::ReadOnly) and [`Snapshot`](Self::Snapshot) it offers
/// writes the server refuses when they are sent (SQLSTATE `25006`). Those two
/// are for code that serves statements it does not know until they arrive,
/// as a language binding does. A program whose statements are pgorm's opens
/// the same transactions with
/// [`read_only_transaction`](DatabaseConnection::read_only_transaction) and
/// [`snapshot`](DatabaseConnection::snapshot), whose handle is a
/// [`ReadOnlyTransaction`] that runs no write.
// [spec:pgorm:req:conn.tx+8]    transaction configuration
#[derive(Debug, Clone, Copy, Default)]
#[doc(alias = "AccessMode")]
pub enum TransactionMode {
    /// Inherit the session defaults: `START TRANSACTION` with no clause, the
    /// same transaction [`Transact::transaction`] opens.
    ///
    /// [`Transact::transaction`]: crate::Transact::transaction
    #[default]
    Default,
    /// `READ WRITE`, emitted explicitly so it overrides a session running
    /// under `SET default_transaction_read_only = on`.
    ReadWrite {
        /// `ISOLATION LEVEL <level>`; `None` inherits the session default.
        isolation: Option<IsolationLevel>,
    },
    /// `READ ONLY`, the server refusing each write the handle sends.
    ReadOnly {
        /// `ISOLATION LEVEL <level>`; `None` inherits the session default.
        isolation: Option<IsolationLevel>,
    },
    /// `ISOLATION LEVEL SERIALIZABLE, READ ONLY, DEFERRABLE`, the one
    /// combination in which PostgreSQL honours `DEFERRABLE`: opening it may
    /// wait until a snapshot is safe, after which no serialization failure
    /// can end it.
    Snapshot,
}

/// A parent a configured transaction opens on: a [`DatabaseConnection`], and
/// the metrics layer's [`InstrumentedConnection`](crate::metric::InstrumentedConnection)
/// around one, whose handle reports its statements and its ending. A
/// savepoint takes no mode, so no transaction is one.
///
/// Opening is generic over the borrow alone, as [`Open`](super::sealed::Open)'s
/// is, so the configured forms stay `Send` on a concrete receiver.
pub(crate) trait OpenWith: Handle {
    fn open_with(
        &mut self,
        mode: TransactionMode,
    ) -> impl Future<Output = Result<Self::Transaction<'_>, Error>> + Send;
}

impl OpenWith for DatabaseConnection {
    // [spec:pgorm:req:conn.tx+8]    configured START TRANSACTION on the pooled client
    async fn open_with(&mut self, mode: TransactionMode) -> Result<DatabaseTransaction<'_>, Error> {
        let builder = self.0.build_transaction();
        let builder = match mode {
            TransactionMode::Default => builder,
            TransactionMode::ReadWrite { isolation } => match isolation {
                Some(level) => builder.isolation_level(level),
                None => builder,
            }
            .read_only(false),
            TransactionMode::ReadOnly { isolation } => match isolation {
                Some(level) => builder.isolation_level(level),
                None => builder,
            }
            .read_only(true),
            TransactionMode::Snapshot => builder
                .isolation_level(IsolationLevel::Serializable)
                .read_only(true)
                .deferrable(true),
        };
        Ok(DatabaseTransaction(Some(builder.start_deferred().await?)))
    }
}

impl OpenReadOnly for DatabaseConnection {
    // [spec:pgorm:req:read-only.transactions+2]    START TRANSACTION .. READ ONLY on the pooled client
    async fn open_read_only(
        &mut self,
        mode: ReadOnlyMode,
    ) -> Result<ReadOnlyTransaction<'_>, Error> {
        let mode = match mode {
            ReadOnlyMode::Isolation(isolation) => TransactionMode::ReadOnly { isolation },
            ReadOnlyMode::Snapshot => TransactionMode::Snapshot,
        };
        self.open_with(mode).await.map(ReadOnlyTransaction)
    }
}

/// `transaction_with`'s body, for every parent [`OpenWith`] covers.
// [spec:pgorm:sem:conn.tx.closure+8]    configured BEGIN
pub(crate) async fn with_mode<C, T, E, F>(
    parent: &mut C,
    mode: TransactionMode,
    f: F,
) -> Result<T, TransactionError<E>>
where
    C: OpenWith,
    F: AsyncFnOnce(&mut C::Transaction<'_>) -> Result<T, E>,
{
    let txn = parent
        .open_with(mode)
        .await
        .map_err(TransactionError::Connection)?;

    drive(txn, f).await
}

/// `transaction_with_retry`'s body, for every parent [`OpenWith`] covers.
// [spec:pgorm:sem:conn.tx.retry+4]
pub(crate) async fn with_retry<C, T, E, F>(
    parent: &mut C,
    mode: TransactionMode,
    max_retries: u32,
    mut f: F,
) -> Result<T, TransactionError<E>>
where
    C: OpenWith,
    F: AsyncFnMut(&mut C::Transaction<'_>) -> Result<T, E>,
    E: RetryableError,
{
    let mut retries = 0;

    loop {
        let mut txn = parent
            .open_with(mode)
            .await
            .map_err(TransactionError::Connection)?;

        let outcome = match f(&mut txn).await {
            Ok(value) => match txn.commit(TOKEN).await {
                Ok(()) => return Ok(value),
                Err(error) => Retryable::Connection(error),
            },
            Err(cause) => match rolled_back(txn, cause).await {
                TransactionError::Transaction(error) => Retryable::Transaction(error),
                unfinished => return Err(unfinished),
            },
        };

        let (retryable, raised_by) = match &outcome {
            Retryable::Connection(error) => (error.is_retryable(), "commit"),
            Retryable::Transaction(error) => (error.is_retryable(), "closure"),
        };

        if !retryable || retries == max_retries {
            return Err(match outcome {
                Retryable::Connection(error) => TransactionError::Connection(error),
                Retryable::Transaction(error) => TransactionError::Transaction(error),
            });
        }

        retries += 1;
        tracing::debug!(retries, max_retries, raised_by, "retrying transaction");
    }
}

impl DatabaseConnection {
    /// [`Transact::transaction`] over a transaction configured by
    /// `mode`.
    ///
    /// This is an inherent method rather than a [`Transact`] one
    /// because a nested transaction is a savepoint, and `SAVEPOINT` takes
    /// neither an isolation level nor an access mode.
    ///
    /// [`Transact`]: crate::Transact
    /// [`Transact::transaction`]: crate::Transact::transaction
    // [spec:pgorm:sem:conn.tx.closure+8]    configured BEGIN
    #[doc(alias("transaction_with_config", "begin_with_config"))]
    pub async fn transaction_with<T, E, F>(
        &mut self,
        mode: TransactionMode,
        f: F,
    ) -> Result<T, TransactionError<E>>
    where
        F: AsyncFnOnce(&mut DatabaseTransaction<'_>) -> Result<T, E>,
    {
        with_mode(self, mode, f).await
    }

    /// Run `f` inside `START TRANSACTION [ISOLATION LEVEL <isolation>] READ
    /// ONLY`, committing on `Ok` and rolling back on `Err`.
    ///
    /// The closure is given a [`ReadOnlyTransaction`], which implements
    /// [`Connection`] alone: a write inside it is a compile error, and the
    /// server refuses what the types cannot see with SQLSTATE `25006`.
    // [spec:pgorm:req:read-only.transactions+2]
    pub async fn read_only_transaction<T, E, F>(
        &mut self,
        isolation: Option<IsolationLevel>,
        f: F,
    ) -> Result<T, TransactionError<E>>
    where
        F: AsyncFnOnce(&mut ReadOnlyTransaction<'_>) -> Result<T, E>,
    {
        super::read_only::read_only(self, ReadOnlyMode::Isolation(isolation), f).await
    }

    /// Run `f` inside `START TRANSACTION ISOLATION LEVEL SERIALIZABLE, READ
    /// ONLY, DEFERRABLE`, the one combination in which PostgreSQL honours
    /// `DEFERRABLE`: opening it may wait until a snapshot is safe, after
    /// which no serialization failure can end it. The closure is given a
    /// [`ReadOnlyTransaction`].
    // [spec:pgorm:req:read-only.transactions+2]
    pub async fn snapshot<T, E, F>(&mut self, f: F) -> Result<T, TransactionError<E>>
    where
        F: AsyncFnOnce(&mut ReadOnlyTransaction<'_>) -> Result<T, E>,
    {
        super::read_only::read_only(self, ReadOnlyMode::Snapshot, f).await
    }

    /// Run `f` inside a transaction configured by `mode`, retrying the whole
    /// begin/run/commit cycle up to `max_retries` extra times while the failure
    /// is retryable.
    ///
    /// Intended for `IsolationLevel::Serializable`, where the server may reject
    /// a transaction that would break serial order and expects the client to
    /// replay it. `f` is [`AsyncFnMut`] because it is called once per attempt,
    /// and must therefore be replayable: every effect it has outside the
    /// transaction happens again on each attempt.
    // [spec:pgorm:sem:conn.tx.retry+4]
    pub async fn transaction_with_retry<T, E, F>(
        &mut self,
        mode: TransactionMode,
        max_retries: u32,
        f: F,
    ) -> Result<T, TransactionError<E>>
    where
        F: AsyncFnMut(&mut DatabaseTransaction<'_>) -> Result<T, E>,
        E: RetryableError,
    {
        with_retry(self, mode, max_retries, f).await
    }
}

enum Retryable<E> {
    Connection(Error),
    Transaction(E),
}

/// The handle a transaction closure is given, borrowing the
/// [`DatabaseConnection`] or parent transaction it was opened on.
///
/// What the closure returns ends it. A closure whose future is dropped before
/// it finishes leaves this handle to roll back as it drops, which queues the
/// `ROLLBACK` without awaiting the server's answer.
// [spec:pgorm:sem:conn.tx.guard+7]
#[derive(Debug)]
pub struct DatabaseTransaction<'a>(pub(crate) Option<Transaction<'a>>);

impl<'a> DatabaseTransaction<'a> {
    /// The open transaction. The `Option` is emptied only by [`take`], which
    /// the consuming commit and rollback alone call, so it is always `Some`
    /// here.
    ///
    /// [`take`]: DatabaseTransaction::take
    pub(super) fn tx(&self) -> &Transaction<'a> {
        self.0.as_ref().expect("transaction already consumed")
    }

    /// As [`DatabaseTransaction::tx`], for the mutable borrow a nested
    /// savepoint needs.
    pub(super) fn tx_mut(&mut self) -> &mut Transaction<'a> {
        self.0.as_mut().expect("transaction already consumed")
    }

    /// The transaction, for a commit or rollback that consumes the handle
    /// and so leaves its `Drop` nothing to roll back.
    pub(super) fn take(&mut self) -> Transaction<'a> {
        self.0.take().expect("transaction already consumed")
    }
}

// [spec:pgorm:sem:conn.tx.guard+7]    rollback-on-drop warning
impl Drop for DatabaseTransaction<'_> {
    fn drop(&mut self) {
        if self.0.is_some() {
            tracing::warn!("Transaction dropped without committing!");
        }
    }
}

#[async_trait::async_trait]
impl Connection for &DatabaseConnection {
    // #[instrument(level = "trace")]
    async fn execute<T>(&self, statement: &T, params: &[&(dyn ToSql + Sync)]) -> Result<u64, Error>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<Self>,
    {
        cached_retry!(&self.0, statement, |prepared| self
            .0
            .execute(prepared, params)
            .await)
    }

    // #[instrument(level = "trace")]
    async fn execute_raw<T, P, I>(&self, statement: &T, params: I) -> Result<u64, Error>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<Self>,
        P: BorrowToSql,
        I: IntoIterator<Item = P> + Send,
        I::IntoIter: ExactSizeIterator,
    {
        cached_evict!(&self.0, statement, |prepared| self
            .0
            .execute_raw(prepared, params)
            .await)
    }

    async fn query_one<T>(
        &self,
        statement: &T,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<pgorm_driver::Row, Error>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<Self>,
    {
        cached_retry!(&self.0, statement, |prepared| self
            .0
            .query_one(prepared, params)
            .await)
    }

    async fn query_opt<T>(
        &self,
        statement: &T,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<Option<pgorm_driver::Row>, Error>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<Self>,
    {
        cached_retry!(&self.0, statement, |prepared| self
            .0
            .query_opt(prepared, params)
            .await)
    }

    async fn query_all<T>(
        &self,
        statement: &T,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<Vec<pgorm_driver::Row>, Error>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<Self>,
    {
        cached_retry!(&self.0, statement, |prepared| self
            .0
            .query(prepared, params)
            .await)
    }

    async fn query_raw<T, P, I>(&self, statement: &T, params: I) -> Result<RowStream, Error>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<Self>,
        P: BorrowToSql,
        I: IntoIterator<Item = P> + Send,
        I::IntoIter: ExactSizeIterator,
    {
        cached_evict!(&self.0, statement, |prepared| self
            .0
            .query_raw(prepared, params)
            .await)
    }
}

#[async_trait::async_trait]
impl ConnectionMut for &DatabaseConnection {
    async fn run_batch(&self, sql: &str) -> Result<(), Error> {
        refuse_copy_statement(sql)?;
        Ok(pgorm_pool::GenericClient::batch_execute(&self.0, sql).await?)
    }
}

/// The connection a pool [`Hook`](crate::Hook) is given, as a
/// [`Connection`].
///
/// A hook's closure receives the pooled client itself, which speaks
/// tokio-postgres's API. `HookConnection::new(client)` borrows it for the
/// hook's length and runs pgorm's statements on it, an entity's `find` or a
/// pipeline's terminal included, through the connection's statement cache as
/// a [`DatabaseConnection`]'s do, so a statement a hook prepares is the one
/// the connection's later borrowers find cached.
///
/// ```no_run
/// use pgorm::{Connection, Hook, HookConnection, HookError};
///
/// // Refuse a connection whose session is a read-only standby's.
/// let writable = Hook::async_fn(|client, _| {
///     Box::pin(async move {
///         let db = HookConnection::new(client);
///         let row = db
///             .query_one("SELECT pg_is_in_recovery()", &[])
///             .await
///             .map_err(|error| HookError::message(error.to_string()))?;
///         if row.get::<_, bool>(0) {
///             return Err(HookError::message("the server is a standby"));
///         }
///         Ok(())
///     })
/// });
/// # let _ = writable;
/// ```
// [spec:pgorm:def:conn.pool.hook-connection+2]
#[derive(Debug, Clone, Copy)]
pub struct HookConnection<'a>(pub(super) &'a pgorm_pool::ClientWrapper);

impl<'a> HookConnection<'a> {
    /// The connection `client`, a hook's, as a [`Connection`].
    pub fn new(client: &'a pgorm_pool::ClientWrapper) -> Self {
        Self(client)
    }
}

// [spec:pgorm:def:conn.pool.hook-connection+2]    the cache-routing impl
// [spec:pgorm:def:conn.pool.conn-trait+13]
#[async_trait::async_trait]
impl Connection for HookConnection<'_> {
    async fn execute<T>(&self, statement: &T, params: &[&(dyn ToSql + Sync)]) -> Result<u64, Error>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<Self>,
    {
        cached_retry!(self.0, statement, |prepared| self
            .0
            .execute(prepared, params)
            .await)
    }

    async fn execute_raw<T, P, I>(&self, statement: &T, params: I) -> Result<u64, Error>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<Self>,
        P: BorrowToSql,
        I: IntoIterator<Item = P> + Send,
        I::IntoIter: ExactSizeIterator,
    {
        cached_evict!(self.0, statement, |prepared| self
            .0
            .execute_raw(prepared, params)
            .await)
    }

    async fn query_one<T>(
        &self,
        statement: &T,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<pgorm_driver::Row, Error>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<Self>,
    {
        cached_retry!(self.0, statement, |prepared| self
            .0
            .query_one(prepared, params)
            .await)
    }

    async fn query_opt<T>(
        &self,
        statement: &T,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<Option<pgorm_driver::Row>, Error>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<Self>,
    {
        cached_retry!(self.0, statement, |prepared| self
            .0
            .query_opt(prepared, params)
            .await)
    }

    async fn query_all<T>(
        &self,
        statement: &T,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<Vec<pgorm_driver::Row>, Error>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<Self>,
    {
        cached_retry!(self.0, statement, |prepared| self
            .0
            .query(prepared, params)
            .await)
    }

    async fn query_raw<T, P, I>(&self, statement: &T, params: I) -> Result<RowStream, Error>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<Self>,
        P: BorrowToSql,
        I: IntoIterator<Item = P> + Send,
        I::IntoIter: ExactSizeIterator,
    {
        cached_evict!(self.0, statement, |prepared| self
            .0
            .query_raw(prepared, params)
            .await)
    }
}

#[async_trait::async_trait]
impl ConnectionMut for HookConnection<'_> {
    async fn run_batch(&self, sql: &str) -> Result<(), Error> {
        Ok(self.0.batch_execute(sql).await?)
    }
}

// [spec:pgorm:def:conn.pool.conn-trait+13]    cache-routing impls
#[async_trait::async_trait]
impl Connection for DatabaseConnection {
    // #[instrument(level = "trace")]
    async fn execute<T>(&self, statement: &T, params: &[&(dyn ToSql + Sync)]) -> Result<u64, Error>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<Self>,
    {
        cached_retry!(&self.0, statement, |prepared| self
            .0
            .execute(prepared, params)
            .await)
    }

    // #[instrument(level = "trace")]
    async fn execute_raw<T, P, I>(&self, statement: &T, params: I) -> Result<u64, Error>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<Self>,
        P: BorrowToSql,
        I: IntoIterator<Item = P> + Send,
        I::IntoIter: ExactSizeIterator,
    {
        cached_evict!(&self.0, statement, |prepared| self
            .0
            .execute_raw(prepared, params)
            .await)
    }

    async fn query_one<T>(
        &self,
        statement: &T,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<pgorm_driver::Row, Error>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<Self>,
    {
        cached_retry!(&self.0, statement, |prepared| self
            .0
            .query_one(prepared, params)
            .await)
    }

    async fn query_opt<T>(
        &self,
        statement: &T,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<Option<pgorm_driver::Row>, Error>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<Self>,
    {
        cached_retry!(&self.0, statement, |prepared| self
            .0
            .query_opt(prepared, params)
            .await)
    }

    async fn query_all<T>(
        &self,
        statement: &T,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<Vec<pgorm_driver::Row>, Error>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<Self>,
    {
        cached_retry!(&self.0, statement, |prepared| self
            .0
            .query(prepared, params)
            .await)
    }

    // [spec:pgorm:def:exec.stream+4]    pooled-client row stream
    async fn query_raw<T, P, I>(&self, statement: &T, params: I) -> Result<RowStream, Error>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<Self>,
        P: BorrowToSql,
        I: IntoIterator<Item = P> + Send,
        I::IntoIter: ExactSizeIterator,
    {
        cached_evict!(&self.0, statement, |prepared| self
            .0
            .query_raw(prepared, params)
            .await)
    }
}

#[async_trait::async_trait]
impl ConnectionMut for DatabaseConnection {
    async fn run_batch(&self, sql: &str) -> Result<(), Error> {
        refuse_copy_statement(sql)?;
        Ok(pgorm_pool::GenericClient::batch_execute(&self.0, sql).await?)
    }
}

#[async_trait::async_trait]
impl Connection for DatabaseTransaction<'_> {
    // #[instrument(level = "trace")]
    async fn execute<T>(&self, statement: &T, params: &[&(dyn ToSql + Sync)]) -> Result<u64, Error>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<Self>,
    {
        cached_evict!(self.tx(), statement, |prepared| self
            .tx()
            .execute(prepared, params)
            .await)
    }

    // #[instrument(level = "trace")]
    async fn execute_raw<T, P, I>(&self, statement: &T, params: I) -> Result<u64, Error>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<Self>,
        P: BorrowToSql,
        I: IntoIterator<Item = P> + Send,
        I::IntoIter: ExactSizeIterator,
    {
        cached_evict!(self.tx(), statement, |prepared| self
            .tx()
            .execute_raw(prepared, params)
            .await)
    }

    async fn query_one<T>(
        &self,
        statement: &T,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<pgorm_driver::Row, Error>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<Self>,
    {
        cached_evict!(self.tx(), statement, |prepared| self
            .tx()
            .query_one(prepared, params)
            .await)
    }

    async fn query_opt<T>(
        &self,
        statement: &T,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<Option<pgorm_driver::Row>, Error>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<Self>,
    {
        cached_evict!(self.tx(), statement, |prepared| self
            .tx()
            .query_opt(prepared, params)
            .await)
    }

    async fn query_all<T>(
        &self,
        statement: &T,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<Vec<pgorm_driver::Row>, Error>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<Self>,
    {
        cached_evict!(self.tx(), statement, |prepared| self
            .tx()
            .query(prepared, params)
            .await)
    }

    // [spec:pgorm:def:exec.stream+4]    in-transaction row stream
    async fn query_raw<T, P, I>(&self, statement: &T, params: I) -> Result<RowStream, Error>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<Self>,
        P: BorrowToSql,
        I: IntoIterator<Item = P> + Send,
        I::IntoIter: ExactSizeIterator,
    {
        cached_evict!(self.tx(), statement, |prepared| self
            .tx()
            .query_raw(prepared, params)
            .await)
    }
}

#[async_trait::async_trait]
impl ConnectionMut for DatabaseTransaction<'_> {
    async fn run_batch(&self, sql: &str) -> Result<(), Error> {
        refuse_copy_statement(sql)?;
        Ok(pgorm_pool::GenericClient::batch_execute(self.tx(), sql).await?)
    }
}

#[cfg(test)]
mod tests {
    use crate::DatabasePool;

    #[test]
    fn assert_database_connection_traits() {
        fn assert_send_sync<T: Send + Sync>() {}

        assert_send_sync::<DatabasePool>();
    }
}
