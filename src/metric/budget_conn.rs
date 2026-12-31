//! Connection, transaction, and pool wrappers enforcing a [`QueryBudget`].

use std::{future::Future, marker::PhantomData, sync::Arc};

use async_trait::async_trait;
use pgorm_driver::{
    Row, RowStream,
    types::{BorrowToSql, ToSql},
};
use pgorm_query::{CopyFormat, CopyFromStatement, CopyToFormat, CopyToStatement};

use super::{QueryBudget, QueryContext};
use crate::{
    Connection, ConnectionMut, ConnectionPool, CopyColumn, CopyConnection, CopyConnectionMut,
    CopyInSink, CopyOutStream, DatabaseConnection, DatabasePool, DatabaseTransaction, Error,
    IsolationLevel, ReadOnlyConnection, ReadOnlyTransaction, RetryableError, RunsOn, SqlText,
    Transact, TransactionError, TransactionMode, Unchecked,
    database::{
        BackendKind, Kinded, OpenWith, drive, pool_sealed,
        sealed::{Close, Handle, Open, OpenReadOnly, ReadOnlyMode, Token},
        with_mode, with_retry,
    },
};

/// A connection wrapper enforcing a shared [`QueryBudget`] on every statement
/// while preserving [`read-only.traits`](crate::Connection) capability typing.
// [spec:pgorm:def:n-plus-one.budget]
// [spec:pgorm:sem:n-plus-one.budget.enforcement]
#[derive(Debug)]
pub struct BudgetedConnection<C = DatabaseConnection> {
    connection: C,
    budget: QueryBudget,
}

impl<C> BudgetedConnection<C> {
    /// Construct a connection wrapper enforcing `budget` on `connection`.
    pub fn new(connection: C, budget: QueryBudget) -> Self {
        Self { connection, budget }
    }

    /// Borrow the wrapped connection.
    pub fn inner(&self) -> &C {
        &self.connection
    }

    /// Unwrap the underlying connection.
    pub fn into_inner(self) -> C {
        self.connection
    }

    /// Borrow the shared [`QueryBudget`] handle.
    pub fn budget(&self) -> &QueryBudget {
        &self.budget
    }
}

impl<C: BackendKind> BackendKind for BudgetedConnection<C> {
    #[cfg(feature = "turso")]
    fn is_turso(&self) -> bool {
        self.connection.is_turso()
    }
}

impl BudgetedConnection {
    /// Run `f` inside a configured transaction sharing this connection's budget.
    pub async fn transaction_with<T, E, F>(
        &mut self,
        mode: TransactionMode,
        f: F,
    ) -> Result<T, TransactionError<E>>
    where
        F: AsyncFnOnce(&mut BudgetedTransaction<'_>) -> Result<T, E>,
    {
        with_mode(self, mode, f).await
    }

    /// Run `f` inside a retryable transaction sharing this connection's budget.
    pub async fn transaction_with_retry<T, E, F>(
        &mut self,
        mode: TransactionMode,
        max_retries: u32,
        f: F,
    ) -> Result<T, TransactionError<E>>
    where
        F: AsyncFnMut(&mut BudgetedTransaction<'_>) -> Result<T, E>,
        E: RetryableError,
    {
        with_retry(self, mode, max_retries, f).await
    }
}

impl<C: OpenReadOnly> BudgetedConnection<C> {
    /// Open a read-only transaction sharing this connection's budget.
    pub async fn read_only_transaction<T, E, F>(
        &mut self,
        isolation: Option<IsolationLevel>,
        f: F,
    ) -> Result<T, TransactionError<E>>
    where
        F: AsyncFnOnce(&mut BudgetedTransaction<'_, ReadOnlyTransaction<'_>>) -> Result<T, E>,
    {
        let txn = self
            .connection
            .open_read_only(ReadOnlyMode::Isolation(isolation))
            .await
            .map_err(TransactionError::Connection)?;
        let budgeted = BudgetedTransaction {
            transaction: txn,
            budget: self.budget.clone(),
            borrow: PhantomData,
        };
        drive(budgeted, f).await
    }

    /// Open a repeatable read-only snapshot transaction sharing this budget.
    pub async fn snapshot<T, E, F>(&mut self, f: F) -> Result<T, TransactionError<E>>
    where
        F: AsyncFnOnce(&mut BudgetedTransaction<'_, ReadOnlyTransaction<'_>>) -> Result<T, E>,
    {
        let txn = self
            .connection
            .open_read_only(ReadOnlyMode::Snapshot)
            .await
            .map_err(TransactionError::Connection)?;
        let budgeted = BudgetedTransaction {
            transaction: txn,
            budget: self.budget.clone(),
            borrow: PhantomData,
        };
        drive(budgeted, f).await
    }
}

impl BudgetedConnection<ReadOnlyConnection> {
    /// Escape hatch mirroring [`ReadOnlyConnection::unchecked`], still budgeted.
    pub fn unchecked(&self) -> Unchecked<'_, Self> {
        Unchecked(self)
    }
}

/// A transaction handle enforcing the parent connection's [`QueryBudget`].
// [spec:pgorm:def:n-plus-one.budget]
// [spec:pgorm:sem:n-plus-one.budget.enforcement]
#[derive(Debug)]
pub struct BudgetedTransaction<'a, T = DatabaseTransaction<'a>> {
    transaction: T,
    budget: QueryBudget,
    borrow: PhantomData<&'a ()>,
}

impl<T> BudgetedTransaction<'_, T> {
    /// Borrow the wrapped transaction.
    pub fn inner(&self) -> &T {
        &self.transaction
    }

