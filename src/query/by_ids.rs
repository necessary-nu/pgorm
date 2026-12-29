use crate::entity::{compared_array, compared_column, compared_value};
use crate::personal::{NoActivity, PurposeAllowed};
use crate::{
    Column, Connection, Entity, Error, IntoPrimaryKey, Iterable, LockRunsOn, Locked, Model,
    Paginate, PrimaryKey, PrimaryKeyToColumn, QueryFilter, QueryOrder, QuerySelect, ScopeError,
    Select, Statement, Unlocked,
};
use pgorm_query::{
    ArrayType, Asterisk, BinOper, Expr, Expression, Func, IntoValueTuple, Name, Query,
    SelectStatement, SimpleExpr, TableFunction, TypeName, Value, ValueTuple, alias,
};
use std::collections::{HashMap, HashSet};

/// A batched primary-key lookup builder returned by [`Entity::find_by_ids`],
/// [`Entity::find_by_ids_for`], and [`Entity::find_by_ids_in`].
///
/// It composes with [`QueryFilter`], [`QueryOrder`], and [`QuerySelect`] just
/// like [`Select`], short-circuits empty key lists without hitting the
/// database, and provides both unordered/filtered [`all`](Self::all) and
/// input-aligned [`all_aligned`](Self::all_aligned) terminals.
// [spec:pgorm:req:n-plus-one.find-by-ids]
pub struct SelectByIds<E, Act: ?Sized = NoActivity, L = Unlocked>
where
    E: Entity,
{
    select: Select<E, Act, L>,
    keys: Vec<ValueTuple>,
    #[cfg(feature = "turso")]
    unique_keys: Vec<ValueTuple>,
    #[cfg(feature = "turso")]
    pg_predicate: Option<SimpleExpr>,
}

impl<E: Entity, Act: ?Sized, L> Clone for SelectByIds<E, Act, L> {
    fn clone(&self) -> Self {
        Self {
            select: self.select.clone(),
            keys: self.keys.clone(),
            #[cfg(feature = "turso")]
            unique_keys: self.unique_keys.clone(),
            #[cfg(feature = "turso")]
            pg_predicate: self.pg_predicate.clone(),
        }
    }
}

impl<E: Entity, Act: ?Sized, L> std::fmt::Debug for SelectByIds<E, Act, L> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SelectByIds")
            .field("select", &self.select)
            .field("key_count", &self.keys.len())
            .finish()
    }
}

impl<E, Act: ?Sized> SelectByIds<E, Act, Unlocked>
where
    E: Entity,
{
    // [spec:pgorm:req:n-plus-one.find-by-ids]
    pub(crate) fn new<I, T>(mut select: Select<E, Act, Unlocked>, ids: I) -> Self
    where
        I: IntoIterator<Item = T>,
        T: IntoPrimaryKey<<E::PrimaryKey as PrimaryKey>::ValueType>,
    {
        let pk_cols: Vec<E::Column> = E::PrimaryKey::iter().map(|pk| pk.into_column()).collect();
        let expected_arity = pk_cols.len();

        let mut keys = Vec::new();
        let mut unique_keys = Vec::new();
        let mut seen = HashSet::new();

        for id in ids {
            let tuple = id.into_primary_key().into_value_tuple();
            assert_eq!(
                tuple.arity(),
                expected_arity,
                "primary key arity mismatch: expected {expected_arity}, got {}",
                tuple.arity()
            );
            if seen.insert(tuple.clone()) {
                unique_keys.push(tuple.clone());
            }
            keys.push(tuple);
        }

        let pg_predicate = if unique_keys.is_empty() {
            select = select.filter(Expr::val(false));
            None
        } else {
            let predicate = build_pg_key_predicate::<E>(&pk_cols, &unique_keys);
            select = select.filter(predicate.clone());
            Some(predicate)
        };

        #[cfg(not(feature = "turso"))]
        let _ = pg_predicate;

        Self {
            select,
            keys,
            #[cfg(feature = "turso")]
            unique_keys,
            #[cfg(feature = "turso")]
            pg_predicate,
        }
    }
}

