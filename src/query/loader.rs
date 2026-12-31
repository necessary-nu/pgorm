use super::loader_lateral::{load_direct_lateral, load_via_lateral, validate_per_parent};
use super::loader_linked::{load_linked_inner, zip_loaded};
use crate::entity::compared_enum;
use crate::personal::PurposeAllowed;
use crate::{
    Column, Condition, Connection, Entity, EntityName, Error, Iterable, Key, Linked, Model,
    NoContext, PrimaryKeyToColumn, QueryFilter, Related, RelationDef, RelationType, Req,
    ScopeContext, ScopedIn, Select, SelectGraph, error::*,
};
use async_trait::async_trait;
use pgorm_query::{
    AliasName, ColumnRef, Expr, Expression, FromItem, IntoColumnRef, Name, NamedTable, SimpleExpr,
    TableName, TypeName, ValueTuple, alias,
};
use std::{
    collections::{HashMap, HashSet},
    str::FromStr,
};

/// Entity, or a `Select<Entity>`; to be used as parameters in [`LoadRelated`]
pub trait EntityOrSelect<E: Entity>: Send {
    /// The selector, which a bare entity produces with `E::find()`.
    fn into_select(self) -> Select<E>;
}

/// This trait implements the Data Loader API
// [spec:pgorm:req:query.loader+2]
#[async_trait]
pub trait LoadRelated {
    /// Source model
    type Model: Model;

    /// Used to eager load has_one relations.
    ///
    /// A key the relation matches to more than one target row contradicts the
    /// `HasOne` it declares — a missing `UNIQUE` on the target's key columns,
    /// typically — and is reported as [`Error::Query`] rather than resolved by
    /// discarding rows.
    async fn load_one<R, S, C>(&self, stmt: S, db: &C) -> Result<Vec<Option<R::Model>>, Error>
    where
        C: Connection,
        R: Entity,
        R::Model: Send + Sync,
        S: EntityOrSelect<R>,
        <<Self as LoadRelated>::Model as Model>::Entity: Related<R>;

    /// Used to eager load has_many relations
    async fn load_many<R, S, C>(&self, stmt: S, db: &C) -> Result<Vec<Vec<R::Model>>, Error>
    where
        C: Connection,
        R: Entity,
        R::Model: Send + Sync,
        S: EntityOrSelect<R>,
        <<Self as LoadRelated>::Model as Model>::Entity: Related<R>;

    /// Used to eager load many-to-many relations.
    ///
    /// The junction is the one the relation's `via` already names, so it is
    /// not passed in: there is no second junction to disagree with it.
    #[doc(alias = "load_many_to_many")]
    async fn load_many_via<R, S, C>(&self, stmt: S, db: &C) -> Result<Vec<Vec<R::Model>>, Error>
    where
        C: Connection,
        R: Entity,
        R::Model: Send + Sync,
        S: EntityOrSelect<R>,
        <<Self as LoadRelated>::Model as Model>::Entity: Related<R>;

    /// Batched counterpart to [`Model::find_linked`]: walks a multi-hop
    /// [`Linked`] chain backwards in one SQL query and returns results aligned
    /// positionally with the input models.
    // [spec:pgorm:sem:n-plus-one.load-linked]
    async fn load_linked<L, C>(
        &self,
        link: L,
        db: &C,
    ) -> Result<Vec<Vec<<L::ToEntity as Entity>::Model>>, Error>
    where
        C: Connection,
        L: Linked<FromEntity = <Self::Model as Model>::Entity> + Send,
        L::ToEntity: ScopedIn<NoContext>,
        <L::ToEntity as Entity>::Model: Send + Sync;

    /// [`load_linked`](Self::load_linked) with a caller-supplied target
    /// selector (`Select<L::ToEntity>`) carrying filters, ordering, or joins.
    // [spec:pgorm:sem:n-plus-one.load-linked]
    async fn load_linked_with<L, S, C>(
        &self,
        link: L,
        stmt: S,
        db: &C,
    ) -> Result<Vec<Vec<<L::ToEntity as Entity>::Model>>, Error>
    where
        C: Connection,
        L: Linked<FromEntity = <Self::Model as Model>::Entity> + Send,
        S: EntityOrSelect<L::ToEntity>,
        <L::ToEntity as Entity>::Model: Send + Sync;

    /// [`load_linked`](Self::load_linked) under the scope context `cx`: scopes
    /// every scoped intermediate hop and the target entity without re-scoping
    /// the already-loaded starting rows.
    // [spec:pgorm:sem:n-plus-one.load-linked]
    async fn load_linked_for<Cx, L, C>(
        &self,
        cx: &Cx,
        link: L,
        db: &C,
    ) -> Result<Vec<Vec<<L::ToEntity as Entity>::Model>>, Error>
    where
        C: Connection,
        Cx: ScopeContext + Sync,
        L: Linked<FromEntity = <Self::Model as Model>::Entity> + Send,
        L::ToEntity: ScopedIn<Cx> + PurposeAllowed<Cx::Activity>,
        <L::ToEntity as Entity>::Model: Send + Sync;

