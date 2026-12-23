//! Carrying base-key bounds from a disjoint read's `WHERE` onto each kind
//! table's `LEFT JOIN ... ON` clause.
//!
//! PostgreSQL's Equivalence Class machinery propagates top-level scalar
//! equalities (`base.id = $1`) across `LEFT JOIN` automatically, but does not
//! carry range, set-membership or disjunctive bounds (`BETWEEN`, `>=`/`<=`,
//! `>`/`<`, `IN`, `= ANY`, pure-key `OR`) to the nullable side of an outer
//! join — leaving it to hash-join a sequential scan of each kind table.
//!
//! Because every kind table is joined to the base by an exact equality on
//! every primary-key column (and shares the same key types and casts), any
//! deterministic, non-volatile top-level `WHERE` conjunct that references only
//! the base's primary-key columns holds on a matching kind row as well.
//! Repeating it in each kind table's `ON` clause preserves exact `LEFT JOIN`
//! semantics — unmatched base rows and unit kinds still survive, and rows
//! failing `WHERE` are still eliminated — while letting PostgreSQL scan each
//! kind table through its primary-key index.

use pgorm_query::{
    BinOper, ColumnRef, Condition, ConditionExpression, ConditionType, Name, SelectStatement,
    SimpleExpr, TypeName,
};

use crate::{DisjointShape, DisjointTable};

impl DisjointShape {
    /// Carry every safe top-level base-key bound already present in `query`'s
    /// `WHERE` clause onto each kind table's `LEFT JOIN ... ON` clause.
    ///
    /// Idempotent: any bound already present in a kind table's `ON` clause is
    /// skipped.
    pub fn carry_key_bounds(&self, query: &mut SelectStatement) {
        let Some(where_cond) = query.where_condition().cloned() else {
            return;
        };
        self.carry_condition_key_bounds(query, &where_cond);
    }

    /// Carry every safe top-level base-key bound in `condition` (which is
    /// being ANDed into `query`'s `WHERE`) onto each kind table's
    /// `LEFT JOIN ... ON` clause.
    pub(crate) fn carry_condition_key_bounds(
        &self,
        query: &mut SelectStatement,
        condition: &Condition,
    ) {
        if query.has_nullifying_outer_join() || self.base.key.is_empty() {
            return;
        }
        let base_info = BaseKeyInfo::of(self);
        for (_, _, table) in self.sources() {
            let mut bounds = Vec::new();
            collect_conjunctive_bounds(&base_info, condition, table, &mut bounds);
            if bounds.is_empty() {
                continue;
            }
            let carried = bounds
                .into_iter()
                .fold(Condition::all(), |cond, item| cond.add(item));
            query.and_left_join_on_by_qualifier(&table.qualifier().to_string(), carried);
        }
    }
}

struct BaseKeyInfo {
    qualifier: String,
    schema: Option<String>,
    table_name: String,
    unaliased: bool,
    key_names: Vec<String>,
    /// Whether an unqualified `ColumnRef::Column(name)` uniquely names this
    /// base key column (no kind table declares a column with the same name).
    unambiguous: Vec<bool>,
}

impl BaseKeyInfo {
    fn of(shape: &DisjointShape) -> Self {
        let key_names: Vec<String> = shape.base.key().map(|c| c.name.to_string()).collect();
        let unambiguous = key_names
            .iter()
            .map(|name| {
                !shape
                    .sources()
                    .any(|(_, _, kind)| kind.column(name).is_some())
            })
            .collect();
        Self {
            qualifier: shape.base.qualifier().to_string(),
            schema: shape.base.table.schema().map(|s| s.to_string()),
            table_name: shape.base.table.table().to_string(),
            unaliased: shape.base.alias.is_none(),
            key_names,
            unambiguous,
        }
    }

