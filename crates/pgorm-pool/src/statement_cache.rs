//! Caching of prepared statements.

use std::{
    borrow::Cow,
    collections::HashMap,
    fmt,
    future::Future,
    sync::{
        Arc, Mutex, RwLock, Weak,
        atomic::{AtomicU64, Ordering},
    },
};

use pgorm_driver::{Client as PgClient, Error, Statement, types::Type};
use tokio::sync::OnceCell;

use crate::{ClientWrapper, StatementCacheSize, cache_listener};

/// Structure holding a reference to all [`StatementCache`]s and providing
/// access for clearing all caches and removing single statements from them.
// [spec:pgorm:sem:conn.pool.statement-cache+6]    manager-level registry
#[derive(Default, Debug)]
pub struct StatementCaches {
    caches: Mutex<Vec<Weak<StatementCache>>>,
    /// Counts [`StatementCaches::clear_before_reuse`] calls and the clears
    /// the statement-cache listener hears. A connection whose cache was last
    /// cleared at an older count is cleared before it is lent. Shared with the
    /// listener's task, which must not hold the manager.
    pub(crate) generation: Arc<AtomicU64>,
}

impl StatementCaches {
    /// Registers a newly created connection's cache. The cache is empty, so it
    /// is current with every clear asked for so far.
    pub(crate) fn attach(&self, client: &mut ClientWrapper) {
        client.cache_generation = self.generation.load(Ordering::Acquire);
        let cache = Arc::downgrade(&client.statement_cache);
        self.caches.lock().unwrap().push(cache);
    }

    pub(crate) fn detach(&self, cache: &Arc<StatementCache>) {
        let cache = Arc::downgrade(cache);
        self.caches.lock().unwrap().retain(|sc| !sc.ptr_eq(&cache));
    }

    /// Clears [`StatementCache`] of all connections which were handed out by a
    /// [`Manager`](crate::Manager).
    ///
    /// Every cache is cleared at once, including those of connections that are
    /// checked out and running statements. An in-flight preparation holds its
    /// own detached cell and will not resurrect the cleared entry when it
    /// finishes; after DDL prefer [`StatementCaches::clear_before_reuse`].
    pub fn clear(&self) {
        let caches = self.caches.lock().unwrap();
        for cache in caches.iter() {
            if let Some(cache) = cache.upgrade() {
                cache.clear();
            }
        }
    }

    /// Marks the [`StatementCache`] of every connection handed out so far as
    /// stale: an idle connection's is cleared before the pool next lends it,
    /// and one checked out at the time keeps its statements until it is
    /// returned and is cleared before it is lent again.
    ///
    /// A cleared statement is closed on the server when its last handle drops,
    /// which for a statement no `Row` still holds is the clear itself, so the
    /// server-side prepared statements are deallocated rather than left until
    /// the connection closes.
    ///
    /// Call it after DDL that changes what a cached plan depends on: PostgreSQL
    /// re-plans most such changes itself, but not a domain's default.
    // [spec:pgorm:req:conn.pool.statement-cache.clear+2]    bump the generation
    pub fn clear_before_reuse(&self) {
        cache_listener::advance(&self.generation);
    }

    /// Clears `client`'s cache if a [`StatementCaches::clear_before_reuse`]
    /// has been asked for since it was last cleared. Called only while the
    /// pool holds the connection idle, so no statement of its owner's can be
    /// mid-preparation.
    // [spec:pgorm:req:conn.pool.statement-cache.clear+2]    an idle connection catches up before it is lent
    pub(crate) fn bring_up_to_date(&self, client: &mut ClientWrapper) {
        let current = self.generation.load(Ordering::Acquire);
        if client.cache_generation != current {
            client.statement_cache.clear();
            client.cache_generation = current;
        }
    }