    /// [`load_linked_with`](Self::load_linked_with) under the scope context `cx`.
    // [spec:pgorm:sem:n-plus-one.load-linked]
    async fn load_linked_with_for<Cx, L, C>(
        &self,
        cx: &Cx,
        link: L,
        stmt: Select<L::ToEntity, Cx::Activity>,
        db: &C,
    ) -> Result<Vec<Vec<<L::ToEntity as Entity>::Model>>, Error>
    where
        C: Connection,
        Cx: ScopeContext + Sync,
        L: Linked<FromEntity = <Self::Model as Model>::Entity> + Send,
        L::ToEntity: ScopedIn<Cx> + PurposeAllowed<Cx::Activity>,
        <L::ToEntity as Entity>::Model: Send + Sync;

    /// Convert the receiver into an owned `Vec` of parent models in input order.
    #[doc(hidden)]
    fn into_parents(self) -> Vec<Self::Model>
    where
        Self: Sized;

    /// Paired counterpart to [`load_one`](Self::load_one), returning
    /// `(parent, Option<child>)` pairs in input order.
    // [spec:pgorm:req:n-plus-one.paired-loaders]
    async fn load_one_paired<R, S, C>(
        self,
        stmt: S,
        db: &C,
    ) -> Result<Vec<(Self::Model, Option<R::Model>)>, Error>
    where
        Self: Sized + Send + Sync,
        C: Connection,
        R: Entity,
        R::Model: Send + Sync,
        S: EntityOrSelect<R>,
        <<Self as LoadRelated>::Model as Model>::Entity: Related<R>,
    {
        let rows = self.load_one(stmt, db).await?;
        zip_loaded(self.into_parents(), rows)
    }

    /// Paired counterpart to [`load_many`](Self::load_many), returning
    /// `(parent, Vec<child>)` pairs in input order.
    // [spec:pgorm:req:n-plus-one.paired-loaders]
    async fn load_many_paired<R, S, C>(
        self,
        stmt: S,
        db: &C,
    ) -> Result<Vec<(Self::Model, Vec<R::Model>)>, Error>
    where
        Self: Sized + Send + Sync,
        C: Connection,
        R: Entity,
        R::Model: Send + Sync,
        S: EntityOrSelect<R>,
        <<Self as LoadRelated>::Model as Model>::Entity: Related<R>,
    {
        let rows = self.load_many(stmt, db).await?;
        zip_loaded(self.into_parents(), rows)
    }

    /// Paired counterpart to [`load_many_via`](Self::load_many_via), returning
    /// `(parent, Vec<child>)` pairs in input order.
    // [spec:pgorm:req:n-plus-one.paired-loaders]
    async fn load_many_via_paired<R, S, C>(
        self,
        stmt: S,
        db: &C,
    ) -> Result<Vec<(Self::Model, Vec<R::Model>)>, Error>
    where
        Self: Sized + Send + Sync,
        C: Connection,
        R: Entity,
        R::Model: Send + Sync,
        S: EntityOrSelect<R>,
        <<Self as LoadRelated>::Model as Model>::Entity: Related<R>,
    {
        let rows = self.load_many_via(stmt, db).await?;
        zip_loaded(self.into_parents(), rows)
    }

    /// Paired counterpart to [`load_linked`](Self::load_linked).
    // [spec:pgorm:req:n-plus-one.paired-loaders]
    async fn load_linked_paired<L, C>(
        self,
        link: L,
        db: &C,
    ) -> Result<Vec<(Self::Model, Vec<<L::ToEntity as Entity>::Model>)>, Error>
    where
        Self: Sized + Send + Sync,
        C: Connection,
        L: Linked<FromEntity = <Self::Model as Model>::Entity> + Send,
        L::ToEntity: ScopedIn<NoContext>,
        <L::ToEntity as Entity>::Model: Send + Sync,
    {
        let rows = self.load_linked(link, db).await?;
        zip_loaded(self.into_parents(), rows)
    }

    /// Paired counterpart to [`load_linked_with`](Self::load_linked_with).
    // [spec:pgorm:req:n-plus-one.paired-loaders]
    async fn load_linked_with_paired<L, S, C>(
        self,
        link: L,
        stmt: S,
        db: &C,
    ) -> Result<Vec<(Self::Model, Vec<<L::ToEntity as Entity>::Model>)>, Error>
    where
        Self: Sized + Send + Sync,
        C: Connection,
        L: Linked<FromEntity = <Self::Model as Model>::Entity> + Send,
        S: EntityOrSelect<L::ToEntity>,
        <L::ToEntity as Entity>::Model: Send + Sync,
    {
        let rows = self.load_linked_with(link, stmt, db).await?;
        zip_loaded(self.into_parents(), rows)
    }

