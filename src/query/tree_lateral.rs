//! Single-query PostgreSQL `LEFT JOIN LATERAL` + `jsonb_agg` / `to_jsonb`
//! compilation and lossless JSONB decoding for [`SelectTree`](super::SelectTree)
//! under [`TreeStrategy::LateralJson`](super::TreeStrategy::LateralJson).

#[cfg(feature = "with-json")]
use std::{any::Any, marker::PhantomData, str::FromStr};

#[cfg(feature = "with-json")]
use pgorm_query::{
    ColumnType, Expr, Expression, FromItem, Func, IntoName, JoinType, Name, Query, SelectExpr,
    SelectStatement, SimpleExpr, StaticName, TableName, Value,
};

#[cfg(feature = "with-json")]
use super::{
    join::{Joined, join_condition, join_side},
    tree::BranchKind,
    tree_batched::{BranchValue, RawResultRow},
};
use super::{tree::Include, tree_batched::TreeNode};
#[cfg(feature = "with-json")]
use crate::{
    ActiveModel, Column, DynScopeContext, FromQueryResult, Iterable, LinkedAlias, RelationDef,
    Selector, TryIntoModel, executor::result_name::result_column_name,
};
use crate::{Connection, Entity, Error, Select, error::query_err};

#[cfg(feature = "with-json")]
type JsonBranchDecoder =
    Box<dyn Fn(Option<serde_json::Value>) -> Result<BranchValue, Error> + Send + Sync>;

/// Compiled correlated `LEFT JOIN LATERAL` branch producing one `jsonb` column
/// (`"data"`) and its recursive JSONB-to-[`TreeNode`] decoder.
#[cfg(feature = "with-json")]
pub(super) struct CompiledLateralBranch {
    pub(super) name: String,
    pub(super) lateral_sub: SelectStatement,
    pub(super) lateral_alias: Name,
    pub(super) out_col: String,
    pub(super) decode: JsonBranchDecoder,
}

/// Validate that every column on `E` has a lossless JSONB-to-model decode path
/// and is neither masked nor carrying personal-data classification.
// [spec:pgorm:sem:n-plus-one.tree.lateral-json]
#[cfg(feature = "with-json")]
pub(super) fn validate_jsonb_columns<E: Entity>() -> Result<(), Error> {
    let table = E::default().table_name().to_owned();
    for col in <E::Column as Iterable>::iter() {
        let def = col.def();
        let col_name = col.as_str();
        if def.mask.is_some() || def.data.is_some() {
            return Err(query_err(format!(
                "cannot project masked or personal-data column `{table}.{col_name}` into JSONB \
                 under TreeStrategy::LateralJson; use TreeStrategy::Batched"
            )));
        }
        let supported = match def.get_column_type() {
            ColumnType::Boolean
            | ColumnType::SmallInteger
            | ColumnType::Integer
            | ColumnType::BigInteger
            | ColumnType::Float
            | ColumnType::Double
            | ColumnType::Char(_)
            | ColumnType::String(_)
            | ColumnType::Text
            | ColumnType::Decimal(_)
            | ColumnType::Money
            | ColumnType::Json
            | ColumnType::JsonBinary
            | ColumnType::Date
            | ColumnType::Time
            | ColumnType::Timestamp
            | ColumnType::TimestampWithTimeZone
            | ColumnType::Enum { .. } => true,
            #[cfg(feature = "with-uuid")]
            ColumnType::Uuid => true,
            _ => false,
        };
        if !supported {
            return Err(query_err(format!(
                "column `{table}.{col_name}` of type {:?} cannot round-trip losslessly through \
                 JSONB under TreeStrategy::LateralJson; use TreeStrategy::Batched",
                def.get_column_type()
            )));
        }
    }
    Ok(())
}

