//! Scoped `update` and `change_kind` statements for [`DisjointShape`],
//! attaching the base table's scope condition to the base CTE's `WHERE`
//! clause so rows outside the context's scopes are never mutated.

use pgorm::pgorm_query::{
    BinOper, ColumnType, CommonTableExpression, Condition, Expr, Expression, FromItem,
    InsertStatement, JoinType, LockType, Name, Query, SelectStatement, SimpleExpr, TableName,
    TypeName, UpdateStatement, Value, WithClause,
};
use pgorm::{ActiveValue, DisjointColumn, DisjointShape, DisjointTable, DisjointValues};

use crate::Failure;

#[derive(Clone, Copy)]
enum KindRows {
    Table,
    Written,
    Deleted,
}

fn enum_type(name: &Name, schema: &Option<Name>, array: bool) -> TypeName {
    let mut ty = TypeName::new(name.clone());
    if let Some(schema) = schema {
        ty = ty.schema(schema.clone());
    }
    if array {
        ty = ty.array();
    }
    ty
}

fn save_expr(column: &DisjointColumn, value: Value) -> SimpleExpr {
    match column.def().get_column_type() {
        ColumnType::Enum { name, schema, .. } => Expr::val(value)
            .cast_as(pgorm::alias("text"))
            .cast_as_type(enum_type(name, schema, false)),
        ColumnType::Array(inner) => match inner.as_ref() {
            ColumnType::Enum { name, schema, .. } => {
                Expr::val(value).cast_as_type(enum_type(name, schema, true))
            }
            _ => Expr::val(value).into(),
        },
        _ => Expr::val(value).into(),
    }
}

fn select_expr(qualifier: &Name, column: &DisjointColumn) -> SimpleExpr {
    let col = Expr::col((Name::clone(qualifier), Name::clone(column.name())));
    match column.def().get_column_type() {
        ColumnType::Enum { .. } => col.cast_as(pgorm::alias("text")),
        _ => col.into(),
    }
}

fn qualified_columns(table: &DisjointTable) -> Vec<(Name, Name)> {
    table
        .columns()
        .iter()
        .map(|col| (Name::clone(table.qualifier()), Name::clone(col.name())))
        .collect()
}

fn joined_from(table: &DisjointTable) -> FromItem {
    let base_from = FromItem::from(table.table().clone());
    if table.qualifier().to_string() != table.name().to_string() {
        FromItem::Table(pgorm::pgorm_query::NamedTable {
            name: table.table().clone(),
            alias: Some(Name::clone(table.qualifier())),
        })
    } else {
        base_from
    }
}

fn key_condition(base: &DisjointTable, kind: &DisjointTable) -> Condition {
    let mut cond = Condition::all();
    for (bk, kk) in base.key().zip(kind.key()) {
        cond = cond.add(
            Expr::col((Name::clone(base.qualifier()), Name::clone(bk.name())))
                .equals((Name::clone(kind.qualifier()), Name::clone(kk.name()))),
        );
    }
    cond
}

fn project(shape: &DisjointShape, query: &mut SelectStatement, rows: &dyn Fn(usize) -> KindRows) {
    let base = shape.base();
    if let Some(names) = shape.result_names(0) {
        for (col, alias) in base.columns().iter().zip(names) {
            query.expr_as(select_expr(base.qualifier(), col), Name::runtime(alias));
        }
    }
    let mut source = 0usize;
    for (index, kind) in shape.kinds().iter().enumerate() {
        let Some(table) = kind.table() else { continue };
        source += 1;
        let mode = rows(index);
        let from = match mode {
            KindRows::Table => joined_from(table),
            KindRows::Written | KindRows::Deleted => {
                FromItem::from(TableName::Table(Name::clone(table.qualifier())))
            }
        };
        let qualifier = Name::clone(from.qualifier());
        match mode {
            KindRows::Deleted => {
                query.join(JoinType::LeftJoin, from, SimpleExpr::Constant(false.into()));
            }
            KindRows::Table | KindRows::Written => {
                let mut on = Condition::all();
                for (bk, kk) in base.key().zip(table.key()) {
                    on = on.add(
                        Expr::col((Name::clone(base.qualifier()), Name::clone(bk.name())))
                            .equals((Name::clone(&qualifier), Name::clone(kk.name()))),
                    );
                }
                query.join(JoinType::LeftJoin, from, on);
            }
        }
        if let Some(names) = shape.result_names(source) {
            for (col, alias) in table.columns().iter().zip(names) {
                query.expr_as(select_expr(&qualifier, col), Name::runtime(alias));
            }
        }
    }
}