    /// Paired counterpart to [`load_linked_for`](Self::load_linked_for).
    // [spec:pgorm:req:n-plus-one.paired-loaders]
    async fn load_linked_for_paired<Cx, L, C>(
        self,
        cx: &Cx,
        link: L,
        db: &C,
    ) -> Result<Vec<(Self::Model, Vec<<L::ToEntity as Entity>::Model>)>, Error>
    where
        Self: Sized + Send + Sync,
        C: Connection,
        Cx: ScopeContext + Sync,
        L: Linked<FromEntity = <Self::Model as Model>::Entity> + Send,
        L::ToEntity: ScopedIn<Cx> + PurposeAllowed<Cx::Activity>,
        <L::ToEntity as Entity>::Model: Send + Sync,
    {
        let rows = self.load_linked_for(cx, link, db).await?;
        zip_loaded(self.into_parents(), rows)
    }

    /// Paired counterpart to [`load_linked_with_for`](Self::load_linked_with_for).
    // [spec:pgorm:req:n-plus-one.paired-loaders]
    async fn load_linked_with_for_paired<Cx, L, C>(
        self,
        cx: &Cx,
        link: L,
        stmt: Select<L::ToEntity, Cx::Activity>,
        db: &C,
    ) -> Result<Vec<(Self::Model, Vec<<L::ToEntity as Entity>::Model>)>, Error>
    where
        Self: Sized + Send + Sync,
        C: Connection,
        Cx: ScopeContext + Sync,
        L: Linked<FromEntity = <Self::Model as Model>::Entity> + Send,
        L::ToEntity: ScopedIn<Cx> + PurposeAllowed<Cx::Activity>,
        <L::ToEntity as Entity>::Model: Send + Sync,
    {
        let rows = self.load_linked_with_for(cx, link, stmt, db).await?;
        zip_loaded(self.into_parents(), rows)
    }
}

/// The entity alone is its every row, read with no context, so a scoped
/// entity is a statement its loader is given, such as `find_for(&cx)`.
// [spec:pgorm:req:scope.compile+1]
impl<E> EntityOrSelect<E> for E
where
    E: Entity + ScopedIn<NoContext>,
{
    fn into_select(self) -> Select<E> {
        E::find()
    }
}

impl<E, Act: ?Sized> EntityOrSelect<E> for Select<E, Act>
where
    E: Entity + crate::personal::PurposeAllowed<Act>,
{
    fn into_select(self) -> Select<E> {
        Select {
            query: self.query,
            entity: std::marker::PhantomData,
            refused: self.refused,
            purpose: self.purpose,
            per_parent: self.per_parent,
        }
    }
}

