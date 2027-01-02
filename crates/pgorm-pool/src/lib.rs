#![doc = include_str!("../README.md")]
#![cfg_attr(docsrs, feature(doc_cfg))]
#![deny(
    nonstandard_style,
    rust_2018_idioms,
    rustdoc::broken_intra_doc_links,
    rustdoc::private_intra_doc_links
)]
#![forbid(non_ascii_idents, unsafe_code)]
#![warn(
    deprecated_in_future,
    missing_copy_implementations,
    missing_debug_implementations,
    missing_docs,
    unreachable_pub,
    unused_import_braces,
    unused_labels,
    unused_lifetimes,
    unused_qualifications,
    unused_results
)]

mod cache_listener;
mod config;
mod copy;
mod generic_client;
mod raw;
mod statement_cache;
mod transaction;

use std::{
    fmt,
    future::Future,
    ops::{Deref, DerefMut},
    pin::Pin,
    sync::Arc,
};

use bytes::Buf;
use cache_listener::CacheListener;
use config::Tag;
use deadpool::managed;
use pgorm_driver::{
    Client as PgClient, Config as PgConfig, CopyInSink, Error, Statement, ToStatement, types::Type,
};
#[cfg(not(target_arch = "wasm32"))]
use tokio::spawn;
use tokio::task::JoinHandle;

#[cfg(not(target_arch = "wasm32"))]
use pgorm_driver::{
    Socket,
    tls::{MakeTlsConnect, TlsConnect},
};

pub use pgorm_driver;

pub use self::config::{
    ChannelBinding, Config, ConfigError, LoadBalanceHosts, ManagerConfig, RecyclingMethod, SslMode,
    StatementCacheSize, TargetSessionAttrs,
};

pub use self::cache_listener::STATEMENT_CACHE_CHANNEL;
pub use self::generic_client::GenericClient;
pub use self::raw::{RawConnection, Unpooled};
pub use self::statement_cache::{StatementCache, StatementCaches};
pub use self::transaction::{Transaction, TransactionBuilder};
pub use pgorm_driver::CommitError;

pub use deadpool::managed::reexports::*;
deadpool::managed_reexports!(
    "pgorm_driver",
    Manager,
    managed::Object<Manager>,
    Error,
    ConfigError
);

type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Type alias for [`Object`]
pub type Client = Object;

type RecycleResult = managed::RecycleResult<Error>;
type RecycleError = managed::RecycleError<Error>;

// #[derive(Debug, Clone, Default)]
// pub struct Status {
//     pub active_connections: Arc<AtomicUsize>,
// }

/// [`Manager`] for creating and recycling configured database connections.
///
/// PostgreSQL targets use the wire driver; file paths and `:memory:` use the
/// experimental native backend when the `turso` feature is enabled.
///
/// [`Manager`]: managed::Manager
pub struct Manager {
    tag: Tag,
    // status: Arc<Status>,
    config: ManagerConfig,
    pg_config: PgConfig,
    connect: Arc<dyn Connect>,
    /// [`StatementCaches`] of [`Client`]s handed out by the [`Pool`].
    pub statement_caches: StatementCaches,
    listener: CacheListener,
}

impl Manager {
    #[cfg(not(target_arch = "wasm32"))]
    /// Creates a new [`Manager`] using the given [`pgorm_driver::Config`] and
    /// `tls` connector.
    pub fn new<T>(pg_config: pgorm_driver::Config, tls: T) -> Self
    where
        T: MakeTlsConnect<Socket> + Clone + Sync + Send + 'static,
        T::Stream: Sync + Send,
        T::TlsConnect: Sync + Send,
        <T::TlsConnect as TlsConnect<Socket>>::Future: Send,
    {
        Self::from_config(pg_config, tls, ManagerConfig::default())
    }

