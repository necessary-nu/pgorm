use super::join::{Joined, join_side};
use super::loader::{extract_key, key_casts, prepare_condition, root_graph, unmatched_key_err};
use super::loader_lateral::{load_linked_lateral, validate_per_parent};
use crate::personal::PurposeAllowed;
use crate::{
    Connection, DynScopeContext, Entity, EntityOrSelect, Error, Iterable, Key, Linked, LinkedAlias,
    LoadRelated, Model, NoContext, PrimaryKeyToColumn, QueryFilter, Related, RelationDef, Req,
    ScopeContext, ScopedIn, Select, SelectGraph, error::query_err,
};
use async_trait::async_trait;
use pgorm_query::{FromItem, IntoName, JoinType, Name, TableName, Value, ValueTuple};
use std::collections::{HashMap, HashSet};
use std::future::Future;

#[async_trait]
impl<M> LoadRelated for Vec<M>
where
    M: Model + Sync,
{
    type Model = M;

    async fn load_one<R, S, C>(&self, stmt: S, db: &C) -> Result<Vec<Option<R::Model>>, Error>
    where
        C: Connection,
        R: Entity,
        R::Model: Send + Sync,
        S: EntityOrSelect<R>,
        <<Self as LoadRelated>::Model as Model>::Entity: Related<R>,
    {
        self.as_slice().load_one(stmt, db).await
    }

    async fn load_many<R, S, C>(&self, stmt: S, db: &C) -> Result<Vec<Vec<R::Model>>, Error>
    where
        C: Connection,
        R: Entity,
        R::Model: Send + Sync,
        S: EntityOrSelect<R>,
        <<Self as LoadRelated>::Model as Model>::Entity: Related<R>,
    {
        self.as_slice().load_many(stmt, db).await
    }

    async fn load_many_via<R, S, C>(&self, stmt: S, db: &C) -> Result<Vec<Vec<R::Model>>, Error>
    where
        C: Connection,
        R: Entity,
        R::Model: Send + Sync,
        S: EntityOrSelect<R>,
        <<Self as LoadRelated>::Model as Model>::Entity: Related<R>,
    {
        self.as_slice().load_many_via(stmt, db).await
    }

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
        self.as_slice().load_linked(link, db).await
    }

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
        self.as_slice().load_linked_with(link, stmt, db).await
    }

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
        self.as_slice().load_linked_for(cx, link, db).await
    }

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
        self.as_slice()
            .load_linked_with_for(cx, link, stmt, db)
            .await
    }

    fn into_parents(self) -> Vec<Self::Model> {
        self
    }
}

pub(super) fn primary_key_spec<E: Entity>() -> Key {
    let cols: Vec<Name> = <E::PrimaryKey as Iterable>::iter()
        .map(|pk| pk.into_column().into_name())
        .collect();
    Key::from(cols)
}

type LinkedGraph<F, R> = (SelectGraph<R, (Req<F>,)>, Name);

enum LinkedLoadPlan<F: Entity, R: Entity> {
    Empty,
    Ready {
        graph: Box<SelectGraph<R, (Req<F>,)>>,
        pk_key: Key,
        keys: Vec<ValueTuple>,
        non_null_keys: Vec<ValueTuple>,
    },
}