impl<E, Act: ?Sized, L> SelectByIds<E, Act, L>
where
    E: Entity,
{
    /// Borrow the underlying [`Select`] statement.
    pub fn as_select(&self) -> &Select<E, Act, L> {
        &self.select
    }

    /// Convert into the underlying [`Select`] statement.
    ///
    /// Empty-input short-circuiting and positional alignment belong to
    /// [`SelectByIds`]; once converted, the statement executes as a normal
    /// [`Select`] (with `WHERE FALSE` when `ids` was empty).
    pub fn into_select(self) -> Select<E, Act, L> {
        self.select
    }

    /// Execute the query and return all matching models.
    ///
    /// When the input key list is empty, short-circuits and returns an empty
    /// `Vec` without sending a query to the database.
    // [spec:pgorm:req:n-plus-one.find-by-ids]
    pub async fn all<C>(self, db: &C) -> Result<Vec<E::Model>, Error>
    where
        C: Connection,
        L: LockRunsOn<C>,
        E: PurposeAllowed<Act>,
    {
        if let Some(refused) = self.select.refused {
            return Err(Error::Scope(refused));
        }
        if self.keys.is_empty() {
            return Ok(Vec::new());
        }
        self.into_exec_select(db).all(db).await
    }

    /// Execute the query and return a `Vec<Option<E::Model>>` positionally
    /// aligned 1-to-1 with the caller's input key sequence.
    ///
    /// Missing keys produce `None`; duplicate input keys receive cloned copies
    /// of the matching model. When the input key list is empty, short-circuits
    /// and returns an empty `Vec` without querying the database.
    // [spec:pgorm:req:n-plus-one.find-by-ids]
    pub async fn all_aligned<C>(self, db: &C) -> Result<Vec<Option<E::Model>>, Error>
    where
        C: Connection,
        L: LockRunsOn<C>,
        E: PurposeAllowed<Act>,
    {
        if let Some(refused) = self.select.refused {
            return Err(Error::Scope(refused));
        }
        if self.keys.is_empty() {
            return Ok(Vec::new());
        }
        let keys = self.keys.clone();
        let rows = self.into_exec_select(db).all(db).await?;
        let pk_cols: Vec<E::Column> = E::PrimaryKey::iter().map(|pk| pk.into_column()).collect();
        let by_key: HashMap<ValueTuple, E::Model> = rows
            .into_iter()
            .map(|model| {
                let key: ValueTuple = pk_cols.iter().map(|col| model.get(*col)).collect();
                (key, model)
            })
            .collect();
        Ok(keys.iter().map(|key| by_key.get(key).cloned()).collect())
    }

    /// Return the first matching model, failing with [`Error::RecordNotFound`]
    /// if none matched (including when `ids` is empty, without querying).
    pub async fn one<C>(self, db: &C) -> Result<E::Model, Error>
    where
        C: Connection,
        L: LockRunsOn<C>,
        E: PurposeAllowed<Act>,
    {
        if let Some(refused) = self.select.refused {
            return Err(Error::Scope(refused));
        }
        if self.keys.is_empty() {
            return Err(Error::RecordNotFound);
        }
        self.into_exec_select(db).one(db).await
    }

    /// Return the first matching model if any exists (short-circuiting to
    /// `Ok(None)` when `ids` is empty).
    pub async fn one_opt<C>(self, db: &C) -> Result<Option<E::Model>, Error>
    where
        C: Connection,
        L: LockRunsOn<C>,
        E: PurposeAllowed<Act>,
    {
        if let Some(refused) = self.select.refused {
            return Err(Error::Scope(refused));
        }
        if self.keys.is_empty() {
            return Ok(None);
        }
        self.into_exec_select(db).one_opt(db).await
    }

    /// Count matching rows (short-circuiting to `Ok(0)` when `ids` is empty).
    pub async fn count<C>(self, db: &C) -> Result<u64, Error>
    where
        C: Connection,
        L: LockRunsOn<C>,
        E: PurposeAllowed<Act>,
        E::Model: Sync,
    {
        if let Some(refused) = self.select.refused {
            return Err(Error::Scope(refused));
        }
        if self.keys.is_empty() {
            return Ok(0);
        }
        Paginate::count(self.into_exec_select(db), db).await
    }

    #[allow(unused_mut)]
    fn into_exec_select<C: Connection>(mut self, db: &C) -> Select<E, Act, L> {
        #[cfg(feature = "turso")]
        if db.is_turso()
            && let Some(pg_predicate) = self.pg_predicate.as_ref()
        {
            let pk_cols: Vec<E::Column> =
                E::PrimaryKey::iter().map(|pk| pk.into_column()).collect();
            let fallback = build_in_predicate::<E>(&pk_cols, &self.unique_keys);
            self.select.query.replace_where_expr(pg_predicate, fallback);
        }
        #[cfg(not(feature = "turso"))]
        let _ = db;
        self.select
    }
}

