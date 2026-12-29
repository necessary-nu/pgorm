//! Per-parent `LIMIT` and `OFFSET` compilation for batched to-many loaders
//! using correlated PostgreSQL `JOIN LATERAL` subqueries.

use std::{
    collections::{HashMap, HashSet},
    future::Future,
    marker::PhantomData,
};

use pgorm_query::{
    AliasName, Asterisk, Expr, FromItem, IntoName, JoinType, Name, Query, SelectExpr,
    SelectStatement, SimpleExpr, StaticName, TableName, Value, ValueTuple, alias,
};

use super::{
    graph::project_source,
    join::{Joined, join_condition, join_side},
    loader::{
        check_target_ref, extract_key, key_casts, prepare_condition, source_alias, table_column,
        unmatched_key_err,
    },
    loader_linked::primary_key_spec,
};
use crate::{
    Connection, DynScopeContext, Entity, Error, GraphRow, Iterable, Key, Linked, LinkedAlias,
    Model, RelationDef, Req, Select, Selector, entity::entity_table, error::query_err,
    executor::result_name::result_column_name, personal::gate::PurposeCheck,
};

const LATERAL_ALIAS: AliasName = alias("pgorm_lateral");

impl<E, Act: ?Sized, L> Select<E, Act, L>
where
    E: Entity,
{
    /// Limit the number of child rows returned **per parent** when this
    /// selector is passed to a batched to-many loader (`load_many`,
    /// `load_many_via`, `load_linked_with`, or a declarative tree branch).
    ///
    /// Distinct from whole-batch [`QuerySelect::limit`](crate::QuerySelect::limit):
    /// combining both on the same loader is refused before any SQL is sent.
    /// Passing `0` short-circuits and returns empty buckets without querying.
    // [spec:pgorm:req:n-plus-one.per-parent-limit]
    pub fn limit_per_parent(mut self, limit: u64) -> Self {
        self.per_parent.limit = Some(limit);
        self
    }

    /// Skip the first `offset` ordered child rows **per parent** when this
    /// selector is passed to a batched to-many loader.
    ///
    /// Combining this with whole-batch [`QuerySelect::offset`](crate::QuerySelect::offset)
    /// or [`QuerySelect::limit`](crate::QuerySelect::limit) on the same loader
    /// is refused before any SQL is sent.
    // [spec:pgorm:req:n-plus-one.per-parent-limit]
    pub fn offset_per_parent(mut self, offset: u64) -> Self {
        self.per_parent.offset = Some(offset);
        self
    }
}

/// Refuse conflicting whole-batch `LIMIT`/`OFFSET` and per-parent slicing
/// before any SQL is sent.
// [spec:pgorm:req:n-plus-one.per-parent-limit]
pub(super) fn validate_per_parent<E: Entity>(select: &Select<E>) -> Result<(), Error> {
    if select.per_parent.is_active() && select.query.has_limit_or_offset() {
        return Err(query_err(
            "cannot combine whole-batch limit()/offset() with limit_per_parent()/offset_per_parent() on the same loader",
        ));
    }
    Ok(())
}

pub(super) fn deduplicate_non_null_keys(keys: &[ValueTuple]) -> Vec<ValueTuple> {
    let mut seen = HashSet::new();
    let mut unique = Vec::new();
    for key in keys {
        if !key.iter().any(Value::is_null) && seen.insert(key.clone()) {
            unique.push(key.clone());
        }
    }
    unique
}

/// Build the correlated PostgreSQL `INNER JOIN LATERAL` statement joining the
/// deduplicated parent-key source (`pgorm_loader_src`) to a per-parent sliced
/// subquery over `R`.
// [spec:pgorm:sem:n-plus-one.per-parent-lateral]
pub(super) fn build_lateral_statement<F: Entity, R: Entity>(
    mut lateral_sub: SelectStatement,
    correlation_rel: RelationDef,
    from_col: &Key,
    unique_keys: &[ValueTuple],
    limit: Option<u64>,
    offset: Option<u64>,
) -> Result<SelectStatement, Error> {
    // Project R's columns under `s0_` inside the LATERAL subquery with the
    // entity's exact read-cast discipline.
    lateral_sub.clear_selects();
    project_source::<R>(&mut lateral_sub, Name::new(R::default()), 0);

    // Correlate the inner subquery against the outer `pgorm_loader_src` alias,
    // preserving column pairs, `on_condition`, and `condition_type`.
    let mut corr_rel = correlation_rel.rev();
    corr_rel.to_tbl = FromItem::from(TableName::Table(source_alias()));
    lateral_sub.cond_where(join_condition(corr_rel));

    if let Some(n) = limit {
        lateral_sub.limit(n);
    }
    if let Some(m) = offset {
        lateral_sub.offset(m);
    }

    // Deduplicate parent keys in `pgorm_loader_src` via `SELECT DISTINCT ON`
    // so duplicate input keys or non-unique parent keys never multiply child rows.
    let parent_from = FromItem::from(entity_table(&F::default()));
    let mut distinct_cols = Vec::with_capacity(from_col.arity());
    for col in from_col.iter() {
        distinct_cols.push(table_column(&parent_from, col)?);
    }
    let key_cond = prepare_condition(
        &parent_from,
        from_col,
        &key_casts::<F>(from_col),
        unique_keys,
    )?;
    let mut src_sub = Query::select();
    src_sub
        .distinct_on(distinct_cols)
        .column(Asterisk)
        .from(parent_from)
        .cond_where(key_cond);

    let lateral_name = Name::new(LATERAL_ALIAS);
    let mut outer = Query::select();
    for col in <R::Column as Iterable>::iter() {
        let alias = result_column_name("s0_", col.as_str());
        outer.expr(SelectExpr::new_as(
            Expr::col((lateral_name.clone(), Name::runtime(&alias))),
            Name::runtime(alias),
        ));
    }
    project_source::<F>(&mut outer, source_alias(), 1);
    outer.from_subquery(src_sub, source_alias()).join_lateral(
        JoinType::InnerJoin,
        lateral_sub,
        lateral_name,
        SimpleExpr::Constant(true.into()),
    );
    Ok(outer)
}

