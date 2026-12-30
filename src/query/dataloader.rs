//! Request-scoped batch coalescing (`BatchLoader<K, V>`) with bounded
//! chunking, per-instance memoization, and error/cancellation/scope isolation.

use std::{
    collections::HashMap,
    fmt,
    future::Future,
    hash::Hash,
    pin::Pin,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use pgorm_query::{IntoValueTuple, ValueTuple};
use tokio::sync::oneshot;

use super::{
    loader::{check_target_ref, collect_buckets, join_source, root_graph, single_target},
    loader_linked::load_linked_by_keys,
};
use crate::{
    Connection, ConnectionPool, DatabasePool, Entity, EntityOrSelect, Error, IntoPrimaryKey,
    Linked, NoContext, PrimaryKey, ReadOnly, ReadOnlyPool, Related, RelationType, ScopeContext,
    ScopedIn, Select,
    error::query_err,
    metric::{BudgetViolation, BudgetedPool, InstrumentedPool, MetricsCollector},
    personal::PurposeAllowed,
};

/// How long a [`BatchLoader`] waits for concurrent `load` calls to accumulate
/// before dispatching a coalesced batch query.
// [spec:pgorm:def:n-plus-one.dataloader]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BatchWindow {
    /// Coalesce calls arriving within one async scheduling turn (`yield_now`).
    #[default]
    Yield,
    /// Coalesce calls arriving within a bounded timer duration.
    Duration(Duration),
}

/// Configuration for a request-scoped [`BatchLoader`].
// [spec:pgorm:def:n-plus-one.dataloader]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatchConfig {
    max_batch_size: usize,
    batch_window: BatchWindow,
    cache_enabled: bool,
}

impl Default for BatchConfig {
    fn default() -> Self {
        Self {
            max_batch_size: 256,
            batch_window: BatchWindow::Yield,
            cache_enabled: true,
        }
    }
}

impl BatchConfig {
    /// Construct a validated [`BatchConfig`], refusing `max_batch_size == 0`.
    pub fn new(
        max_batch_size: usize,
        batch_window: BatchWindow,
        cache_enabled: bool,
    ) -> Result<Self, Error> {
        if max_batch_size == 0 {
            return Err(query_err("BatchConfig max_batch_size must be at least 1"));
        }
        Ok(Self {
            max_batch_size,
            batch_window,
            cache_enabled,
        })
    }

    /// Set the maximum number of distinct keys per dispatched batch query.
    pub fn with_max_batch_size(mut self, max_batch_size: usize) -> Result<Self, Error> {
        if max_batch_size == 0 {
            return Err(query_err("BatchConfig max_batch_size must be at least 1"));
        }
        self.max_batch_size = max_batch_size;
        Ok(self)
    }

    /// Set the coalescing window before dispatching a queued batch.
    pub fn with_batch_window(mut self, batch_window: BatchWindow) -> Self {
        self.batch_window = batch_window;
        self
    }

    /// Enable or disable per-instance memoization.
    pub fn with_cache_enabled(mut self, cache_enabled: bool) -> Self {
        self.cache_enabled = cache_enabled;
        self
    }

    /// Maximum distinct keys dispatched in a single batch query.
    pub fn max_batch_size(&self) -> usize {
        self.max_batch_size
    }

    /// Coalescing window before dispatching queued keys.
    pub fn batch_window(&self) -> BatchWindow {
        self.batch_window
    }

    /// Whether resolved entries are memoized for this loader's lifetime.
    pub fn cache_enabled(&self) -> bool {
        self.cache_enabled
    }
}

/// Connection source that a [`BatchLoader`] executes read batches against:
/// any pool (`DatabasePool`, `ReadOnlyPool`, `InstrumentedPool`,
/// `BudgetedPool`) or a shared `Arc<C>` (`C: Connection + Send + Sync + 'static`).
// [spec:pgorm:def:n-plus-one.dataloader]
// [spec:pgorm:sem:n-plus-one.dataloader.isolation]
pub trait BatchSource: Clone + Send + Sync + 'static {
    /// Borrowed or checked-out read-capable connection for one batch dispatch.
    type Conn<'a>: Connection + Send + Sync
    where
        Self: 'a;

    /// Obtain a connection for executing one batch query.
    fn acquire(&self) -> impl Future<Output = Result<Self::Conn<'_>, Error>> + Send;
}

impl BatchSource for DatabasePool {
    type Conn<'a> = crate::DatabaseConnection;