impl<E, Act: ?Sized, L> Statement for SelectByIds<E, Act, L>
where
    E: Entity,
{
    type QueryStatement = SelectStatement;

    fn query(&mut self) -> &mut SelectStatement {
        &mut self.select.query
    }

    fn as_query(&self) -> &SelectStatement {
        &self.select.query
    }

    fn into_query(self) -> SelectStatement {
        self.select.query
    }
}

impl<E, Act: ?Sized, L> QueryFilter for SelectByIds<E, Act, L>
where
    E: Entity,
{
    type QueryStatement = SelectStatement;

    fn query(&mut self) -> &mut SelectStatement {
        &mut self.select.query
    }
}

impl<E, Act: ?Sized, L> QueryOrder for SelectByIds<E, Act, L>
where
    E: Entity,
{
    type QueryStatement = SelectStatement;

    fn query(&mut self) -> &mut SelectStatement {
        &mut self.select.query
    }
}

impl<E, Act: ?Sized, L> QuerySelect for SelectByIds<E, Act, L>
where
    E: Entity,
{
    type QueryStatement = SelectStatement;
    type Projected = Select<E, Act, L>;
    type Locked = SelectByIds<E, Act, Locked>;

    fn query(&mut self) -> &mut SelectStatement {
        &mut self.select.query
    }

    fn into_projected(self) -> Self::Projected {
        self.select.into_projected()
    }

    fn into_locked(self) -> Self::Locked {
        SelectByIds {
            select: self.select.into_locked(),
            keys: self.keys,
            #[cfg(feature = "turso")]
            unique_keys: self.unique_keys,
            #[cfg(feature = "turso")]
            pg_predicate: self.pg_predicate,
        }
    }

    fn refuse(&mut self, refusal: ScopeError) {
        self.select.refuse(refusal);
    }

    fn purpose_mut(&mut self) -> Option<&mut crate::personal::gate::PurposeCheck> {
        self.select.purpose_mut()
    }
}

fn pg_array_element_type(arr_ty: &ArrayType) -> Option<TypeName> {
    let name = match arr_ty {
        ArrayType::Bool => "bool",
        ArrayType::SmallInt => "int2",
        ArrayType::Int => "int4",
        ArrayType::BigInt => "int8",
        ArrayType::Unsigned => "oid",
        ArrayType::Float => "float4",
        ArrayType::Double => "float8",
        ArrayType::String => "text",
        ArrayType::Bytes => "bytea",
        ArrayType::Json => "jsonb",
        ArrayType::Decimal => "numeric",
        ArrayType::Uuid => "uuid",
        ArrayType::Date => "date",
        ArrayType::Time => "time",
        ArrayType::DateTime => "timestamp",
        ArrayType::DateTimeWithTimeZone => "timestamptz",
        ArrayType::IpNetwork => "inet",
        ArrayType::MacAddress => "macaddr",
        ArrayType::Interval => "interval",
        ArrayType::Range(range) => range.range_type_name(),
        ArrayType::Multirange(range) => range.multirange_type_name(),
        ArrayType::TinyInt | ArrayType::BigUnsigned | ArrayType::Char | ArrayType::Vector => {
            return None;
        }
        _ => return None,
    };
    Some(TypeName::new(Name::runtime(name)))
}

fn can_bind_as_pg_array(values: &[Value]) -> Option<ArrayType> {
    let first = values.first()?;
    if matches!(first.unmasked(), Value::Array(_, _)) {
        return None;
    }
    let arr_ty = first.array_type();
    pg_array_element_type(&arr_ty)?;
    if values.iter().any(|v| {
        v.is_null() || matches!(v.unmasked(), Value::Array(_, _)) || v.array_type() != arr_ty
    }) {
        return None;
    }
    Some(arr_ty)
}