#[cfg(feature = "with-json")]
fn project_json_column<E: Entity>(col: E::Column, qualifier: &Name) -> SimpleExpr {
    let expr: SimpleExpr = Expr::col((qualifier.clone(), col.into_name())).into();
    match col.def().get_column_type() {
        // Project exact decimals, temporal values, and enums as text so JSONB
        // preserves full decimal precision and canonical formatting.
        ColumnType::Decimal(_)
        | ColumnType::Money
        | ColumnType::Date
        | ColumnType::Time
        | ColumnType::Timestamp
        | ColumnType::TimestampWithTimeZone
        | ColumnType::Enum { .. } => expr.cast_as(Name::runtime("text")),
        _ => expr,
    }
}

#[cfg(feature = "with-json")]
fn json_to_column_value(
    val: &serde_json::Value,
    col_type: &ColumnType,
    col_name: &str,
) -> Result<Value, Error> {
    if val.is_null() {
        return Ok(match col_type {
            ColumnType::Boolean => Value::Bool(None),
            ColumnType::SmallInteger => Value::SmallInt(None),
            ColumnType::Integer => Value::Int(None),
            ColumnType::BigInteger => Value::BigInt(None),
            ColumnType::Float => Value::Float(None),
            ColumnType::Double => Value::Double(None),
            ColumnType::Char(_)
            | ColumnType::String(_)
            | ColumnType::Text
            | ColumnType::Enum { .. } => Value::String(None),
            ColumnType::Decimal(_) | ColumnType::Money => Value::Decimal(None),
            ColumnType::Json | ColumnType::JsonBinary => Value::Json(None),
            ColumnType::Date => Value::Date(None),
            ColumnType::Time => Value::Time(None),
            ColumnType::Timestamp => Value::DateTime(None),
            ColumnType::TimestampWithTimeZone => Value::DateTimeWithTimeZone(None),
            #[cfg(feature = "with-uuid")]
            ColumnType::Uuid => Value::Uuid(None),
            other => {
                return Err(query_err(format!(
                    "unsupported JSONB null column `{col_name}` of type {other:?}"
                )));
            }
        });
    }

    let type_mismatch = || {
        query_err(format!(
            "failed to decode JSONB value {val} for column `{col_name}` ({col_type:?})"
        ))
    };

    match col_type {
        ColumnType::Boolean => val
            .as_bool()
            .map(|b| Value::Bool(Some(b)))
            .ok_or_else(type_mismatch),
        ColumnType::SmallInteger => val
            .as_i64()
            .and_then(|n| i16::try_from(n).ok())
            .map(|n| Value::SmallInt(Some(n)))
            .ok_or_else(type_mismatch),
        ColumnType::Integer => val
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .map(|n| Value::Int(Some(n)))
            .ok_or_else(type_mismatch),
        ColumnType::BigInteger => val
            .as_i64()
            .map(|n| Value::BigInt(Some(n)))
            .ok_or_else(type_mismatch),
        ColumnType::Float => val
            .as_f64()
            .map(|n| Value::Float(Some(n as f32)))
            .ok_or_else(type_mismatch),
        ColumnType::Double => val
            .as_f64()
            .map(|n| Value::Double(Some(n)))
            .ok_or_else(type_mismatch),
        ColumnType::Char(_)
        | ColumnType::String(_)
        | ColumnType::Text
        | ColumnType::Enum { .. } => val
            .as_str()
            .map(|s| Value::String(Some(Box::new(s.to_owned()))))
            .ok_or_else(type_mismatch),
        ColumnType::Decimal(_) | ColumnType::Money => {
            let text = val
                .as_str()
                .map(str::to_owned)
                .or_else(|| val.as_f64().map(|n| n.to_string()))
                .ok_or_else(type_mismatch)?;
            let dec = rust_decimal::Decimal::from_str(&text).map_err(|_| type_mismatch())?;
            Ok(Value::Decimal(Some(Box::new(dec))))
        }
        ColumnType::Json | ColumnType::JsonBinary => Ok(Value::Json(Some(Box::new(val.clone())))),
        ColumnType::Date => {
            let text = val.as_str().ok_or_else(type_mismatch)?;
            let d = jiff::civil::Date::from_str(text).map_err(|_| type_mismatch())?;
            Ok(Value::Date(Some(Box::new(d))))
        }
        ColumnType::Time => {
            let text = val.as_str().ok_or_else(type_mismatch)?;
            let t = jiff::civil::Time::from_str(text).map_err(|_| type_mismatch())?;
            Ok(Value::Time(Some(Box::new(t))))
        }
        ColumnType::Timestamp => {
            let text = val.as_str().ok_or_else(type_mismatch)?;
            let dt = jiff::civil::DateTime::from_str(&text.replace(' ', "T"))
                .map_err(|_| type_mismatch())?;
            Ok(Value::DateTime(Some(Box::new(dt))))
        }
        ColumnType::TimestampWithTimeZone => {
            let text = val.as_str().ok_or_else(type_mismatch)?;
            let normalized = text.replace(' ', "T");
            let ts = jiff::Timestamp::from_str(&normalized)
                .or_else(|_| {
                    let fixed = if normalized.ends_with("+00") || normalized.ends_with("-00") {
                        format!("{normalized}:00")
                    } else {
                        normalized.clone()
                    };
                    jiff::Timestamp::from_str(&fixed)
                })
                .map_err(|_| type_mismatch())?;
            Ok(Value::DateTimeWithTimeZone(Some(Box::new(ts))))
        }
        #[cfg(feature = "with-uuid")]
        ColumnType::Uuid => {
            let text = val.as_str().ok_or_else(type_mismatch)?;
            let u = uuid::Uuid::parse_str(text).map_err(|_| type_mismatch())?;
            Ok(Value::Uuid(Some(Box::new(u))))
        }
        other => Err(query_err(format!(
            "unsupported JSONB column `{col_name}` of type {other:?}"
        ))),
    }
}

