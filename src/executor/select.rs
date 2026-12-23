use crate::personal::{PartialModelPurpose, PurposeAllowed, gate::PurposeCheck};
use crate::{
    Connection, Entity, FromQueryResult, LockRunsOn, PartialModel, QueryResult, RunsOn, ScopeError,
    Select, SelectProjected, SqlText, Statement, TryGetableMany, Unlocked, Writes,
    database::{Kinded, ScrubbedSql},
    error::*,
};
use futures::{Stream, StreamExt};
use pgorm_driver::types::ToSql;
use pgorm_query::{Mask, SelectStatement, Values};
use std::marker::PhantomData;
use std::pin::Pin;

use super::ValueHolder;

/// A boxed stream of decoded rows.
///
/// Unlike [`PinBoxStream`](crate::PinBoxStream) this is `Send`, so it can be
/// consumed from a spawned task.
// [spec:pgorm:def:exec.stream+4]
pub type PinBoxSendStream<'db, Item> = Pin<Box<dyn Stream<Item = Item> + Send + 'db>>;

/// The guard every ORM path that sends a `SELECT` passes through: a statement
/// whose projection list is empty renders as `SELECT  FROM "tbl"`, which the
/// server rejects with an opaque syntax error, so it is refused here instead,
/// and so are a tie limit PostgreSQL's grammar refuses and a WINDOW clause, or
/// a reference to one, that it refuses (`check_clauses`).
///
/// The `select_only` typestate keeps the ORM's own builders out of this state,
/// but an empty `columns([])` / `exprs([])` iterator and a hand-rolled
/// [`SelectStatement`] both still reach it.
// [spec:pgorm:sem:query.build.modifiers+12]
// [spec:pgorm:req:exec.tie-limit+2]
// [spec:pgorm:def:sql.ast.window-statement+8]
// [spec:pgorm:req:sql.ast.select.tie-limit+2]
pub(crate) fn ensure_select_list(query: &SelectStatement) -> Result<(), Error> {
    if query.selects().is_empty() {
        return Err(Error::Query(RuntimeError::Internal(
            "select list is empty; add at least one column or expression".to_owned(),
        )));
    }
    query.check_clauses()?;
    Ok(())
}

/// Refuse a tie limit where the ORM writes a row limit of its own: a
/// paginator's pages and a cursor's window are counted in rows, so replacing
/// a `FETCH FIRST .. WITH TIES` with them would drop its ties without a word.
// [spec:pgorm:req:exec.tie-limit+2]
pub(crate) fn refuse_tie_limit(query: &SelectStatement, reader: &str) -> Result<(), Error> {
    if query.has_tie_limit() {
        return Err(Error::Query(RuntimeError::Internal(format!(
            "a {reader} counts its own rows and cannot keep a FETCH FIRST .. WITH TIES; \
             read the tie-limited query with `all` or wrap it as a subquery"
        ))));
    }
    Ok(())
}

/// A `SELECT` statement and the decode target its rows are read into.
///
/// It renders as the [`Select`] it came from does, through [`Statement`]:
/// what [`into_partial_model`](Select::into_partial_model),
/// [`into_model`](SelectProjected::into_model),
/// [`into_tuple`](SelectProjected::into_tuple) or
/// [`into_values`](SelectProjected::into_values) will run can be asserted
/// and logged before it runs.
///
/// ```
/// use pgorm::{entity::*, query::*, tests_cfg::cake};
///
/// let names = cake::Entity::find()
///     .select(cake::Column::Name)
///     .filter(cake::Column::Id.gt(2))
///     .into_tuple::<(String,)>();
///
/// assert_eq!(
///     names.build().0,
///     r#"SELECT "cake"."name" FROM "cake" WHERE "cake"."id" > $1"#
/// );
/// ```
// [spec:pgorm:def:exec.crud+3]
pub struct Selector<S, L = Unlocked>
where
    S: DecodeRow,
{
    pub(crate) query: SelectStatement,
    pub(crate) selector: S,
    /// What a table the statement's context does not cover was refused with,
    /// held until it would run.
    pub(crate) refused: Option<ScopeError>,
    /// Masked columns of the entity(s) queried, for scrubbing PostgreSQL
    /// error details.
    pub(crate) masked_columns: Vec<(String, Mask)>,
    /// Purpose-limitation checks collected from every entity under an activity
    /// in this statement, run before the SQL is sent.
    pub(crate) purpose: PurposeCheck,
    pub(crate) lock: PhantomData<fn() -> L>,
}

impl<S: DecodeRow + Clone, L> Clone for Selector<S, L> {
    fn clone(&self) -> Self {
        Self {
            query: self.query.clone(),
            selector: self.selector.clone(),
            refused: self.refused.clone(),
            masked_columns: self.masked_columns.clone(),
            purpose: self.purpose.clone(),
            lock: PhantomData,
        }
    }
}

impl<S: DecodeRow + std::fmt::Debug, L> std::fmt::Debug for Selector<S, L> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Selector")
            .field("query", &self.query)
            .field("selector", &self.selector)
            .field("refused", &self.refused)
            .field("masked_columns", &self.masked_columns)
            .field("purpose", &self.purpose)
            .finish()
    }
}