// [spec:pgorm:req:n-plus-one.find-by-ids]
fn build_pg_key_predicate<E: Entity>(
    pk_cols: &[E::Column],
    unique_keys: &[ValueTuple],
) -> SimpleExpr {
    match pk_cols {
        [col] => {
            let col_values: Vec<Value> = unique_keys
                .iter()
                .filter_map(|k| k.clone().into_iter().next())
                .collect();
            if let Some(arr_ty) = can_bind_as_pg_array(&col_values) {
                let array_val = Value::Array(arr_ty, Some(Box::new(col_values)));
                let array_expr = compared_array(col, Expr::val(array_val));
                compared_column(col, Expr::col((col.entity_name(), *col)))
                    .binary(BinOper::Equal, Func::any(array_expr))
            } else {
                build_in_predicate::<E>(pk_cols, unique_keys)
            }
        }
        _ => {
            let arity = pk_cols.len();
            let mut per_col: Vec<Vec<Value>> = (0..arity)
                .map(|_| Vec::with_capacity(unique_keys.len()))
                .collect();
            for key in unique_keys {
                for (i, val) in key.clone().into_iter().enumerate() {
                    per_col[i].push(val);
                }
            }

            let mut array_types = Vec::with_capacity(arity);
            for vals in &per_col {
                if let Some(arr_ty) = can_bind_as_pg_array(vals) {
                    array_types.push(arr_ty);
                } else {
                    return build_in_predicate::<E>(pk_cols, unique_keys);
                }
            }

            let mut args =
                pk_cols
                    .iter()
                    .zip(per_col)
                    .zip(array_types)
                    .map(|((col, vals), arr_ty)| {
                        let array_val = Value::Array(arr_ty, Some(Box::new(vals)));
                        compared_array(col, Expr::val(array_val))
                    });
            let first_arg = args.next().expect("composite key has at least two columns");
            let mut unnest = Func::unnest(first_arg);
            for arg in args {
                unnest = unnest.arg(arg);
            }

            let unnest_select = Query::select()
                .column(Asterisk)
                .from(TableFunction::new(unnest).alias(alias("pgorm_ids")))
                .to_owned();
            let tuple_cols: Vec<SimpleExpr> = pk_cols
                .iter()
                .map(|col| {
                    SimpleExpr::from(compared_column(col, Expr::col((col.entity_name(), *col))))
                })
                .collect();
            Expr::tuple(tuple_cols).in_subquery(unnest_select)
        }
    }
}

fn build_in_predicate<E: Entity>(pk_cols: &[E::Column], unique_keys: &[ValueTuple]) -> SimpleExpr {
    match pk_cols {
        [col] => {
            let lhs = compared_column(col, Expr::col((col.entity_name(), *col)));
            let vals = unique_keys
                .iter()
                .filter_map(|k| k.clone().into_iter().next())
                .map(|v| compared_value(col, Expr::val(v)));
            Expr::expr(lhs).is_in(vals)
        }
        _ => {
            let tuple_cols: Vec<SimpleExpr> = pk_cols
                .iter()
                .map(|col| {
                    SimpleExpr::from(compared_column(col, Expr::col((col.entity_name(), *col))))
                })
                .collect();
            let rows = unique_keys.iter().map(|key| {
                SimpleExpr::Tuple(
                    pk_cols
                        .iter()
                        .zip(key.clone())
                        .map(|(col, v)| compared_value(col, Expr::val(v)))
                        .collect(),
                )
            });
            Expr::tuple(tuple_cols).is_in(rows)
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::tests_cfg::{cake, cake_filling};
    use crate::{Entity, QueryOrder, Statement};
    use pretty_assertions::assert_eq;

    #[test]
    fn unary_find_by_ids_uses_any() {
        let (sql, values) = cake::Entity::find_by_ids([3, 1, 3, 2])
            .order_by_asc(cake::Column::Id)
            .build();
        assert_eq!(
            sql,
            r#"SELECT "cake"."id", "cake"."name" FROM "cake" WHERE "cake"."id" = ANY($1) ORDER BY "cake"."id" ASC"#
        );
        assert_eq!(values.0.len(), 1);
        assert_eq!(
            values.0[0],
            pgorm_query::Value::Array(
                pgorm_query::ArrayType::Int,
                Some(Box::new(vec![
                    pgorm_query::Value::Int(Some(3)),
                    pgorm_query::Value::Int(Some(1)),
                    pgorm_query::Value::Int(Some(2)),
                ]))
            )
        );
    }

    #[test]
    fn composite_find_by_ids_uses_unnest() {
        let (sql, values) = cake_filling::Entity::find_by_ids([(1, 2), (3, 4), (1, 2)]).build();
        assert_eq!(
            sql,
            [
                r#"SELECT "cake_filling"."cake_id", "cake_filling"."filling_id""#,
                r#"FROM "cake_filling""#,
                r#"WHERE ("cake_filling"."cake_id", "cake_filling"."filling_id")"#,
                r#"IN (SELECT * FROM UNNEST($1::int4[], $2::int4[]) AS "pgorm_ids")"#,
            ]
            .join(" ")
        );
        assert_eq!(values.0.len(), 2);
    }

    #[test]
    fn empty_find_by_ids_renders_false_predicate() {
        let (sql, values) = cake::Entity::find_by_ids(Vec::<i32>::new()).build();
        assert_eq!(
            sql,
            r#"SELECT "cake"."id", "cake"."name" FROM "cake" WHERE $1"#
        );
        assert_eq!(values.0, vec![pgorm_query::Value::Bool(Some(false))]);
    }
}