    /// Removes statement from all caches which were handed out by a
    /// [`Manager`](crate::Manager).
    pub fn remove(&self, query: &str, types: &[Type]) {
        let caches = self.caches.lock().unwrap();
        for cache in caches.iter() {
            if let Some(cache) = cache.upgrade() {
                drop(cache.remove(query, types));
            }
        }
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct StatementCacheKey<'a> {
    query: Cow<'a, str>,
    types: Cow<'a, [Type]>,
}

impl<'a> StatementCacheKey<'a> {
    fn borrowed(query: &'a str, types: &'a [Type]) -> Self {
        Self {
            query: Cow::Borrowed(query),
            types: Cow::Borrowed(types),
        }
    }

    fn owned(query: &str, types: &[Type]) -> StatementCacheKey<'static> {
        StatementCacheKey {
            query: Cow::Owned(query.to_owned()),
            types: Cow::Owned(types.to_owned()),
        }
    }
}

/// Bounded map of lazily prepared cells.
///
/// Each key maps to an `Arc<OnceCell<V>>` so concurrent callers for the same
/// key coalesce into one preparation, and `clear()`/`remove()` detaches an
/// in-flight cell rather than letting it resurrect the evicted key on completion.
struct StatementCacheInner<V> {
    map: RwLock<HashMap<StatementCacheKey<'static>, Arc<OnceCell<V>>>>,
    capacity: StatementCacheSize,
}

impl<V: Clone> StatementCacheInner<V> {
    fn new(capacity: StatementCacheSize) -> Self {
        Self {
            map: RwLock::new(HashMap::new()),
            capacity,
        }
    }

    fn size(&self) -> usize {
        self.map
            .read()
            .unwrap()
            .values()
            .filter(|cell| cell.initialized())
            .count()
    }

    fn clear(&self) {
        let drained: Vec<_> = {
            let mut map = self.map.write().unwrap();
            map.drain().collect()
        };
        drop(drained);
    }

    fn remove(&self, query: &str, types: &[Type]) -> Option<V> {
        let cell = self
            .map
            .write()
            .unwrap()
            .remove(&StatementCacheKey::owned(query, types))?;
        cell.get().cloned()
    }

    /// Returns the cell for `query`/`types`, inserting a fresh empty cell (and
    /// evicting one existing entry first when at capacity) if absent.
    // [spec:pgorm:req:conn.pool.statement-cache.bound+2]    evict one to make room
    fn cell(&self, query: &str, types: &[Type]) -> Option<Arc<OnceCell<V>>> {
        let capacity = self.capacity.limit()?;
        if let Some(cell) = self
            .map
            .read()
            .unwrap()
            .get(&StatementCacheKey::borrowed(query, types))
        {
            return Some(cell.clone());
        }
        let key = StatementCacheKey::owned(query, types);
        // Drop any evicted cell after releasing the guard, because dropping
        // the last handle to a `Statement` queues a `Close` on the connection.
        let (evicted, cell) = {
            let mut map = self.map.write().unwrap();
            if let Some(cell) = map.get(&key) {
                (None, cell.clone())
            } else {
                let evicted = if map.len() >= capacity.get() {
                    map.keys()
                        .next()
                        .cloned()
                        .and_then(|victim| map.remove(&victim))
                } else {
                    None
                };
                let cell = Arc::new(OnceCell::new());
                let _ = map.insert(key, cell.clone());
                (evicted, cell)
            }
        };
        drop(evicted);
        Some(cell)
    }

    #[cfg(feature = "turso")]
    fn replace(&self, query: &str, types: &[Type], value: V) {
        let Some(capacity) = self.capacity.limit() else {
            return;
        };
        let key = StatementCacheKey::owned(query, types);
        let cell = Arc::new(OnceCell::from(value));
        let (evicted_victim, previous) = {
            let mut map = self.map.write().unwrap();
            let evicted_victim = if map.len() >= capacity.get() && !map.contains_key(&key) {
                map.keys()
                    .next()
                    .cloned()
                    .and_then(|victim| map.remove(&victim))
            } else {
                None
            };
            let previous = map.insert(key, cell);
            (evicted_victim, previous)
        };
        drop(evicted_victim);
        drop(previous);
    }