/// Performs a raw `SELECT` operation on a model.
///
/// `K` is the [`SqlText::Kind`] of its statement, which decides the
/// connections its terminals run on: [`Reads`] for a statement `sql!`
/// classified as a read or one pgorm built, which runs on every
/// [`Connection`]; [`Writes`], the default, for text known only at run time,
/// which runs only where such text does ([`RunsOn`]).
// [spec:pgorm:req:read-only.text]
pub struct SelectorRaw<S, K = Writes>
where
    S: DecodeRow,
{
    pub(crate) stmt: String,
    pub(crate) values: Values,
    #[allow(dead_code)]
    pub(crate) selector: S,
    pub(crate) kind: PhantomData<fn() -> K>,
    pub(crate) masked_columns: Vec<(String, Mask)>,
}

impl<S: DecodeRow + Clone, K> Clone for SelectorRaw<S, K> {
    fn clone(&self) -> Self {
        Self {
            stmt: self.stmt.clone(),
            values: self.values.clone(),
            selector: self.selector.clone(),
            kind: PhantomData,
            masked_columns: self.masked_columns.clone(),
        }
    }
}

impl<S: DecodeRow + std::fmt::Debug, K> std::fmt::Debug for SelectorRaw<S, K> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SelectorRaw")
            .field("stmt", &self.stmt)
            .field("values", &self.values)
            .field("selector", &self.selector)
            .finish()
    }
}

/// A Trait for any type that can perform SELECT queries
// [spec:pgorm:def:exec.crud+3]
pub trait DecodeRow {
    #[allow(missing_docs)]
    type Item: Sized;

    /// The method to perform a query on a Model
    fn from_raw_query_result(res: QueryResult) -> Result<Self::Item, Error>;
}

/// Get tuple from query result based on a list of column identifiers
#[derive(Debug)]
pub struct SelectGetableValue<T, C>
where
    T: TryGetableMany,
    C: strum::IntoEnumIterator + pgorm_query::SqlName,
{
    columns: PhantomData<C>,
    model: PhantomData<T>,
}

/// Get tuple from query result based on column index
#[derive(Debug)]
pub struct SelectGetableTuple<T>
where
    T: TryGetableMany,
{
    model: PhantomData<T>,
}

/// Defines a type to get a Model
#[derive(Debug)]
pub struct SelectModel<M>
where
    M: FromQueryResult,
{
    model: PhantomData<M>,
}

impl<T, C> DecodeRow for SelectGetableValue<T, C>
where
    T: TryGetableMany,
    C: strum::IntoEnumIterator + pgorm_query::SqlName,
{
    type Item = T;

    fn from_raw_query_result(res: QueryResult) -> Result<Self::Item, Error> {
        let cols: Vec<String> = C::iter().map(|col| col.to_string()).collect();
        T::try_get_many(&res, "", &cols).map_err(Into::into)
    }
}

impl<T> DecodeRow for SelectGetableTuple<T>
where
    T: TryGetableMany,
{
    type Item = T;

    fn from_raw_query_result(res: QueryResult) -> Result<Self::Item, Error> {
        T::try_get_many_by_index(&res).map_err(Into::into)
    }
}

impl<M> DecodeRow for SelectModel<M>
where
    M: FromQueryResult + Sized,
{
    type Item = M;

    fn from_raw_query_result(res: QueryResult) -> Result<Self::Item, Error> {
        // tracing::debug!("Got raw query result: {:?}", res);
        M::from_query_result(&res, "")
    }
}