    #[cfg(not(target_arch = "wasm32"))]
    /// Create a new [`Manager`] using the given [`pgorm_driver::Config`], and
    /// `tls` connector and [`ManagerConfig`].
    pub fn from_config<T>(pg_config: pgorm_driver::Config, tls: T, config: ManagerConfig) -> Self
    where
        T: MakeTlsConnect<Socket> + Clone + Sync + Send + 'static,
        T::Stream: Sync + Send,
        T::TlsConnect: Sync + Send,
        <T::TlsConnect as TlsConnect<Socket>>::Future: Send,
    {
        Self::from_connect(pg_config, ConfigConnectImpl { tls }, config)
    }

    #[cfg(not(target_arch = "wasm32"))]
    /// Create a new [`Manager`] using the given [`pgorm_driver::Config`],
    /// `tls` connector, [`ManagerConfig`], and a pinned [`tokio::runtime::Handle`]
    /// on which every connection is opened and driven.
    pub fn from_config_on_runtime<T>(
        pg_config: pgorm_driver::Config,
        tls: T,
        config: ManagerConfig,
        runtime: tokio::runtime::Handle,
    ) -> Self
    where
        T: MakeTlsConnect<Socket> + Clone + Sync + Send + 'static,
        T::Stream: Sync + Send,
        T::TlsConnect: Sync + Send,
        <T::TlsConnect as TlsConnect<Socket>>::Future: Send,
    {
        Self::from_connect(pg_config, RuntimeConnect::new(tls, runtime), config)
    }

    /// Create a new [`Manager`] using the given [`pgorm_driver::Config`], and
    /// `connect` impl and [`ManagerConfig`].
    pub fn from_connect(
        pg_config: pgorm_driver::Config,
        connect: impl Connect + 'static,
        config: ManagerConfig,
    ) -> Self {
        Self {
            tag: config
                .tag
                .as_deref()
                .map(|x| Tag(Arc::new(x.to_string())))
                .unwrap_or_default(),
            config,
            pg_config,
            // status: Arc::new(Status::default()),
            connect: Arc::new(connect),
            statement_caches: StatementCaches::default(),
            listener: CacheListener::default(),
        }
    }

    /// The Tokio runtime connections opened by this manager are driven on,
    /// when pinned to one.
    pub fn driver_runtime(&self) -> Option<&tokio::runtime::Handle> {
        self.connect.driver_runtime()
    }

    /// The tag identifying this manager's pool, either the one given in
    /// [`ManagerConfig`] or a generated `default-N`.
    pub fn tag(&self) -> Arc<String> {
        self.tag.0.clone()
    }

    /// Open a connection with this manager's configuration and connector,
    /// outside the pool: it is not counted against the pool's size, gets no
    /// statement cache and is never recycled, and its I/O half is returned
    /// undriven (see [`Connect::connect_raw`]).
    ///
    /// Native Turso factories refuse this notification connection before
    /// opening a client.
    // [spec:pgorm:req:conn.listen+4]    a pool's listener connects as its connections do
    pub async fn connect_raw(&self) -> Result<Unpooled, Error> {
        if self.pg_config.is_turso() {
            return Err(Error::turso_unsupported("native notification connections"));
        }
        self.connect.connect_raw(&self.pg_config).await
    }

    /// Close the connection listening on
    /// [`ManagerConfig::statement_cache_channel`] and end its task, or keep
    /// one from opening if the pool has not opened a connection yet.
    ///
    /// [`Pool::close`] does not reach the manager, so a pool closed without
    /// this keeps listening until it is dropped; pgorm's
    /// `DatabasePool::close` calls both.
    // [spec:pgorm:req:conn.pool.statement-cache.listen+1]    closing the pool ends the listener
    pub fn stop_statement_cache_listener(&self) {
        self.listener.stop();
    }

    /// Start listening on [`ManagerConfig::statement_cache_channel`], once.
    fn start_statement_cache_listener(&self) {
        let Some(channel) = &self.config.statement_cache_channel else {
            return;
        };
        self.listener.start(self.connect.driver_runtime(), || {
            cache_listener::listen_for_clears(
                self.connect.clone(),
                self.pg_config.clone(),
                channel.clone(),
                self.statement_caches.generation.clone(),
            )
        });
    }