/// Build the single-query graph for [`crate::LoadRelated::load_linked`] over
/// `select`, walking `hops` backwards under `r0..r{n-1}` and binding the last
/// hop (the starting entity) as the single required slot `r{n-1}` without
/// re-scoping it.
// [spec:pgorm:sem:n-plus-one.load-linked]
pub(super) fn build_linked_graph<F: Entity, R: Entity>(
    mut select: Select<R>,
    hops: Vec<RelationDef>,
    cx: Option<&dyn DynScopeContext>,
) -> Result<LinkedGraph<F, R>, Error> {
    let len = hops.len();
    if len == 0 {
        return Err(query_err("Linked chain must contain at least one relation"));
    }
    let last_idx = len - 1;
    let mut rev_iter = hops.into_iter().rev();

    for i in 0..last_idx {
        let mut rel = rev_iter
            .next()
            .expect("length checked before walking intermediate hops");
        if i > 0 {
            rel.to_tbl = rel.to_tbl.alias(LinkedAlias::hop(i - 1));
        }
        rel.from_tbl = rel.from_tbl.alias(LinkedAlias::hop(i).into_name());
        select = join_side(select, cx, JoinType::InnerJoin, rel, Joined::From);
    }

    let mut last_rel = rev_iter
        .next()
        .expect("length checked before joining last hop");
    if last_idx > 0 {
        last_rel.to_tbl = last_rel.to_tbl.alias(LinkedAlias::hop(last_idx - 1));
    }
    let last_alias = LinkedAlias::hop(last_idx).into_name();
    let graph = root_graph::<R>(select).keyed_slot::<F>(last_rel.rev(), last_alias.clone());
    Ok((graph, last_alias))
}

// [spec:pgorm:sem:n-plus-one.load-linked]
fn prepare_linked_load<M, L>(
    models: &[M],
    link: L,
    select: Select<L::ToEntity>,
    cx: Option<&dyn DynScopeContext>,
) -> Result<LinkedLoadPlan<M::Entity, L::ToEntity>, Error>
where
    M: Model,
    L: Linked<FromEntity = M::Entity>,
{
    let hops = link.link();
    if hops.is_empty() {
        return Err(query_err("Linked chain must contain at least one relation"));
    }
    if models.is_empty() {
        return Ok(LinkedLoadPlan::Empty);
    }

    let pk_key = primary_key_spec::<M::Entity>();
    let keys: Vec<ValueTuple> = models
        .iter()
        .map(|model| extract_key(&pk_key, model))
        .collect::<Result<_, Error>>()?;

    let mut seen = HashSet::new();
    let mut non_null_keys = Vec::new();
    for key in &keys {
        if !key.iter().any(Value::is_null) && seen.insert(key.clone()) {
            non_null_keys.push(key.clone());
        }
    }
    if non_null_keys.is_empty() {
        if let Some(refused) = select.refused {
            return Err(Error::Scope(refused));
        }
        return Ok(LinkedLoadPlan::Empty);
    }

    let (graph, last_alias) = build_linked_graph::<M::Entity, L::ToEntity>(select, hops, cx)?;
    let src_tbl = FromItem::from(TableName::Table(last_alias));
    let condition = prepare_condition(
        &src_tbl,
        &pk_key,
        &key_casts::<M::Entity>(&pk_key),
        &non_null_keys,
    )?;
    let graph = QueryFilter::filter(graph, condition);
    Ok(LinkedLoadPlan::Ready {
        graph: Box::new(graph),
        pk_key,
        keys,
        non_null_keys,
    })
}

// [spec:pgorm:sem:n-plus-one.load-linked]
pub(super) fn load_linked_inner<'a, M, L, C>(
    models: &'a [M],
    link: L,
    select: Select<L::ToEntity>,
    cx: Option<&dyn DynScopeContext>,
    db: &'a C,
) -> impl Future<Output = Result<Vec<Vec<<L::ToEntity as Entity>::Model>>, Error>> + Send + 'a
where
    C: Connection,
    M: Model,
    L: Linked<FromEntity = M::Entity>,
    <L::ToEntity as Entity>::Model: Send + Sync,
{
    let (lateral_fut, prepared) = if select.per_parent.is_active() {
        (
            Some(load_linked_lateral::<M, L, C>(models, link, select, cx, db)),
            Ok(LinkedLoadPlan::Empty),
        )
    } else {
        (
            None,
            validate_per_parent(&select)
                .and_then(|()| prepare_linked_load::<M, L>(models, link, select, cx)),
        )
    };
    let model_count = models.len();
    async move {
        if let Some(fut) = lateral_fut {
            return fut.await;
        }
        let LinkedLoadPlan::Ready {
            graph,
            pk_key,
            keys,
            non_null_keys,
        } = prepared?
        else {
            return Ok(vec![Vec::new(); model_count]);
        };

        let mut buckets: HashMap<ValueTuple, Vec<<L::ToEntity as Entity>::Model>> = non_null_keys
            .iter()
            .map(|key| (key.clone(), Vec::new()))
            .collect();

        for (target, source) in graph.all(db).await? {
            let key = extract_key(&pk_key, &source)?;
            let bucket = buckets
                .get_mut(&key)
                .ok_or_else(|| unmatched_key_err(&key, &non_null_keys, &pk_key))?;
            bucket.push(target);
        }

        Ok(keys
            .iter()
            .map(|key| {
                if key.iter().any(Value::is_null) {
                    Vec::new()
                } else {
                    buckets.get(key).cloned().unwrap_or_default()
                }
            })
            .collect())
    }
}