impl<E, Act: ?Sized, L> Select<E, Act, L>
where
    E: Entity,
{
    /// Read the entity's models from a raw statement, its SQL text and the
    /// values bound into it, in place of the query built so far.
    // [spec:pgorm:sem:exec.crud.selector-entry+4]
    #[allow(clippy::wrong_self_convention)]
    pub fn from_raw_sql<T>(
        self,
        sql: &T,
        values: Values,
    ) -> SelectorRaw<SelectModel<E::Model>, T::Kind>
    where
        T: ?Sized + SqlText,
    {
        SelectorRaw::from_statement(sql, values)
            .with_masked_columns(crate::redacted::masked_columns::<E>())
    }

    /// Return a [Selector] from `Self` that wraps a [SelectModel]
    // [spec:pgorm:req:personal.purpose]
    pub fn into_model<M>(self) -> Selector<SelectModel<M>, L>
    where
        M: FromQueryResult,
        E: PurposeAllowed<Act>,
    {
        Selector {
            query: self.query,
            selector: SelectModel { model: PhantomData },
            refused: self.refused,
            masked_columns: crate::redacted::masked_columns::<E>(),
            purpose: self.purpose,
            lock: PhantomData,
        }
    }

    /// Return a [Selector] from `Self` that wraps a [SelectModel] with a [PartialModel](PartialModel)
    ///
    /// ```
    /// # #[cfg(feature = "macros")]
    /// # {
    /// use pgorm::{
    ///     entity::*,
    ///     query::*,
    ///     tests_cfg::cake::{self, Entity as Cake},
    ///     PartialModel,
    /// };
    /// use pgorm_query::{Expr, Func, SimpleExpr};
    ///
    /// #[derive(PartialModel)]
    /// #[pgorm(entity = Cake)]
    /// struct PartialCake {
    ///     name: String,
    ///     #[pgorm(
    ///         from_expr = SimpleExpr::FunctionCall(Func::upper(Expr::col((Cake, cake::Column::Name))))
    ///     )]
    ///     name_upper: String,
    /// }
    ///
    /// // The select list is cleared, then re-filled with exactly the columns
    /// // and expressions the partial model asks for.
    /// assert_eq!(
    ///     PartialCake::select_cols(cake::Entity::find().select_only())
    ///         .build()
    ///         .0,
    ///     r#"SELECT "cake"."name", UPPER("cake"."name") AS "name_upper" FROM "cake""#
    /// );
    /// # }
    /// ```
    ///
    /// ```no_run
    /// # #[cfg(feature = "macros")]
    /// # {
    /// # use pgorm::{
    /// #     entity::*, error::*, query::*,
    /// #     tests_cfg::cake::{self, Entity as Cake},
    /// #     DatabasePool, PartialModel,
    /// # };
    /// # use pgorm_query::{Expr, Func, SimpleExpr};
    /// #
    /// # #[derive(PartialModel)]
    /// # #[pgorm(entity = Cake)]
    /// # struct PartialCake {
    /// #     name: String,
    /// #     #[pgorm(
    /// #         from_expr = SimpleExpr::FunctionCall(Func::upper(Expr::col((Cake, cake::Column::Name))))
    /// #     )]
    /// #     name_upper: String,
    /// # }
    /// #
    /// # async fn example(pool: &DatabasePool) -> Result<(), Error> {
    /// let db = pool.get().await?;
    ///
    /// let cakes: Vec<PartialCake> = cake::Entity::find()
    ///     .into_partial_model::<PartialCake>()
    ///     .all(&db)
    ///     .await?;
    /// # Ok(())
    /// # }
    /// # }
    /// ```
    // [spec:pgorm:req:personal.purpose]
    pub fn into_partial_model<M>(self) -> Selector<SelectModel<M>, L>
    where
        M: PartialModel + PartialModelPurpose<Act>,
    {
        M::select_cols(self.select_only()).into_model::<M>()
    }

    /// Decode selected columns into a value or tuple named by a column enum.
    ///
    /// ```no_run
    /// # #[cfg(feature = "macros")]
    /// # {
    /// # use pgorm::{entity::*, error::*, query::*, tests_cfg::cake, DatabasePool, Column};
    /// #
    /// # async fn example(pool: &DatabasePool) -> Result<(), Error> {
    /// #[derive(Copy, Clone, Debug, Column)]
    /// enum QueryAs {
    ///     CakeName,
    /// }
    ///
    /// let db = pool.get().await?;
    ///
    /// let res: Vec<String> = cake::Entity::find()
    ///     .select_only()
    ///     .column_as(cake::Column::Name, QueryAs::CakeName)
    ///     .into_values::<_, QueryAs>()
    ///     .all(&db)
    ///     .await?;
    /// # Ok(())
    /// # }
    /// # }
    /// ```
    ///
    /// ```
    /// # #[cfg(feature = "macros")]
    /// # {
    /// use pgorm::{entity::*, query::*, tests_cfg::cake, Column};
    ///
    /// #[derive(Copy, Clone, Debug, Column)]
    /// enum QueryAs {
    ///     CakeName,
    /// }
    ///
    /// assert_eq!(
    ///     cake::Entity::find()
    ///         .select_only()
    ///         .column_as(cake::Column::Name, QueryAs::CakeName)
    ///         .build()
    ///         .0,
    ///     r#"SELECT "cake"."name" AS "cake_name" FROM "cake""#
    /// );
    /// # }
    /// ```
    ///
    /// Several columns decode into a tuple:
    ///
    /// ```no_run
    /// # #[cfg(feature = "macros")]
    /// # {
    /// # use pgorm::{entity::*, error::*, query::*, tests_cfg::cake, DatabasePool, Column};
    /// #
    /// # async fn example(pool: &DatabasePool) -> Result<(), Error> {
    /// #[derive(Copy, Clone, Debug, Column)]
    /// enum QueryAs {
    ///     CakeName,
    ///     NumOfCakes,
    /// }
    ///
    /// let db = pool.get().await?;
    ///
    /// let res: Vec<(String, i64)> = cake::Entity::find()
    ///     .select_only()
    ///     .column_as(cake::Column::Name, QueryAs::CakeName)
    ///     .column_as(cake::Column::Id.count(), QueryAs::NumOfCakes)
    ///     .group_by(cake::Column::Name)
    ///     .into_values::<_, QueryAs>()
    ///     .all(&db)
    ///     .await?;
    /// # Ok(())
    /// # }
    /// # }
    /// ```
    pub fn into_values<T, C>(self) -> Selector<SelectGetableValue<T, C>, L>
    where
        T: TryGetableMany,
        C: strum::IntoEnumIterator + pgorm_query::SqlName,
    {
        Selector {
            query: self.query,
            selector: SelectGetableValue {
                columns: PhantomData,
                model: PhantomData,
            },
            refused: self.refused,
            masked_columns: Vec::new(),
            purpose: self.purpose,
            lock: PhantomData,
        }
    }

    /// Decode selected columns into a value or tuple by ordinal position.
    ///
    /// ```no_run
    /// # use pgorm::{entity::*, error::*, query::*, tests_cfg::cake, DatabasePool};
    /// #
    /// # async fn example(pool: &DatabasePool) -> Result<(), Error> {
    /// let db = pool.get().await?;
    ///
    /// let res: Vec<String> = cake::Entity::find()
    ///     .select_only()
    ///     .column(cake::Column::Name)
    ///     .into_tuple()
    ///     .all(&db)
    ///     .await?;
    ///
    /// let pairs: Vec<(String, i32)> = cake::Entity::find()
    ///     .select_only()
    ///     .column(cake::Column::Name)
    ///     .column(cake::Column::Id)
    ///     .group_by(cake::Column::Name)
    ///     .into_tuple()
    ///     .all(&db)
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// ```
    /// use pgorm::{entity::*, query::*, tests_cfg::cake};
    ///
    /// assert_eq!(
    ///     cake::Entity::find()
    ///         .select_only()
    ///         .column(cake::Column::Name)
    ///         .column(cake::Column::Id)
    ///         .group_by(cake::Column::Name)
    ///         .build()
    ///         .0,
    ///     r#"SELECT "cake"."name", "cake"."id" FROM "cake" GROUP BY "cake"."name""#
    /// );
    /// ```
    pub fn into_tuple<T>(self) -> Selector<SelectGetableTuple<T>, L>
    where
        T: TryGetableMany,
    {
        Selector {
            query: self.query,
            selector: SelectGetableTuple { model: PhantomData },
            refused: self.refused,
            masked_columns: Vec::new(),
            purpose: self.purpose,
            lock: PhantomData,
        }
    }

    /// Get one Model from the SELECT query
    // [spec:pgorm:req:personal.purpose]
    pub async fn one<C>(self, db: &C) -> Result<E::Model, Error>
    where
        C: Connection,
        L: LockRunsOn<C>,
        E: PurposeAllowed<Act>,
    {
        self.into_model().one(db).await
    }

    /// Get one Model from the SELECT query
    // [spec:pgorm:req:personal.purpose]
    pub async fn one_opt<C>(self, db: &C) -> Result<Option<E::Model>, Error>
    where
        C: Connection,
        L: LockRunsOn<C>,
        E: PurposeAllowed<Act>,
    {
        self.into_model().one_opt(db).await
    }

    /// Get all Models from the SELECT query
    // [spec:pgorm:req:personal.purpose]
    pub async fn all<C>(self, db: &C) -> Result<Vec<E::Model>, Error>
    where
        C: Connection,
        L: LockRunsOn<C>,
        E: PurposeAllowed<Act>,
    {
        self.into_model().all(db).await
    }

    /// Stream the results of a SELECT operation on a Model
    // [spec:pgorm:def:exec.stream+4]
    // [spec:pgorm:req:personal.purpose]
    pub async fn stream<'b, C>(
        self,
        db: &C,
    ) -> Result<PinBoxSendStream<'b, Result<E::Model, Error>>, Error>
    where
        C: Connection,
        L: LockRunsOn<C>,
        E: PurposeAllowed<Act>,
        E::Model: 'b,
    {
        self.into_model().stream(db).await
    }

    /// Stream the result of the operation with PartialModel
    // [spec:pgorm:def:exec.stream+4]
    // [spec:pgorm:req:personal.purpose]
    pub async fn stream_partial_model<'b, C, M>(
        self,
        db: &C,
    ) -> Result<PinBoxSendStream<'b, Result<M, Error>>, Error>
    where
        C: Connection,
        L: LockRunsOn<C>,
        M: PartialModel + PartialModelPurpose<Act> + 'b,
    {
        self.into_partial_model::<M>().stream(db).await
    }
}