    fn acquire(&self) -> impl Future<Output = Result<Self::Conn<'_>, Error>> + Send {
        ConnectionPool::get(self)
    }
}

impl BatchSource for ReadOnlyPool {
    type Conn<'a> = crate::ReadOnlyConnection;

    fn acquire(&self) -> impl Future<Output = Result<Self::Conn<'_>, Error>> + Send {
        ConnectionPool::get(self)
    }
}

impl<M: MetricsCollector, P: ConnectionPool + Clone + Send + 'static> BatchSource
    for InstrumentedPool<M, P>
where
    P::Connection: Send + Sync,
{
    type Conn<'a> = crate::metric::InstrumentedConnection<M, P::Connection>;

    fn acquire(&self) -> impl Future<Output = Result<Self::Conn<'_>, Error>> + Send {
        ConnectionPool::get(self)
    }
}

impl<P: ConnectionPool + Clone + Send + 'static> BatchSource for BudgetedPool<P>
where
    P::Connection: Send + Sync,
{
    type Conn<'a> = crate::metric::BudgetedConnection<P::Connection>;

    fn acquire(&self) -> impl Future<Output = Result<Self::Conn<'_>, Error>> + Send {
        ConnectionPool::get(self)
    }
}

impl<C: Connection + Send + Sync + 'static> BatchSource for Arc<C> {
    type Conn<'a> = ReadOnly<'a, C>;

    fn acquire(&self) -> impl Future<Output = Result<Self::Conn<'_>, Error>> + Send {
        let ro = ReadOnly::new(self.as_ref());
        async move { Ok(ro) }
    }
}

type FetchFuture<K, V> = Pin<Box<dyn Future<Output = Result<HashMap<K, V>, Error>> + Send>>;
type FetchFn<K, V> = Arc<dyn Fn(Vec<K>) -> FetchFuture<K, V> + Send + Sync>;

#[derive(Clone, Debug)]
enum BatchFail {
    Budget(Box<BudgetViolation>),
    MissingKey(String),
    Query(String),
}

impl BatchFail {
    fn from_error(err: Error) -> Self {
        match err {
            Error::QueryBudgetExceeded(v) => Self::Budget(v),
            other => Self::Query(other.to_string()),
        }
    }

    fn into_error(self) -> Error {
        match self {
            Self::Budget(v) => Error::QueryBudgetExceeded(v),
            Self::MissingKey(msg) => query_err(msg),
            Self::Query(msg) => Error::Custom(msg),
        }
    }
}

struct LoaderState<K, V> {
    cache: HashMap<K, V>,
    pending_order: Vec<K>,
    pending_waiters: HashMap<K, Vec<oneshot::Sender<Result<V, BatchFail>>>>,
    in_flight: HashMap<K, Vec<oneshot::Sender<Result<V, BatchFail>>>>,
    scheduled: bool,
}

struct LoaderInner<K, V> {
    config: BatchConfig,
    fetcher: FetchFn<K, V>,
    state: Mutex<LoaderState<K, V>>,
}

/// Request-scoped batch coalescer and memoization table.
///
/// Cloning a `BatchLoader` shares its request-scoped queue and cache across
/// concurrent tasks within that request. No state is kept globally; dropping
/// all handles drops the cache immediately.
// [spec:pgorm:def:n-plus-one.dataloader]
// [spec:pgorm:sem:n-plus-one.dataloader.coalesce]
// [spec:pgorm:sem:n-plus-one.dataloader.isolation]
pub struct BatchLoader<K, V> {
    inner: Arc<LoaderInner<K, V>>,
}

impl<K, V> Clone for BatchLoader<K, V> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<K, V> fmt::Debug for BatchLoader<K, V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BatchLoader")
            .field("config", &self.inner.config)
            .finish_non_exhaustive()
    }
}