    /// Borrow the shared [`QueryBudget`] handle.
    pub fn budget(&self) -> &QueryBudget {
        &self.budget
    }
}

impl<'a> BudgetedTransaction<'a, ReadOnlyTransaction<'a>> {
    /// Escape hatch mirroring [`ReadOnlyTransaction::unchecked`], still budgeted.
    pub fn unchecked(&self) -> Unchecked<'_, Self> {
        Unchecked(self)
    }
}

impl<T: BackendKind> BackendKind for BudgetedTransaction<'_, T> {
    #[cfg(feature = "turso")]
    fn is_turso(&self) -> bool {
        self.transaction.is_turso()
    }
}

macro_rules! budgeted_connection_impl {
    ([$($generics:tt)*] $ty:ty, $field:ident) => {
        #[async_trait]
        impl<$($generics)*> Connection for $ty {
            async fn execute<T>(
                &self,
                statement: &T,
                params: &[&(dyn ToSql + Sync)],
            ) -> Result<u64, Error>
            where
                T: ?Sized + SqlText + Sync,
                T::Kind: RunsOn<Self>,
            {
                self.budget
                    .check_and_record(QueryContext::new("execute", Some(statement.sql_text())))?;
                self.$field
                    .execute(&Kinded::read(statement), params)
                    .await
            }

            async fn execute_raw<T, P, I>(&self, statement: &T, params: I) -> Result<u64, Error>
            where
                T: ?Sized + SqlText + Sync,
                T::Kind: RunsOn<Self>,
                P: BorrowToSql,
                I: IntoIterator<Item = P> + Send,
                I::IntoIter: ExactSizeIterator,
            {
                self.budget
                    .check_and_record(QueryContext::new("execute_raw", Some(statement.sql_text())))?;
                self.$field
                    .execute_raw(&Kinded::read(statement), params)
                    .await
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
                self.budget
                    .check_and_record(QueryContext::new("query_one", Some(statement.sql_text())))?;
                self.$field
                    .query_one(&Kinded::read(statement), params)
                    .await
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
                self.budget
                    .check_and_record(QueryContext::new("query_opt", Some(statement.sql_text())))?;
                self.$field
                    .query_opt(&Kinded::read(statement), params)
                    .await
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
                self.budget
                    .check_and_record(QueryContext::new("query_all", Some(statement.sql_text())))?;
                self.$field
                    .query_all(&Kinded::read(statement), params)
                    .await
            }

            async fn query_raw<T, P, I>(&self, statement: &T, params: I) -> Result<RowStream, Error>
            where
                T: ?Sized + SqlText + Sync,
                T::Kind: RunsOn<Self>,
                P: BorrowToSql,
                I: IntoIterator<Item = P> + Send,
                I::IntoIter: ExactSizeIterator,
            {
                self.budget
                    .check_and_record(QueryContext::new("query_raw", Some(statement.sql_text())))?;
                self.$field
                    .query_raw(&Kinded::read(statement), params)
                    .await
            }
        }
    };
}