// [spec:pgorm:sem:query.build.modifiers+12]
impl<E, Act: ?Sized, L> SelectProjected<E, Act, L>
where
    E: Entity,
{
    /// Name the type the custom projection decodes into.
    ///
    /// ```no_run
    /// # #[cfg(feature = "macros")]
    /// # {
    /// # use pgorm::{entity::*, error::*, query::*, tests_cfg::cake, DatabasePool, FromQueryResult};
    /// #
    /// # async fn example(pool: &DatabasePool) -> Result<(), Error> {
    /// #[derive(Debug, FromQueryResult)]
    /// struct NameOnly {
    ///     name: String,
    /// }
    ///
    /// let db = pool.get().await?;
    ///
    /// let names: Vec<NameOnly> = cake::Entity::find()
    ///     .select_only()
    ///     .column(cake::Column::Name)
    ///     .into_model::<NameOnly>()
    ///     .all(&db)
    ///     .await?;
    /// # Ok(())
    /// # }
    /// # }
    /// ```
    pub fn into_model<M>(self) -> Selector<SelectModel<M>, L>
    where
        M: FromQueryResult,
    {
        Selector {
            query: self.query,
            selector: SelectModel { model: PhantomData },
            refused: self.refused,
            masked_columns: crate::redacted::masked_columns::<E>(),
            purpose: self.purpose,
            lock: PhantomData,
        }
    }

    /// Decode the custom projection into a value or tuple named by a column
    /// enum. See [`Select::into_values`].
    pub fn into_values<T, C>(self) -> Selector<SelectGetableValue<T, C>, L>
    where
        T: TryGetableMany,
        C: strum::IntoEnumIterator + pgorm_query::SqlName,
    {
        Selector {
            query: self.query,
            selector: SelectGetableValue {
                columns: PhantomData,
                model: PhantomData,
            },
            refused: self.refused,
            masked_columns: Vec::new(),
            purpose: self.purpose,
            lock: PhantomData,
        }
    }

    /// Decode the custom projection into a value or tuple by ordinal
    /// position. See [`Select::into_tuple`].
    pub fn into_tuple<T>(self) -> Selector<SelectGetableTuple<T>, L>
    where
        T: TryGetableMany,
    {
        Selector {
            query: self.query,
            selector: SelectGetableTuple { model: PhantomData },
            refused: self.refused,
            masked_columns: Vec::new(),
            purpose: self.purpose,
            lock: PhantomData,
        }
    }

    /// Replace the projection with the one the partial model declares.
    ///
    /// The partial model owns the whole select list, exactly as it does on
    /// [`Select::into_partial_model`]; the projection built so far is
    /// discarded, while filters, joins and ordering are kept.
    // [spec:pgorm:req:personal.purpose]
    pub fn into_partial_model<M>(self) -> Selector<SelectModel<M>, L>
    where
        M: PartialModel + PartialModelPurpose<Act>,
    {
        M::select_cols(self.select_only()).into_model::<M>()
    }
}

