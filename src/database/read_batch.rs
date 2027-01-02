//! High-level wire pipelining for independent read operations over a single
//! [`Connection`].

use std::{any::Any, fmt, future::Future, marker::PhantomData, pin::Pin};

use pgorm_driver::{Row, error::SqlState, types::ToSql};

use crate::{
    Connection, DecodeRow, Entity, EntityOrSelect, Error, GraphItem, GraphRow, Linked, LoadRelated,
    LockRunsOn, Model, NoContext, Paginate, ReadOnly, Related, RunsOn, ScopedIn, Select,
    SelectByIds, SelectGraph, SqlText, Unsliced, personal::PurposeAllowed,
};

type BoxedReadFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Box<dyn Any + Send>, Error>> + Send + 'a>>;
type ReadOp<'a, C> = Box<dyn FnOnce(ReadOnly<'a, C>) -> BoxedReadFuture<'a> + Send + 'a>;

/// Move-only typed token referencing one queued read inside a [`ReadBatch`]
/// for retrieving its decoded result from [`BatchResults::take`].
// [spec:pgorm:def:n-plus-one.wire-pipeline]
pub struct ReadHandle<T> {
    index: usize,
    _ty: PhantomData<fn() -> T>,
}

impl<T> fmt::Debug for ReadHandle<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReadHandle")
            .field("index", &self.index)
            .finish()
    }
}

impl<T> ReadHandle<T> {
    /// Zero-based submission position of this read inside its batch.
    pub fn index(&self) -> usize {
        self.index
    }
}

/// Ordered decoded results produced by executing a [`ReadBatch`].
// [spec:pgorm:def:n-plus-one.wire-pipeline]
pub struct BatchResults {
    slots: Vec<Option<Box<dyn Any + Send>>>,
}

impl fmt::Debug for BatchResults {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BatchResults")
            .field("len", &self.slots.len())
            .finish()
    }
}

impl BatchResults {
    /// Number of completed read operations in this batch.
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    /// Whether the batch contained zero operations.
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// Extract the decoded result corresponding to `handle`.
    pub fn take<T: 'static>(&mut self, handle: ReadHandle<T>) -> Result<T, Error> {
        let slot = self.slots.get_mut(handle.index).ok_or_else(|| {
            Error::Custom(format!("read batch index {} out of range", handle.index))
        })?;
        let boxed = slot.take().ok_or_else(|| {
            Error::Custom(format!(
                "read batch result at index {} was already taken",
                handle.index
            ))
        })?;
        boxed.downcast::<T>().map(|v| *v).map_err(|_| {
            Error::Custom(format!(
                "read batch result type mismatch at index {}",
                handle.index
            ))
        })
    }
}

/// Batch of independent read operations pipelined over a single [`Connection`]
/// borrow without checking out additional pool connections.
///
/// Every queued operation runs against [`ReadOnly<'a, C>`], rejecting writes
/// at compile time even when executed on a writable [`DatabaseConnection`](crate::DatabaseConnection)
/// or [`DatabaseTransaction`](crate::DatabaseTransaction).
// [spec:pgorm:def:n-plus-one.wire-pipeline]
// [spec:pgorm:sem:n-plus-one.wire-pipeline.execution]
pub struct ReadBatch<'a, C: Connection> {
    ops: Vec<ReadOp<'a, C>>,
}

impl<C: Connection> Default for ReadBatch<'_, C> {
    fn default() -> Self {
        Self::new()
    }
}

impl<C: Connection> fmt::Debug for ReadBatch<'_, C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReadBatch")
            .field("len", &self.ops.len())
            .finish()
    }
}

impl<'a, C: Connection> ReadBatch<'a, C> {
    /// Construct an empty read batch.
    pub fn new() -> Self {
        Self { ops: Vec::new() }
    }

    /// Number of queued read operations.
    pub fn len(&self) -> usize {
        self.ops.len()
    }