#[cfg(feature = "with-json")]
fn decode_model_from_json<E: Entity>(
    obj: &serde_json::Map<String, serde_json::Value>,
) -> Result<E::Model, Error>
where
    E::ActiveModel: TryIntoModel<E::Model>,
{
    let mut am = <E::ActiveModel as ActiveModel>::default();
    for col in <E::Column as Iterable>::iter() {
        let col_name = col.as_str();
        let json_val = obj.get(col_name).unwrap_or(&serde_json::Value::Null);
        let value = json_to_column_value(json_val, col.def().get_column_type(), col_name)?;
        am.set(col, value)?;
    }
    am.try_into_model()
}

#[cfg(feature = "with-json")]
fn correlate_rel(rel: RelationDef, parent_alias: &Name) -> pgorm_query::Condition {
    let mut corr = rel.rev();
    corr.to_tbl = FromItem::from(TableName::Table(parent_alias.clone()));
    join_condition(corr)
}

/// Compile one tree branch (and all its nested descendants) into a correlated
/// PostgreSQL `LEFT JOIN LATERAL` subquery returning one `jsonb` column `"data"`.
// [spec:pgorm:sem:n-plus-one.tree.lateral-json]
#[cfg(feature = "with-json")]
pub(super) fn compile_branch_lateral<P, R>(
    name: String,
    kind: BranchKind,
    mut select: Select<R>,
    children: Vec<Include<R>>,
    parent_alias: &Name,
    counter: &mut usize,
) -> Result<CompiledLateralBranch, Error>
where
    P: Entity + 'static,
    R: Entity + 'static,
    R::Model: Send + Sync + 'static,
    R::ActiveModel: TryIntoModel<R::Model>,
{
    validate_jsonb_columns::<R>()?;

    let id = *counter;
    *counter += 1;
    let is_one = kind.is_one();
    let row_alias = Name::runtime(format!("pgorm_lj_r{id}"));
    let lateral_alias = Name::runtime(format!("pgorm_lj_{id}"));
    let out_col = format!("pgorm_tb_{id}");

    let r_table = Name::new(R::default());
    select.query.clear_selects();
    for col in <R::Column as Iterable>::iter() {
        let alias_name = col.into_name();
        let proj = project_json_column::<R>(col, &r_table);
        select.query.expr(SelectExpr::new_as(proj, alias_name));
    }

    match kind {
        BranchKind::DirectOne(rel) | BranchKind::DirectMany(rel) => {
            select.query.cond_where(correlate_rel(rel, parent_alias));
        }
        BranchKind::Via { rel_def, via_rel } => {
            let junction_rel = rel_def.rev();
            let junction_tbl = junction_rel.to_tbl.clone();
            select.query.join(
                JoinType::InnerJoin,
                junction_tbl,
                join_condition(junction_rel),
            );
            select
                .query
                .cond_where(correlate_rel(via_rel, parent_alias));
        }
        BranchKind::Linked { hops, scope_cx } => {
            let cx = scope_cx.as_deref().map(|c| c as &dyn DynScopeContext);
            let len = hops.len();
            let last_idx = len - 1;
            let mut rev_iter = hops.into_iter().rev();
            for i in 0..last_idx {
                let mut rel = rev_iter
                    .next()
                    .ok_or_else(|| query_err("Linked chain hop missing"))?;
                if i > 0 {
                    rel.to_tbl = rel.to_tbl.alias(LinkedAlias::hop(i - 1));
                }
                rel.from_tbl = rel.from_tbl.alias(LinkedAlias::hop(i).into_name());
                select = join_side(select, cx, JoinType::InnerJoin, rel, Joined::From);
            }
            let mut last_rel = rev_iter
                .next()
                .ok_or_else(|| query_err("Linked chain last hop missing"))?;
            if last_idx > 0 {
                last_rel.to_tbl = last_rel.to_tbl.alias(LinkedAlias::hop(last_idx - 1));
            }
            select
                .query
                .cond_where(correlate_rel(last_rel, parent_alias));
        }
    }

    if is_one {
        select.query.limit(1);
    } else {
        if let Some(n) = select.per_parent.limit {
            select.query.limit(n);
        }
        if let Some(m) = select.per_parent.offset {
            select.query.offset(m);
        }
    }

    let mut compiled_children = Vec::with_capacity(children.len());
    for child in children {
        compiled_children.push(child.inner.compile_lateral(&row_alias, counter)?);
    }

    let row_to_json: SimpleExpr = Func::named(Name::runtime("to_jsonb"))
        .arg(Expr::col(row_alias.clone()))
        .into();

    let item_expr: SimpleExpr = if compiled_children.is_empty() {
        row_to_json
    } else {
        let mut child_obj_args: Vec<SimpleExpr> = Vec::with_capacity(compiled_children.len() * 2);
        for c in &compiled_children {
            child_obj_args.push(Expr::val(c.out_col.as_str()).cast_as(Name::runtime("text")));
            child_obj_args.push(Expr::col((c.lateral_alias.clone(), Name::runtime("data"))).into());
        }
        let child_obj: SimpleExpr = Func::named(Name::runtime("jsonb_build_object"))
            .args(child_obj_args)
            .into();
        Func::named(Name::runtime("jsonb_build_object"))
            .args([
                Expr::val("m").cast_as(Name::runtime("text")),
                row_to_json,
                Expr::val("c").cast_as(Name::runtime("text")),
                child_obj,
            ])
            .into()
    };

    let data_expr: SimpleExpr = if is_one {
        item_expr
    } else {
        let agg: SimpleExpr = Func::named(Name::runtime("jsonb_agg"))
            .arg(item_expr)
            .into();
        let empty_arr: SimpleExpr = Expr::val("[]").cast_as(Name::runtime("jsonb"));
        Func::coalesce([agg, empty_arr]).into()
    };

    let mut lateral_sub = Query::select();
    lateral_sub
        .expr(SelectExpr::new_as(data_expr, Name::runtime("data")))
        .from_subquery(select.query, row_alias);

    let mut child_decoders: Vec<(String, String, JsonBranchDecoder)> =
        Vec::with_capacity(compiled_children.len());
    for c in compiled_children {
        lateral_sub.join_lateral(
            JoinType::LeftJoin,
            c.lateral_sub,
            c.lateral_alias,
            SimpleExpr::Constant(true.into()),
        );
        child_decoders.push((c.name, c.out_col, c.decode));
    }

    let has_children = !child_decoders.is_empty();
    let decode: JsonBranchDecoder = Box::new(move |json_opt| {
        let decode_one_item = |item: serde_json::Value| -> Result<TreeNode<R::Model>, Error> {
            let mut obj = match item {
                serde_json::Value::Object(map) => map,
                other => {
                    return Err(query_err(format!(
                        "expected JSONB object for tree node, got {other}"
                    )));
                }
            };
            if !has_children {
                return Ok(TreeNode::new(decode_model_from_json::<R>(&obj)?));
            }
            let model_map = match obj.remove("m") {
                Some(serde_json::Value::Object(map)) => map,
                _ => return Err(query_err("missing JSONB model payload `m` in tree node")),
            };
            let mut children_map = match obj.remove("c") {
                Some(serde_json::Value::Object(map)) => map,
                _ => serde_json::Map::new(),
            };
            let mut node = TreeNode::new(decode_model_from_json::<R>(&model_map)?);
            for (child_name, key, child_decode) in &child_decoders {
                let child_val = children_map.remove(key).filter(|v| !v.is_null());
                node.insert_branch(child_name.clone(), child_decode(child_val)?);
            }
            Ok(node)
        };

        if is_one {
            match json_opt {
                None | Some(serde_json::Value::Null) => Ok(BranchValue::One(None)),
                Some(val) => {
                    let node = decode_one_item(val)?;
                    Ok(BranchValue::One(Some(
                        Box::new(node) as Box<dyn Any + Send + Sync>
                    )))
                }
            }
        } else {
            let arr = match json_opt {
                None | Some(serde_json::Value::Null) => Vec::new(),
                Some(serde_json::Value::Array(items)) => items,
                Some(other) => {
                    return Err(query_err(format!(
                        "expected JSONB array for to-many tree branch, got {other}"
                    )));
                }
            };
            let mut nodes = Vec::with_capacity(arr.len());
            for item in arr {
                nodes.push(decode_one_item(item)?);
            }
            Ok(BranchValue::Many(
                Box::new(nodes) as Box<dyn Any + Send + Sync>
            ))
        }
    });

    Ok(CompiledLateralBranch {
        name,
        lateral_sub,
        lateral_alias,
        out_col,
        decode,
    })
}