// [spec:pgorm:def:exec.crud+3]
impl<S, L> Statement for Selector<S, L>
where
    S: DecodeRow,
{
    type QueryStatement = SelectStatement;

    fn query(&mut self) -> &mut SelectStatement {
        &mut self.query
    }

    fn as_query(&self) -> &SelectStatement {
        &self.query
    }

    fn into_query(self) -> SelectStatement {
        self.query
    }
}

// [spec:pgorm:sem:exec.crud.selector-entry+4]
impl<M> Selector<SelectModel<M>>
where
    M: FromQueryResult,
{
    /// Decode a caller-built [`SelectStatement`]'s rows into a
    /// [`FromQueryResult`] type.
    ///
    /// The statement need not have an entity behind it — a CTE used as the
    /// driving table is the motivating case — and it stays a statement, so
    /// [`one`](Selector::one) still injects its `LIMIT 1` and the
    /// empty-projection guard still runs before anything reaches the server.
    ///
    /// ```no_run
    /// # #[cfg(feature = "macros")]
    /// # {
    /// # use pgorm::{DatabasePool, Error, FromQueryResult, SelectModel, Selector, tests_cfg::cake};
    /// # use pgorm::alias;
    /// # use pgorm::pgorm_query::{Expr, Query};
    /// #
    /// # async fn example(pool: &DatabasePool) -> Result<(), Error> {
    /// #[derive(Debug, FromQueryResult)]
    /// struct NameOnly {
    ///     name: String,
    /// }
    ///
    /// let statement = Query::select()
    ///     .expr_as(Expr::col(cake::Column::Name), alias("name"))
    ///     .from(cake::Entity)
    ///     .to_owned();
    ///
    /// let db = pool.get().await?;
    /// let names: Vec<NameOnly> = Selector::<SelectModel<NameOnly>>::from_select(statement)
    ///     .all(&db)
    ///     .await?;
    /// # Ok(())
    /// # }
    /// # }
    /// ```
    // [spec:pgorm:sem:exec.crud.selector-entry+4]
    pub fn from_select(query: SelectStatement) -> Self {
        Selector {
            query,
            selector: SelectModel { model: PhantomData },
            refused: None,
            masked_columns: Vec::new(),
            purpose: PurposeCheck::none(),
            lock: PhantomData,
        }
    }
}

// [spec:pgorm:sem:exec.crud.selector-entry+4]
impl<T> Selector<SelectGetableTuple<T>>
where
    T: TryGetableMany,
{
    /// Decode a caller-built [`SelectStatement`]'s rows into a tuple, by
    /// column position.
    pub fn into_tuple(query: SelectStatement) -> Self {
        Selector {
            query,
            selector: SelectGetableTuple { model: PhantomData },
            refused: None,
            masked_columns: Vec::new(),
            purpose: PurposeCheck::none(),
            lock: PhantomData,
        }
    }
}