    // [spec:pgorm:sem:turso.cleanup] a pool borrower never waits behind abandoned native work
    #[cfg(feature = "turso")]
    async fn recycle_turso(&self, client: &mut ClientWrapper) -> RecycleResult {
        if !client.is_turso_clean() {
            return Err(RecycleError::message(
                "Native Turso connection is not clean",
            ));
        }
        self.statement_caches.bring_up_to_date(client);
        let result = match &self.config.recycling_method {
            RecyclingMethod::Fast => return Ok(()),
            RecyclingMethod::Verified => client.check_connection().await,
            RecyclingMethod::Custom(sql) => client.batch_execute(sql).await,
            RecyclingMethod::Clean => {
                return Err(RecycleError::message(
                    "Native Turso does not support PostgreSQL Clean recycling",
                ));
            }
        };
        if let Err(error) = result {
            return Err(error.into());
        }
        if !client.is_turso_clean() {
            return Err(RecycleError::message(
                "Native Turso recycling left unfinished work or an open transaction",
            ));
        }
        Ok(())
    }
}

// [spec:pgorm:req:conn.pool.statement-cache.listen+1]    a dropped pool does not leak the listener
impl Drop for Manager {
    fn drop(&mut self) {
        self.listener.stop();
    }
}

impl fmt::Debug for Manager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Manager")
            .field("config", &self.config)
            .field("pg_config", &self.pg_config)
            // .field("status", &self.status)
            .field("tag", &self.tag)
            //.field("connect", &self.connect)
            .field("statement_caches", &self.statement_caches)
            .finish()
    }
}

// [spec:pgorm:sem:conn.pool.lifecycle+5]    create/recycle/detach
impl managed::Manager for Manager {
    type Type = ClientWrapper;
    type Error = Error;

    async fn create(&self) -> Result<ClientWrapper, Error> {
        if self.pg_config.is_turso() {
            if matches!(self.config.recycling_method, RecyclingMethod::Clean) {
                return Err(Error::turso_unsupported("PostgreSQL Clean recycling"));
            }
            if self.config.statement_cache_channel.is_some() {
                return Err(Error::turso_unsupported(
                    "notification-based statement cache invalidation",
                ));
            }
        }
        // Started ahead of the connection, so that its first `LISTEN`, which
        // clears, tends to precede the first statement prepared.
        self.start_statement_cache_listener();
        let (client, conn_task) = self.connect.connect(&self.pg_config).await?;
        let mut client_wrapper =
            ClientWrapper::with_cache_size(client, conn_task, self.config.statement_cache);
        self.statement_caches.attach(&mut client_wrapper);
        Ok(client_wrapper)
    }

    async fn recycle(&self, client: &mut ClientWrapper, _: &Metrics) -> RecycleResult {
        if client.is_closed() {
            tracing::warn!(target: "deadpool.postgres", "Connection could not be recycled: Connection closed");
            return Err(RecycleError::message("Connection closed"));
        }
        #[cfg(feature = "turso")]
        if client.is_turso() {
            return self.recycle_turso(client).await;
        }
        self.statement_caches.bring_up_to_date(client);
        match self.config.recycling_method.query() {
            Some(sql) => match client.simple_query(sql).await {
                Ok(_) => Ok(()),
                Err(e) => {
                    tracing::warn!(target: "deadpool.postgres", "Connection could not be recycled: {}", e);
                    Err(e.into())
                }
            },
            None => Ok(()),
        }
    }

    fn detach(&self, object: &mut ClientWrapper) {
        // let _ = self.status.active_connections.fetch_sub(1, Ordering::Relaxed);
        self.statement_caches.detach(&object.statement_cache);
    }
}