pub(super) fn load_linked_by_keys<'a, F, L, C>(
    keys: Vec<ValueTuple>,
    link: L,
    select: Select<L::ToEntity>,
    cx: Option<&dyn DynScopeContext>,
    db: &'a C,
) -> impl Future<Output = Result<Vec<Vec<<L::ToEntity as Entity>::Model>>, Error>> + Send + 'a
where
    C: Connection,
    F: Entity,
    L: Linked<FromEntity = F>,
    <L::ToEntity as Entity>::Model: Send + Sync,
{
    let prepared = (|| -> Result<_, Error> {
        let hops = link.link();
        if hops.is_empty() {
            return Err(query_err("Linked chain must contain at least one relation"));
        }
        if keys.is_empty() {
            return Ok(None);
        }
        let pk_key = primary_key_spec::<F>();
        let mut seen = HashSet::new();
        let mut non_null_keys = Vec::new();
        for key in &keys {
            if !key.iter().any(Value::is_null) && seen.insert(key.clone()) {
                non_null_keys.push(key.clone());
            }
        }
        if non_null_keys.is_empty() {
            if let Some(refused) = select.refused {
                return Err(Error::Scope(refused));
            }
            return Ok(None);
        }
        let (graph, last_alias) = build_linked_graph::<F, L::ToEntity>(select, hops, cx)?;
        let src_tbl = FromItem::from(TableName::Table(last_alias));
        let condition =
            prepare_condition(&src_tbl, &pk_key, &key_casts::<F>(&pk_key), &non_null_keys)?;
        let graph = QueryFilter::filter(graph, condition);
        Ok(Some((graph, pk_key, keys, non_null_keys)))
    })();
    async move {
        let Some((graph, pk_key, keys, non_null_keys)) = prepared? else {
            return Ok(Vec::new());
        };
        let mut buckets: HashMap<ValueTuple, Vec<<L::ToEntity as Entity>::Model>> = non_null_keys
            .iter()
            .map(|key| (key.clone(), Vec::new()))
            .collect();
        for (target, source) in graph.all(db).await? {
            let key = extract_key(&pk_key, &source)?;
            let bucket = buckets
                .get_mut(&key)
                .ok_or_else(|| unmatched_key_err(&key, &non_null_keys, &pk_key))?;
            bucket.push(target);
        }
        Ok(keys
            .iter()
            .map(|key| {
                if key.iter().any(Value::is_null) {
                    Vec::new()
                } else {
                    buckets.get(key).cloned().unwrap_or_default()
                }
            })
            .collect())
    }
}

pub(super) fn zip_loaded<M, T>(parents: Vec<M>, loaded: Vec<T>) -> Result<Vec<(M, T)>, Error> {
    if parents.len() != loaded.len() {
        return Err(query_err(format!(
            "paired loader length mismatch: {} parents vs {} loaded buckets",
            parents.len(),
            loaded.len()
        )));
    }
    Ok(parents.into_iter().zip(loaded).collect())
}