    fn key_index(&self, col_ref: &ColumnRef) -> Option<usize> {
        match col_ref {
            ColumnRef::TableColumn(tbl, col) => {
                if tbl.to_string() != self.qualifier {
                    return None;
                }
                let col = col.to_string();
                self.key_names.iter().position(|name| *name == col)
            }
            ColumnRef::SchemaTableColumn(schema, tbl, col) => {
                if !self.unaliased
                    || self.schema.as_deref() != Some(schema.to_string().as_str())
                    || tbl.to_string() != self.table_name
                {
                    return None;
                }
                let col = col.to_string();
                self.key_names.iter().position(|name| *name == col)
            }
            ColumnRef::Column(col) => {
                let col = col.to_string();
                self.key_names
                    .iter()
                    .position(|name| *name == col)
                    .filter(|&idx| self.unambiguous[idx])
            }
            _ => None,
        }
    }
}

/// If `expr` refers to one of the base's primary-key columns (optionally
/// wrapped in `CAST(... AS type)` for domain-over-enum keys), rewrite it onto
/// `kind_table`'s corresponding key column with the same outer casts.
fn remap_key_col(
    base: &BaseKeyInfo,
    expr: &SimpleExpr,
    kind_table: &DisjointTable,
) -> Option<SimpleExpr> {
    let mut casts: Vec<&TypeName> = Vec::new();
    let mut current = expr;
    while let SimpleExpr::AsEnum(ty, inner) = current {
        casts.push(ty);
        current = inner;
    }
    let SimpleExpr::Column(col_ref) = current else {
        return None;
    };
    let key_idx = base.key_index(col_ref)?;
    let kind_col = kind_table.key().nth(key_idx)?;
    let mut remapped = SimpleExpr::Column(ColumnRef::TableColumn(
        Name::clone(kind_table.qualifier()),
        Name::clone(&kind_col.name),
    ));
    for ty in casts.into_iter().rev() {
        remapped = SimpleExpr::AsEnum(Box::new(ty.clone()), Box::new(remapped));
    }
    Some(remapped)
}

fn remap_key_tuple(
    base: &BaseKeyInfo,
    expr: &SimpleExpr,
    kind_table: &DisjointTable,
) -> Option<(SimpleExpr, usize)> {
    let SimpleExpr::Tuple(items) = expr else {
        return None;
    };
    if items.is_empty() {
        return None;
    }
    let remapped: Option<Vec<SimpleExpr>> = items
        .iter()
        .map(|item| remap_key_col(base, item, kind_table))
        .collect();
    let remapped = remapped?;
    let len = remapped.len();
    Some((SimpleExpr::Tuple(remapped), len))
}

/// Whether `expr` is a deterministic, column-free value expression safe to
/// repeat in a join `ON` clause without changing evaluation semantics or side
/// effects.
fn is_pure_value_expr(expr: &SimpleExpr) -> bool {
    match expr {
        SimpleExpr::Value(_) | SimpleExpr::Values(_) | SimpleExpr::Constant(_) => true,
        SimpleExpr::AsEnum(_, inner) | SimpleExpr::Collate(inner, _) => is_pure_value_expr(inner),
        SimpleExpr::Tuple(items) => !items.is_empty() && items.iter().all(is_pure_value_expr),
        _ => false,
    }
}

fn is_pure_value_tuple_of_arity(expr: &SimpleExpr, arity: usize) -> bool {
    matches!(
        expr,
        SimpleExpr::Tuple(items) if items.len() == arity && items.iter().all(is_pure_value_expr)
    )
}