// [spec:pgorm:sem:exec.crud.selector-entry+4]
impl<T, C> Selector<SelectGetableValue<T, C>>
where
    T: TryGetableMany,
    C: strum::IntoEnumIterator + pgorm_query::SqlName,
{
    /// Decode a caller-built [`SelectStatement`]'s rows into a tuple, by the
    /// column names of the column enum `C`.
    pub fn with_columns(query: SelectStatement) -> Self {
        Selector {
            query,
            selector: SelectGetableValue {
                columns: PhantomData,
                model: PhantomData,
            },
            refused: None,
            masked_columns: Vec::new(),
            purpose: PurposeCheck::none(),
            lock: PhantomData,
        }
    }
}

impl<S, L> Selector<S, L>
where
    S: DecodeRow,
{
    // [spec:pgorm:req:scope.refusals+1]
    // [spec:pgorm:req:personal.purpose]
    fn into_selector_raw<K>(self) -> Result<SelectorRaw<S, K>, Error> {
        if let Some(refused) = self.refused {
            return Err(Error::Scope(refused));
        }
        ensure_select_list(&self.query)?;
        let (stmt, values) = self.query.build();
        self.purpose.check_sql(&stmt).map_err(Error::Scope)?;

        Ok(SelectorRaw {
            stmt,
            values,
            selector: self.selector,
            kind: PhantomData,
            masked_columns: self.masked_columns,
        })
    }

    /// Get an item from the Select query, failing with
    /// [`Error::RecordNotFound`] when it returns no rows.
    ///
    /// The row limit is narrowed to one row, never widened: a query limited
    /// to no row reads none.
    // [spec:pgorm:sem:exec.crud.select+4]
    pub async fn one<C>(mut self, db: &C) -> Result<S::Item, Error>
    where
        C: Connection,
        L: LockRunsOn<C>,
    {
        self.query.narrow_limit_to_one();
        self.into_selector_raw::<L::SqlKind>()?.one(db).await
    }

    /// Get an item from the Select query, or `None` when it returns no rows.
    /// The row limit is narrowed as on [`one`](Selector::one).
    // [spec:pgorm:sem:exec.crud.select+4]
    pub async fn one_opt<C>(mut self, db: &C) -> Result<Option<S::Item>, Error>
    where
        C: Connection,
        L: LockRunsOn<C>,
    {
        self.query.narrow_limit_to_one();
        self.into_selector_raw::<L::SqlKind>()?.one_opt(db).await
    }

    /// Get all items from the Select query
    pub async fn all<C>(self, db: &C) -> Result<Vec<S::Item>, Error>
    where
        C: Connection,
        L: LockRunsOn<C>,
    {
        self.into_selector_raw::<L::SqlKind>()?.all(db).await
    }

    /// Stream the results of the Select operation
    // [spec:pgorm:def:exec.stream+4]
    pub async fn stream<'b, C>(
        self,
        db: &C,
    ) -> Result<PinBoxSendStream<'b, Result<S::Item, Error>>, Error>
    where
        C: Connection,
        L: LockRunsOn<C>,
        S: 'b,
    {
        self.into_selector_raw::<L::SqlKind>()?.stream(db).await
    }
}

// [spec:pgorm:sem:exec.crud.selector-entry+4]
impl<M> SelectorRaw<SelectModel<M>>
where
    M: FromQueryResult,
{
    /// Decode a raw statement's rows into a [`FromQueryResult`] type: the
    /// SQL text and the values bound into it, as a
    /// [`Connection`] method takes them.
    ///
    /// ```no_run
    /// # use pgorm::{DatabasePool, Error, SelectModel, SelectorRaw, tests_cfg::cake};
    /// # use pgorm::pgorm_query::Values;
    /// #
    /// # async fn example(pool: &DatabasePool) -> Result<(), Error> {
    /// let db = pool.get().await?;
    ///
    /// let cakes: Vec<cake::Model> = SelectorRaw::<SelectModel<cake::Model>>::from_statement(
    ///     r#"SELECT "cake"."id", "cake"."name" FROM "cake" WHERE "cake"."id" > $1"#,
    ///     Values(vec![1.into()]),
    /// )
    /// .all(&db)
    /// .await?;
    /// # Ok(())
    /// # }
    /// ```
    // [spec:pgorm:sem:exec.crud.selector-entry+4]
    pub fn from_statement<T>(sql: &T, values: Values) -> SelectorRaw<SelectModel<M>, T::Kind>
    where
        T: ?Sized + SqlText,
    {
        SelectorRaw {
            stmt: sql.sql_text().to_owned(),
            values,
            selector: SelectModel { model: PhantomData },
            kind: PhantomData,
            masked_columns: Vec::new(),
        }
    }
}