/// Describes a mechanism for establishing a database connection through
/// `pgorm_driver`.
pub trait Connect: Sync + Send {
    /// Establishes a new `pgorm_driver` connection, returning
    /// the associated `Client` and a `JoinHandle` to a tokio task
    /// for processing the connection.
    fn connect<'a>(
        &'a self,
        pg_config: &'a PgConfig,
    ) -> BoxFuture<'a, Result<(PgClient, JoinHandle<()>), Error>>;

    /// Establishes a new `pgorm_driver` connection and returns its I/O half
    /// undriven, for an owner that polls it itself to see the asynchronous
    /// messages a spawned connection task discards.
    ///
    /// A factory without notification support returns an error before
    /// opening a connection.
    fn connect_raw<'a>(&'a self, pg_config: &'a PgConfig)
    -> BoxFuture<'a, Result<Unpooled, Error>>;

    /// The Tokio runtime that connections opened through this connector are
    /// driven on, when pinned to one. Background tasks owned by the pool
    /// (statement-cache invalidation and dedicated `LISTEN` drivers) spawn on
    /// this runtime too when present.
    fn driver_runtime(&self) -> Option<&tokio::runtime::Handle> {
        None
    }
}

#[cfg(not(target_arch = "wasm32"))]
/// Provides an implementation of [`Connect`] that establishes the connection
/// using the `pgorm_driver` configuration itself.
#[derive(Debug)]
pub struct ConfigConnectImpl<T>
where
    T: MakeTlsConnect<Socket> + Clone + Sync + Send + 'static,
    T::Stream: Sync + Send,
    T::TlsConnect: Sync + Send,
    <T::TlsConnect as TlsConnect<Socket>>::Future: Send,
{
    /// The TLS connector to use for the connection.
    pub tls: T,
}

#[cfg(not(target_arch = "wasm32"))]
impl<T> Connect for ConfigConnectImpl<T>
where
    T: MakeTlsConnect<Socket> + Clone + Sync + Send + 'static,
    T::Stream: Sync + Send,
    T::TlsConnect: Sync + Send,
    <T::TlsConnect as TlsConnect<Socket>>::Future: Send,
{
    // [spec:pgorm:req:turso.pool+1] one retained Config owns the pool's lazy native database
    fn connect<'a>(
        &'a self,
        pg_config: &'a PgConfig,
    ) -> BoxFuture<'a, Result<(PgClient, JoinHandle<()>), Error>> {
        let tls = self.tls.clone();
        Box::pin(async move {
            let fut = pg_config.connect(tls);
            let (client, connection) = fut.await?;
            let conn_task = spawn(async move {
                if let Err(e) = connection.await {
                    tracing::warn!(target: "deadpool.postgres", "Connection error: {}", e);
                }
            });
            Ok((client, conn_task))
        })
    }

    fn connect_raw<'a>(
        &'a self,
        pg_config: &'a PgConfig,
    ) -> BoxFuture<'a, Result<Unpooled, Error>> {
        let tls = self.tls.clone();
        Box::pin(async move {
            if pg_config.is_turso() {
                return Err(Error::turso_unsupported("native notification connections"));
            }
            let (client, connection) = pg_config.connect(tls).await?;
            Ok((client, Box::new(connection) as Box<dyn RawConnection>))
        })
    }
}

#[cfg(not(target_arch = "wasm32"))]
/// Provides an implementation of [`Connect`] that opens each connection on a
/// pinned [`tokio::runtime::Handle`] and drives its I/O task there, whichever
/// runtime checked out the connection.
///
/// If the pinned runtime is shutting down when a connection is requested,
/// opening falls back to the caller's runtime so in-flight shutdown paths
/// degrade cleanly.
#[derive(Debug)]
pub struct RuntimeConnect<T>
where
    T: MakeTlsConnect<Socket> + Clone + Sync + Send + 'static,
    T::Stream: Sync + Send,
    T::TlsConnect: Sync + Send,
    <T::TlsConnect as TlsConnect<Socket>>::Future: Send,
{
    /// The TLS connector to use for the connection.
    pub tls: T,
    /// The Tokio runtime that opens and drives every connection.
    pub runtime: tokio::runtime::Handle,
}