    /// Whether no operations have been queued yet.
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    /// Queue an arbitrary read operation executing against a compile-time
    /// read-only view of the connection.
    // [spec:pgorm:def:n-plus-one.wire-pipeline]
    pub fn push_read<T, F, Fut>(&mut self, op: F) -> ReadHandle<T>
    where
        T: Send + 'static,
        F: FnOnce(ReadOnly<'a, C>) -> Fut + Send + 'a,
        Fut: Future<Output = Result<T, Error>> + Send + 'a,
    {
        let index = self.ops.len();
        self.ops.push(Box::new(move |ro| {
            Box::pin(async move {
                let value = op(ro).await?;
                Ok(Box::new(value) as Box<dyn Any + Send>)
            })
        }));
        ReadHandle {
            index,
            _ty: PhantomData,
        }
    }

    /// Enqueue a `Select` query returning all matching models.
    pub fn select_all<E, Act, L>(&mut self, select: Select<E, Act, L>) -> ReadHandle<Vec<E::Model>>
    where
        E: Entity + PurposeAllowed<Act> + 'static,
        Act: ?Sized + 'static,
        L: LockRunsOn<ReadOnly<'a, C>> + Send + 'static,
    {
        self.push_read(move |ro| async move { select.all(&ro).await })
    }

    /// Enqueue a `Select` query requiring exactly one matching model.
    pub fn select_one<E, Act, L>(&mut self, select: Select<E, Act, L>) -> ReadHandle<E::Model>
    where
        E: Entity + PurposeAllowed<Act> + 'static,
        Act: ?Sized + 'static,
        L: LockRunsOn<ReadOnly<'a, C>> + Send + 'static,
    {
        self.push_read(move |ro| async move { select.one(&ro).await })
    }

    /// Enqueue a `Select` query returning at most one matching model.
    pub fn select_one_opt<E, Act, L>(
        &mut self,
        select: Select<E, Act, L>,
    ) -> ReadHandle<Option<E::Model>>
    where
        E: Entity + PurposeAllowed<Act> + 'static,
        Act: ?Sized + 'static,
        L: LockRunsOn<ReadOnly<'a, C>> + Send + 'static,
    {
        self.push_read(move |ro| async move { select.one_opt(&ro).await })
    }

    /// Queue a row count over `select`.
    pub fn select_count<E, Act, L>(&mut self, select: Select<E, Act, L>) -> ReadHandle<u64>
    where
        E: Entity + PurposeAllowed<Act> + 'static,
        E::Model: Sync,
        Act: ?Sized + 'static,
        L: LockRunsOn<ReadOnly<'a, C>> + Send + 'static,
    {
        self.push_read(move |ro| async move { Paginate::count(select, &ro).await })
    }

    /// Enqueue a batched primary-key lookup returning all matching models.
    pub fn by_ids_all<E, Act, L>(
        &mut self,
        select: SelectByIds<E, Act, L>,
    ) -> ReadHandle<Vec<E::Model>>
    where
        E: Entity + PurposeAllowed<Act> + 'static,
        Act: ?Sized + 'static,
        L: LockRunsOn<ReadOnly<'a, C>> + Send + 'static,
    {
        self.push_read(move |ro| async move { select.all(&ro).await })
    }

    /// Queue `SelectByIds::all_aligned`.
    pub fn by_ids_aligned<E, Act, L>(
        &mut self,
        select: SelectByIds<E, Act, L>,
    ) -> ReadHandle<Vec<Option<E::Model>>>
    where
        E: Entity + PurposeAllowed<Act> + 'static,
        Act: ?Sized + 'static,
        L: LockRunsOn<ReadOnly<'a, C>> + Send + 'static,
    {
        self.push_read(move |ro| async move { select.all_aligned(&ro).await })
    }

    /// Enqueue a batched primary-key count query.
    pub fn by_ids_count<E, Act, L>(&mut self, select: SelectByIds<E, Act, L>) -> ReadHandle<u64>
    where
        E: Entity + PurposeAllowed<Act> + 'static,
        E::Model: Sync,
        Act: ?Sized + 'static,
        L: LockRunsOn<ReadOnly<'a, C>> + Send + 'static,
    {
        self.push_read(move |ro| async move { select.count(&ro).await })
    }

    /// Enqueue a multi-source `SelectGraph` query returning all decoded tuples.
    pub fn graph_all<E, S, R, Cx>(
        &mut self,
        graph: SelectGraph<E, S, R, Cx>,
    ) -> ReadHandle<Vec<GraphItem<E, S>>>
    where
        E: Entity + 'static,
        S: Send + 'static,
        R: Send + 'static,
        Cx: Send + 'static,
        GraphRow<E, S>: DecodeRow,
        GraphItem<E, S>: Send + 'static,
    {
        self.push_read(move |ro| async move { graph.all(&ro).await })
    }

    /// Enqueue a row-count query over an unsliced `SelectGraph`.
    pub fn graph_count<E, S, Cx>(
        &mut self,
        graph: SelectGraph<E, S, Unsliced, Cx>,
    ) -> ReadHandle<u64>
    where
        E: Entity + 'static,
        S: Send + 'static,
        Cx: Send + 'static,
        GraphRow<E, S>: DecodeRow + Send + Sync,
        GraphItem<E, S>: Send + 'static,
    {
        self.push_read(move |ro| async move { Paginate::count(graph, &ro).await })
    }

    /// Queue `LoadRelated::load_one` over `parents`.
    pub fn load_one<M, R, S>(
        &mut self,
        parents: &'a [M],
        stmt: S,
    ) -> ReadHandle<Vec<Option<R::Model>>>
    where
        M: Model + Sync + 'static,
        R: Entity + 'static,
        R::Model: Send + Sync,
        S: EntityOrSelect<R> + 'a,
        M::Entity: Related<R>,
    {
        self.push_read(move |ro| async move { parents.load_one(stmt, &ro).await })
    }

    /// Queue `LoadRelated::load_many` over `parents`.
    pub fn load_many<M, R, S>(
        &mut self,
        parents: &'a [M],
        stmt: S,
    ) -> ReadHandle<Vec<Vec<R::Model>>>
    where
        M: Model + Sync + 'static,
        R: Entity + 'static,
        R::Model: Send + Sync,
        S: EntityOrSelect<R> + 'a,
        M::Entity: Related<R>,
    {
        self.push_read(move |ro| async move { parents.load_many(stmt, &ro).await })
    }

    /// Queue `LoadRelated::load_many_via` over `parents`.
    pub fn load_many_via<M, R, S>(
        &mut self,
        parents: &'a [M],
        stmt: S,
    ) -> ReadHandle<Vec<Vec<R::Model>>>
    where
        M: Model + Sync + 'static,
        R: Entity + 'static,
        R::Model: Send + Sync,
        S: EntityOrSelect<R> + 'a,
        M::Entity: Related<R>,
    {
        self.push_read(move |ro| async move { parents.load_many_via(stmt, &ro).await })
    }

    /// Queue `LoadRelated::load_linked` over `parents`.
    pub fn load_linked<M, L>(
        &mut self,
        parents: &'a [M],
        link: L,
    ) -> ReadHandle<Vec<Vec<<L::ToEntity as Entity>::Model>>>
    where
        M: Model + Sync + 'static,
        L: Linked<FromEntity = M::Entity> + Send + 'a,
        L::ToEntity: ScopedIn<NoContext> + 'static,
        <L::ToEntity as Entity>::Model: Send + Sync,
    {
        self.push_read(move |ro| async move { parents.load_linked(link, &ro).await })
    }

    /// Queue a read-only `query_all` (`Sql<Reads>`).
    pub fn query_all<T>(
        &mut self,
        statement: &'a T,
        params: &'a [&'a (dyn ToSql + Sync)],
    ) -> ReadHandle<Vec<Row>>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<ReadOnly<'a, C>>,
    {
        self.push_read(move |ro| async move { ro.query_all(statement, params).await })
    }

