use crate::errors::{ConstructionError, Raise as _, Redactions};
use std::{
    collections::BTreeMap,
    num::NonZeroUsize,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use crate::panics::future_into_py;
use pgorm::{
    Config, Connection, ManagerConfig, NoTls, RecyclingMethod, Runtime, StatementCacheSize,
    metric::{InstrumentedPool, QueryBudget},
};
use pgorm_bindings::{Built, Connector, HookEvent, Metrics, PoolOptions};
use pyo3::{exceptions::PyTypeError, prelude::*};
use tokio_util::sync::CancellationToken;

use crate::{
    config::{self, DIALECT, NativePoolShape, Owner, seconds},
    errors::LifecycleError,
};

/// The event loop a pool, and everything it lends, belongs to.
pub(crate) type Loop = Arc<Py<PyAny>>;
pub(crate) type PoolState = pgorm_bindings::PoolState<Loop>;
pub(crate) type ConnectionState = pgorm_bindings::ConnectionState<Loop>;
pub(crate) type Operation = pgorm_bindings::Operation<Loop>;
pub(crate) use pgorm_bindings::Held;

/// What is used from its pool's event loop alone.
pub(crate) trait Owned {
    /// Refuse to run from any event loop but the pool's.
    fn check_owner(&self, py: Python<'_>) -> PyResult<()>;
}

impl Owned for PoolState {
    fn check_owner(&self, py: Python<'_>) -> PyResult<()> {
        check_loop(py, &self.owner, "pool")
    }
}

/// Refuse to run from any event loop but `owner`, the one the pool or
/// listener `what` names was built on.
pub(crate) fn check_loop(py: Python<'_>, owner: &Py<PyAny>, what: &str) -> PyResult<()> {
    let current = running_loop(py)?;
    if !owner.bind(py).is(&current) {
        return Err(LifecycleError::new_err(format!(
            "{what} belongs to another asyncio event loop"
        )));
    }
    Ok(())
}

pub(crate) fn running_loop(py: Python<'_>) -> PyResult<Bound<'_, PyAny>> {
    py.import("asyncio")?
        .call_method0("get_running_loop")
        .map_err(|_| {
            LifecycleError::new_err("pgorm resources require a running asyncio event loop")
        })
}

/// Closes its pool once the last native pool over it is gone: a pool and
/// every instrumented pool wrapping it share one.
#[derive(Debug)]
struct Closer(Arc<PoolState>);

impl Drop for Closer {
    fn drop(&mut self) {
        // Cleanup may run after the Python event loop has stopped.
        drop(self.0.close_now());
    }
}

// [spec:pgorm:req:python.runtime+2]
// [spec:pgorm:req:bindings.connections+5]
#[derive(Debug)]
#[pyclass(name = "_Pool", module = "pgorm._native", frozen)]
pub(crate) struct NativePool {
    pub(crate) state: Arc<PoolState>,
    /// An instrumented pool's pgorm wrapper, which every connection this
    /// pool lends is checked out through.
    pub(crate) metered: Option<InstrumentedPool<Metrics>>,
    pub(crate) budget: Option<QueryBudget>,
    pub(crate) detached: Arc<AtomicBool>,
    closer: Arc<Closer>,
    pub(crate) read_only: bool,
}

impl NativePool {
    /// The native pool over `state`, which closes once the last native pool
    /// over it is gone.
    fn over(state: Arc<PoolState>, read_only: bool) -> Self {
        Self {
            closer: Arc::new(Closer(state.clone())),
            state,
            metered: None,
            budget: None,
            detached: Arc::new(AtomicBool::new(false)),
            read_only,
        }
    }

    pub(crate) fn ensure_attached(&self) -> PyResult<()> {
        if self.detached.load(Ordering::SeqCst) {
            Err(LifecycleError::new_err("the budgeted pool scope is closed"))
        } else {
            Ok(())
        }
    }
}

/// Build a read-only pool whose sessions start with
/// `default_transaction_read_only=on` on PostgreSQL or read-only file access
/// on native Turso (refusing `:memory:` before anything opens).
fn build_read_only(
    settings: pgorm_bindings::PoolSettings,
    options: &PoolOptions<Arc<Py<PyAny>>>,
    owner: &Owner,
) -> PyResult<Built> {
    if options.max_size == 0 || options.max_size > tokio::sync::Semaphore::MAX_PERMITS {
        return Err(ConstructionError::new_err(
            "max_size is outside the supported range",
        ));
    }
    if settings
        .statement_cache_channel
        .as_ref()
        .is_some_and(|channel| channel.is_empty() || channel.len() > 63)
    {
        return Err(ConstructionError::new_err(
            "statement_cache_channel must be a channel name of 1 to 63 bytes",
        ));
    }
    if settings.tag.as_ref().is_some_and(String::is_empty) {
        return Err(ConstructionError::new_err("tag must not be empty"));
    }
    let mut config: Config = settings
        .dsn
        .parse()
        .map_err(|_| ConstructionError::new_err("invalid PostgreSQL connection string"))?;
    if !config.is_turso() && config.get_hosts().is_empty() {
        return Err(ConstructionError::new_err(
            "the connection string names no host",
        ));
    }
    if !config.is_turso() {
        config.connect_timeout(settings.connect_timeout.unwrap_or(Duration::from_secs(10)));
    }
    let manager = ManagerConfig {
        recycling_method: settings.recycling_method.unwrap_or(RecyclingMethod::Fast),
        tag: settings.tag,
        statement_cache_channel: settings.statement_cache_channel,
        statement_cache: match NonZeroUsize::new(settings.statement_cache_size) {
            None => StatementCacheSize::Disabled,
            Some(size) => StatementCacheSize::Bounded(size),
        },
    };
    let native = config.is_turso();
    let connector = if native {
        if settings.tls.mode.is_some()
            || settings.tls.ca.is_some()
            || settings.tls.cert.is_some()
            || settings.tls.key.is_some()
        {
            return Err(ConstructionError::new_err(
                "native database paths do not accept TLS options",
            ));
        }
        if settings.connect_timeout.is_some() {
            return Err(ConstructionError::new_err(
                "native database paths do not accept connect_timeout",
            ));
        }
        if matches!(manager.recycling_method, RecyclingMethod::Clean)
            || manager.statement_cache_channel.is_some()
        {
            return Err(ConstructionError::new_err(
                "native database paths do not support Clean recycling or notification-based statement cache invalidation",
            ));
        }
        #[cfg(not(feature = "turso"))]
        return Err(crate::UnsupportedCapabilityError::new_err(
            "this pgorm build does not include the experimental turso feature",
        ));
        #[cfg(feature = "turso")]
        {
            config.turso_read_only().map_err(|err| {
                crate::errors::database_error(pgorm::Error::from(err), &Redactions::default())
            })?;
            Connector::Plain
        }
    } else {
        let connector = settings
            .tls
            .connector(&mut config, DIALECT)
            .map_err(|refusal| ConstructionError::new_err(refusal.into_message()))?;
        const READ_ONLY_OPTION: &str = "-c default_transaction_read_only=on";
        let opts = match config.get_options() {
            Some(existing) if !existing.trim().is_empty() => {
                format!("{existing} {READ_ONLY_OPTION}")
            }
            _ => READ_ONLY_OPTION.to_owned(),
        };
        config.options(opts);
        connector
    };
    let secrets = Redactions::from_config(&config);
    let post_create = options
        .post_create
        .as_ref()
        .map(|call| owner.hook(HookEvent::PostCreate, call, &secrets));
    let pre_recycle = options
        .pre_recycle
        .as_ref()
        .map(|call| owner.hook(HookEvent::PreRecycle, call, &secrets));
    let post_recycle = options
        .post_recycle
        .as_ref()
        .map(|call| owner.hook(HookEvent::PostRecycle, call, &secrets));
    let max_size = options.max_size;
    let wait_timeout = options.wait_timeout;
    let create_timeout = options.create_timeout;
    let recycle_timeout = options.recycle_timeout;
    let queue_mode = options.queue_mode;
    let build = move |mut builder: pgorm::PoolBuilder| {
        builder = builder
            .max_size(max_size)
            .runtime(Runtime::Tokio1)
            .wait_timeout(wait_timeout)
            .create_timeout(create_timeout)
            .recycle_timeout(recycle_timeout)
            .queue_mode(queue_mode);
        if let Some(hook) = post_create {
            builder = builder.post_create(hook);
        }
        if let Some(hook) = pre_recycle {
            builder = builder.pre_recycle(hook);
        }
        if let Some(hook) = post_recycle {
            builder = builder.post_recycle(hook);
        }
        builder
    };
    let pool = match connector {
        Connector::Plain => pgorm::connect_with(config, NoTls, manager, build),
        Connector::Rustls(tls) => pgorm::connect_with(config, tls, manager, build),
    }
    .map_err(|_| ConstructionError::new_err("invalid database pool configuration"))?;
    Ok(Built {
        pool,
        secrets,
        acquire_timeout: options.acquire_timeout,
        native,
    })
}

/// The options every pool built from one connection string shares, read
/// into pgorm-bindings' settings.
#[allow(clippy::too_many_arguments)]
fn settings(
    dsn: String,
    tag: Option<String>,
    tls: Option<&str>,
    ca_pem: Option<Vec<u8>>,
    cert_pem: Option<Vec<u8>>,
    key_pem: Option<Vec<u8>>,
    connect_timeout: Option<f64>,
    statement_cache_size: usize,
    recycle: Option<&str>,
    recycle_sql: Option<String>,
    statement_cache_channel: Option<String>,
) -> PyResult<pgorm_bindings::PoolSettings> {
    Ok(pgorm_bindings::PoolSettings {
        dsn,
        tls: config::tls(tls, ca_pem, cert_pem, key_pem)?,
        connect_timeout: connect_timeout
            .map(|value| seconds(value, "connect_timeout"))
            .transpose()?,
        recycling_method: config::recycling(recycle, recycle_sql)?,
        statement_cache_size,
        statement_cache_channel,
        tag,
    })
}

#[pymethods]
impl NativePool {
    #[new]
    #[pyo3(signature = (dsn, shape, *, tag=None, tls=None, ca_pem=None, cert_pem=None, key_pem=None, connect_timeout=None, statement_cache_size=128, recycle=None, recycle_sql=None, statement_cache_channel=None, read_only=false))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        py: Python<'_>,
        dsn: String,
        shape: PyRef<'_, NativePoolShape>,
        tag: Option<String>,
        tls: Option<String>,
        ca_pem: Option<Vec<u8>>,
        cert_pem: Option<Vec<u8>>,
        key_pem: Option<Vec<u8>>,
        connect_timeout: Option<f64>,
        statement_cache_size: usize,
        recycle: Option<&str>,
        recycle_sql: Option<String>,
        statement_cache_channel: Option<String>,
        read_only: bool,
    ) -> PyResult<Self> {
        let owner = Owner::current(py)?;
        let settings = settings(
            dsn,
            tag,
            tls.as_deref(),
            ca_pem,
            cert_pem,
            key_pem,
            connect_timeout,
            statement_cache_size,
            recycle,
            recycle_sql,
            statement_cache_channel,
        )?;
        let built = if read_only {
            build_read_only(settings, &shape.0, &owner)?
        } else {
            settings
                .pool(
                    &shape.0,
                    |event, call, secrets| owner.hook(event, call, secrets),
                    DIALECT,
                )
                .py()?
        };
        Ok(Self::over(
            PoolState::new(built, owner.owner, DIALECT),
            read_only,
        ))
    }

    /// One pool per entry of `shapes`, each tagged with its key, sharing the
    /// connection, TLS and manager configuration, in the tags' order.
    // [spec:pgorm:req:bindings.multi-pool]
    #[staticmethod]
    #[pyo3(signature = (dsn, shapes, *, tls=None, ca_pem=None, cert_pem=None, key_pem=None, connect_timeout=None, statement_cache_size=128, recycle=None, recycle_sql=None, statement_cache_channel=None))]
    #[allow(clippy::too_many_arguments)]
    fn multi(
        py: Python<'_>,
        dsn: String,
        shapes: BTreeMap<String, PyRef<'_, NativePoolShape>>,
        tls: Option<String>,
        ca_pem: Option<Vec<u8>>,
        cert_pem: Option<Vec<u8>>,
        key_pem: Option<Vec<u8>>,
        connect_timeout: Option<f64>,
        statement_cache_size: usize,
        recycle: Option<&str>,
        recycle_sql: Option<String>,
        statement_cache_channel: Option<String>,
    ) -> PyResult<Vec<(String, Self)>> {
        let owner = Owner::current(py)?;
        let settings = settings(
            dsn,
            None,
            tls.as_deref(),
            ca_pem,
            cert_pem,
            key_pem,
            connect_timeout,
            statement_cache_size,
            recycle,
            recycle_sql,
            statement_cache_channel,
        )?;
        let options = shapes
            .iter()
            .map(|(tag, shape)| (tag.clone(), shape.0.clone()))
            .collect();
        let pools = settings
            .pools(
                &options,
                |event, call, secrets| owner.hook(event, call, secrets),
                DIALECT,
            )
            .py()?;
        Ok(pools
            .into_iter()
            .map(|(tag, built)| {
                let state = PoolState::new(built, owner.owner.clone(), DIALECT);
                (tag, Self::over(state, false))
            })
            .collect())
    }

    /// The pool's tag, or the `default-N` pgorm named it.
    fn tag(&self) -> String {
        self.state.pool.tag().to_string()
    }

    /// This pool, sharing its connections and its closing, reporting to the
    /// collector whose seven hooks `hooks` holds in `METRICS_HOOKS`' order —
    /// `None` for one never to run — each run on this pool's event loop by
    /// `dispatch`.
    // [spec:pgorm:req:bindings.metrics+2]
    fn instrumented(
        &self,
        py: Python<'_>,
        hooks: Vec<Option<Py<PyAny>>>,
        dispatch: Py<PyAny>,
    ) -> PyResult<Self> {
        self.state.check_owner(py)?;
        if self.metered.is_some() {
            return Err(pyo3::exceptions::PyTypeError::new_err(
                "an InstrumentedPool wraps a pool that is not instrumented",
            ));
        }
        let hooks: [Option<Py<PyAny>>; pgorm_bindings::Hook::ALL.len()] = hooks
            .try_into()
            .map_err(|_| pyo3::exceptions::PyTypeError::new_err("a collector has seven hooks"))?;
        let metrics = crate::metrics::metrics(
            self.state.owner.clone_ref(py),
            dispatch,
            hooks,
            self.state.secrets.clone(),
        );
        Ok(Self {
            state: self.state.clone(),
            metered: Some(InstrumentedPool::new(self.state.pool.clone(), metrics)),
            budget: self.budget.clone(),
            detached: self.detached.clone(),
            closer: self.closer.clone(),
            read_only: self.read_only,
        })
    }

    /// A scoped view over this pool enforcing `budget` without mutating the
    /// underlying pool.
    fn with_budget(
        &self,
        py: Python<'_>,
        budget: &crate::budget::NativeQueryBudget,
    ) -> PyResult<Self> {
        self.state.check_owner(py)?;
        self.ensure_attached()?;
        self.state.ensure_open().py()?;
        Ok(Self {
            state: self.state.clone(),
            metered: self.metered.clone(),
            budget: Some(budget.inner.inner().clone()),
            detached: Arc::new(AtomicBool::new(false)),
            closer: self.closer.clone(),
            read_only: self.read_only,
        })
    }

    fn detach(&self) {
        self.detached.store(true, Ordering::SeqCst);
    }

    /// A read-only view over this pool, sharing its connections and lifecycle.
    fn as_read_only(&self) -> Self {
        Self {
            state: self.state.clone(),
            metered: self.metered.clone(),
            budget: self.budget.clone(),
            detached: self.detached.clone(),
            closer: self.closer.clone(),
            read_only: true,
        }
    }

    fn acquire<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        self.state.check_owner(py)?;
        self.ensure_attached()?;
        self.state.ensure_open().py()?;
        let pool = self.state.clone();
        let metered = self.metered.clone();
        let budget = self.budget.clone();
        let read_only = self.read_only;
        future_into_py(py, async move {
            Ok(NativeConnection {
                state: pool.lend(metered.as_ref()).await.py()?,
                budget,
                detached: Arc::new(AtomicBool::new(false)),
                read_only,
                owned: true,
            })
        })
    }

    fn close<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        self.state.check_owner(py)?;
        let closed = self.state.close_now();
        future_into_py(py, async move {
            closed.released().await;
            Ok(())
        })
    }

    fn closed(&self) -> bool {
        self.detached.load(Ordering::SeqCst) || self.state.closed.is_cancelled()
    }

    /// Open a dedicated listening connection with this pool's configuration.
    #[pyo3(signature = (capacity=1024))]
    fn listener<'py>(&self, py: Python<'py>, capacity: usize) -> PyResult<Bound<'py, PyAny>> {
        if self.read_only {
            return Err(PyTypeError::new_err(
                "a read-only pool cannot open a listener",
            ));
        }
        crate::listen::open(py, self.state.clone(), capacity)
    }

    /// Mark every connection's cached prepared statements stale, as
    /// `DatabasePool::clear_statement_caches` does. Nothing is sent, so a
    /// closed pool or another event loop is no reason to refuse it.
    // [spec:pgorm:req:bindings.connections+5]
    // [spec:pgorm:req:conn.pool.statement-cache.clear+2]
    fn clear_statement_caches(&self) {
        self.state.pool.clear_statement_caches();
    }

    fn status(&self, py: Python<'_>) -> PyResult<(usize, usize, usize, usize)> {
        self.state.check_owner(py)?;
        let status = self.state.pool.status();
        Ok((
            status.max_size,
            status.size,
            status.available,
            status.waiting,
        ))
    }

    fn __repr__(&self) -> String {
        format!("<pgorm native pool closed={}>", self.closed())
    }
}