// [spec:pgorm:req:query.loader+2]
#[async_trait]
impl<M> LoadRelated for &[M]
where
    M: Model + Sync,
{
    type Model = M;

    // [spec:pgorm:sem:query.loader.batching+8]
    // [spec:pgorm:sem:query.loader.regroup+6]
    async fn load_one<R, S, C>(&self, stmt: S, db: &C) -> Result<Vec<Option<R::Model>>, Error>
    where
        C: Connection,
        R: Entity,
        R::Model: Send + Sync,
        S: EntityOrSelect<R>,
        <<Self as LoadRelated>::Model as Model>::Entity: Related<R>,
    {
        let select = stmt.into_select();
        if select.per_parent.is_active() {
            return Err(query_err(
                "limit_per_parent() and offset_per_parent() are only supported on to-many loaders",
            ));
        }
        // we verify that is HasOne relation
        if <<<Self as LoadRelated>::Model as Model>::Entity as Related<R>>::via().is_some() {
            return Err(query_err("Relation is ManytoMany instead of HasOne"));
        }
        let rel_def = <<<Self as LoadRelated>::Model as Model>::Entity as Related<R>>::to();
        if rel_def.rel_type == RelationType::HasMany {
            return Err(query_err("Relation is HasMany instead of HasOne"));
        }

        if self.is_empty() {
            return Ok(Vec::new());
        }

        let from_col = rel_def.columns.from_key();
        let (keys, buckets) = load_related(self, select, rel_def, db).await?;

        keys.iter()
            .zip(buckets)
            .map(|(key, bucket)| single_target::<R>(bucket, key, &from_col))
            .collect()
    }

    // [spec:pgorm:sem:query.loader.batching+8]
    // [spec:pgorm:sem:query.loader.regroup+6]
    async fn load_many<R, S, C>(&self, stmt: S, db: &C) -> Result<Vec<Vec<R::Model>>, Error>
    where
        C: Connection,
        R: Entity,
        R::Model: Send + Sync,
        S: EntityOrSelect<R>,
        <<Self as LoadRelated>::Model as Model>::Entity: Related<R>,
    {
        let select = stmt.into_select();
        validate_per_parent(&select)?;
        // we verify that is HasMany relation

        if <<<Self as LoadRelated>::Model as Model>::Entity as Related<R>>::via().is_some() {
            return Err(query_err("Relation is ManyToMany instead of HasMany"));
        }
        let rel_def = <<<Self as LoadRelated>::Model as Model>::Entity as Related<R>>::to();
        if rel_def.rel_type == RelationType::HasOne {
            return Err(query_err("Relation is HasOne instead of HasMany"));
        }

        if select.per_parent.is_active() {
            return load_direct_lateral(self, select, rel_def, db).await;
        }
        if self.is_empty() {
            return Ok(Vec::new());
        }

        Ok(load_related(self, select, rel_def, db).await?.1)
    }

    // [spec:pgorm:sem:query.loader.many-to-many+3]
    async fn load_many_via<R, S, C>(&self, stmt: S, db: &C) -> Result<Vec<Vec<R::Model>>, Error>
    where
        C: Connection,
        R: Entity,
        R::Model: Send + Sync,
        S: EntityOrSelect<R>,
        <<Self as LoadRelated>::Model as Model>::Entity: Related<R>,
    {
        let select = stmt.into_select();
        validate_per_parent(&select)?;
        let Some(via_rel) = <<<Self as LoadRelated>::Model as Model>::Entity as Related<R>>::via()
        else {
            return Err(query_err("Relation is not ManyToMany"));
        };

        let rel_def = <<<Self as LoadRelated>::Model as Model>::Entity as Related<R>>::to();
        if rel_def.rel_type != RelationType::HasOne {
            return Err(query_err("Relation to is not HasOne"));
        }

        if select.per_parent.is_active() {
            return load_via_lateral(self, select, via_rel, rel_def, db).await;
        }
        if self.is_empty() {
            return Ok(Vec::new());
        }

        // The source side of the via relation: the columns the input models
        // are keyed by, and the columns the junction points back at.
        let via_from_col = via_rel.columns.from_key();

        let keys: Vec<ValueTuple> = self
            .iter()
            .map(|model: &M| extract_key(&via_from_col, model))
            .collect::<Result<_, Error>>()?;

        // One graph read: the caller's target selector is the root, the
        // junction is a hop nobody decodes, and the input entity is the one
        // required slot, which is what carries the key back out of the join.
        // The hop joins LEFT and the slot INNER, which is INNER end to end:
        // the slot's ON references the junction's columns, and NULLs do not
        // satisfy it.
        let graph = join_source::<R, <M as Model>::Entity>(
            root_graph::<R>(select).keyed_hop(rel_def.rev()),
            via_rel,
        );

        collect_buckets(graph, &keys, &via_from_col, db).await
    }

    // [spec:pgorm:sem:n-plus-one.load-linked]
    async fn load_linked<L, C>(
        &self,
        link: L,
        db: &C,
    ) -> Result<Vec<Vec<<L::ToEntity as Entity>::Model>>, Error>
    where
        C: Connection,
        L: Linked<FromEntity = <Self::Model as Model>::Entity> + Send,
        L::ToEntity: ScopedIn<NoContext>,
        <L::ToEntity as Entity>::Model: Send + Sync,
    {
        load_linked_inner::<M, L, C>(self, link, L::ToEntity::find(), None, db).await
    }

    // [spec:pgorm:sem:n-plus-one.load-linked]
    async fn load_linked_with<L, S, C>(
        &self,
        link: L,
        stmt: S,
        db: &C,
    ) -> Result<Vec<Vec<<L::ToEntity as Entity>::Model>>, Error>
    where
        C: Connection,
        L: Linked<FromEntity = <Self::Model as Model>::Entity> + Send,
        S: EntityOrSelect<L::ToEntity>,
        <L::ToEntity as Entity>::Model: Send + Sync,
    {
        load_linked_inner::<M, L, C>(self, link, stmt.into_select(), None, db).await
    }

    // [spec:pgorm:sem:n-plus-one.load-linked]
    async fn load_linked_for<Cx, L, C>(
        &self,
        cx: &Cx,
        link: L,
        db: &C,
    ) -> Result<Vec<Vec<<L::ToEntity as Entity>::Model>>, Error>
    where
        C: Connection,
        Cx: ScopeContext + Sync,
        L: Linked<FromEntity = <Self::Model as Model>::Entity> + Send,
        L::ToEntity: ScopedIn<Cx> + PurposeAllowed<Cx::Activity>,
        <L::ToEntity as Entity>::Model: Send + Sync,
    {
        let select =
            Select::<L::ToEntity, Cx::Activity>::scoped(&L::ToEntity::default(), cx).into_select();
        load_linked_inner::<M, L, C>(self, link, select, Some(cx), db).await
    }

    // [spec:pgorm:sem:n-plus-one.load-linked]
    async fn load_linked_with_for<Cx, L, C>(
        &self,
        cx: &Cx,
        link: L,
        stmt: Select<L::ToEntity, Cx::Activity>,
        db: &C,
    ) -> Result<Vec<Vec<<L::ToEntity as Entity>::Model>>, Error>
    where
        C: Connection,
        Cx: ScopeContext + Sync,
        L: Linked<FromEntity = <Self::Model as Model>::Entity> + Send,
        L::ToEntity: ScopedIn<Cx> + PurposeAllowed<Cx::Activity>,
        <L::ToEntity as Entity>::Model: Send + Sync,
    {
        load_linked_inner::<M, L, C>(self, link, stmt.into_select(), Some(cx), db).await
    }

    fn into_parents(self) -> Vec<Self::Model> {
        self.to_vec()
    }
}