// [spec:pgorm:def:n-plus-one.budget]
// [spec:pgorm:sem:n-plus-one.budget.enforcement]
budgeted_connection_impl!([C: Connection] BudgetedConnection<C>, connection);
budgeted_connection_impl!(['a, Tx: Connection] BudgetedTransaction<'a, Tx>, transaction);

#[async_trait]
impl<C: ConnectionMut> ConnectionMut for BudgetedConnection<C> {
    async fn run_batch(&self, sql: &str) -> Result<(), Error> {
        self.budget
            .check_and_record(QueryContext::new("batch_execute", Some(sql)))?;
        self.connection.batch_execute(sql).await
    }
}

#[async_trait]
impl<T: ConnectionMut> ConnectionMut for BudgetedTransaction<'_, T> {
    async fn run_batch(&self, sql: &str) -> Result<(), Error> {
        self.budget
            .check_and_record(QueryContext::new("batch_execute", Some(sql)))?;
        self.transaction.batch_execute(sql).await
    }
}

macro_rules! budgeted_copy_impl {
    ([$($generics:tt)*] $ty:ty, $field:ident) => {
        #[async_trait]
        impl<$($generics)*> CopyConnection for $ty {
            async fn copy_out<F>(
                &mut self,
                statement: &CopyToStatement<F>,
            ) -> Result<CopyOutStream<'_>, Error>
            where
                F: CopyToFormat,
            {
                let sql = statement.to_string();
                self.budget
                    .check_and_record(QueryContext::new("copy_out", Some(&sql)))?;
                self.$field.copy_out(statement).await
            }

            async fn copy_out_columns<F>(
                &mut self,
                statement: &CopyToStatement<F>,
            ) -> Result<Vec<CopyColumn>, Error>
            where
                F: CopyToFormat,
            {
                self.$field.copy_out_columns(statement).await
            }
        }
    };
}

macro_rules! budgeted_copy_mut_impl {
    ([$($generics:tt)*] $ty:ty, $field:ident) => {
        #[async_trait]
        impl<$($generics)*> CopyConnectionMut for $ty {
            async fn run_copy_in<F>(
                &mut self,
                statement: &CopyFromStatement<F>,
            ) -> Result<CopyInSink<'_>, Error>
            where
                F: CopyFormat,
            {
                let sql = statement.to_string();
                self.budget
                    .check_and_record(QueryContext::new("copy_in", Some(&sql)))?;
                self.$field.copy_in(statement).await
            }

            async fn run_copy_in_columns<F>(
                &mut self,
                statement: &CopyFromStatement<F>,
            ) -> Result<Vec<CopyColumn>, Error>
            where
                F: CopyFormat,
            {
                self.$field.copy_in_columns(statement).await
            }
        }
    };
}