    /// Queue a read-only `query_one` (`Sql<Reads>`).
    pub fn query_one<T>(
        &mut self,
        statement: &'a T,
        params: &'a [&'a (dyn ToSql + Sync)],
    ) -> ReadHandle<Row>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<ReadOnly<'a, C>>,
    {
        self.push_read(move |ro| async move { ro.query_one(statement, params).await })
    }

    /// Queue a read-only `query_opt` (`Sql<Reads>`).
    pub fn query_opt<T>(
        &mut self,
        statement: &'a T,
        params: &'a [&'a (dyn ToSql + Sync)],
    ) -> ReadHandle<Option<Row>>
    where
        T: ?Sized + SqlText + Sync,
        T::Kind: RunsOn<ReadOnly<'a, C>>,
    {
        self.push_read(move |ro| async move { ro.query_opt(statement, params).await })
    }

    /// Queue a read-only typed database function call
    /// ([`DbFunctionCall<R, Reads>`](crate::function::DbFunctionCall)) for
    /// single-round-trip wire pipelining alongside other reads.
    // [spec:pgorm:sem:db-fn.execution]
    pub fn call_function<R>(
        &mut self,
        call: crate::function::DbFunctionCall<R, crate::Reads>,
    ) -> ReadHandle<R::Output>
    where
        R: crate::function::FunctionReturn + Send + 'static,
        R::Output: Send + 'static,
    {
        self.push_read(move |ro| async move { call.exec(&ro).await })
    }

    /// Queue a dynamically validated read SQL statement for language bindings.
    #[doc(hidden)]
    pub fn push_verified_read_sql<P>(&mut self, sql: String, params: Vec<P>) -> ReadHandle<Vec<Row>>
    where
        P: ToSql + Sync + Send + 'static,
    {
        self.push_read(move |ro| async move {
            let refs: Vec<&(dyn ToSql + Sync)> =
                params.iter().map(|p| p as &(dyn ToSql + Sync)).collect();
            ro.query_all(
                &crate::database::connection::Kinded::read(sql.as_str()),
                &refs,
            )
            .await
        })
    }

    /// Execute all queued reads over `db`, pipelining concurrently on
    /// PostgreSQL and executing sequentially in submission order on native
    /// Turso.
    // [spec:pgorm:sem:n-plus-one.wire-pipeline.execution]
    // [spec:pgorm:sem:n-plus-one.wire-pipeline.errors]
    pub async fn execute(self, db: &'a C) -> Result<BatchResults, Error> {
        if self.ops.is_empty() {
            return Ok(BatchResults { slots: Vec::new() });
        }

        let ro = db.read_only();

        #[cfg(feature = "turso")]
        if db.is_turso() {
            let mut slots = Vec::with_capacity(self.ops.len());
            for op in self.ops {
                slots.push(Some(op(ro).await?));
            }
            return Ok(BatchResults { slots });
        }

        let futures: Vec<_> = self.ops.into_iter().map(|op| op(ro)).collect();
        // Poll every pipelined future to completion so no unread wire frames
        // remain on the connection when an earlier statement errors.
        let outcomes = futures::future::join_all(futures).await;
        resolve_pipelined_outcomes(outcomes)
    }
}