    async fn get_or_try_init<F, Fut, E>(&self, query: &str, types: &[Type], init: F) -> Result<V, E>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<V, E>>,
    {
        let Some(cell) = self.cell(query, types) else {
            return init().await;
        };
        cell.get_or_try_init(init).await.cloned()
    }
}

/// Representation of a cache of [`Statement`]s.
///
/// [`StatementCache`] is bound to one [`Client`](crate::Client), and
/// [`Statement`]s generated by that [`Client`](crate::Client) must not be used
/// with other [`Client`](crate::Client)s.
///
/// Preparing the same statement from several tasks at once is coalesced: one of
/// them sends a `PREPARE` to the database while the others wait for its result,
/// so a burst of concurrent requests for an uncached statement costs a single
/// round trip rather than one per task. If that preparation fails or its task
/// is cancelled, one of the waiting tasks starts a fresh one instead of failing
/// along with it, and nothing is cached until a preparation succeeds.
// [spec:pgorm:sem:conn.pool.statement-cache+6]
pub struct StatementCache {
    inner: StatementCacheInner<Statement>,
}

impl fmt::Debug for StatementCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StatementCache")
            .field("size", &self.inner.size())
            .finish()
    }
}

impl StatementCache {
    pub(crate) fn new(capacity: StatementCacheSize) -> Self {
        Self {
            inner: StatementCacheInner::new(capacity),
        }
    }

    /// Returns current size of this [`StatementCache`].
    pub fn size(&self) -> usize {
        self.inner.size()
    }

    /// Clears this [`StatementCache`].
    ///
    /// **Important:** This only clears the [`StatementCache`] of one
    /// [`Client`](crate::Client) instance. If you want to clear the
    /// [`StatementCache`] of all [`Client`](crate::Client)s
    /// you should be calling `pool.manager().statement_caches.clear()` instead.
    pub fn clear(&self) {
        self.inner.clear();
    }

    /// Removes a [`Statement`] from this [`StatementCache`].
    ///
    /// **Important:** This only removes a [`Statement`] from one
    /// [`Client`](crate::Client) cache. If you want to remove a [`Statement`]
    /// from all [`StatementCaches`] you should be calling
    /// `pool.manager().statement_caches.remove()` instead.
    pub fn remove(&self, query: &str, types: &[Type]) -> Option<Statement> {
        self.inner.remove(query, types)
    }

    /// Removes the native statement at this key only if it is invalidated.
    ///
    /// A concurrent caller may have replaced the invalidated handle before
    /// its error was received. That fresh entry remains cached.
    // [spec:pgorm:req:conn.pool.statement-cache.invalidate+6]
    #[cfg(feature = "turso")]
    pub fn remove_invalidated(&self, query: &str, types: &[Type]) {
        self.discard_invalidated(query, types);
    }

    /// A stream can discover invalidation after its creation returned. Remove
    /// that handle on the next lookup, without replaying its operation.
    // [spec:pgorm:req:conn.pool.statement-cache.invalidate+6]
    #[cfg(feature = "turso")]
    fn discard_invalidated(&self, query: &str, types: &[Type]) {
        let key = StatementCacheKey::owned(query, types);
        let evicted = {
            let mut map = self.inner.map.write().unwrap();
            if map
                .get(&key)
                .and_then(|cell| cell.get())
                .is_some_and(Statement::is_invalidated)
            {
                map.remove(&key)
            } else {
                None
            }
        };
        drop(evicted);
    }

    /// Creates a new prepared [`Statement`] using this [`StatementCache`], if
    /// possible.
    ///
    /// See [`pgorm_driver::Client::prepare()`].
    pub async fn prepare(&self, client: &PgClient, query: &str) -> Result<Statement, Error> {
        self.prepare_typed(client, query, &[]).await
    }