budgeted_copy_impl!([C: CopyConnection + Send] BudgetedConnection<C>, connection);
budgeted_copy_mut_impl!([C: CopyConnectionMut + Send] BudgetedConnection<C>, connection);
budgeted_copy_impl!(['a, Tx: CopyConnection + Send] BudgetedTransaction<'a, Tx>, transaction);
budgeted_copy_mut_impl!(['a, Tx: CopyConnectionMut + Send] BudgetedTransaction<'a, Tx>, transaction);

impl<C: Open + Send> Transact for BudgetedConnection<C> {}

impl<C: Handle> Handle for BudgetedConnection<C> {
    type Transaction<'t> = BudgetedTransaction<'t, C::Transaction<'t>>;
}

impl<C: Open + Send> Open for BudgetedConnection<C> {
    async fn open(&mut self, token: Token) -> Result<Self::Transaction<'_>, Error> {
        let transaction = self.connection.open(token).await?;
        Ok(BudgetedTransaction {
            transaction,
            budget: self.budget.clone(),
            borrow: PhantomData,
        })
    }
}

impl<C: OpenWith + Send> OpenWith for BudgetedConnection<C> {
    async fn open_with(&mut self, mode: TransactionMode) -> Result<Self::Transaction<'_>, Error> {
        let transaction = self.connection.open_with(mode).await?;
        Ok(BudgetedTransaction {
            transaction,
            budget: self.budget.clone(),
            borrow: PhantomData,
        })
    }
}

impl<T: Open + Send> Transact for BudgetedTransaction<'_, T> {}

impl<T: Handle> Handle for BudgetedTransaction<'_, T> {
    type Transaction<'t> = BudgetedTransaction<'t, T::Transaction<'t>>;
}

impl<T: Open + Send> Open for BudgetedTransaction<'_, T> {
    async fn open(&mut self, token: Token) -> Result<Self::Transaction<'_>, Error> {
        let transaction = self.transaction.open(token).await?;
        Ok(BudgetedTransaction {
            transaction,
            budget: self.budget.clone(),
            borrow: PhantomData,
        })
    }
}

impl<T: Close + Send> Close for BudgetedTransaction<'_, T> {
    async fn commit(self, token: Token) -> Result<(), Error> {
        self.transaction.commit(token).await
    }

    async fn rollback(self, token: Token) -> Result<(), Error> {
        self.transaction.rollback(token).await
    }
}

/// A pool wrapper whose lent connections share one scoped [`QueryBudget`].
///
/// Wraps any [`ConnectionPool`]: [`DatabasePool`], [`ReadOnlyPool`](crate::ReadOnlyPool),
/// or [`InstrumentedPool`](super::InstrumentedPool).
// [spec:pgorm:def:n-plus-one.budget]
#[derive(Debug, Clone)]
pub struct BudgetedPool<P = DatabasePool> {
    pool: P,
    budget: QueryBudget,
}

impl<P: ConnectionPool> BudgetedPool<P> {
    /// Construct a budgeted pool whose lent connections share `budget`.
    pub fn new(pool: P, budget: QueryBudget) -> Self {
        Self { pool, budget }
    }

    /// Acquire a budgeted connection sharing this pool's [`QueryBudget`].
    pub async fn get(&self) -> Result<BudgetedConnection<P::Connection>, Error> {
        let conn = self.pool.get().await?;
        Ok(BudgetedConnection::new(conn, self.budget.clone()))
    }

    /// The underlying pool's tag.
    pub fn tag(&self) -> Arc<String> {
        self.pool.tag()
    }

    /// The underlying pool's status.
    pub fn status(&self) -> deadpool::Status {
        self.pool.status()
    }

    /// Drop every lent connection's cached prepared statements on the wrapped pool.
    pub fn clear_statement_caches(&self) {
        self.pool.clear_statement_caches();
    }

    /// Borrow the wrapped pool.
    pub fn inner(&self) -> &P {
        &self.pool
    }

    /// Borrow the shared [`QueryBudget`] handle.
    pub fn budget(&self) -> &QueryBudget {
        &self.budget
    }
}

impl<P: ConnectionPool> pool_sealed::Sealed for BudgetedPool<P> {}

impl<P: ConnectionPool> ConnectionPool for BudgetedPool<P> {
    type Connection = BudgetedConnection<P::Connection>;

    fn get(&self) -> impl Future<Output = Result<Self::Connection, Error>> + Send {
        BudgetedPool::get(self)
    }

    fn tag(&self) -> Arc<String> {
        BudgetedPool::tag(self)
    }

    fn status(&self) -> deadpool::Status {
        BudgetedPool::status(self)
    }

    fn clear_statement_caches(&self) {
        BudgetedPool::clear_statement_caches(self)
    }
}