fn finish_write(
    shape: &DisjointShape,
    base: CommonTableExpression,
    kinds: impl IntoIterator<Item = CommonTableExpression>,
    rows: &dyn Fn(usize) -> KindRows,
) -> SelectStatement {
    let mut with = WithClause::new(base);
    for part in kinds {
        with.cte(part);
    }
    let mut query = SelectStatement::new();
    query.from(TableName::Table(Name::clone(shape.base().qualifier())));
    project(shape, &mut query, rows);
    query.with(with);
    query
}

fn table_named(table: &DisjointTable) -> pgorm::pgorm_query::NamedTable {
    pgorm::pgorm_query::NamedTable {
        name: table.table().clone(),
        alias: (table.qualifier().to_string() != table.name().to_string())
            .then(|| Name::clone(table.qualifier())),
    }
}

/// Scope conditions attached to the base and kind CTEs of an update.
pub(super) struct WriteScopes {
    pub(super) base: Option<Condition>,
    pub(super) kind: Option<Condition>,
}

/// Build a scoped `update` statement, validating all `DisjointShape` rules
/// first and applying `scopes.base` to the base CTE's `WHERE` (and
/// `scopes.kind` to the kind CTE's `WHERE` when present).
pub(super) fn update_under(
    shape: &DisjointShape,
    base_values: &DisjointValues,
    base_pairs: &[(String, ActiveValue<Value>)],
    kind: &str,
    kind_values: Option<&DisjointValues>,
    kind_pairs: Option<&[(String, ActiveValue<Value>)]>,
    scopes: WriteScopes,
) -> Result<SelectStatement, Failure> {
    let unscoped = shape
        .update(base_values, kind, kind_values)
        .map_err(|error| Failure::Construction(error.to_string()))?;
    if scopes.base.is_none() && scopes.kind.is_none() {
        return Ok(unscoped);
    }
    let WriteScopes {
        base: base_scope,
        kind: kind_scope,
    } = scopes;
    let (current, entry) = shape
        .kind(kind)
        .map_err(|error| Failure::Construction(error.to_string()))?;
    let base_table = shape.base();
    let key_names: Vec<String> = base_table.key().map(|col| col.name().to_string()).collect();
    let mut key = Vec::with_capacity(key_names.len());
    for key_name in &key_names {
        let val = base_pairs
            .iter()
            .find(|(name, _)| name == key_name)
            .and_then(|(_, v)| match v {
                ActiveValue::Set(v) | ActiveValue::Unchanged(v) => Some(v.clone()),
                ActiveValue::NotSet => None,
            })
            .ok_or_else(|| Failure::Construction(pgorm::Error::PrimaryKeyNotSet.to_string()))?;
        key.push(val);
    }
    let mut base_update = UpdateStatement::new();
    base_update.table(table_named(base_table));
    for (col_name, active) in base_pairs {
        if let ActiveValue::Set(val) = active
            && !key_names.contains(col_name)
            && let Some((_, col)) = base_table.column(col_name)
        {
            base_update.value(Name::clone(col.name()), save_expr(col, val.clone()));
        }
    }
    let mut cond = shape
        .key_is(key)
        .map_err(|e| Failure::Construction(e.to_string()))?
        .add(
            shape
                .kind_is(kind)
                .map_err(|e| Failure::Construction(e.to_string()))?,
        );
    if let Some(scope) = base_scope {
        cond = cond.add(scope);
    }
    let base_cte = if !base_update.get_values().is_empty() {
        base_update
            .cond_where(cond)
            .returning(Query::returning().columns(qualified_columns(base_table)));
        CommonTableExpression::new(Name::clone(base_table.qualifier()), base_update)
    } else {
        let mut guard = SelectStatement::new();
        guard
            .columns(qualified_columns(base_table))
            .from(joined_from(base_table))
            .cond_where(cond)
            .lock(LockType::KeyShare);
        CommonTableExpression::new(Name::clone(base_table.qualifier()), guard)
    };
    let mut kind_cte = None;
    if let (Some(kind_table), Some(pairs)) = (entry.table(), kind_pairs) {
        let mut upd = UpdateStatement::new();
        upd.table(table_named(kind_table));
        for (col_name, active) in pairs {
            if let ActiveValue::Set(val) = active
                && let Some((_, col)) = kind_table.column(col_name)
            {
                upd.value(Name::clone(col.name()), save_expr(col, val.clone()));
            }
        }
        if !upd.get_values().is_empty() {
            let mut kcond = key_condition(base_table, kind_table);
            if let Some(ks) = kind_scope {
                kcond = kcond.add(ks);
            }
            upd.from(TableName::Table(Name::clone(base_table.qualifier())))
                .cond_where(kcond)
                .returning(Query::returning().columns(qualified_columns(kind_table)));
            kind_cte = Some(CommonTableExpression::new(
                Name::clone(kind_table.qualifier()),
                upd,
            ));
        }
    }
    let written = kind_cte.is_some();
    Ok(finish_write(shape, base_cte, kind_cte, &|idx| {
        if written && idx == current {
            KindRows::Written
        } else {
            KindRows::Table
        }
    }))
}