/// The alias the input entity's table is joined back under by every loader
/// operation. Internal: it is never handed to a caller, who filters against
/// the target entity by its own name.
const LOADER_SOURCE_ALIAS: AliasName = alias("pgorm_loader_src");

/// The identifier the input entity's table is bound to inside a loader read.
// [spec:pgorm:sem:query.loader.batching+8]
pub(super) fn source_alias() -> Name {
    Name::new(LOADER_SOURCE_ALIAS)
}

/// The read every loader operation issues, minus its terminal: the caller's
/// target selector re-rooted as a graph, and the input entity `F` joined back
/// under [`LOADER_SOURCE_ALIAS`] as the single required slot the key is read
/// from.
///
/// The join is written by the graph's one edge walker, so the relation arrives
/// whole — its column pairs, its `on_condition` and its `condition_type`
/// composed by the same `join_condition` every other join goes through. The
/// loader reconstructs no part of a relation and so can drop no part of one.
// [spec:pgorm:sem:query.loader.batching+8]
pub(super) fn join_source<R, F>(
    graph: SelectGraph<R, ()>,
    rel: RelationDef,
) -> SelectGraph<R, (Req<F>,)>
where
    R: Entity,
    F: Entity,
{
    graph.keyed_slot::<F>(rel.rev(), source_alias())
}

/// Run a loader's graph read under the batch key predicate and hand back, per
/// input key in input order, the target models the read attributed to it.
///
/// Each row carries the input entity's own row beside its target, so the key a
/// target is filed under is read back from the source side rather than
/// re-derived from the target — which is what lets a relation whose
/// `condition_type` is `Any` file one target under several keys.
// [spec:pgorm:sem:query.loader.regroup+6]
pub(super) async fn collect_buckets<R, F, C>(
    graph: SelectGraph<R, (Req<F>,)>,
    keys: &[ValueTuple],
    from_col: &Key,
    db: &C,
) -> Result<Vec<Vec<R::Model>>, Error>
where
    C: Connection,
    R: Entity,
    R::Model: Send + Sync,
    F: Entity,
{
    let src_tbl = FromItem::from(TableName::Table(source_alias()));
    let condition = prepare_condition(&src_tbl, from_col, &key_casts::<F>(from_col), keys)?;
    let graph = QueryFilter::filter(graph, condition);

    let mut buckets: HashMap<ValueTuple, Vec<R::Model>> = keys
        .iter()
        .map(|key: &ValueTuple| (key.clone(), Vec::new()))
        .collect();

    for (target, source) in graph.all(db).await? {
        let key = extract_key(from_col, &source)?;
        let bucket = buckets
            .get_mut(&key)
            .ok_or_else(|| unmatched_key_err(&key, keys, from_col))?;
        bucket.push(target);
    }

    Ok(keys
        .iter()
        .map(|key: &ValueTuple| buckets.get(key).cloned().unwrap_or_default())
        .collect())
}

/// The whole of a direct load: the relation's target checked against what the
/// graph can qualify, the keys read off the input models in input order, and
/// the one graph read regrouped into a bucket per input.
///
/// The keys are handed back beside the buckets they filed rows under — the two
/// lists are the same length and the same order as the input models — so a
/// caller reporting on a bucket can name the key it was collected for without
/// reading the input models a second time.
// [spec:pgorm:sem:query.loader.batching+8]
async fn load_related<M, R, C>(
    models: &[M],
    select: Select<R>,
    rel_def: RelationDef,
    db: &C,
) -> Result<(Vec<ValueTuple>, Vec<Vec<R::Model>>), Error>
where
    C: Connection,
    M: Model,
    R: Entity,
    R::Model: Send + Sync,
{
    check_target_ref(&rel_def)?;

    let from_col = rel_def.columns.from_key();
    let keys: Vec<ValueTuple> = models
        .iter()
        .map(|model: &M| extract_key(&from_col, model))
        .collect::<Result<_, Error>>()?;

    let graph = join_source::<R, <M as Model>::Entity>(root_graph::<R>(select), rel_def);

    let buckets = collect_buckets(graph, &keys, &from_col, db).await?;
    Ok((keys, buckets))
}

