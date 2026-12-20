#[cfg(feature = "runtime")]
use crate::Socket;
use crate::copy_out::CopyOutStream;
use crate::opening::Outcome;
use crate::query::RowStream;
#[cfg(feature = "runtime")]
use crate::tls::MakeTlsConnect;
use crate::tls::TlsConnect;
use crate::types::{BorrowToSql, ToSql, Type};
use crate::{
    CancelToken, Client, CopyInSink, Error, Portal, Row, SimpleQueryMessage, Statement,
    ToStatement, bind, query, simple_query, slice_iter,
};
use bytes::Buf;
use futures_util::TryStreamExt;
use std::{error::Error as StdError, fmt};
use tokio::io::{AsyncRead, AsyncWrite};

#[cfg(feature = "turso")]
mod turso;

/// Why [`Transaction::commit_checked`] could not confirm a commit.
///
/// A transaction a failed statement had aborted is distinct from a `COMMIT`
/// that failed, and a failed rollback travels beside the abort.
// [spec:pgorm:sem:conn.tx.aborted+3]
// [spec:pgorm:sem:turso.transactions]
#[derive(Debug)]
pub enum CommitError {
    /// The `COMMIT` or `RELEASE` failed, or the connection broke before the
    /// server answered. PostgreSQL ends a transaction whose `COMMIT` fails,
    /// so nothing is left to roll back. A native connection with an unknown
    /// outcome is closed.
    Failed(Error),
    /// A statement that failed inside the transaction had aborted it, so it
    /// could only roll back, and was rolled back (a savepoint rolled back
    /// to): nothing in it committed.
    Aborted {
        /// How the abort was learned: the server answering `COMMIT` with the
        /// command tag `ROLLBACK`, or refusing a savepoint's `RELEASE`, or a
        /// native connection's refusal in its aborted state.
        refusal: Error,
        /// What the `ROLLBACK TO` or native rollback that followed failed
        /// with, if it failed.
        rollback: Option<Error>,
    },
}

impl fmt::Display for CommitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Failed(error) => write!(f, "{error}"),
            Self::Aborted { rollback: None, .. } => f.write_str(
                "a statement that failed inside the transaction had aborted it, so it was rolled back",
            ),
            Self::Aborted {
                rollback: Some(rollback),
                ..
            } => write!(
                f,
                "a statement that failed inside the transaction had aborted it, and its ROLLBACK failed: {rollback}"
            ),
        }
    }
}

impl StdError for CommitError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Self::Failed(error) | Self::Aborted { refusal: error, .. } => Some(error),
        }
    }
}

#[cfg(feature = "turso")]
impl CommitError {
    pub(crate) fn into_error(self) -> Error {
        match self {
            CommitError::Failed(error) => error,
            CommitError::Aborted { refusal, rollback } => match rollback {
                Some(rollback) => Error::turso_cleanup(refusal, rollback),
                None => refusal,
            },
        }
    }
}

/// A representation of a PostgreSQL database transaction.
///
/// Transactions will implicitly roll back when dropped. Use the `commit` method to commit the changes made in the
/// transaction. Transactions can be nested, with inner transactions implemented via savepoints.
pub struct Transaction<'a> {
    client: &'a mut Client,
    savepoint: Option<Savepoint>,
    done: bool,
}

/// A representation of a PostgreSQL database savepoint.
struct Savepoint {
    name: String,
    depth: u32,
}

impl Drop for Transaction<'_> {
    fn drop(&mut self) {
        if self.done {
            return;
        }

        let name = self.savepoint.as_ref().map(|sp| sp.name.as_str());
        self.client.__private_api_rollback(name);
    }
}