#[derive(Debug)]
#[pyclass(name = "_Connection", module = "pgorm._native", frozen)]
pub(crate) struct NativeConnection {
    pub(crate) state: Arc<ConnectionState>,
    pub(crate) budget: Option<QueryBudget>,
    pub(crate) detached: Arc<AtomicBool>,
    pub(crate) read_only: bool,
    pub(crate) owned: bool,
}

impl NativeConnection {
    pub(crate) fn ensure_attached(&self) -> PyResult<()> {
        if self.detached.load(Ordering::SeqCst) {
            Err(LifecycleError::new_err(
                "the budgeted connection scope is closed",
            ))
        } else {
            Ok(())
        }
    }
}

#[pymethods]
impl NativeConnection {
    /// A non-owning read-only view of this connection: dropping it never closes
    /// the underlying connection.
    fn as_read_only(&self) -> Self {
        Self {
            state: self.state.clone(),
            budget: self.budget.clone(),
            detached: self.detached.clone(),
            read_only: true,
            owned: false,
        }
    }

    /// A non-owning budgeted view of this connection: dropping or detaching it
    /// never closes the underlying connection.
    fn with_budget(
        &self,
        py: Python<'_>,
        budget: &crate::budget::NativeQueryBudget,
    ) -> PyResult<Self> {
        self.state.pool.check_owner(py)?;
        self.ensure_attached()?;
        self.state.ensure_open().py()?;
        Ok(Self {
            state: self.state.clone(),
            budget: Some(budget.inner.inner().clone()),
            detached: Arc::new(AtomicBool::new(false)),
            read_only: self.read_only,
            owned: false,
        })
    }