/// Rewrite one leaf key-bound predicate onto `kind_table`.
///
/// Top-level scalar equality (`base.k = $1`) is skipped when `allow_scalar_eq`
/// is `false` because PostgreSQL's Equivalence Class machinery already
/// propagates it across `LEFT JOIN` without repeating bound parameters; inside
/// a pure-key `OR`, PostgreSQL does not build an Equivalence Class, so
/// `allow_scalar_eq` is `true`.
fn rewrite_leaf_bound(
    base: &BaseKeyInfo,
    expr: &SimpleExpr,
    kind_table: &DisjointTable,
    allow_scalar_eq: bool,
) -> Option<SimpleExpr> {
    let SimpleExpr::Binary(left, op, right) = expr else {
        return None;
    };
    match op {
        BinOper::GreaterThan
        | BinOper::GreaterThanOrEqual
        | BinOper::SmallerThan
        | BinOper::SmallerThanOrEqual => {
            if let Some(rl) = remap_key_col(base, left, kind_table)
                && is_pure_value_expr(right)
            {
                return Some(SimpleExpr::Binary(Box::new(rl), *op, right.clone()));
            }
            if is_pure_value_expr(left)
                && let Some(rr) = remap_key_col(base, right, kind_table)
            {
                return Some(SimpleExpr::Binary(left.clone(), *op, Box::new(rr)));
            }
            if let Some((rl, arity)) = remap_key_tuple(base, left, kind_table)
                && is_pure_value_tuple_of_arity(right, arity)
            {
                return Some(SimpleExpr::Binary(Box::new(rl), *op, right.clone()));
            }
            if let Some((rr, arity)) = remap_key_tuple(base, right, kind_table)
                && is_pure_value_tuple_of_arity(left, arity)
            {
                return Some(SimpleExpr::Binary(left.clone(), *op, Box::new(rr)));
            }
            None
        }
        BinOper::Between | BinOper::BetweenSymmetric => {
            let rl = remap_key_col(base, left, kind_table)?;
            let SimpleExpr::Binary(lo, BinOper::And, hi) = right.as_ref() else {
                return None;
            };
            if is_pure_value_expr(lo) && is_pure_value_expr(hi) {
                Some(SimpleExpr::Binary(Box::new(rl), *op, right.clone()))
            } else {
                None
            }
        }
        BinOper::In => {
            if let Some(rl) = remap_key_col(base, left, kind_table)
                && is_pure_value_expr(right)
            {
                return Some(SimpleExpr::Binary(Box::new(rl), BinOper::In, right.clone()));
            }
            if let Some((rl, arity)) = remap_key_tuple(base, left, kind_table)
                && let SimpleExpr::Tuple(rows) = right.as_ref()
                && !rows.is_empty()
                && rows
                    .iter()
                    .all(|row| is_pure_value_tuple_of_arity(row, arity))
            {
                return Some(SimpleExpr::Binary(Box::new(rl), BinOper::In, right.clone()));
            }
            None
        }
        BinOper::Equal => {
            // `col = ANY(array_param)` / `col = SOME(array_param)` is a
            // ScalarArrayOpExpr in PostgreSQL, not an Equivalence Class
            // member, so it always needs to be carried onto `ON`.
            if let Some(rl) = remap_key_col(base, left, kind_table)
                && let SimpleExpr::FunctionCall(fc) = right.as_ref()
                && fc.any_arg().is_some_and(is_pure_value_expr)
            {
                return Some(SimpleExpr::Binary(
                    Box::new(rl),
                    BinOper::Equal,
                    right.clone(),
                ));
            }
            if !allow_scalar_eq {
                return None;
            }
            if let Some(rl) = remap_key_col(base, left, kind_table)
                && is_pure_value_expr(right)
            {
                return Some(SimpleExpr::Binary(
                    Box::new(rl),
                    BinOper::Equal,
                    right.clone(),
                ));
            }
            if is_pure_value_expr(left)
                && let Some(rr) = remap_key_col(base, right, kind_table)
            {
                return Some(SimpleExpr::Binary(
                    left.clone(),
                    BinOper::Equal,
                    Box::new(rr),
                ));
            }
            if let Some((rl, arity)) = remap_key_tuple(base, left, kind_table)
                && is_pure_value_tuple_of_arity(right, arity)
            {
                return Some(SimpleExpr::Binary(
                    Box::new(rl),
                    BinOper::Equal,
                    right.clone(),
                ));
            }
            if let Some((rr, arity)) = remap_key_tuple(base, right, kind_table)
                && is_pure_value_tuple_of_arity(left, arity)
            {
                return Some(SimpleExpr::Binary(
                    left.clone(),
                    BinOper::Equal,
                    Box::new(rr),
                ));
            }
            None
        }
        _ => None,
    }
}