impl<'a> Transaction<'a> {
    pub(crate) fn new(client: &'a mut Client) -> Transaction<'a> {
        Transaction {
            client,
            savepoint: None,
            done: false,
        }
    }

    /// Consumes the transaction, committing all changes made within it.
    pub async fn commit(mut self) -> Result<(), Error> {
        #[cfg(feature = "turso")]
        if self.client.is_turso() {
            return self.commit_checked().await.map_err(CommitError::into_error);
        }
        self.done = true;
        let query = if let Some(sp) = self.savepoint.as_ref() {
            format!("RELEASE {}", sp.name)
        } else {
            "COMMIT".to_string()
        };
        self.client.batch_execute(&query).await
    }

    /// Consumes the transaction, committing it, or releasing its savepoint,
    /// and tells one the server rolled back from one it committed.
    ///
    /// PostgreSQL answers the `COMMIT` of a transaction a failed statement
    /// aborted with the command tag `ROLLBACK` and no error, having rolled it
    /// back: that is [`CommitError::Aborted`], with nothing left to roll back.
    /// An aborted savepoint refuses its `RELEASE`, and is then rolled back to
    /// through this handle, so the transaction it is nested in carries on. No
    /// statement is sent to ask. A native transaction checks its state and
    /// ends in one serialized operation.
    ///
    /// A deferred transaction that sent nothing commits nothing and sends
    /// nothing; one whose `START TRANSACTION` the server refused fails with
    /// that refusal, nothing sent.
    // [spec:pgorm:sem:conn.tx.aborted+3]
    // [spec:pgorm:sem:conn.tx.deferred]
    // [spec:pgorm:sem:turso.transactions]
    pub async fn commit_checked(mut self) -> Result<(), CommitError> {
        #[cfg(feature = "turso")]
        if let Some(client) = self.client.inner().native() {
            self.done = true;
            return client
                .commit(
                    self.savepoint
                        .as_ref()
                        .map(|savepoint| savepoint.name.as_str()),
                )
                .await;
        }
        let Some(savepoint) = self.savepoint.as_ref() else {
            match self.client.inner().opening_outcome().await {
                Ok(Outcome::Opened) => {}
                Ok(Outcome::Unsent) => {
                    self.done = true;
                    self.client.inner().settle_opening();
                    return Ok(());
                }
                Ok(Outcome::Refused(refusal)) => {
                    self.done = true;
                    self.client.inner().settle_opening();
                    return Err(CommitError::Failed(refusal));
                }
                Err(error) => return Err(CommitError::Failed(error)),
            }
            self.done = true;
            return match simple_query::command_tag(self.client.inner(), "COMMIT").await {
                Ok(tag) if tag == "ROLLBACK" => Err(CommitError::Aborted {
                    refusal: Error::rolled_back(),
                    rollback: None,
                }),
                Ok(_) => Ok(()),
                Err(error) => Err(CommitError::Failed(error)),
            };
        };
        let release = format!("RELEASE {}", savepoint.name);
        match self.client.batch_execute(&release).await {
            Ok(()) => {
                self.done = true;
                Ok(())
            }
            Err(refusal) if refusal.as_db_error().is_some() => Err(CommitError::Aborted {
                rollback: self.rollback().await.err(),
                refusal,
            }),
            Err(error) => Err(CommitError::Failed(error)),
        }
    }

    /// Rolls the transaction back, discarding all changes made within it.
    ///
    /// This is equivalent to `Transaction`'s `Drop` implementation, but provides any error encountered to the caller.
    /// A deferred transaction that sent nothing, or whose `START TRANSACTION`
    /// the server refused, has nothing to roll back and sends nothing.
    // [spec:pgorm:sem:turso.transactions]
    // [spec:pgorm:sem:conn.tx.deferred]
    pub async fn rollback(mut self) -> Result<(), Error> {
        #[cfg(feature = "turso")]
        if let Some(client) = self.client.inner().native() {
            self.done = true;
            return client
                .rollback(
                    self.savepoint
                        .as_ref()
                        .map(|savepoint| savepoint.name.as_str()),
                )
                .await;
        }
        if self.savepoint.is_none() {
            match self.client.inner().opening_outcome().await? {
                Outcome::Opened => {}
                Outcome::Unsent | Outcome::Refused(_) => {
                    self.done = true;
                    self.client.inner().settle_opening();
                    return Ok(());
                }
            }
        }
        self.done = true;
        let query = if let Some(sp) = self.savepoint.as_ref() {
            format!("ROLLBACK TO {}", sp.name)
        } else {
            "ROLLBACK".to_string()
        };
        self.client.batch_execute(&query).await
    }

    /// Like `Client::prepare`.
    pub async fn prepare(&self, query: &str) -> Result<Statement, Error> {
        self.client.prepare(query).await
    }

    /// Like `Client::prepare_typed`.
    pub async fn prepare_typed(
        &self,
        query: &str,
        parameter_types: &[Type],
    ) -> Result<Statement, Error> {
        self.client.prepare_typed(query, parameter_types).await
    }

    /// Like `Client::query`.
    pub async fn query<T>(
        &self,
        statement: &T,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<Vec<Row>, Error>
    where
        T: ?Sized + ToStatement,
    {
        self.client.query(statement, params).await
    }

    /// Like `Client::query_one`.
    pub async fn query_one<T>(
        &self,
        statement: &T,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<Row, Error>
    where
        T: ?Sized + ToStatement,
    {
        self.client.query_one(statement, params).await
    }

    /// Like `Client::query_opt`.
    pub async fn query_opt<T>(
        &self,
        statement: &T,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<Option<Row>, Error>
    where
        T: ?Sized + ToStatement,
    {
        self.client.query_opt(statement, params).await
    }

    /// Like `Client::query_raw`.
    pub async fn query_raw<T, P, I>(&self, statement: &T, params: I) -> Result<RowStream, Error>
    where
        T: ?Sized + ToStatement,
        P: BorrowToSql,
        I: IntoIterator<Item = P>,
        I::IntoIter: ExactSizeIterator,
    {
        self.client.query_raw(statement, params).await
    }

    /// Like `Client::query_typed`.
    pub async fn query_typed(
        &self,
        statement: &str,
        params: &[(&(dyn ToSql + Sync), Type)],
    ) -> Result<Vec<Row>, Error> {
        self.client.query_typed(statement, params).await
    }

    /// Like `Client::query_typed_one`.
    pub async fn query_typed_one(
        &self,
        statement: &str,
        params: &[(&(dyn ToSql + Sync), Type)],
    ) -> Result<Row, Error> {
        self.client.query_typed_one(statement, params).await
    }

    /// Like `Client::query_typed_opt`.
    pub async fn query_typed_opt(
        &self,
        statement: &str,
        params: &[(&(dyn ToSql + Sync), Type)],
    ) -> Result<Option<Row>, Error> {
        self.client.query_typed_opt(statement, params).await
    }

    /// Like `Client::query_typed_raw`.
    pub async fn query_typed_raw<P, I>(&self, query: &str, params: I) -> Result<RowStream, Error>
    where
        P: BorrowToSql,
        I: IntoIterator<Item = (P, Type)>,
    {
        self.client.query_typed_raw(query, params).await
    }

    /// Like `Client::execute`.
    pub async fn execute<T>(
        &self,
        statement: &T,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<u64, Error>
    where
        T: ?Sized + ToStatement,
    {
        self.client.execute(statement, params).await
    }

    /// Like `Client::execute_typed`.
    pub async fn execute_typed(
        &self,
        statement: &str,
        params: &[(&(dyn ToSql + Sync), Type)],
    ) -> Result<u64, Error> {
        self.client.execute_typed(statement, params).await
    }

    /// Like `Client::execute_raw`.
    pub async fn execute_raw<P, I, T>(&self, statement: &T, params: I) -> Result<u64, Error>
    where
        T: ?Sized + ToStatement,
        P: BorrowToSql,
        I: IntoIterator<Item = P>,
        I::IntoIter: ExactSizeIterator,
    {
        self.client.execute_raw(statement, params).await
    }

    /// Binds a statement to a set of parameters, creating a `Portal` which can be incrementally queried.
    ///
    /// Portals only last for the duration of the transaction in which they are created, and can only be used on the
    /// connection that created them.
    ///
    /// # Panics
    ///
    /// Panics if the number of parameters provided does not match the number expected.
    pub async fn bind<T>(
        &self,
        statement: &T,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<Portal, Error>
    where
        T: ?Sized + ToStatement,
    {
        self.bind_raw(statement, slice_iter(params)).await
    }

    /// A maximally flexible version of [`bind`].
    ///
    /// [`bind`]: #method.bind
    pub async fn bind_raw<P, T, I>(&self, statement: &T, params: I) -> Result<Portal, Error>
    where
        T: ?Sized + ToStatement,
        P: BorrowToSql,
        I: IntoIterator<Item = P>,
        I::IntoIter: ExactSizeIterator,
    {
        #[cfg(feature = "turso")]
        self.client.inner().require_postgres("portals")?;
        let statement = statement
            .__convert()
            .into_statement(self.client.inner())
            .await?;
        bind::bind(self.client.inner(), statement, params).await
    }

    /// Continues execution of a portal, returning a stream of the resulting rows.
    ///
    /// Unlike `query`, portals can be incrementally evaluated by limiting the number of rows returned in each call to
    /// `query_portal`. If the requested number is negative or 0, all rows will be returned.
    pub async fn query_portal(&self, portal: &Portal, max_rows: i32) -> Result<Vec<Row>, Error> {
        self.query_portal_raw(portal, max_rows)
            .await?
            .try_collect()
            .await
    }

    /// The maximally flexible version of [`query_portal`].
    ///
    /// [`query_portal`]: #method.query_portal
    pub async fn query_portal_raw(
        &self,
        portal: &Portal,
        max_rows: i32,
    ) -> Result<RowStream, Error> {
        #[cfg(feature = "turso")]
        self.client.inner().require_postgres("portals")?;
        query::query_portal(self.client.inner(), portal, max_rows).await
    }

    /// Like `Client::copy_in`.
    pub async fn copy_in<T, U>(&self, statement: &T) -> Result<CopyInSink<U>, Error>
    where
        T: ?Sized + ToStatement,
        U: Buf + 'static + Send,
    {
        self.client.copy_in(statement).await
    }

    /// Like `Client::copy_out`.
    pub async fn copy_out<T>(&self, statement: &T) -> Result<CopyOutStream, Error>
    where
        T: ?Sized + ToStatement,
    {
        self.client.copy_out(statement).await
    }

    /// Like `Client::simple_query`.
    pub async fn simple_query(&self, query: &str) -> Result<Vec<SimpleQueryMessage>, Error> {
        self.client.simple_query(query).await
    }

    /// Like `Client::batch_execute`.
    pub async fn batch_execute(&self, query: &str) -> Result<(), Error> {
        self.client.batch_execute(query).await
    }

    /// Like `Client::cancel_token`.
    pub fn cancel_token(&self) -> CancelToken {
        self.client.cancel_token()
    }

    /// Like `Client::cancel_query`.
    #[cfg(feature = "runtime")]
    #[deprecated(since = "0.6.0", note = "use Transaction::cancel_token() instead")]
    pub async fn cancel_query<T>(&self, tls: T) -> Result<(), Error>
    where
        T: MakeTlsConnect<Socket>,
    {
        #[allow(deprecated)]
        self.client.cancel_query(tls).await
    }

    /// Like `Client::cancel_query_raw`.
    #[deprecated(since = "0.6.0", note = "use Transaction::cancel_token() instead")]
    pub async fn cancel_query_raw<S, T>(&self, stream: S, tls: T) -> Result<(), Error>
    where
        S: AsyncRead + AsyncWrite + Unpin,
        T: TlsConnect<S>,
    {
        #[allow(deprecated)]
        self.client.cancel_query_raw(stream, tls).await
    }

    /// Like `Client::transaction`, but creates a nested transaction via a savepoint.
    pub async fn transaction(&mut self) -> Result<Transaction<'_>, Error> {
        self._savepoint(None).await
    }

    /// Like `Client::transaction`, but creates a nested transaction via a savepoint with the specified name.
    pub async fn savepoint<I>(&mut self, name: I) -> Result<Transaction<'_>, Error>
    where
        I: Into<String>,
    {
        self._savepoint(Some(name.into())).await
    }

    async fn _savepoint(&mut self, name: Option<String>) -> Result<Transaction<'_>, Error> {
        let depth = self.savepoint.as_ref().map_or(0, |sp| sp.depth) + 1;
        let name = name.unwrap_or_else(|| format!("sp_{depth}"));
        let query = format!("SAVEPOINT {name}");
        #[cfg(feature = "turso")]
        if self.client.is_turso() {
            let mut guard = turso::SavepointGuard {
                client: self.client,
                name: &name,
                complete: false,
            };
            self.batch_execute(&query).await?;
            guard.complete = true;
        } else {
            self.batch_execute(&query).await?;
        }
        #[cfg(not(feature = "turso"))]
        self.batch_execute(&query).await?;

        Ok(Transaction {
            client: self.client,
            savepoint: Some(Savepoint { name, depth }),
            done: false,
        })
    }

    /// Returns a reference to the underlying `Client`.
    pub fn client(&self) -> &Client {
        self.client
    }
}