/// The one target a has-one bucket is allowed to hold.
///
/// A bucket repeats a target once per input-entity row whose key matched it —
/// the join multiplicity [`load_related`] pays for reading the relation whole —
/// so the rows are counted by the target's own primary key rather than by
/// length: repeats of one row collapse, and two genuinely different rows under
/// one key are what contradicts the `HasOne` the relation declares. Reported
/// rather than resolved, because the row a discard would keep is the join's
/// choice, not the caller's.
// [spec:pgorm:sem:query.loader.regroup+6]
pub(super) fn single_target<R>(
    bucket: Vec<R::Model>,
    key: &ValueTuple,
    from_col: &Key,
) -> Result<Option<R::Model>, Error>
where
    R: Entity,
{
    let distinct: HashSet<ValueTuple> = bucket
        .iter()
        .map(|target| {
            <R::PrimaryKey as Iterable>::iter()
                .map(|pk| target.get(pk.into_column()))
                .collect::<ValueTuple>()
        })
        .collect();

    if distinct.len() > 1 {
        let entity = <R as Default>::default();
        return Err(query_err(format!(
            "load_one matched {rows} distinct `{table}` rows against the key {key:?} read from \
             `{from}`, but the relation declares HasOne: at most one row may match a key. Check \
             for a missing UNIQUE constraint on the target's key columns, or load the relation \
             with load_many.",
            rows = distinct.len(),
            table = entity.table_name(),
            from = key_columns(from_col),
        )));
    }

    Ok(bucket.into_iter().next_back())
}

/// Re-root the caller's target selector as a graph.
///
/// The statement keeps everything the caller put on it — its FROM, its
/// filters, its ordering, its limit — and gives up only its projection, which
/// the graph's one writer regenerates under `s0_`. That is the whole reason
/// this is not a `Select<R>` conversion: a graph's select list is generated
/// from its declaration, never inherited from a builder a caller may have
/// edited, and clearing before projecting is what makes the two statements
/// the same one.
// [spec:pgorm:sem:query.loader.batching+8]
// [spec:pgorm:sem:query.loader.many-to-many+3]
pub(super) fn root_graph<R: Entity>(select: Select<R>) -> SelectGraph<R, ()> {
    let mut query = select.query;
    query.clear_selects();
    SelectGraph::rooted(
        query,
        R::default().table_ref(),
        select.refused,
        select.purpose,
    )
}