fn collect_conjunctive_bounds(
    base: &BaseKeyInfo,
    condition: &Condition,
    kind_table: &DisjointTable,
    out: &mut Vec<ConditionExpression>,
) {
    if condition.is_negated() {
        return;
    }
    match condition.condition_type() {
        ConditionType::All => {
            for item in condition.expressions() {
                match item {
                    ConditionExpression::Condition(nested) => {
                        collect_conjunctive_bounds(base, nested, kind_table, out);
                    }
                    ConditionExpression::SimpleExpr(expr) => {
                        collect_conjunctive_expr(base, expr, kind_table, out);
                    }
                }
            }
        }
        ConditionType::Any => match condition.expressions() {
            [] => {}
            [ConditionExpression::Condition(single)] => {
                collect_conjunctive_bounds(base, single, kind_table, out);
            }
            [ConditionExpression::SimpleExpr(single)] => {
                collect_conjunctive_expr(base, single, kind_table, out);
            }
            branches => {
                let rewritten: Option<Vec<ConditionExpression>> = branches
                    .iter()
                    .map(|branch| rewrite_whole_item(base, branch, kind_table))
                    .collect();
                if let Some(rewritten) = rewritten {
                    let any = rewritten
                        .into_iter()
                        .fold(Condition::any(), |cond, item| cond.add(item));
                    out.push(ConditionExpression::Condition(any));
                }
            }
        },
    }
}

fn collect_conjunctive_expr(
    base: &BaseKeyInfo,
    expr: &SimpleExpr,
    kind_table: &DisjointTable,
    out: &mut Vec<ConditionExpression>,
) {
    match expr {
        SimpleExpr::Binary(left, BinOper::And, right) => {
            collect_conjunctive_expr(base, left, kind_table, out);
            collect_conjunctive_expr(base, right, kind_table, out);
        }
        SimpleExpr::Binary(left, BinOper::Or, right) => {
            if let (Some(rl), Some(rr)) = (
                rewrite_whole_expr(base, left, kind_table),
                rewrite_whole_expr(base, right, kind_table),
            ) {
                out.push(ConditionExpression::SimpleExpr(SimpleExpr::Binary(
                    Box::new(rl),
                    BinOper::Or,
                    Box::new(rr),
                )));
            }
        }
        other => {
            if let Some(rewritten) = rewrite_leaf_bound(base, other, kind_table, false) {
                out.push(ConditionExpression::SimpleExpr(rewritten));
            }
        }
    }
}

/// Rewrite an entire `ConditionExpression` inside a disjunction: succeeds only
/// when every sub-expression is a pure base-key bound.
fn rewrite_whole_item(
    base: &BaseKeyInfo,
    item: &ConditionExpression,
    kind_table: &DisjointTable,
) -> Option<ConditionExpression> {
    match item {
        ConditionExpression::Condition(cond) => {
            rewrite_whole_condition(base, cond, kind_table).map(ConditionExpression::Condition)
        }
        ConditionExpression::SimpleExpr(expr) => {
            rewrite_whole_expr(base, expr, kind_table).map(ConditionExpression::SimpleExpr)
        }
    }
}

fn rewrite_whole_condition(
    base: &BaseKeyInfo,
    cond: &Condition,
    kind_table: &DisjointTable,
) -> Option<Condition> {
    if cond.is_negated() || cond.is_empty() {
        return None;
    }
    let rewritten: Option<Vec<ConditionExpression>> = cond
        .expressions()
        .iter()
        .map(|item| rewrite_whole_item(base, item, kind_table))
        .collect();
    let rewritten = rewritten?;
    let init = match cond.condition_type() {
        ConditionType::All => Condition::all(),
        ConditionType::Any => Condition::any(),
    };
    Some(rewritten.into_iter().fold(init, |acc, item| acc.add(item)))
}

fn rewrite_whole_expr(
    base: &BaseKeyInfo,
    expr: &SimpleExpr,
    kind_table: &DisjointTable,
) -> Option<SimpleExpr> {
    match expr {
        SimpleExpr::Binary(left, op @ (BinOper::And | BinOper::Or), right) => {
            let rl = rewrite_whole_expr(base, left, kind_table)?;
            let rr = rewrite_whole_expr(base, right, kind_table)?;
            Some(SimpleExpr::Binary(Box::new(rl), *op, Box::new(rr)))
        }
        other => rewrite_leaf_bound(base, other, kind_table, true),
    }
}