/// Build a scoped `change_kind` statement, validating all `DisjointShape`
/// rules first and applying `base_scope` to the base CTE's `WHERE`.
pub(super) fn change_kind_under(
    shape: &DisjointShape,
    key: Vec<Value>,
    kind: &str,
    kind_values: Option<&DisjointValues>,
    kind_pairs: Option<&[(String, ActiveValue<Value>)]>,
    base_scope: Option<Condition>,
) -> Result<SelectStatement, Failure> {
    let unscoped = shape
        .change_kind(key.clone(), kind, kind_values)
        .map_err(|error| Failure::Construction(error.to_string()))?;
    let Some(scope) = base_scope else {
        return Ok(unscoped);
    };
    let (new_index, _) = shape
        .kind(kind)
        .map_err(|error| Failure::Construction(error.to_string()))?;
    let base_table = shape.base();
    let kind_col = shape.kind_column().ok_or_else(|| {
        Failure::Construction("an unkinded disjoint shape is read-only".to_owned())
    })?;
    let kind_val = save_expr(kind_col, Value::from(kind));
    let mut parts = Vec::new();
    for (index, entry) in shape.kinds().iter().enumerate() {
        let Some(table) = entry.table() else { continue };
        if index == new_index {
            let mut cols = Vec::new();
            let mut select = SelectStatement::new();
            for (bk, kk) in base_table.key().zip(table.key()) {
                cols.push(Name::clone(kk.name()));
                select.expr(Expr::col((
                    Name::clone(base_table.qualifier()),
                    Name::clone(bk.name()),
                )));
            }
            if let Some(pairs) = kind_pairs {
                for (col_name, active) in pairs {
                    if let ActiveValue::Set(val) | ActiveValue::Unchanged(val) = active
                        && let Some((_, col)) = table.column(col_name)
                    {
                        cols.push(Name::clone(col.name()));
                        select.expr(save_expr(col, val.clone()));
                    }
                }
            }
            select.from(TableName::Table(Name::clone(base_table.qualifier())));
            let mut insert = InsertStatement::new();
            insert
                .into_table(table_named(table))
                .columns(cols)
                .select_from(select)
                .map_err(|e| Failure::Construction(e.to_string()))?
                .returning(Query::returning().columns(qualified_columns(table)));
            parts.push(CommonTableExpression::new(
                Name::clone(table.qualifier()),
                insert,
            ));
        } else {
            let mut delete = Query::delete();
            delete
                .from_table(table_named(table))
                .using(TableName::Table(Name::clone(base_table.qualifier())))
                .cond_where(key_condition(base_table, table))
                .returning(Query::returning().columns(qualified_columns(table)));
            parts.push(CommonTableExpression::new(
                Name::clone(table.qualifier()),
                delete,
            ));
        }
    }
    let not_already = Expr::col((
        Name::clone(base_table.qualifier()),
        Name::clone(kind_col.name()),
    ))
    .binary(BinOper::NotEqual, kind_val.clone());
    let cond = shape
        .key_is(key)
        .map_err(|e| Failure::Construction(e.to_string()))?
        .add(not_already)
        .add(scope);
    let mut base_update = UpdateStatement::new();
    base_update
        .table(table_named(base_table))
        .value(Name::clone(kind_col.name()), kind_val)
        .cond_where(cond)
        .returning(Query::returning().columns(qualified_columns(base_table)));
    Ok(finish_write(
        shape,
        CommonTableExpression::new(Name::clone(base_table.qualifier()), base_update),
        parts,
        &|idx| {
            if idx == new_index {
                KindRows::Written
            } else {
                KindRows::Deleted
            }
        },
    ))
}