/// Prefer the first non-`25P02` error in submission order so a transaction's
/// primary failing statement is never masked by downstream aborted-transaction
/// refusals from later pipelined statements.
// [spec:pgorm:sem:n-plus-one.wire-pipeline.errors]
fn resolve_pipelined_outcomes(
    outcomes: Vec<Result<Box<dyn Any + Send>, Error>>,
) -> Result<BatchResults, Error> {
    let mut first_error: Option<Error> = None;
    let mut slots = Vec::with_capacity(outcomes.len());

    for outcome in outcomes {
        match outcome {
            Ok(value) => slots.push(Some(value)),
            Err(err) => {
                let is_aborted_tx = err
                    .as_db_error()
                    .is_some_and(|db| *db.code() == SqlState::IN_FAILED_SQL_TRANSACTION);
                match &first_error {
                    None => first_error = Some(err),
                    Some(prev) => {
                        let prev_is_aborted = prev
                            .as_db_error()
                            .is_some_and(|db| *db.code() == SqlState::IN_FAILED_SQL_TRANSACTION);
                        if prev_is_aborted && !is_aborted_tx {
                            first_error = Some(err);
                        }
                    }
                }
            }
        }
    }

    if let Some(err) = first_error {
        return Err(err);
    }
    Ok(BatchResults { slots })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn take_extracts_once_and_refuses_double_take() {
        let mut results = BatchResults {
            slots: vec![Some(Box::new(42i32) as Box<dyn Any + Send>)],
        };
        let h1 = ReadHandle::<i32> {
            index: 0,
            _ty: PhantomData,
        };
        let h2 = ReadHandle::<i32> {
            index: 0,
            _ty: PhantomData,
        };
        assert_eq!(results.take(h1).expect("first take"), 42);
        assert!(results.take(h2).is_err());
    }
}