    /// Creates a new prepared [`Statement`] with specifying its [`Type`]s
    /// explicitly using this [`StatementCache`], if possible.
    ///
    /// Under [`StatementCacheSize::Disabled`] nothing is stored or looked up,
    /// so this is [`pgorm_driver::Client::prepare_typed()`] itself.
    ///
    /// See [`pgorm_driver::Client::prepare_typed()`].
    // [spec:pgorm:req:conn.pool.statement-cache.bound+2]    Disabled prepares afresh
    pub async fn prepare_typed(
        &self,
        client: &PgClient,
        query: &str,
        types: &[Type],
    ) -> Result<Statement, Error> {
        if self.inner.capacity.limit().is_none() {
            return client.prepare_typed(query, types).await;
        }

        // [spec:pgorm:sem:turso.cleanup] preparation follows queued rollback before using its restored context
        #[cfg(feature = "turso")]
        if client.has_pending_turso_restore() {
            let stmt = client.prepare_typed(query, types).await?;
            self.inner.replace(query, types, stmt.clone());
            return Ok(stmt);
        }

        #[cfg(feature = "turso")]
        {
            let invalidated = self
                .inner
                .map
                .read()
                .unwrap()
                .get(&StatementCacheKey::borrowed(query, types))
                .and_then(|cell| cell.get())
                .is_some_and(Statement::is_invalidated);
            if invalidated {
                self.discard_invalidated(query, types);
            }
        }

        self.inner
            .get_or_try_init(query, types, || client.prepare_typed(query, types))
            .await
    }
}

#[cfg(test)]
mod tests {
    use std::{
        num::NonZeroUsize,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
    };

    use tokio::sync::{Notify, oneshot};

    use super::*;

    #[tokio::test]
    async fn initializes_on_miss_and_caches() {
        let cache = StatementCacheInner::<u32>::new(StatementCacheSize::default());
        let calls = AtomicUsize::new(0);

        let first = cache
            .get_or_try_init("q", &[], || async {
                let _ = calls.fetch_add(1, Ordering::Relaxed);
                Ok::<u32, ()>(42)
            })
            .await
            .unwrap();
        assert_eq!(first, 42);
        assert_eq!(cache.size(), 1);

        let second = cache
            .get_or_try_init("q", &[], || async {
                let _ = calls.fetch_add(1, Ordering::Relaxed);
                Ok::<u32, ()>(99)
            })
            .await
            .unwrap();
        assert_eq!(second, 42);
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        assert_eq!(cache.size(), 1);
    }

    #[tokio::test]
    async fn borrowed_key_matches_stored_owned_key() {
        let cache = StatementCacheInner::<u32>::new(StatementCacheSize::default());

        let query = String::from("SELECT $1");
        let types = vec![Type::INT4];
        let first = cache
            .get_or_try_init(&query, &types, || async { Ok::<u32, ()>(1) })
            .await
            .unwrap();
        assert_eq!(first, 1);

        let second = cache
            .get_or_try_init("SELECT $1", &[Type::INT4], || async { Ok::<u32, ()>(2) })
            .await
            .unwrap();
        assert_eq!(second, 1);
        assert_eq!(cache.size(), 1);

        let other = cache
            .get_or_try_init("SELECT $1", &[Type::TEXT], || async { Ok::<u32, ()>(3) })
            .await
            .unwrap();
        assert_eq!(other, 3);
        assert_eq!(cache.size(), 2);

        assert_eq!(cache.remove("SELECT $1", &types), Some(1));
        assert_eq!(cache.size(), 1);
    }

    #[tokio::test]
    async fn coalesces_concurrent_initializations() {
        let cache = Arc::new(StatementCacheInner::<u32>::new(
            StatementCacheSize::default(),
        ));
        let calls = Arc::new(AtomicUsize::new(0));
        let started = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());

        let mut handles = Vec::with_capacity(64);
        for _ in 0..64 {
            let cache = cache.clone();
            let calls = calls.clone();
            let started = started.clone();
            let release = release.clone();
            handles.push(tokio::spawn(async move {
                cache
                    .get_or_try_init("SELECT $1", &[Type::INT4], || async move {
                        let _ = calls.fetch_add(1, Ordering::Relaxed);
                        started.notify_one();
                        release.notified().await;
                        Ok::<u32, ()>(7)
                    })
                    .await
                    .unwrap()
            }));
        }