/// Compile `root` and `branches` into a single PostgreSQL `SELECT` using
/// correlated `LEFT JOIN LATERAL` + `COALESCE(jsonb_agg(...), '[]'::jsonb)` /
/// `to_jsonb(...)` and execute it over `&db`.
// [spec:pgorm:sem:n-plus-one.tree.lateral-json]
pub(super) async fn execute_lateral_json_tree<Root, C>(
    root: Select<Root>,
    branches: Vec<Include<Root>>,
    db: &C,
) -> Result<Vec<TreeNode<Root::Model>>, Error>
where
    Root: Entity,
    Root::Model: Send + Sync + 'static,
    C: Connection,
{
    #[cfg(feature = "turso")]
    if db.is_turso() {
        return Err(pgorm_driver::Error::turso_unsupported(
            "TreeStrategy::LateralJson (LEFT JOIN LATERAL + jsonb_agg)",
        )
        .into());
    }

    #[cfg(not(feature = "with-json"))]
    {
        let _ = (root, branches, db);
        Err(query_err(
            "TreeStrategy::LateralJson requires the `with-json` feature",
        ))
    }

    #[cfg(feature = "with-json")]
    {
        let (selector, decoders) = build_lateral_json_selector(root, branches)?;
        let rows = selector.all(db).await?;
        let mut nodes = Vec::with_capacity(rows.len());
        for row in rows {
            let model = Root::Model::from_query_result(&row, "s0_")?;
            let mut node = TreeNode::new(model);
            for (name, out_col, decode) in &decoders {
                let json_opt: Option<serde_json::Value> = row.try_get("", out_col)?;
                node.insert_branch(name.clone(), decode(json_opt)?);
            }
            nodes.push(node);
        }
        Ok(nodes)
    }
}