#[cfg(not(target_arch = "wasm32"))]
impl<T> RuntimeConnect<T>
where
    T: MakeTlsConnect<Socket> + Clone + Sync + Send + 'static,
    T::Stream: Sync + Send,
    T::TlsConnect: Sync + Send,
    <T::TlsConnect as TlsConnect<Socket>>::Future: Send,
{
    /// Create a [`RuntimeConnect`] pairing `tls` with `runtime`.
    pub fn new(tls: T, runtime: tokio::runtime::Handle) -> Self {
        Self { tls, runtime }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl<T> Connect for RuntimeConnect<T>
where
    T: MakeTlsConnect<Socket> + Clone + Sync + Send + 'static,
    T::Stream: Sync + Send,
    T::TlsConnect: Sync + Send,
    <T::TlsConnect as TlsConnect<Socket>>::Future: Send,
{
    fn connect<'a>(
        &'a self,
        pg_config: &'a PgConfig,
    ) -> BoxFuture<'a, Result<(PgClient, JoinHandle<()>), Error>> {
        let (opened_tx, opened) = tokio::sync::oneshot::channel();
        let config_for_task = pg_config.clone();
        let tls_for_task = self.tls.clone();
        let driver = self.runtime.spawn(async move {
            match config_for_task.connect(tls_for_task).await {
                Ok((client, connection)) => {
                    if opened_tx.send(Ok(client)).is_ok()
                        && let Err(e) = connection.await
                    {
                        tracing::warn!(target: "deadpool.postgres", "Connection error: {}", e);
                    }
                }
                Err(e) => {
                    let _ = opened_tx.send(Err(e));
                }
            }
        });
        let fallback_config = pg_config.clone();
        let fallback_tls = self.tls.clone();
        Box::pin(async move {
            match opened.await {
                Ok(Ok(client)) => Ok((client, driver)),
                Ok(Err(e)) => Err(e),
                Err(_) => {
                    let (client, connection) = fallback_config.connect(fallback_tls).await?;
                    let conn_task = spawn(async move {
                        if let Err(e) = connection.await {
                            tracing::warn!(target: "deadpool.postgres", "Connection error: {}", e);
                        }
                    });
                    Ok((client, conn_task))
                }
            }
        })
    }

    fn connect_raw<'a>(
        &'a self,
        pg_config: &'a PgConfig,
    ) -> BoxFuture<'a, Result<Unpooled, Error>> {
        let config = pg_config.clone();
        let tls = self.tls.clone();
        let runtime = self.runtime.clone();
        Box::pin(async move {
            if config.is_turso() {
                return Err(Error::turso_unsupported("native notification connections"));
            }
            let fallback_config = config.clone();
            let fallback_tls = tls.clone();
            let opened = runtime
                .spawn(async move {
                    let (client, connection) = config.connect(tls).await?;
                    Ok::<Unpooled, Error>((client, Box::new(connection) as Box<dyn RawConnection>))
                })
                .await;
            match opened {
                Ok(result) => result,
                Err(_) => {
                    let (client, connection) = fallback_config.connect(fallback_tls).await?;
                    Ok((client, Box::new(connection) as Box<dyn RawConnection>))
                }
            }
        })
    }

    fn driver_runtime(&self) -> Option<&tokio::runtime::Handle> {
        Some(&self.runtime)
    }
}

/// Wrapper around [`pgorm_driver::Client`] with a [`StatementCache`].
#[derive(Debug)]
pub struct ClientWrapper {
    /// Original [`PgClient`].
    client: PgClient,

    /// A handle to the connection task that should be aborted when the client
    /// wrapper is dropped.
    conn_task: JoinHandle<()>,

    /// [`StatementCache`] of this client.
    pub statement_cache: Arc<StatementCache>,

    /// The [`StatementCaches`] generation this client's cache was last
    /// cleared at.
    pub(crate) cache_generation: u64,
}