#[cfg(test)]
mod tests {
    use crate::tests_cfg::{
        car,
        gallery_exhibit::{self, Exhibit},
        listing::{self, Listing},
        shop::{self, Shop},
        vehicle::{self, Vehicle, VehicleKind},
    };
    use crate::{
        Column, Disjoint, DisjointShape, QueryFilter, Statement, count_statement, page_statement,
    };
    use pgorm_query::{Condition, Expr, Expression, Func, Query, Value, Values};
    use pretty_assertions::assert_eq;
    use std::num::NonZeroU64;

    #[test]
    fn between_and_range_bounds_carry() {
        let (sql, values) = Vehicle::find()
            .filter(vehicle::Column::Id.between(50_000, 50_999))
            .build();
        assert!(
            sql.contains(
                r#"LEFT JOIN "car" ON "vehicle"."id" = "car"."id" AND "car"."id" BETWEEN $1 AND $2"#
            ),
            "{sql}"
        );
        assert!(
            sql.contains(
                r#"LEFT JOIN "truck" ON "vehicle"."id" = "truck"."vehicle_id" AND "truck"."vehicle_id" BETWEEN $3 AND $4"#
            ),
            "{sql}"
        );
        assert!(
            sql.ends_with(r#"WHERE "vehicle"."id" BETWEEN $5 AND $6"#),
            "{sql}"
        );
        assert_eq!(
            values,
            Values(vec![
                50_000.into(),
                50_999.into(),
                50_000.into(),
                50_999.into(),
                50_000.into(),
                50_999.into(),
            ])
        );

        let sym = Vehicle::find()
            .filter(vehicle::Column::Id.between_symmetric(50_999, 50_000))
            .build()
            .0;
        assert!(
            sym.contains(r#"AND "car"."id" BETWEEN SYMMETRIC $1 AND $2"#),
            "{sym}"
        );
        assert!(
            sym.contains(r#"AND "truck"."vehicle_id" BETWEEN SYMMETRIC $3 AND $4"#),
            "{sym}"
        );

        let chained = Vehicle::find()
            .filter(vehicle::Column::Id.gte(100))
            .filter(vehicle::Column::Id.lte(200))
            .build()
            .0;
        assert!(
            chained.contains(
                r#"LEFT JOIN "car" ON "vehicle"."id" = "car"."id" AND "car"."id" >= $1 AND "car"."id" <= $2"#
            ),
            "{chained}"
        );
        assert!(
            chained.contains(
                r#"LEFT JOIN "truck" ON "vehicle"."id" = "truck"."vehicle_id" AND "truck"."vehicle_id" >= $3 AND "truck"."vehicle_id" <= $4"#
            ),
            "{chained}"
        );

        let flipped = Vehicle::find()
            .filter(Expr::val(100).lt(Expr::col((vehicle::Entity, vehicle::Column::Id))))
            .build()
            .0;
        assert!(flipped.contains(r#"AND $1 < "car"."id""#), "{flipped}");
        assert!(
            flipped.contains(r#"AND $2 < "truck"."vehicle_id""#),
            "{flipped}"
        );
    }

    #[test]
    fn in_and_eq_any_carry_bounds() {
        let in_sql = Vehicle::find()
            .filter(vehicle::Column::Id.is_in([10, 20, 30]))
            .build()
            .0;
        assert!(
            in_sql.contains(r#"AND "car"."id" IN ($1, $2, $3)"#),
            "{in_sql}"
        );
        assert!(
            in_sql.contains(r#"AND "truck"."vehicle_id" IN ($4, $5, $6)"#),
            "{in_sql}"
        );

        let any_sql = Vehicle::find()
            .filter(vehicle::Column::Id.eq_any([10, 20, 30]))
            .build()
            .0;
        assert!(any_sql.contains(r#"AND "car"."id" = ANY($1)"#), "{any_sql}");
        assert!(
            any_sql.contains(r#"AND "truck"."vehicle_id" = ANY($2)"#),
            "{any_sql}"
        );

        // Empty `IN ()` short-circuits in PostgreSQL without scanning; leave ON clean.
        let empty_in = Vehicle::find()
            .filter(vehicle::Column::Id.is_in(Vec::<i32>::new()))
            .build()
            .0;
        assert!(
            empty_in.contains(r#"LEFT JOIN "car" ON "vehicle"."id" = "car"."id" LEFT JOIN"#),
            "{empty_in}"
        );

        // Top-level scalar equality is already propagated by PostgreSQL's
        // Equivalence Classes, so `find_by_id` keeps its single parameter.
        let (by_id, vals) = Vehicle::find_by_id(7).build();
        assert!(
            by_id.contains(r#"LEFT JOIN "car" ON "vehicle"."id" = "car"."id" LEFT JOIN"#),
            "{by_id}"
        );
        assert_eq!(vals, Values(vec![Value::Int(Some(7))]));
    }

    #[test]
    fn composite_aliased_and_unkinded_keys_remap() {
        let comp = Listing::find()
            .filter(listing::Column::TenantId.eq(7))
            .filter(listing::Column::Id.between(100_i64, 200_i64))
            .build()
            .0;
        assert!(
            comp.contains(
                r#"LEFT JOIN "market"."flat" ON "listing"."tenant_id" = "flat"."tenant" AND "listing"."id" = "flat"."listing" AND "flat"."listing" BETWEEN $1 AND $2"#
            ),
            "{comp}"
        );

        let tuple_gt = Listing::find()
            .filter(
                Expr::tuple([
                    Expr::col((listing::Entity, listing::Column::TenantId)).into(),
                    Expr::col((listing::Entity, listing::Column::Id)).into(),
                ])
                .gt(Expr::tuple([Expr::value(7), Expr::value(100_i64)])),
            )
            .build()
            .0;
        assert!(
            tuple_gt.contains(r#"AND ("flat"."tenant", "flat"."listing") > ($1, $2)"#),
            "{tuple_gt}"
        );

        let aliased = Exhibit::find()
            .filter(gallery_exhibit::Column::Id.between(10, 20))
            .build()
            .0;
        assert!(
            aliased.contains(
                r#"LEFT JOIN "archive"."exhibit" AS "archive.exhibit" ON "exhibit"."id" = "archive.exhibit"."id" AND "archive.exhibit"."id" BETWEEN $1 AND $2"#
            ),
            "{aliased}"
        );
        assert!(
            aliased.contains(
                r#"LEFT JOIN "loan"."exhibit" AS "loan.exhibit" ON "exhibit"."id" = "loan.exhibit"."id" AND "loan.exhibit"."id" BETWEEN $3 AND $4"#
            ),
            "{aliased}"
        );

        let unkinded = Shop::find()
            .filter(shop::Column::Id.between(10, 20))
            .build()
            .0;
        assert!(
            unkinded.contains(r#"AND "web_shop"."shop_id" BETWEEN $1 AND $2"#),
            "{unkinded}"
        );
        assert!(
            unkinded.contains(r#"AND "storefront"."id" BETWEEN $3 AND $4"#),
            "{unkinded}"
        );
    }

    #[test]
    fn safe_or_carries_while_unsafe_predicates_skip() {
        let pure_or = Vehicle::find()
            .filter(
                Condition::any()
                    .add(vehicle::Column::Id.between(10, 20))
                    .add(vehicle::Column::Id.between(30, 40)),
            )
            .build()
            .0;
        assert!(
            pure_or
                .contains(r#"AND ("car"."id" BETWEEN $1 AND $2 OR "car"."id" BETWEEN $3 AND $4)"#),
            "{pure_or}"
        );

        // Equality inside a pure-key `OR` is carried because PG does not
        // build Equivalence Classes across `OR`.
        let or_eq = Listing::find()
            .filter(
                Condition::any()
                    .add(
                        Condition::all()
                            .add(listing::Column::TenantId.eq(7))
                            .add(listing::Column::Id.eq(1_i64)),
                    )
                    .add(
                        Condition::all()
                            .add(listing::Column::TenantId.eq(8))
                            .add(listing::Column::Id.eq(2_i64)),
                    ),
            )
            .build()
            .0;
        assert!(
            or_eq.contains(
                r#"AND (("flat"."tenant" = $1 AND "flat"."listing" = $2) OR ("flat"."tenant" = $3 AND "flat"."listing" = $4))"#
            ),
            "{or_eq}"
        );

        let assert_plain_joins = |label: &str, sql: String| {
            assert!(
                sql.contains(
                    r#"LEFT JOIN "car" ON "vehicle"."id" = "car"."id" LEFT JOIN "truck" ON "vehicle"."id" = "truck"."vehicle_id" WHERE"#
                ),
                "{label}: {sql}"
            );
        };

        assert_plain_joins(
            "mixed OR",
            Vehicle::find()
                .filter(
                    Condition::any()
                        .add(vehicle::Column::Id.between(10, 20))
                        .add(vehicle::Column::Name.eq("van")),
                )
                .build()
                .0,
        );
        assert_plain_joins(
            "NOT Condition",
            Vehicle::find()
                .filter(
                    Condition::all()
                        .not()
                        .add(vehicle::Column::Id.between(10, 20)),
                )
                .build()
                .0,
        );
        assert_plain_joins(
            "Unary NOT",
            Vehicle::find()
                .filter(vehicle::Column::Id.between(10, 20).not())
                .build()
                .0,
        );
        assert_plain_joins(
            "NOT BETWEEN",
            Vehicle::find()
                .filter(vehicle::Column::Id.not_between(10, 20))
                .build()
                .0,
        );
        assert_plain_joins(
            "NOT IN",
            Vehicle::find()
                .filter(vehicle::Column::Id.is_not_in([1, 2]))
                .build()
                .0,
        );
        assert_plain_joins(
            "non-key base column",
            Vehicle::find()
                .filter(vehicle::Column::Name.between("a", "z"))
                .build()
                .0,
        );
        assert_plain_joins(
            "kind column",
            Vehicle::find()
                .filter_kind::<car::Model>(car::Column::Seats.gte(4))
                .build()
                .0,
        );
        assert_plain_joins(
            "volatile function",
            Vehicle::find()
                .filter(Expr::col((vehicle::Entity, vehicle::Column::Id)).gt(Func::random()))
                .build()
                .0,
        );
        assert_plain_joins(
            "subquery",
            Vehicle::find()
                .filter(
                    Expr::col((vehicle::Entity, vehicle::Column::Id)).in_subquery(
                        Query::select()
                            .column(vehicle::Column::Id)
                            .from(vehicle::Entity)
                            .take(),
                    ),
                )
                .build()
                .0,
        );
        assert_plain_joins(
            "column comparison",
            Vehicle::find()
                .filter(
                    Expr::col((vehicle::Entity, vehicle::Column::Id))
                        .gt(Expr::col((car::Entity, car::Column::Seats))),
                )
                .build()
                .0,
        );
        assert_plain_joins(
            "raw rhs",
            Vehicle::find()
                .filter(Expr::col((vehicle::Entity, vehicle::Column::Id)).gt(Expr::raw("1")))
                .build()
                .0,
        );
        assert_plain_joins(
            "kind narrowing",
            Vehicle::find().kind(VehicleKind::Car).build().0,
        );
    }

    #[test]
    fn cursors_and_pagination_carry_key_bounds() {
        let mut cursor = Vehicle::find().cursor_by(vehicle::Column::Id).unwrap();
        let asc_sql = cursor.after(100).first(20).statement().unwrap().build().0;
        assert!(asc_sql.contains(r#"AND "car"."id" > $1"#), "{asc_sql}");
        assert!(
            asc_sql.contains(r#"AND "truck"."vehicle_id" > $2"#),
            "{asc_sql}"
        );

        let moved = cursor
            .after(200)
            .before(300)
            .first(20)
            .statement()
            .unwrap()
            .build();
        assert!(
            moved
                .0
                .contains(r#"AND "car"."id" > $1 AND "car"."id" < $2"#),
            "{}",
            moved.0
        );
        assert!(
            moved
                .0
                .contains(r#"AND "truck"."vehicle_id" > $3 AND "truck"."vehicle_id" < $4"#),
            "{}",
            moved.0
        );
        assert_eq!(
            moved.1,
            Values(vec![
                200.into(),
                300.into(),
                200.into(),
                300.into(),
                200.into(),
                300.into(),
                Value::BigUnsigned(Some(20)),
            ])
        );

        let desc_sql = cursor
            .desc()
            .after(200)
            .before(100)
            .statement()
            .unwrap()
            .build()
            .0;
        assert!(
            desc_sql.contains(r#"AND "car"."id" < $1 AND "car"."id" > $2"#),
            "{desc_sql}"
        );

        let mut filtered_cursor = Vehicle::find()
            .filter(vehicle::Column::Id.lte(500))
            .cursor_by(vehicle::Column::Id)
            .unwrap();
        let fc_sql = filtered_cursor
            .after(100)
            .first(10)
            .statement()
            .unwrap()
            .build()
            .0;
        assert!(
            fc_sql.contains(
                r#"LEFT JOIN "car" ON "vehicle"."id" = "car"."id" AND "car"."id" <= $1 AND "car"."id" > $2"#
            ),
            "{fc_sql}"
        );

        let mut comp_cursor = Listing::find()
            .cursor_by((listing::Column::TenantId, listing::Column::Id))
            .unwrap();
        let comp_sql = comp_cursor
            .after((15, 5_000_i64))
            .first(50)
            .statement()
            .unwrap()
            .build()
            .0;
        assert!(
            comp_sql.contains(r#"AND ("flat"."tenant", "flat"."listing") > ($1, $2)"#),
            "{comp_sql}"
        );

        // A leading key prefix followed by a non-key column widens to `>=` / `<=`.
        let mut prefix_cursor = Listing::find()
            .cursor_by((listing::Column::TenantId, listing::Column::Title))
            .unwrap();
        let prefix_asc = prefix_cursor
            .after((15, "loft"))
            .first(50)
            .statement()
            .unwrap()
            .build()
            .0;
        assert!(
            prefix_asc.contains(r#"AND "flat"."tenant" >= $1"#),
            "{prefix_asc}"
        );
        let prefix_desc = prefix_cursor
            .desc()
            .after((15, "loft"))
            .first(50)
            .statement()
            .unwrap()
            .build()
            .0;
        assert!(
            prefix_desc.contains(r#"AND "flat"."tenant" <= $1"#),
            "{prefix_desc}"
        );

        let mut by_name = Vehicle::find().cursor_by(vehicle::Column::Name).unwrap();
        let by_name_sql = by_name
            .after("lorry")
            .first(10)
            .statement()
            .unwrap()
            .build()
            .0;
        assert!(
            by_name_sql.contains(
                r#"LEFT JOIN "car" ON "vehicle"."id" = "car"."id" LEFT JOIN "truck" ON "vehicle"."id" = "truck"."vehicle_id" WHERE"#
            ),
            "{by_name_sql}"
        );

        let shape = DisjointShape::of::<Vehicle>();
        let mut raw = shape.find();
        raw.and_where(vehicle::Column::Id.lte(500));
        let mut rt_cursor = shape.cursor_by(raw, &["id"]).unwrap();
        let rt_sql = rt_cursor
            .after(100)
            .first(10)
            .statement()
            .unwrap()
            .build()
            .0;
        assert!(
            rt_sql.contains(
                r#"LEFT JOIN "car" ON "vehicle"."id" = "car"."id" AND "car"."id" <= $1 AND "car"."id" > $2"#
            ),
            "{rt_sql}"
        );

        let mut query = Vehicle::find()
            .filter(vehicle::Column::Id.between(10, 20))
            .into_query();
        let before = query.build();
        shape.carry_key_bounds(&mut query);
        assert_eq!(query.build(), before);

        let filtered = Vehicle::find()
            .filter(vehicle::Column::Id.between(10, 20))
            .into_query();
        let page = page_statement(&filtered, NonZeroU64::new(5).unwrap(), 1)
            .unwrap()
            .build()
            .0;
        let count = count_statement(&filtered).unwrap().build().0;
        assert!(
            page.contains(r#"AND "car"."id" BETWEEN $1 AND $2"#),
            "{page}"
        );
        assert!(
            count.contains(r#"AND "car"."id" BETWEEN $1 AND $2"#),
            "{count}"
        );
    }
}