#[cfg(feature = "with-json")]
#[allow(clippy::type_complexity)]
pub(super) fn build_lateral_json_selector<Root: Entity>(
    mut root: Select<Root>,
    branches: Vec<Include<Root>>,
) -> Result<
    (
        Selector<RawResultRow>,
        Vec<(String, String, JsonBranchDecoder)>,
    ),
    Error,
> {
    let root_alias = Name::runtime("pgorm_tree_root");
    let root_table = Name::new(Root::default());

    root.query.clear_selects();
    for col in <Root::Column as Iterable>::iter() {
        root.query.expr(SelectExpr::new_as(
            Expr::col((root_table.clone(), col.into_name())),
            col.into_name(),
        ));
    }

    let mut outer = Query::select();
    for col in <Root::Column as Iterable>::iter() {
        let alias = result_column_name("s0_", col.as_str());
        let expr = Expr::col((root_alias.clone(), col.into_name()));
        outer.expr(SelectExpr::new_as(
            col.select_as(expr),
            Name::runtime(alias),
        ));
    }
    outer.from_subquery(root.query, root_alias.clone());

    let mut counter = 0usize;
    let mut decoders = Vec::with_capacity(branches.len());
    for branch in branches {
        let compiled = branch.inner.compile_lateral(&root_alias, &mut counter)?;
        outer.expr(SelectExpr::new_as(
            Expr::col((compiled.lateral_alias.clone(), Name::runtime("data"))),
            Name::runtime(&compiled.out_col),
        ));
        outer.join_lateral(
            JoinType::LeftJoin,
            compiled.lateral_sub,
            compiled.lateral_alias,
            SimpleExpr::Constant(true.into()),
        );
        decoders.push((compiled.name, compiled.out_col, compiled.decode));
    }

    let selector = Selector {
        query: outer,
        selector: RawResultRow,
        refused: root.refused,
        masked_columns: crate::redacted::masked_columns::<Root>(),
        purpose: root.purpose,
        lock: PhantomData,
    };
    Ok((selector, decoders))
}

#[cfg(all(test, feature = "with-json"))]
mod tests {
    use super::*;
    use crate::query::tree::Include;
    use crate::tests_cfg::{cake, fruit};
    use crate::{QueryOrder, QuerySelect};

    #[test]
    fn lateral_json_compiles_single_select_with_lateral_agg() {
        let tree = cake::Entity::find()
            .order_by_asc(cake::Column::Id)
            .limit(2)
            .tree()
            .include(
                Include::<cake::Entity>::has_many::<fruit::Entity>("fruits")
                    .order_by_desc(fruit::Column::Id)
                    .limit_per_parent(3),
            );
        let (sel, _) =
            build_lateral_json_selector(tree.root, tree.branches).expect("lateral json compiles");
        let sql = sel.query.to_string();
        assert!(sql.contains("LEFT JOIN LATERAL ("), "{sql}");
        assert!(sql.contains("jsonb_agg"), "{sql}");
        assert!(sql.contains("to_jsonb"), "{sql}");
        assert!(sql.contains("COALESCE("), "{sql}");
        assert!(sql.contains("LIMIT 3"), "{sql}");
    }
}