// [spec:pgorm:sem:exec.crud.selector-entry+4]
impl<T> SelectorRaw<SelectGetableTuple<T>>
where
    T: TryGetableMany,
{
    /// Decode a raw statement's rows into a tuple by column index.
    ///
    /// The ordinal counterpart of [`with_columns`](SelectorRaw::with_columns),
    /// which needs an `SqlName` enum to name the columns — an enum a caller who
    /// already holds the SQL text usually does not have.
    ///
    /// ```no_run
    /// # use pgorm::{DatabasePool, Error, SelectGetableTuple, SelectorRaw};
    /// # use pgorm::pgorm_query::Values;
    /// #
    /// # async fn example(pool: &DatabasePool) -> Result<(), Error> {
    /// let db = pool.get().await?;
    ///
    /// let rows: Vec<(i32, String)> = SelectorRaw::<SelectGetableTuple<(i32, String)>>::into_tuple(
    ///     r#"SELECT "cake"."id", "cake"."name" FROM "cake""#,
    ///     Values(vec![]),
    /// )
    /// .all(&db)
    /// .await?;
    /// # Ok(())
    /// # }
    /// ```
    // [spec:pgorm:sem:exec.crud.selector-entry+4]
    pub fn into_tuple<Q>(sql: &Q, values: Values) -> SelectorRaw<SelectGetableTuple<T>, Q::Kind>
    where
        Q: ?Sized + SqlText,
    {
        SelectorRaw {
            stmt: sql.sql_text().to_owned(),
            values,
            selector: SelectGetableTuple { model: PhantomData },
            kind: PhantomData,
            masked_columns: Vec::new(),
        }
    }
}

// [spec:pgorm:sem:exec.crud.selector-entry+4]
impl<T, C> SelectorRaw<SelectGetableValue<T, C>>
where
    T: TryGetableMany,
    C: strum::IntoEnumIterator + pgorm_query::SqlName,
{
    /// Decode a raw statement's rows into a tuple, by the column names of the
    /// column enum `C`.
    // [spec:pgorm:sem:exec.crud.selector-entry+4]
    pub fn with_columns<Q>(
        sql: &Q,
        values: Values,
    ) -> SelectorRaw<SelectGetableValue<T, C>, Q::Kind>
    where
        Q: ?Sized + SqlText,
    {
        SelectorRaw {
            stmt: sql.sql_text().to_owned(),
            values,
            selector: SelectGetableValue {
                columns: PhantomData,
                model: PhantomData,
            },
            kind: PhantomData,
            masked_columns: Vec::new(),
        }
    }
}