        started.notified().await;
        release.notify_waiters();

        for handle in handles {
            assert_eq!(handle.await.unwrap(), 7);
        }
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        assert_eq!(cache.size(), 1);
    }

    #[tokio::test]
    async fn size_accounting_with_uninitialized_cells() {
        let cache = StatementCacheInner::<u32>::new(StatementCacheSize::default());

        let _ = cache
            .get_or_try_init("q", &[], || async { Err::<u32, ()>(()) })
            .await;
        assert_eq!(cache.size(), 0);
        assert_eq!(cache.remove("q", &[]), None);
        assert_eq!(cache.size(), 0);

        let value = cache
            .get_or_try_init("q", &[], || async { Ok::<u32, ()>(1) })
            .await
            .unwrap();
        assert_eq!(value, 1);
        assert_eq!(cache.size(), 1);

        assert_eq!(cache.remove("q", &[]), Some(1));
        assert_eq!(cache.size(), 0);
    }

    #[tokio::test]
    async fn clear_resets() {
        let cache = StatementCacheInner::<u32>::new(StatementCacheSize::default());

        for i in 0..5u32 {
            let query = format!("q{i}");
            let _ = cache
                .get_or_try_init(&query, &[], || async { Ok::<u32, ()>(i) })
                .await
                .unwrap();
        }
        assert_eq!(cache.size(), 5);

        cache.clear();
        assert_eq!(cache.size(), 0);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn clear_during_initialization_does_not_resurrect() {
        assert_eq!(evict_during_initialization(|cache| cache.clear()).await, 1);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn remove_during_initialization_does_not_resurrect() {
        assert_eq!(
            evict_during_initialization(|cache| {
                assert_eq!(cache.remove("q", &[]), None);
            })
            .await,
            1
        );
    }

    #[tokio::test]
    async fn capacity_bound_evicts_and_disabled_caches_nothing() {
        let bounded = StatementCacheInner::<u32>::new(StatementCacheSize::Bounded(
            NonZeroUsize::new(2).unwrap(),
        ));
        for i in 0..5u32 {
            let query = format!("q{i}");
            let _ = bounded
                .get_or_try_init(&query, &[], || async { Ok::<u32, ()>(i) })
                .await
                .unwrap();
            assert!(bounded.size() <= 2);
        }
        assert_eq!(bounded.size(), 2);

        let disabled = StatementCacheInner::<u32>::new(StatementCacheSize::Disabled);
        let calls = AtomicUsize::new(0);
        for _ in 0..2 {
            let _ = disabled
                .get_or_try_init("q", &[], || async {
                    let _ = calls.fetch_add(1, Ordering::Relaxed);
                    Ok::<u32, ()>(1)
                })
                .await
                .unwrap();
        }
        assert_eq!(calls.load(Ordering::Relaxed), 2);
        assert_eq!(disabled.size(), 0);
    }

    async fn evict_during_initialization(evict: impl FnOnce(&StatementCacheInner<u32>)) -> u32 {
        let cache = Arc::new(StatementCacheInner::<u32>::new(
            StatementCacheSize::default(),
        ));
        let (gate_tx, gate_rx) = oneshot::channel::<()>();
        let (started_tx, started_rx) = oneshot::channel::<()>();

        let task_a = {
            let cache = cache.clone();
            tokio::spawn(async move {
                cache
                    .get_or_try_init("q", &[], || async move {
                        let _ = started_tx.send(());
                        let _ = gate_rx.await;
                        Ok::<u32, ()>(0)
                    })
                    .await
            })
        };

        let _ = started_rx.await;
        assert_eq!(cache.size(), 0);
        evict(&cache);

        let _ = gate_tx.send(());
        assert_eq!(task_a.await.unwrap(), Ok(0));
        assert_eq!(cache.size(), 0);

        cache
            .get_or_try_init("q", &[], || async { Ok::<u32, ()>(1) })
            .await
            .unwrap()
    }
}
