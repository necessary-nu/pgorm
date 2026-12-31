use std::fmt;

use crate::{
    Connection, ConnectionMut, DatabaseConnection, DatabaseTransaction, Error, HookConnection,
    RunsOn, SqlText,
    database::Kinded,
    metric::{
        InstrumentedConnection, InstrumentedTransaction, MetricsCollector, NoOpMetrics, QueryBudget,
    },
};
use pgorm_driver::{
    Row, RowStream,
    types::{BorrowToSql, ToSql},
};

/// A borrowed executor of any kind: a connection, or a transaction or
/// savepoint on one, plain or wrapped by the metrics layer's collector `M`,
/// or the connection a pool hook is about while the hook runs.
///
/// Code that chooses at run time where a statement runs — a language binding
/// holding whichever handle its caller passed — reaches pgorm's generic
/// terminals through this one [`Connection`] type, each method the
/// borrowed executor's own. Every executor it borrows may write, so it is a
/// [`ConnectionMut`] too.
///
/// ```
/// # async fn count(db: &pgorm::DatabaseConnection) -> Result<(), pgorm::Error> {
/// use pgorm::{Connection, DatabaseRef};
///
/// let either: DatabaseRef<'_> = DatabaseRef::from(db);
/// either.execute("SELECT 1", &[]).await?;
/// # Ok(())
/// # }
/// ```
// [spec:pgorm:def:conn.database-ref+3]
pub enum DatabaseRef<'a, M: MetricsCollector = NoOpMetrics> {
    /// A connection, statements running on it outside any transaction.
    Connection(&'a DatabaseConnection),
    /// A transaction or savepoint, statements running inside it.
    Transaction(&'a DatabaseTransaction<'a>),
    /// A connection the metrics layer records through `M`.
    InstrumentedConnection(&'a InstrumentedConnection<M>),
    /// A transaction or savepoint the metrics layer records through `M`.
    InstrumentedTransaction(&'a InstrumentedTransaction<'a, M>),
    /// The connection a pool [`Hook`](crate::Hook) is about, while the hook
    /// runs (`conn.pool.hook-connection`).
    Hook(HookConnection<'a>),
    /// Any borrowed executor guarded by a [`QueryBudget`].
    Budgeted(&'a DatabaseRef<'a, M>, &'a QueryBudget),
}

impl<M: MetricsCollector> Clone for DatabaseRef<'_, M> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<M: MetricsCollector> Copy for DatabaseRef<'_, M> {}

impl<M: MetricsCollector> fmt::Debug for DatabaseRef<'_, M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Connection(_) => "DatabaseRef::Connection",
            Self::Transaction(_) => "DatabaseRef::Transaction",
            Self::InstrumentedConnection(_) => "DatabaseRef::InstrumentedConnection",
            Self::InstrumentedTransaction(_) => "DatabaseRef::InstrumentedTransaction",
            Self::Hook(_) => "DatabaseRef::Hook",
            Self::Budgeted(_, _) => "DatabaseRef::Budgeted",
        })
    }
}

impl<'a, M: MetricsCollector> From<&'a DatabaseConnection> for DatabaseRef<'a, M> {
    fn from(connection: &'a DatabaseConnection) -> Self {
        Self::Connection(connection)
    }
}

impl<'a, M: MetricsCollector> From<&'a DatabaseTransaction<'a>> for DatabaseRef<'a, M> {
    fn from(transaction: &'a DatabaseTransaction<'a>) -> Self {
        Self::Transaction(transaction)
    }
}

impl<'a, M: MetricsCollector> From<&'a InstrumentedConnection<M>> for DatabaseRef<'a, M> {
    fn from(connection: &'a InstrumentedConnection<M>) -> Self {
        Self::InstrumentedConnection(connection)
    }
}

impl<'a, M: MetricsCollector> From<&'a InstrumentedTransaction<'a, M>> for DatabaseRef<'a, M> {
    fn from(transaction: &'a InstrumentedTransaction<'a, M>) -> Self {
        Self::InstrumentedTransaction(transaction)
    }
}

impl<'a, M: MetricsCollector> From<HookConnection<'a>> for DatabaseRef<'a, M> {
    fn from(connection: HookConnection<'a>) -> Self {
        Self::Hook(connection)
    }
}

macro_rules! delegate {
    ($db:expr, $op:expr, $sql:expr, $method:ident $(, $arg:expr)*) => {{
        let mut cur = $db;
        while let DatabaseRef::Budgeted(inner, budget) = cur {
            budget.check_statement($op, Some($sql))?;
            cur = inner;
        }
        match cur {
            DatabaseRef::Connection(connection) => connection.$method($($arg),*).await,
            DatabaseRef::Transaction(transaction) => transaction.$method($($arg),*).await,
            DatabaseRef::InstrumentedConnection(connection) => connection.$method($($arg),*).await,
            DatabaseRef::InstrumentedTransaction(transaction) => transaction.$method($($arg),*).await,
            DatabaseRef::Hook(connection) => connection.$method($($arg),*).await,
            DatabaseRef::Budgeted(_, _) => {
                Err(Error::Custom("nested DatabaseRef::Budgeted".to_owned()))
            }
        }
    }};
}

// [spec:pgorm:def:conn.database-ref+3]
#[async_trait::async_trait]
impl<M: MetricsCollector> Connection for DatabaseRef<'_, M> {
    async fn execute<T>(&self, statement: &T, params: &[&(dyn ToSql + Sync)]) -> Result<u64, Error>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<Self>,
    {
        delegate!(
            self,
            "execute",
            statement.sql_text(),
            execute,
            &Kinded::read(statement),
            params
        )
    }

    async fn execute_raw<T, P, I>(&self, statement: &T, params: I) -> Result<u64, Error>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<Self>,
        P: BorrowToSql,
        I: IntoIterator<Item = P> + Send,
        I::IntoIter: ExactSizeIterator,
    {
        delegate!(
            self,
            "execute_raw",
            statement.sql_text(),
            execute_raw,
            &Kinded::read(statement),
            params
        )
    }

    async fn query_one<T>(
        &self,
        statement: &T,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<Row, Error>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<Self>,
    {
        delegate!(
            self,
            "query_one",
            statement.sql_text(),
            query_one,
            &Kinded::read(statement),
            params
        )
    }

    async fn query_opt<T>(
        &self,
        statement: &T,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<Option<Row>, Error>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<Self>,
    {
        delegate!(
            self,
            "query_opt",
            statement.sql_text(),
            query_opt,
            &Kinded::read(statement),
            params
        )
    }

    async fn query_all<T>(
        &self,
        statement: &T,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<Vec<Row>, Error>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<Self>,
    {
        delegate!(
            self,
            "query_all",
            statement.sql_text(),
            query_all,
            &Kinded::read(statement),
            params
        )
    }

    async fn query_raw<T, P, I>(&self, statement: &T, params: I) -> Result<RowStream, Error>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<Self>,
        P: BorrowToSql,
        I: IntoIterator<Item = P> + Send,
        I::IntoIter: ExactSizeIterator,
    {
        delegate!(
            self,
            "query_raw",
            statement.sql_text(),
            query_raw,
            &Kinded::read(statement),
            params
        )
    }
}

// [spec:pgorm:def:conn.database-ref+3]    every executor it borrows may write
#[async_trait::async_trait]
impl<M: MetricsCollector> ConnectionMut for DatabaseRef<'_, M> {
    async fn run_batch(&self, sql: &str) -> Result<(), Error> {
        delegate!(self, "batch_execute", sql, batch_execute, sql)
    }
}