impl<S, K> SelectorRaw<S, K>
where
    S: DecodeRow,
{
    pub(crate) fn with_masked_columns(mut self, masked_columns: Vec<(String, Mask)>) -> Self {
        self.masked_columns = masked_columns;
        self
    }

    /// Decode the raw statement's rows into a custom `FromQueryResult` type.
    ///
    /// ```no_run
    /// # #[cfg(feature = "macros")]
    /// # {
    /// # use pgorm::{entity::*, error::*, query::*, tests_cfg::cake, DatabasePool, FromQueryResult};
    /// # use pgorm::pgorm_query::Values;
    /// #
    /// # async fn example(pool: &DatabasePool) -> Result<(), Error> {
    /// #[derive(Debug, PartialEq, FromQueryResult)]
    /// struct SelectResult {
    ///     name: String,
    ///     num_of_cakes: i64,
    /// }
    ///
    /// let db = pool.get().await?;
    ///
    /// let res: Vec<SelectResult> = cake::Entity::find()
    ///     .from_raw_sql(
    ///         r#"SELECT "cake"."name", count("cake"."id") AS "num_of_cakes" FROM "cake" GROUP BY "cake"."name""#,
    ///         Values(vec![]),
    ///     )
    ///     .into_model::<SelectResult>()
    ///     .all(&db)
    ///     .await?;
    /// # Ok(())
    /// # }
    /// # }
    /// ```
    pub fn into_model<M>(self) -> SelectorRaw<SelectModel<M>, K>
    where
        M: FromQueryResult,
    {
        SelectorRaw {
            stmt: self.stmt,
            values: self.values,
            selector: SelectModel { model: PhantomData },
            kind: PhantomData,
            masked_columns: self.masked_columns,
        }
    }

    /// Get an item from the Select query.
    ///
    /// The raw statement is executed exactly as written — no `LIMIT` is
    /// injected. Zero rows fails with [`Error::RecordNotFound`]; use
    /// [`one_opt`](SelectorRaw::one_opt) for an `Option` instead.
    ///
    /// ```no_run
    /// # use pgorm::{entity::*, error::*, query::*, tests_cfg::cake, DatabasePool};
    /// # use pgorm::pgorm_query::{Value, Values};
    /// #
    /// # async fn example(pool: &DatabasePool) -> Result<(), Error> {
    /// let db = pool.get().await?;
    ///
    /// let cake: cake::Model = cake::Entity::find()
    ///     .from_raw_sql(
    ///         r#"SELECT "cake"."id", "cake"."name" FROM "cake" WHERE "id" = $1"#,
    ///         Values(vec![Value::Int(Some(1))]),
    ///     )
    ///     .one(&db)
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    // [spec:pgorm:sem:exec.crud.select+4]
    pub async fn one<C>(self, db: &C) -> Result<S::Item, Error>
    where
        C: Connection,
        K: RunsOn<C>,
    {
        let values = self
            .values
            .0
            .into_iter()
            .map(ValueHolder)
            .collect::<Vec<_>>();
        #[cfg(feature = "turso")]
        let text = &crate::database::ValueSql::new(&self.stmt, &values);
        #[cfg(not(feature = "turso"))]
        let text = self.stmt.as_str();
        let scrubbed = ScrubbedSql::new(text, &values, &self.masked_columns);
        let stmt = &Kinded::<_, K>::new(&scrubbed);
        let values = values.iter().map(|x| x as _).collect::<Vec<_>>();
        let row = db.query_opt(stmt, &values).await?;
        match row {
            Some(row) => Ok(S::from_raw_query_result(QueryResult { row })?),
            None => Err(Error::RecordNotFound),
        }
    }

    /// Get an item from the Select query, or `None` when it returns no rows.
    ///
    /// ```no_run
    /// # use pgorm::{entity::*, error::*, query::*, tests_cfg::cake, DatabasePool};
    /// # use pgorm::pgorm_query::{Value, Values};
    /// #
    /// # async fn example(pool: &DatabasePool) -> Result<(), Error> {
    /// let db = pool.get().await?;
    ///
    /// let cake: Option<cake::Model> = cake::Entity::find()
    ///     .from_raw_sql(
    ///         r#"SELECT "cake"."id", "cake"."name" FROM "cake" WHERE "id" = $1"#,
    ///         Values(vec![Value::Int(Some(1))]),
    ///     )
    ///     .one_opt(&db)
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn one_opt<C>(self, db: &C) -> Result<Option<S::Item>, Error>
    where
        C: Connection,
        K: RunsOn<C>,
    {
        let values = self
            .values
            .0
            .into_iter()
            .map(ValueHolder)
            .collect::<Vec<_>>();
        #[cfg(feature = "turso")]
        let text = &crate::database::ValueSql::new(&self.stmt, &values);
        #[cfg(not(feature = "turso"))]
        let text = self.stmt.as_str();
        let scrubbed = ScrubbedSql::new(text, &values, &self.masked_columns);
        let stmt = &Kinded::<_, K>::new(&scrubbed);
        let values = values.iter().map(|x| x as _).collect::<Vec<_>>();
        let row = db.query_opt(stmt, &values).await?;
        match row {
            Some(row) => Ok(Some(S::from_raw_query_result(QueryResult { row })?)),
            None => Ok(None),
        }
    }

    /// Get all items from the Select query.
    ///
    /// ```no_run
    /// # use pgorm::{entity::*, error::*, query::*, tests_cfg::cake, DatabasePool};
    /// # use pgorm::pgorm_query::Values;
    /// #
    /// # async fn example(pool: &DatabasePool) -> Result<(), Error> {
    /// let db = pool.get().await?;
    ///
    /// let cakes: Vec<cake::Model> = cake::Entity::find()
    ///     .from_raw_sql(
    ///         r#"SELECT "cake"."id", "cake"."name" FROM "cake""#,
    ///         Values(vec![]),
    ///     )
    ///     .all(&db)
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn all<C>(self, db: &C) -> Result<Vec<S::Item>, Error>
    where
        C: Connection,
        K: RunsOn<C>,
    {
        let values = self
            .values
            .0
            .into_iter()
            .map(ValueHolder)
            .collect::<Vec<_>>();
        #[cfg(feature = "turso")]
        let text = &crate::database::ValueSql::new(&self.stmt, &values);
        #[cfg(not(feature = "turso"))]
        let text = self.stmt.as_str();
        let scrubbed = ScrubbedSql::new(text, &values, &self.masked_columns);
        let stmt = &Kinded::<_, K>::new(&scrubbed);
        let values = values.iter().map(|x| x as _).collect::<Vec<_>>();
        let rows = db.query_all(stmt, &values).await?;
        let mut models = Vec::new();
        for row in rows.into_iter() {
            models.push(S::from_raw_query_result(QueryResult { row })?);
        }
        Ok(models)
    }

    /// Stream the results of the Select operation, decoding each row as it
    /// arrives rather than buffering the whole result set
    // [spec:pgorm:sem:exec.stream.decode+2]
    pub async fn stream<'b, C>(
        self,
        db: &C,
    ) -> Result<PinBoxSendStream<'b, Result<S::Item, Error>>, Error>
    where
        C: Connection,
        K: RunsOn<C>,
        S: 'b,
    {
        let values = self
            .values
            .0
            .into_iter()
            .map(ValueHolder)
            .collect::<Vec<_>>();
        #[cfg(feature = "turso")]
        let text = &crate::database::ValueSql::new(&self.stmt, &values);
        #[cfg(not(feature = "turso"))]
        let text = self.stmt.as_str();
        let scrubbed = ScrubbedSql::new(text, &values, &self.masked_columns);
        let stmt = &Kinded::<_, K>::new(&scrubbed);
        let rows = db
            .query_raw(stmt, values.iter().map(|x| x as &(dyn ToSql + Sync)))
            .await?;
        let masked_columns = self.masked_columns;
        Ok(Box::pin(rows.map(move |row| match row {
            Ok(row) => S::from_raw_query_result(QueryResult { row }),
            Err(err) => Err(crate::redacted::scrub_error(
                Error::Postgres(err),
                &values,
                &masked_columns,
            )),
        })))
    }
}