fn key_columns(identity: &Key) -> String {
    identity
        .clone()
        .into_iter()
        .map(|col| col.to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

// [spec:pgorm:sem:query.loader.regroup+6]
pub(super) fn unmatched_key_err(
    key: &ValueTuple,
    input_keys: &[ValueTuple],
    from_col: &Key,
) -> Error {
    let sample = match input_keys.first() {
        Some(sample) => format!("{sample:?}"),
        None => "none".to_owned(),
    };
    query_err(format!(
        "Loader cannot regroup a returned row: the key {key:?} read back from `{from}` equals \
         none of the keys read from the input models (an input key reads as {sample}). The \
         stored row and the input model match in SQL but not as Rust values; check for a width, \
         padding or collation difference between them.",
        from = key_columns(from_col),
    ))
}

/// Refuse a relation whose target is not the from item the caller's selector
/// selects from.
///
/// The graph roots at the caller's `Select<R>` — `FROM` the entity's own
/// table — while the join condition qualifies the target side by whatever
/// identifier the relation's `to_tbl` carries. An aliased or value-producing
/// target would name a table the statement does not have, so it is reported
/// on the terms [`table_column`] states rather than rendered.
// [spec:pgorm:req:query.loader.table-ref-limitation+4]
pub(super) fn check_target_ref(rel: &RelationDef) -> Result<(), Error> {
    for col in rel.columns.to_key().iter() {
        table_column(&rel.to_tbl, col)?;
    }
    Ok(())
}

// [spec:pgorm:sem:query.loader.batching+8]
fn resolve_column<M>(col: &Name) -> Result<<M::Entity as Entity>::Column, Error>
where
    M: Model,
{
    let name = col.to_string();
    <<M::Entity as Entity>::Column as FromStr>::from_str(&name).map_err(|_| {
        let entity = <M::Entity as Default>::default();
        query_err(format!(
            "Relation names column `{name}`, which is not a column of `{}`",
            entity.table_name(),
        ))
    })
}

// [spec:pgorm:sem:query.loader.batching+8]
pub(super) fn extract_key<M>(target_col: &Key, model: &M) -> Result<ValueTuple, Error>
where
    M: Model,
{
    let mut values = Vec::with_capacity(target_col.arity());
    for col in target_col.iter() {
        values.push(model.get(resolve_column::<M>(col)?));
    }
    Ok(ValueTuple::from(values))
}

/// The enum each key column compares as, by the input entity's own
/// definition of it: `None` but for a column whose domain is over an enum. A
/// name the entity does not resolve is `None` here, [`extract_key`] having
/// already refused it.
// [spec:pgorm:sem:entity.traits.column.enum-cast+19]
pub(super) fn key_casts<F: Entity>(from_col: &Key) -> Vec<Option<TypeName>> {
    from_col
        .iter()
        .map(|name| {
            <F::Column as FromStr>::from_str(&name.to_string())
                .ok()
                .and_then(|col| compared_enum(col.def().get_column_type()))
        })
        .collect()
}

// [spec:pgorm:sem:query.loader.batching+8]
pub(super) fn prepare_condition(
    table: &FromItem,
    col: &Key,
    casts: &[Option<TypeName>],
    keys: &[ValueTuple],
) -> Result<Condition, Error> {
    // TODO when value is hashable, retain only unique values
    let keys = keys.to_owned();
    let mut columns = Vec::with_capacity(col.arity());
    for col in col.iter() {
        columns.push(table_column(table, col)?);
    }
    if casts.iter().any(Option::is_some) {
        return Ok(Condition::all().add(compared_key_predicate(columns, casts, keys)));
    }
    Ok(match columns.as_slice() {
        [column_a] => {
            Condition::all().add(Expr::col(column_a.clone()).is_in(keys.into_iter().flatten()))
        }
        _ => Condition::all()
            .add(Expr::tuple(columns.iter().cloned().map(SimpleExpr::Column)).in_tuples(keys)),
    })
}

/// The key predicate where some key column's domain is over an enum: that
/// column, and every value bound against it, cast to the enum, PostgreSQL
/// resolving no operator for the domain itself.
// [spec:pgorm:sem:query.loader.batching+8]
// [spec:pgorm:sem:entity.traits.column.enum-cast+19]
fn compared_key_predicate(
    columns: Vec<ColumnRef>,
    casts: &[Option<TypeName>],
    keys: Vec<ValueTuple>,
) -> SimpleExpr {
    let compared = |i: usize, expr: Expr| match casts.get(i).and_then(Option::as_ref) {
        Some(enum_type) => expr.cast_as_type(enum_type.clone()),
        None => SimpleExpr::from(expr),
    };
    let columns: Vec<SimpleExpr> = columns
        .into_iter()
        .enumerate()
        .map(|(i, column)| compared(i, Expr::col(column)))
        .collect();
    let rows = keys.into_iter().map(|key| {
        key.into_iter()
            .enumerate()
            .map(|(i, value)| compared(i, Expr::val(value)))
            .collect::<Vec<_>>()
    });
    match <[SimpleExpr; 1]>::try_from(columns) {
        Ok([column]) => Expr::expr(column).is_in(rows.flatten()),
        Err(columns) => Expr::tuple(columns).is_in(rows.map(SimpleExpr::Tuple)),
    }
}

// [spec:pgorm:req:query.loader.table-ref-limitation+4]
pub(super) fn table_column(tbl: &FromItem, col: &Name) -> Result<ColumnRef, Error> {
    match tbl.to_owned() {
        FromItem::Table(NamedTable {
            name: TableName::Table(tbl),
            alias: None,
        }) => Ok((tbl, col.clone()).into_column_ref()),
        FromItem::Table(NamedTable {
            name: TableName::SchemaTable(sch, tbl),
            alias: None,
        }) => Ok((sch, tbl, col.clone()).into_column_ref()),
        val => Err(query_err(format!(
            "Loader cannot qualify key column `{}` against table reference {val:?}: only \
             unaliased `FromItem::Table` relation targets are supported",
            col.to_string(),
        ))),
    }
}

// [spec:pgorm:sem:query.loader.batching+8/test]    the one read a direct load
// issues: the caller's selector rooted, the input entity joined back under the
// alias the key predicate qualifies against, and the authored relation carried
// into the `ON` whole — its predicate under either composition
// [spec:pgorm:sem:query.loader.many-to-many+3/test]    the one read the
// junction-mediated load issues: the caller's selector rooted and reprojected
// under the graph's prefixes, the junction joined but never projected, and the
// input entity joined back under the alias the key predicate qualifies against
#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests_cfg::{cake, filling, fruit};
    use crate::{Relation, Statement};
    use pgorm_query::IntoValueTuple;
    use pretty_assertions::assert_eq;

    /// The statement a loader sends for a two-key batch.
    #[track_caller]
    fn batch_sql<R: Entity, F: Entity>(graph: SelectGraph<R, (Req<F>,)>, from_col: &Key) -> String {
        let src_tbl = FromItem::from(TableName::Table(source_alias()));
        let keys = vec![1i32.into_value_tuple(), 2i32.into_value_tuple()];
        let condition = prepare_condition(&src_tbl, from_col, &[], &keys)
            .expect("a bare table qualifies the key column");
        QueryFilter::filter(graph, condition).as_query().to_string()
    }

    /// The read a direct load of `cake -> fruit` issues, under the relation
    /// named by `rel`.
    fn direct_sql(rel: RelationDef) -> String {
        let from_col = rel.columns.from_key();
        let graph = join_source::<fruit::Entity, cake::Entity>(
            root_graph::<fruit::Entity>(fruit::Entity::find()),
            rel,
        );
        batch_sql(graph, &from_col)
    }

    #[test]
    fn many_to_many_reads_one_graph() {
        let via_rel = <cake::Entity as Related<filling::Entity>>::via()
            .expect("cake is related to filling through a junction");
        let rel_def = <cake::Entity as Related<filling::Entity>>::to();
        let via_from_col = via_rel.columns.from_key();

        let graph = join_source::<filling::Entity, cake::Entity>(
            root_graph::<filling::Entity>(filling::Entity::find()).via(rel_def.rev()),
            via_rel,
        );

        assert_eq!(
            batch_sql(graph, &via_from_col),
            [
                r#"SELECT "filling"."id" AS "s0_id", "filling"."name" AS "s0_name","#,
                r#""filling"."vendor_id" AS "s0_vendor_id","#,
                r#""pgorm_loader_src"."id" AS "s1_id", "pgorm_loader_src"."name" AS "s1_name""#,
                r#"FROM "filling""#,
                r#"LEFT JOIN "cake_filling" ON "filling"."id" = "cake_filling"."filling_id""#,
                r#"INNER JOIN "cake" AS "pgorm_loader_src""#,
                r#"ON "cake_filling"."cake_id" = "pgorm_loader_src"."id""#,
                r#"WHERE "pgorm_loader_src"."id" IN (1, 2)"#,
            ]
            .join(" ")
        );
    }

    #[test]
    fn direct_read_joins_the_input_entity_back() {
        assert_eq!(
            direct_sql(cake::Relation::Fruit.def()),
            [
                r#"SELECT "fruit"."id" AS "s0_id", "fruit"."name" AS "s0_name","#,
                r#""fruit"."cake_id" AS "s0_cake_id","#,
                r#""pgorm_loader_src"."id" AS "s1_id", "pgorm_loader_src"."name" AS "s1_name""#,
                r#"FROM "fruit""#,
                r#"INNER JOIN "cake" AS "pgorm_loader_src""#,
                r#"ON "fruit"."cake_id" = "pgorm_loader_src"."id""#,
                r#"WHERE "pgorm_loader_src"."id" IN (1, 2)"#,
            ]
            .join(" ")
        );
    }

    #[test]
    fn direct_read_carries_the_authored_predicate() {
        let sql = direct_sql(cake::Relation::TropicalFruit.def());

        assert!(
            sql.contains(
                r#"ON "fruit"."cake_id" = "pgorm_loader_src"."id" AND "fruit"."name" LIKE '%tropical%'"#
            ),
            "{sql}"
        );
    }

    #[test]
    fn direct_read_carries_any_composition() {
        let sql = direct_sql(cake::Relation::OrTropicalFruit.def());

        assert!(
            sql.contains(
                r#"ON "fruit"."cake_id" = "pgorm_loader_src"."id" OR "fruit"."name" LIKE '%tropical%'"#
            ),
            "{sql}"
        );
    }

    #[test]
    fn caller_clauses_survive_the_reroot() {
        use crate::{Column, QueryOrder};

        let sql = root_graph::<filling::Entity>(
            filling::Entity::find()
                .filter(filling::Column::Name.like("Ch%"))
                .order_by_desc(filling::Column::Id),
        )
        .as_query()
        .to_string();

        assert_eq!(
            sql,
            [
                r#"SELECT "filling"."id" AS "s0_id", "filling"."name" AS "s0_name","#,
                r#""filling"."vendor_id" AS "s0_vendor_id""#,
                r#"FROM "filling""#,
                r#"WHERE "filling"."name" LIKE 'Ch%'"#,
                r#"ORDER BY "filling"."id" DESC"#,
            ]
            .join(" ")
        );
    }

    // [spec:pgorm:sem:query.loader.batching+8/test]    a key column whose
    // domain is over an enum is cast with each value bound against it, a
    // composite key holding one written as tuples of the cast values, its
    // other columns bare
    #[test]
    fn domain_enum_key_columns_compare_cast() {
        let src_tbl = FromItem::from(TableName::Table(source_alias()));
        let predicate = |col: Key, casts: &[Option<TypeName>], keys: Vec<ValueTuple>| {
            let condition = prepare_condition(&src_tbl, &col, casts, &keys)
                .expect("a bare table qualifies the key columns");
            fruit::Entity::find()
                .filter(condition)
                .as_query()
                .to_string()
                .split_once("WHERE ")
                .expect("a WHERE clause")
                .1
                .to_owned()
        };
        let mood = || Some(TypeName::new(Name::runtime("mood")));
        assert_eq!(
            predicate(
                Key::from(Name::runtime("mood")),
                &[mood()],
                vec!["calm".into_value_tuple(), "glad".into_value_tuple()],
            ),
            [
                r#"CAST("pgorm_loader_src"."mood" AS mood)"#,
                "IN (CAST('calm' AS mood), CAST('glad' AS mood))",
            ]
            .join(" ")
        );
        assert_eq!(
            predicate(
                Key::from(vec![Name::runtime("mood"), Name::runtime("id")]),
                &[mood(), None],
                vec![
                    ("calm", 1).into_value_tuple(),
                    ("glad", 2).into_value_tuple()
                ],
            ),
            [
                r#"(CAST("pgorm_loader_src"."mood" AS mood), "pgorm_loader_src"."id")"#,
                "IN ((CAST('calm' AS mood), 1), (CAST('glad' AS mood), 2))",
            ]
            .join(" ")
        );
    }
}