impl<K, V> BatchLoader<K, V>
where
    K: Eq + Hash + Clone + Send + Sync + 'static,
    V: Clone + Send + Sync + 'static,
{
    /// Construct a custom request-scoped `BatchLoader` backed by an async batch
    /// callback returning a map from requested keys to resolved values.
    ///
    /// If the callback omits a requested key from its returned map, affected
    /// waiters receive a typed error without panicking.
    // [spec:pgorm:def:n-plus-one.dataloader]
    // [spec:pgorm:sem:n-plus-one.dataloader.isolation]
    pub fn custom<F, Fut>(config: BatchConfig, fetcher: F) -> Self
    where
        F: Fn(Vec<K>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<HashMap<K, V>, Error>> + Send + 'static,
    {
        let wrapped: FetchFn<K, V> = Arc::new(move |keys| Box::pin(fetcher(keys)));
        Self {
            inner: Arc::new(LoaderInner {
                config,
                fetcher: wrapped,
                state: Mutex::new(LoaderState {
                    cache: HashMap::new(),
                    pending_order: Vec::new(),
                    pending_waiters: HashMap::new(),
                    in_flight: HashMap::new(),
                    scheduled: false,
                }),
            }),
        }
    }

    /// Coalesced primary-key loader delegating to [`Entity::find_by_ids`].
    // [spec:pgorm:def:n-plus-one.dataloader]
    // [spec:pgorm:sem:n-plus-one.dataloader.coalesce]
    pub fn by_id<E, S>(source: S, config: BatchConfig) -> BatchLoader<K, Option<E::Model>>
    where
        E: Entity + ScopedIn<NoContext> + 'static,
        E::Model: Send + Sync,
        K: IntoPrimaryKey<<E::PrimaryKey as PrimaryKey>::ValueType>,
        S: BatchSource,
    {
        BatchLoader::custom(config, move |keys: Vec<K>| {
            let source = source.clone();
            async move {
                let conn = source.acquire().await?;
                let aligned = E::find_by_ids(keys.clone()).all_aligned(&conn).await?;
                Ok(keys.into_iter().zip(aligned).collect())
            }
        })
    }

    /// Scoped primary-key loader bound to a fixed [`ScopeContext`], delegating
    /// to [`Entity::find_by_ids_for`].
    // [spec:pgorm:def:n-plus-one.dataloader]
    // [spec:pgorm:sem:n-plus-one.dataloader.isolation]
    pub fn by_id_for<E, Cx, S>(
        source: S,
        cx: Cx,
        config: BatchConfig,
    ) -> BatchLoader<K, Option<E::Model>>
    where
        E: Entity + ScopedIn<Cx> + PurposeAllowed<Cx::Activity> + 'static,
        E::Model: Send + Sync,
        Cx: ScopeContext + Send + Sync + 'static,
        K: IntoPrimaryKey<<E::PrimaryKey as PrimaryKey>::ValueType>,
        S: BatchSource,
    {
        let cx = Arc::new(cx);
        BatchLoader::custom(config, move |keys: Vec<K>| {
            let source = source.clone();
            let cx = Arc::clone(&cx);
            async move {
                let conn = source.acquire().await?;
                let aligned = E::find_by_ids_for(cx.as_ref(), keys.clone())
                    .all_aligned(&conn)
                    .await?;
                Ok(keys.into_iter().zip(aligned).collect())
            }
        })
    }

    /// Coalesced to-many relation loader keyed by the parent relation key,
    /// delegating to pgorm's batched relation loader.
    // [spec:pgorm:def:n-plus-one.dataloader]
    // [spec:pgorm:sem:n-plus-one.dataloader.coalesce]
    pub fn for_relation<P, R, Q, S>(
        source: S,
        stmt: Q,
        config: BatchConfig,
    ) -> BatchLoader<K, Vec<R::Model>>
    where
        P: Entity + Related<R> + 'static,
        R: Entity + 'static,
        R::Model: Send + Sync,
        Q: EntityOrSelect<R>,
        K: IntoValueTuple,
        S: BatchSource,
    {
        let select = stmt.into_select();
        BatchLoader::custom(config, move |keys: Vec<K>| {
            let source = source.clone();
            let select = select.clone();
            async move {
                let rel_def = <P as Related<R>>::to();
                if <P as Related<R>>::via().is_some() {
                    return Err(query_err("for_relation requires a direct HasMany relation"));
                }
                if rel_def.rel_type == RelationType::HasOne {
                    return Err(query_err(
                        "Relation is HasOne; use BatchLoader::for_relation_one",
                    ));
                }
                check_target_ref(&rel_def)?;
                let from_col = rel_def.columns.from_key();
                let tuples: Vec<ValueTuple> = keys
                    .iter()
                    .cloned()
                    .map(IntoValueTuple::into_value_tuple)
                    .collect();
                let conn = source.acquire().await?;
                let graph = join_source::<R, P>(root_graph::<R>(select), rel_def);
                let buckets = collect_buckets(graph, &tuples, &from_col, &conn).await?;
                Ok(keys.into_iter().zip(buckets).collect())
            }
        })
    }

    /// Coalesced to-one (`HasOne` / `BelongsTo`) relation loader keyed by the
    /// parent relation key.
    // [spec:pgorm:def:n-plus-one.dataloader]
    // [spec:pgorm:sem:n-plus-one.dataloader.coalesce]
    pub fn for_relation_one<P, R, Q, S>(
        source: S,
        stmt: Q,
        config: BatchConfig,
    ) -> BatchLoader<K, Option<R::Model>>
    where
        P: Entity + Related<R> + 'static,
        R: Entity + 'static,
        R::Model: Send + Sync,
        Q: EntityOrSelect<R>,
        K: IntoValueTuple,
        S: BatchSource,
    {
        let select = stmt.into_select();
        BatchLoader::custom(config, move |keys: Vec<K>| {
            let source = source.clone();
            let select = select.clone();
            async move {
                let rel_def = <P as Related<R>>::to();
                if <P as Related<R>>::via().is_some() || rel_def.rel_type == RelationType::HasMany {
                    return Err(query_err("for_relation_one requires a to-one relation"));
                }
                check_target_ref(&rel_def)?;
                let from_col = rel_def.columns.from_key();
                let tuples: Vec<ValueTuple> = keys
                    .iter()
                    .cloned()
                    .map(IntoValueTuple::into_value_tuple)
                    .collect();
                let conn = source.acquire().await?;
                let graph = join_source::<R, P>(root_graph::<R>(select), rel_def);
                let buckets = collect_buckets(graph, &tuples, &from_col, &conn).await?;
                let mut out = HashMap::with_capacity(keys.len());
                for ((k, tuple), bucket) in keys.into_iter().zip(tuples).zip(buckets) {
                    out.insert(k, single_target::<R>(bucket, &tuple, &from_col)?);
                }
                Ok(out)
            }
        })
    }

    /// Coalesced [`Linked`] chain loader keyed by the starting entity's
    /// primary key, delegating to pgorm's batched `load_linked` execution.
    // [spec:pgorm:def:n-plus-one.dataloader]
    // [spec:pgorm:sem:n-plus-one.dataloader.coalesce]
    pub fn for_linked<L, S>(
        source: S,
        link: L,
        config: BatchConfig,
    ) -> BatchLoader<K, Vec<<L::ToEntity as Entity>::Model>>
    where
        L: Linked + Clone + Send + Sync + 'static,
        L::FromEntity: 'static,
        L::ToEntity: ScopedIn<NoContext> + 'static,
        <L::ToEntity as Entity>::Model: Send + Sync,
        K: IntoPrimaryKey<<<L::FromEntity as Entity>::PrimaryKey as PrimaryKey>::ValueType>,
        S: BatchSource,
    {
        BatchLoader::custom(config, move |keys: Vec<K>| {
            let source = source.clone();
            let link = link.clone();
            async move {
                let tuples: Vec<ValueTuple> = keys
                    .iter()
                    .cloned()
                    .map(|k| k.into_primary_key().into_value_tuple())
                    .collect();
                let conn = source.acquire().await?;
                let buckets = load_linked_by_keys::<L::FromEntity, L, _>(
                    tuples,
                    link,
                    L::ToEntity::find(),
                    None,
                    &conn,
                )
                .await?;
                Ok(keys.into_iter().zip(buckets).collect())
            }
        })
    }

    /// Scoped [`Linked`] chain loader bound to a fixed [`ScopeContext`].
    // [spec:pgorm:def:n-plus-one.dataloader]
    // [spec:pgorm:sem:n-plus-one.dataloader.isolation]
    pub fn for_linked_for<Cx, L, S>(
        source: S,
        cx: Cx,
        link: L,
        config: BatchConfig,
    ) -> BatchLoader<K, Vec<<L::ToEntity as Entity>::Model>>
    where
        Cx: ScopeContext + Send + Sync + 'static,
        L: Linked + Clone + Send + Sync + 'static,
        L::FromEntity: 'static,
        L::ToEntity: ScopedIn<Cx> + PurposeAllowed<Cx::Activity> + 'static,
        <L::ToEntity as Entity>::Model: Send + Sync,
        K: IntoPrimaryKey<<<L::FromEntity as Entity>::PrimaryKey as PrimaryKey>::ValueType>,
        S: BatchSource,
    {
        let cx = Arc::new(cx);
        BatchLoader::custom(config, move |keys: Vec<K>| {
            let source = source.clone();
            let cx = Arc::clone(&cx);
            let link = link.clone();
            async move {
                let tuples: Vec<ValueTuple> = keys
                    .iter()
                    .cloned()
                    .map(|k| k.into_primary_key().into_value_tuple())
                    .collect();
                let conn = source.acquire().await?;
                let select = Select::<L::ToEntity, Cx::Activity>::scoped(
                    &L::ToEntity::default(),
                    cx.as_ref(),
                )
                .into_select();
                let buckets = load_linked_by_keys::<L::FromEntity, L, _>(
                    tuples,
                    link,
                    select,
                    Some(cx.as_ref()),
                    &conn,
                )
                .await?;
                Ok(keys.into_iter().zip(buckets).collect())
            }
        })
    }

    /// Load a single key, coalescing with concurrent callers arriving within
    /// `batch_window` and serving memoized hits when `cache_enabled` is true.
    // [spec:pgorm:sem:n-plus-one.dataloader.coalesce]
    // [spec:pgorm:sem:n-plus-one.dataloader.isolation]
    pub async fn load(&self, key: K) -> Result<V, Error> {
        let (rx, should_yield) = {
            let mut state = self
                .inner
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if self.inner.config.cache_enabled
                && let Some(hit) = state.cache.get(&key)
            {
                return Ok(hit.clone());
            }
            let (tx, rx) = oneshot::channel();
            let should_yield = if self.inner.config.cache_enabled
                && let Some(waiters) = state.in_flight.get_mut(&key)
            {
                waiters.push(tx);
                false
            } else {
                if !state.pending_waiters.contains_key(&key) {
                    state.pending_order.push(key.clone());
                }
                state.pending_waiters.entry(key).or_default().push(tx);
                match self.inner.config.batch_window {
                    BatchWindow::Yield => true,
                    BatchWindow::Duration(duration) => {
                        if !state.scheduled {
                            state.scheduled = true;
                            let inner = Arc::clone(&self.inner);
                            tokio::spawn(async move {
                                tokio::time::sleep(duration).await;
                                dispatch_pending(&inner);
                            });
                        }
                        false
                    }
                }
            };
            (rx, should_yield)
        };

        if should_yield {
            tokio::task::yield_now().await;
            dispatch_pending(&self.inner);
        }

        match rx.await {
            Ok(Ok(val)) => Ok(val),
            Ok(Err(fail)) => Err(fail.into_error()),
            Err(_) => Err(query_err("BatchLoader batch task ended before replying")),
        }
    }

    /// Load multiple keys in submission order, coalescing them into chunked
    /// batch queries.
    // [spec:pgorm:sem:n-plus-one.dataloader.coalesce]
    pub async fn load_many<I>(&self, keys: I) -> Result<Vec<V>, Error>
    where
        I: IntoIterator<Item = K>,
    {
        let futures: Vec<_> = keys.into_iter().map(|k| self.load(k)).collect();
        futures::future::try_join_all(futures).await
    }

    /// Insert a precomputed `(key, value)` entry into this loader's
    /// request-scoped cache (no-op when `cache_enabled` is false).
    // [spec:pgorm:def:n-plus-one.dataloader]
    pub fn prime(&self, key: K, value: V) {
        if !self.inner.config.cache_enabled {
            return;
        }
        let mut state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        state.cache.insert(key, value);
    }

    /// Remove `key` from this loader's request-scoped cache.
    // [spec:pgorm:def:n-plus-one.dataloader]
    pub fn clear(&self, key: &K) {
        let mut state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        state.cache.remove(key);
    }

    /// Evict all entries from this loader's request-scoped cache.
    // [spec:pgorm:def:n-plus-one.dataloader]
    pub fn clear_all(&self) {
        let mut state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        state.cache.clear();
    }
}

fn dispatch_pending<K, V>(inner: &Arc<LoaderInner<K, V>>)
where
    K: Eq + Hash + Clone + Send + Sync + 'static,
    V: Clone + Send + Sync + 'static,
{
    let chunks: Vec<Vec<(K, Vec<oneshot::Sender<Result<V, BatchFail>>>)>> = {
        let mut state = inner.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.scheduled = false;
        let order = std::mem::take(&mut state.pending_order);
        let mut waiters = std::mem::take(&mut state.pending_waiters);

        let mut drained = Vec::with_capacity(order.len());
        for key in order {
            if let Some(list) = waiters.remove(&key) {
                if inner.config.cache_enabled {
                    state.in_flight.entry(key.clone()).or_default();
                }
                drained.push((key, list));
            }
        }

        let max = inner.config.max_batch_size;
        let mut chunks = Vec::new();
        let mut iter = drained.into_iter();
        loop {
            let chunk: Vec<_> = iter.by_ref().take(max).collect();
            if chunk.is_empty() {
                break;
            }
            chunks.push(chunk);
        }
        chunks
    };

    for chunk in chunks {
        let inner = Arc::clone(inner);
        // Spawn each chunk independently so an error in one chunk never
        // poisons sibling chunks and waiter drops never cancel the DB query.
        tokio::spawn(async move {
            run_chunk(inner, chunk).await;
        });
    }
}

async fn run_chunk<K, V>(
    inner: Arc<LoaderInner<K, V>>,
    chunk: Vec<(K, Vec<oneshot::Sender<Result<V, BatchFail>>>)>,
) where
    K: Eq + Hash + Clone + Send + Sync + 'static,
    V: Clone + Send + Sync + 'static,
{
    let keys: Vec<K> = chunk.iter().map(|(k, _)| k.clone()).collect();
    let outcome = (inner.fetcher)(keys).await;

    let extra_waiters: Vec<(K, Vec<oneshot::Sender<Result<V, BatchFail>>>)> = {
        let mut state = inner.state.lock().unwrap_or_else(PoisonError::into_inner);
        let mut extras = Vec::with_capacity(chunk.len());
        match &outcome {
            Ok(resolved) => {
                for (key, _) in &chunk {
                    let attached = state.in_flight.remove(key).unwrap_or_default();
                    if inner.config.cache_enabled
                        && let Some(val) = resolved.get(key)
                    {
                        state.cache.insert(key.clone(), val.clone());
                    }
                    extras.push((key.clone(), attached));
                }
            }
            Err(_) => {
                for (key, _) in &chunk {
                    let attached = state.in_flight.remove(key).unwrap_or_default();
                    extras.push((key.clone(), attached));
                }
            }
        }
        extras
    };

    match outcome {
        Ok(mut resolved) => {
            for ((key, mut initial), (_, attached)) in chunk.into_iter().zip(extra_waiters) {
                initial.extend(attached);
                match resolved.remove(&key) {
                    Some(val) => {
                        for tx in initial {
                            let _ = tx.send(Ok(val.clone()));
                        }
                    }
                    None => {
                        let fail = BatchFail::MissingKey(
                            "BatchLoader custom callback omitted a requested key".to_owned(),
                        );
                        for tx in initial {
                            let _ = tx.send(Err(fail.clone()));
                        }
                    }
                }
            }
        }
        Err(err) => {
            let fail = BatchFail::from_error(err);
            for ((_, mut initial), (_, attached)) in chunk.into_iter().zip(extra_waiters) {
                initial.extend(attached);
                for tx in initial {
                    let _ = tx.send(Err(fail.clone()));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn batch_config_rejects_zero_size() {
        assert!(BatchConfig::new(0, BatchWindow::Yield, true).is_err());
        assert!(BatchConfig::default().with_max_batch_size(0).is_err());
        let cfg = BatchConfig::default()
            .with_max_batch_size(16)
            .expect("non-zero batch size");
        assert_eq!(cfg.max_batch_size(), 16);
    }

    #[tokio::test]
    async fn custom_loader_coalesces_chunks_and_isolates_missing_key() {
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_ref = Arc::clone(&calls);
        let cfg = BatchConfig::default()
            .with_max_batch_size(2)
            .expect("valid size");
        let loader = BatchLoader::<i32, i32>::custom(cfg, move |keys| {
            let calls_ref = Arc::clone(&calls_ref);
            async move {
                calls_ref.fetch_add(1, Ordering::SeqCst);
                let mut map = HashMap::new();
                for k in keys {
                    if k != 99 {
                        map.insert(k, k * 10);
                    }
                }
                Ok(map)
            }
        });

        let (a, b, c, missing) = tokio::join!(
            loader.load(1),
            loader.load(1),
            loader.load(2),
            loader.load(99),
        );
        assert_eq!(a.expect("key 1"), 10);
        assert_eq!(b.expect("dup key 1"), 10);
        assert_eq!(c.expect("key 2"), 20);
        assert!(missing.is_err(), "omitted key must return typed error");
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }
}