impl ClientWrapper {
    /// Create a new [`ClientWrapper`] instance using the given
    /// [`pgorm_driver::Client`] and handle to the connection task, with a
    /// statement cache of the default size.
    #[must_use]
    pub fn new(client: PgClient, conn_task: JoinHandle<()>) -> Self {
        Self::with_cache_size(client, conn_task, StatementCacheSize::default())
    }

    /// [`ClientWrapper::new`] with the size of the connection's
    /// [`StatementCache`] chosen explicitly, as [`ManagerConfig`] does.
    // [spec:pgorm:req:conn.pool.statement-cache.bound+2]    per-connection capacity
    #[must_use]
    pub fn with_cache_size(
        client: PgClient,
        conn_task: JoinHandle<()>,
        cache_size: StatementCacheSize,
    ) -> Self {
        Self {
            client,
            conn_task,
            statement_cache: Arc::new(StatementCache::new(cache_size)),
            cache_generation: 0,
        }
    }

    /// Like [`pgorm_driver::Client::prepare()`], but uses an existing
    /// [`Statement`] from the [`StatementCache`] if possible.
    pub async fn prepare_cached(&self, query: &str) -> Result<Statement, Error> {
        self.statement_cache.prepare(&self.client, query).await
    }

    /// Like [`pgorm_driver::Client::prepare_typed()`], but uses an
    /// existing [`Statement`] from the [`StatementCache`] if possible.
    pub async fn prepare_typed_cached(
        &self,
        query: &str,
        types: &[Type],
    ) -> Result<Statement, Error> {
        self.statement_cache
            .prepare_typed(&self.client, query, types)
            .await
    }

    /// Like [`pgorm_driver::Client::transaction()`], but returns a wrapped
    /// [`Transaction`] with a [`StatementCache`].
    #[allow(unused_lifetimes)] // false positive
    pub async fn transaction(&mut self) -> Result<Transaction<'_>, Error> {
        Ok(Transaction {
            txn: PgClient::transaction(&mut self.client).await?,
            statement_cache: self.statement_cache.clone(),
            connection: self.conn_task.abort_handle(),
        })
    }

    /// Like [`pgorm_driver::Client::build_transaction()`], but creates a
    /// wrapped [`Transaction`] with a [`StatementCache`].
    pub fn build_transaction(&mut self) -> TransactionBuilder<'_> {
        TransactionBuilder {
            builder: self.client.build_transaction(),
            statement_cache: self.statement_cache.clone(),
            connection: self.conn_task.abort_handle(),
        }
    }

    /// Like [`pgorm_driver::Client::copy_in()`], but a COPY the server
    /// refuses before its data flow starts closes the connection, because
    /// tokio-postgres leaves an answer behind that the next request would read
    /// as its own. Pass a prepared [`Statement`]: preparing is a request of its
    /// own, and a statement refused there leaves the connection intact.
    /// Native Turso refuses COPY before starting work and keeps the client usable.
    // [spec:pgorm:req:conn.copy+6]
    pub async fn copy_in<T, U>(&self, statement: &T) -> Result<CopyInSink<U>, Error>
    where
        T: ?Sized + ToStatement,
        U: Buf + 'static + Send,
    {
        #[cfg(feature = "turso")]
        if self.client.is_turso() {
            return self.client.copy_in(statement).await;
        }
        copy::guarded(
            &self.conn_task.abort_handle(),
            self.client.copy_in(statement),
        )
        .await
    }
}

impl Deref for ClientWrapper {
    type Target = PgClient;

    fn deref(&self) -> &PgClient {
        &self.client
    }
}

impl DerefMut for ClientWrapper {
    fn deref_mut(&mut self) -> &mut PgClient {
        &mut self.client
    }
}

// [spec:pgorm:sem:conn.pool.lifecycle+5]    connection task abort on drop
impl Drop for ClientWrapper {
    fn drop(&mut self) {
        self.conn_task.abort()
    }
}