    fn detach(&self) {
        self.detached.store(true, Ordering::SeqCst);
    }

    #[pyo3(signature=(*, mode="default", isolation=None, read_only=false))]
    fn begin<'py>(
        &self,
        py: Python<'py>,
        mode: &str,
        isolation: Option<&str>,
        read_only: bool,
    ) -> PyResult<Bound<'py, PyAny>> {
        self.state.pool.check_owner(py)?;
        self.ensure_attached()?;
        self.state.ensure_open().py()?;
        let effective_read_only = self.read_only || read_only;
        if effective_read_only && mode == "read_write" {
            return Err(PyTypeError::new_err(
                "a read-only connection cannot open a read_write transaction",
            ));
        }
        let mode = crate::transactions::mode(mode, isolation)?;
        let state = self.state.clone();
        let budget = self.budget.clone();
        future_into_py(py, async move {
            Ok(crate::transactions::NativeTransaction {
                state: crate::transactions::begin(state, mode).await?,
                budget,
                detached: Arc::new(AtomicBool::new(false)),
                read_only: effective_read_only,
                owned: true,
            })
        })
    }

    /// Open a transaction pgorm runs again from `BEGIN`, up to `retries`
    /// times, while an attempt fails with a serialization failure or a
    /// deadlock.
    #[pyo3(signature=(retries, *, mode="default", isolation=None, read_only=false))]
    fn begin_retrying<'py>(
        &self,
        py: Python<'py>,
        retries: u32,
        mode: &str,
        isolation: Option<&str>,
        read_only: bool,
    ) -> PyResult<Bound<'py, PyAny>> {
        self.state.pool.check_owner(py)?;
        self.ensure_attached()?;
        self.state.ensure_open().py()?;
        let effective_read_only = self.read_only || read_only;
        if effective_read_only && mode == "read_write" {
            return Err(PyTypeError::new_err(
                "a read-only connection cannot open a read_write transaction",
            ));
        }
        let mode = crate::transactions::mode(mode, isolation)?;
        let state = self.state.clone();
        let budget = self.budget.clone();
        future_into_py(py, async move {
            Ok(crate::transactions::NativeRetrying {
                inner: crate::transactions::begin_retrying(state, mode, retries)?,
                budget,
                read_only: effective_read_only,
            })
        })
    }

    fn execute<'py>(
        &self,
        py: Python<'py>,
        query: &Bound<'_, PyAny>,
    ) -> PyResult<Bound<'py, PyAny>> {
        self.ensure_attached()?;
        if self.read_only {
            return Err(PyTypeError::new_err(
                "read-only connection cannot execute write statements",
            ));
        }
        crate::results::execute(
            py,
            crate::execution::Target::Connection(self.state.clone(), false, self.budget.clone()),
            query,
        )
    }

    fn fetch<'py>(
        &self,
        py: Python<'py>,
        query: &Bound<'_, PyAny>,
        mode: &str,
    ) -> PyResult<Bound<'py, PyAny>> {
        self.ensure_attached()?;
        crate::results::fetch(
            py,
            crate::execution::Executor::Held(crate::execution::Target::Connection(
                self.state.clone(),
                self.read_only,
                self.budget.clone(),
            )),
            query,
            mode,
        )
    }

    /// A stream of `query`'s rows, each a `Record`, or what `decoder`, a
    /// disjoint read's or a registered read's, decodes it as.
    #[pyo3(signature = (query, decoder=None))]
    fn stream<'py>(
        &self,
        py: Python<'py>,
        query: &Bound<'_, PyAny>,
        decoder: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Bound<'py, PyAny>> {
        self.ensure_attached()?;
        crate::results::open(
            py,
            crate::results::Source::Connection(
                self.state.clone(),
                self.read_only,
                self.budget.clone(),
            ),
            query,
            crate::results::row_decoder(decoder)?,
        )
    }

    fn notify<'py>(
        &self,
        py: Python<'py>,
        channel: &Bound<'_, PyAny>,
        payload: &Bound<'_, PyAny>,
    ) -> PyResult<Bound<'py, PyAny>> {
        self.ensure_attached()?;
        if self.read_only {
            return Err(PyTypeError::new_err(
                "read-only connection cannot send notifications",
            ));
        }
        crate::listen::notify(
            py,
            crate::execution::Target::Connection(self.state.clone(), false, self.budget.clone()),
            channel,
            payload,
        )
    }

    fn ping<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        self.state.pool.check_owner(py)?;
        self.ensure_attached()?;
        let state = self.state.clone();
        let budget = self.budget.clone();
        future_into_py(py, async move {
            let operation = Operation::begin(state.clone()).py()?;
            ConnectionState::run(operation, &CancellationToken::new(), async |db| {
                let base = db.database();
                let exec = match &budget {
                    Some(b) => pgorm_bindings::Database::Budgeted(&base, b),
                    None => base,
                };
                let row = exec
                    .query_one("SELECT TRUE", &[])
                    .await
                    .map_err(|error| state.pool.failure(&error))?;
                row.try_get::<_, bool>(0)
                    .map_err(|error| state.pool.failure(&pgorm::Error::from(error)))
            })
            .await
            .py()
        })
    }

    fn close<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        self.state.pool.check_owner(py)?;
        self.state.close_now();
        let state = self.state.clone();
        future_into_py(py, async move {
            state.released().await;
            Ok(())
        })
    }

    /// Close the connection, returning it to its pool at once if no
    /// operation holds it, and say whether it did; `close` waits for one an
    /// operation holds.
    // [spec:pgorm:req:bindings.streams+3]
    fn close_now(&self, py: Python<'_>) -> PyResult<bool> {
        self.state.pool.check_owner(py)?;
        Ok(self.state.close_now())
    }

    /// Close the connection and discard it, as `DatabaseConnection::discard`
    /// does, so the pool opens a fresh one in its place; an instrumented
    /// pool's is discarded through the connection it wraps.
    // [spec:pgorm:req:bindings.connections+5]
    fn discard<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        self.state.pool.check_owner(py)?;
        self.state.discard_now();
        let state = self.state.clone();
        future_into_py(py, async move {
            state.discarded().await;
            Ok(())
        })
    }

    fn closed(&self) -> bool {
        self.detached.load(Ordering::SeqCst) || self.state.is_closed()
    }

    fn __repr__(&self) -> String {
        format!("<pgorm native connection closed={}>", self.closed())
    }
}

impl Drop for NativeConnection {
    fn drop(&mut self) {
        if self.owned {
            self.state.close_now();
        }
    }
}

pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    // [spec:pgorm:req:bindings.connections+5]    the channel pgorm-migration's runner notifies
    module.add("STATEMENT_CACHE_CHANNEL", pgorm::STATEMENT_CACHE_CHANNEL)?;
    module.add_class::<NativePool>()?;
    module.add_class::<NativePoolShape>()?;
    module.add_class::<crate::hooks::NativeHookConnection>()?;
    module.add_class::<NativeConnection>()?;
    module.add_class::<crate::transactions::NativeTransaction>()?;
    module.add_class::<crate::transactions::NativeRetrying>()?;
    Ok(())
}