async fn execute_lateral<F, R, C>(
    stmt: SelectStatement,
    refused: Option<crate::ScopeError>,
    purpose: PurposeCheck,
    from_col: &Key,
    keys: &[ValueTuple],
    unique_keys: &[ValueTuple],
    db: &C,
) -> Result<Vec<Vec<R::Model>>, Error>
where
    C: Connection,
    F: Entity,
    R: Entity,
    R::Model: Send + Sync,
{
    // [spec:pgorm:req:n-plus-one.per-parent-turso]
    #[cfg(feature = "turso")]
    if db.is_turso() {
        return Err(pgorm_driver::Error::turso_unsupported(
            "per-parent LIMIT/OFFSET (JOIN LATERAL)",
        )
        .into());
    }

    let selector = Selector::<GraphRow<R, (Req<F>,)>> {
        query: stmt,
        selector: GraphRow::new(),
        refused,
        masked_columns: crate::redacted::masked_columns::<R>(),
        purpose,
        lock: PhantomData,
    };

    let mut buckets: HashMap<ValueTuple, Vec<R::Model>> = unique_keys
        .iter()
        .map(|key| (key.clone(), Vec::new()))
        .collect();

    for (target, source) in selector.all(db).await? {
        let key = extract_key(from_col, &source)?;
        let bucket = buckets
            .get_mut(&key)
            .ok_or_else(|| unmatched_key_err(&key, unique_keys, from_col))?;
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

// [spec:pgorm:req:n-plus-one.per-parent-limit]
// [spec:pgorm:sem:n-plus-one.per-parent-lateral]
pub(super) async fn load_direct_lateral<M, R, C>(
    models: &[M],
    select: Select<R>,
    rel_def: RelationDef,
    db: &C,
) -> Result<Vec<Vec<R::Model>>, Error>
where
    C: Connection,
    M: Model,
    R: Entity,
    R::Model: Send + Sync,
{
    validate_per_parent(&select)?;
    check_target_ref(&rel_def)?;
    if let Some(refused) = select.refused.clone() {
        return Err(Error::Scope(refused));
    }
    if models.is_empty() || select.per_parent.limit == Some(0) {
        return Ok(vec![Vec::new(); models.len()]);
    }

    let from_col = rel_def.columns.from_key();
    let keys: Vec<ValueTuple> = models
        .iter()
        .map(|m| extract_key(&from_col, m))
        .collect::<Result<_, Error>>()?;
    let unique_keys = deduplicate_non_null_keys(&keys);
    if unique_keys.is_empty() {
        return Ok(vec![Vec::new(); models.len()]);
    }

    let stmt = build_lateral_statement::<M::Entity, R>(
        select.query,
        rel_def,
        &from_col,
        &unique_keys,
        select.per_parent.limit,
        select.per_parent.offset,
    )?;
    execute_lateral::<M::Entity, R, C>(
        stmt,
        select.refused,
        select.purpose,
        &from_col,
        &keys,
        &unique_keys,
        db,
    )
    .await
}

// [spec:pgorm:req:n-plus-one.per-parent-limit]
// [spec:pgorm:sem:n-plus-one.per-parent-lateral]
pub(super) async fn load_via_lateral<M, R, C>(
    models: &[M],
    mut select: Select<R>,
    via_rel: RelationDef,
    rel_def: RelationDef,
    db: &C,
) -> Result<Vec<Vec<R::Model>>, Error>
where
    C: Connection,
    M: Model,
    R: Entity,
    R::Model: Send + Sync,
{
    validate_per_parent(&select)?;
    check_target_ref(&rel_def)?;
    if let Some(refused) = select.refused.clone() {
        return Err(Error::Scope(refused));
    }
    if models.is_empty() || select.per_parent.limit == Some(0) {
        return Ok(vec![Vec::new(); models.len()]);
    }

    let from_col = via_rel.columns.from_key();
    let keys: Vec<ValueTuple> = models
        .iter()
        .map(|m| extract_key(&from_col, m))
        .collect::<Result<_, Error>>()?;
    let unique_keys = deduplicate_non_null_keys(&keys);
    if unique_keys.is_empty() {
        return Ok(vec![Vec::new(); models.len()]);
    }

    // Join the junction table inside the LATERAL subquery before correlating
    // against `pgorm_loader_src`.
    let junction_rel = rel_def.rev();
    let junction_tbl = junction_rel.to_tbl.clone();
    select.query.join(
        JoinType::InnerJoin,
        junction_tbl,
        join_condition(junction_rel),
    );

    let stmt = build_lateral_statement::<M::Entity, R>(
        select.query,
        via_rel,
        &from_col,
        &unique_keys,
        select.per_parent.limit,
        select.per_parent.offset,
    )?;
    execute_lateral::<M::Entity, R, C>(
        stmt,
        select.refused,
        select.purpose,
        &from_col,
        &keys,
        &unique_keys,
        db,
    )
    .await
}

#[allow(clippy::type_complexity)]
fn prepare_linked_lateral<M, L>(
    models: &[M],
    link: L,
    mut select: Select<L::ToEntity>,
    cx: Option<&dyn DynScopeContext>,
) -> Result<
    Option<(
        SelectStatement,
        Option<crate::ScopeError>,
        PurposeCheck,
        Key,
        Vec<ValueTuple>,
        Vec<ValueTuple>,
    )>,
    Error,
>
where
    M: Model,
    L: Linked<FromEntity = M::Entity>,
{
    validate_per_parent(&select)?;
    let hops = link.link();
    if hops.is_empty() {
        return Err(query_err("Linked chain must contain at least one relation"));
    }
    if let Some(refused) = select.refused.clone() {
        return Err(Error::Scope(refused));
    }
    if models.is_empty() || select.per_parent.limit == Some(0) {
        return Ok(None);
    }

    let pk_key = primary_key_spec::<M::Entity>();
    let keys: Vec<ValueTuple> = models
        .iter()
        .map(|m| extract_key(&pk_key, m))
        .collect::<Result<_, Error>>()?;
    let unique_keys = deduplicate_non_null_keys(&keys);
    if unique_keys.is_empty() {
        return Ok(None);
    }

    let len = hops.len();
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
        .expect("length checked before correlating last hop");
    if last_idx > 0 {
        last_rel.to_tbl = last_rel.to_tbl.alias(LinkedAlias::hop(last_idx - 1));
    }

    let stmt = build_lateral_statement::<M::Entity, L::ToEntity>(
        select.query,
        last_rel,
        &pk_key,
        &unique_keys,
        select.per_parent.limit,
        select.per_parent.offset,
    )?;
    Ok(Some((
        stmt,
        select.refused,
        select.purpose,
        pk_key,
        keys,
        unique_keys,
    )))
}

// [spec:pgorm:req:n-plus-one.per-parent-limit]
// [spec:pgorm:sem:n-plus-one.per-parent-lateral]
pub(super) fn load_linked_lateral<'a, M, L, C>(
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
    let prepared = prepare_linked_lateral::<M, L>(models, link, select, cx);
    let model_count = models.len();
    async move {
        let Some((stmt, refused, purpose, pk_key, keys, unique_keys)) = prepared? else {
            return Ok(vec![Vec::new(); model_count]);
        };
        execute_lateral::<M::Entity, L::ToEntity, C>(
            stmt,
            refused,
            purpose,
            &pk_key,
            &keys,
            &unique_keys,
            db,
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests_cfg::{cake, fruit};
    use crate::{QueryOrder, QuerySelect, Relation};
    use pgorm_query::IntoValueTuple;

    #[test]
    fn direct_per_parent_renders_lateral_subquery() {
        let select = fruit::Entity::find()
            .order_by_desc(fruit::Column::Id)
            .limit_per_parent(2)
            .offset_per_parent(1);
        let rel = cake::Relation::Fruit.def();
        let from_col = rel.columns.from_key();
        let keys = vec![1i32.into_value_tuple(), 2i32.into_value_tuple()];

        let sql = build_lateral_statement::<cake::Entity, fruit::Entity>(
            select.query,
            rel,
            &from_col,
            &keys,
            select.per_parent.limit,
            select.per_parent.offset,
        )
        .expect("lateral statement")
        .to_string();

        assert!(sql.contains("INNER JOIN LATERAL ("), "{sql}");
        assert!(sql.contains(r#"AS "pgorm_loader_src""#), "{sql}");
        assert!(
            sql.contains(r#"ORDER BY "fruit"."id" DESC LIMIT 2 OFFSET 1"#),
            "{sql}"
        );
    }

    #[test]
    fn per_parent_and_batch_limit_conflict_refused() {
        let select = fruit::Entity::find().limit(5).limit_per_parent(2);
        let err = validate_per_parent(&select).expect_err("conflict must be refused");
        assert!(err.to_string().contains("cannot combine"), "{err}");
    }
}
