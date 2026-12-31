use crate::entity::entity_table;
use crate::personal::NoActivity;
use crate::personal::gate::{PurposeCheck, gate_condition};
use crate::{
    Column, DynScopeContext, Entity, Iterable, QueryFilter, QueryOrder, QuerySelect, ScopeError,
    Statement,
};
use core::fmt::Debug;
use core::marker::PhantomData;
use pgorm_query::{
    AliasName, CaseStatement, Expr, FunctionCall, Grouping, IntoColumnRef, JsonArray, JsonArrayAgg,
    JsonArrayQuery, JsonExists, JsonObject, JsonObjectAgg, JsonParse, JsonQuery, JsonSerialize,
    JsonValue, Name, SelectExpr, SelectStatement, SimpleCaseStatement, SimpleExpr, SqlJson,
};

/// The row-locking state of a select builder whose statement carries no
/// row-locking clause, so it only reads and runs on any
/// [`Connection`](crate::Connection).
#[derive(Clone, Copy, Debug)]
pub enum Unlocked {}

/// The row-locking state of a select builder whose statement carries a
/// row-locking clause (`FOR UPDATE`, `FOR NO KEY UPDATE`, `FOR SHARE`, or
/// `FOR KEY SHARE`), so it runs only on a [`ConnectionMut`](crate::ConnectionMut).
#[derive(Clone, Copy, Debug)]
pub enum Locked {}

mod lock_sealed {
    pub trait Sealed {}
    impl Sealed for super::Unlocked {}
    impl Sealed for super::Locked {}
}

/// The connection capability a select's row-locking state requires:
/// [`Unlocked`] runs on any [`Connection`](crate::Connection), while
/// [`Locked`] requires a [`ConnectionMut`](crate::ConnectionMut).
pub trait LockRunsOn<C: ?Sized>: lock_sealed::Sealed {
    #[doc(hidden)]
    type SqlKind: crate::RunsOn<C>;
}

impl<C: ?Sized + crate::Connection> LockRunsOn<C> for Unlocked {
    type SqlKind = crate::Reads;
}

impl<C: ?Sized + crate::ConnectionMut> LockRunsOn<C> for Locked {
    type SqlKind = crate::Writes;
}

/// Per-parent slicing bounds attached to a [`Select`] when executed through
/// a batched to-many loader (`load_many`, `load_many_via`, `load_linked`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PerParentSlice {
    pub(crate) limit: Option<u64>,
    pub(crate) offset: Option<u64>,
}

impl PerParentSlice {
    pub(crate) fn is_active(self) -> bool {
        self.limit.is_some() || self.offset.is_some()
    }
}

/// Defines a structure to perform select operations
// [spec:pgorm:req:query.build+3]
pub struct Select<E, Act: ?Sized = NoActivity, L = Unlocked>
where
    E: Entity,
{
    pub(crate) query: SelectStatement,
    pub(crate) entity: PhantomData<fn(&Act, L) -> E>,
    /// What a scoped or gated table its context does not cover was refused
    /// with, the root's or a join's, held until the statement would run.
    pub(crate) refused: Option<ScopeError>,
    /// Tables with disallowed personal columns under the statement's activity,
    /// checked against the built SQL before anything is sent.
    pub(crate) purpose: PurposeCheck,
    pub(crate) per_parent: PerParentSlice,
}

impl<E: Entity, Act: ?Sized, L> Clone for Select<E, Act, L> {
    fn clone(&self) -> Self {
        Self {
            query: self.query.clone(),
            entity: PhantomData,
            refused: self.refused.clone(),
            purpose: self.purpose.clone(),
            per_parent: self.per_parent,
        }
    }
}

impl<E: Entity, Act: ?Sized, L> Debug for Select<E, Act, L> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Select")
            .field("query", &self.query)
            .field("refused", &self.refused)
            .field("purpose", &self.purpose)
            .field("per_parent", &self.per_parent)
            .finish()
    }
}

/// A [`Select<E>`] whose projection list has been cleared by
/// [`Select::select_only`] and not yet refilled.
///
/// The statement still renders — `as_query`, `build` and the rest of
/// [`Statement`] are available — but nothing can execute it, because a
/// `SELECT` with no projection has no rows to decode. Adding any column or
/// expression moves to [`SelectProjected<E>`], where the terminal operations
/// live.
// [spec:pgorm:sem:query.build.modifiers+12]
pub struct SelectCustom<E, Act: ?Sized = NoActivity, L = Unlocked>
where
    E: Entity,
{
    pub(crate) query: SelectStatement,
    pub(crate) entity: PhantomData<fn(&Act, L) -> E>,
    /// What a scoped or gated table its context does not cover was refused
    /// with, the root's or a join's, held until the statement would run.
    pub(crate) refused: Option<ScopeError>,
    /// Tables with disallowed personal columns under the statement's activity.
    pub(crate) purpose: PurposeCheck,
}

impl<E: Entity, Act: ?Sized, L> Clone for SelectCustom<E, Act, L> {
    fn clone(&self) -> Self {
        Self {
            query: self.query.clone(),
            entity: PhantomData,
            refused: self.refused.clone(),
            purpose: self.purpose.clone(),
        }
    }
}

impl<E: Entity, Act: ?Sized, L> Debug for SelectCustom<E, Act, L> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SelectCustom")
            .field("query", &self.query)
            .field("refused", &self.refused)
            .field("purpose", &self.purpose)
            .finish()
    }
}

/// A select carrying a caller-authored projection instead of `E`'s columns.
///
/// The rows no longer have `E::Model`'s shape, so the model-typed terminals
/// (`all`, `one`, `stream`) are absent and the decode target must be named:
/// [`into_model`](SelectProjected::into_model),
/// [`into_partial_model`](SelectProjected::into_partial_model),
/// [`into_tuple`](SelectProjected::into_tuple) or
/// [`into_values`](SelectProjected::into_values).
// [spec:pgorm:sem:query.build.modifiers+12]
pub struct SelectProjected<E, Act: ?Sized = NoActivity, L = Unlocked>
where
    E: Entity,
{
    pub(crate) query: SelectStatement,
    pub(crate) entity: PhantomData<fn(&Act, L) -> E>,
    /// What a scoped or gated table its context does not cover was refused
    /// with, the root's or a join's, held until the statement would run.
    pub(crate) refused: Option<ScopeError>,
    /// Tables with disallowed personal columns under the statement's activity.
    pub(crate) purpose: PurposeCheck,
}

impl<E: Entity, Act: ?Sized, L> Clone for SelectProjected<E, Act, L> {
    fn clone(&self) -> Self {
        Self {
            query: self.query.clone(),
            entity: PhantomData,
            refused: self.refused.clone(),
            purpose: self.purpose.clone(),
        }
    }
}

impl<E: Entity, Act: ?Sized, L> Debug for SelectProjected<E, Act, L> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SelectProjected")
            .field("query", &self.query)
            .field("refused", &self.refused)
            .field("purpose", &self.purpose)
            .finish()
    }
}

/// Performs a conversion to [SimpleExpr]
// [spec:pgorm:def:query.build.query-trait+3]
pub trait IntoSimpleExpr {
    /// Method to perform the conversion
    fn into_simple_expr(self) -> SimpleExpr;
}

macro_rules! impl_trait {
    ( $trait: ident ) => {
        impl<E, Act: ?Sized, L> $trait for Select<E, Act, L>
        where
            E: Entity,
        {
            type QueryStatement = SelectStatement;

            fn query(&mut self) -> &mut SelectStatement {
                &mut self.query
            }
        }

        impl<E, Act: ?Sized, L> $trait for SelectCustom<E, Act, L>
        where
            E: Entity,
        {
            type QueryStatement = SelectStatement;

            fn query(&mut self) -> &mut SelectStatement {
                &mut self.query
            }
        }

        impl<E, Act: ?Sized, L> $trait for SelectProjected<E, Act, L>
        where
            E: Entity,
        {
            type QueryStatement = SelectStatement;

            fn query(&mut self) -> &mut SelectStatement {
                &mut self.query
            }
        }
    };
}

impl_trait!(QueryFilter);
impl_trait!(QueryOrder);

macro_rules! impl_query_select {
    (
        $selector: ident < $param: ident, $act: ident, $lock: ident >,
        $projected: ty,
        | $this: ident | $body: expr,
        | $lock_this: ident | $lock_body: expr
    ) => {
        impl<$param, $act: ?Sized, $lock> QuerySelect for $selector<$param, $act, $lock>
        where
            $param: Entity,
        {
            type QueryStatement = SelectStatement;
            type Projected = $projected;
            type Locked = $selector<$param, $act, Locked>;

            fn query(&mut self) -> &mut SelectStatement {
                &mut self.query
            }

            fn into_projected(self) -> Self::Projected {
                let $this = self;
                $body
            }

            fn into_locked(self) -> Self::Locked {
                let $lock_this = self;
                $lock_body
            }

            fn refuse(&mut self, refusal: ScopeError) {
                self.refused.get_or_insert(refusal);
            }

            fn purpose_mut(&mut self) -> Option<&mut PurposeCheck> {
                Some(&mut self.purpose)
            }

            fn take_refused(&mut self) -> Option<ScopeError> {
                self.refused.take()
            }

            fn take_purpose(&mut self) -> Option<PurposeCheck> {
                Some(core::mem::replace(&mut self.purpose, PurposeCheck::none()))
            }
        }
    };
}

impl_query_select!(
    Select<E, Act, L>,
    Self,
    |this| this,
    |this| Select {
        query: this.query,
        entity: PhantomData,
        refused: this.refused,
        purpose: this.purpose,
        per_parent: this.per_parent,
    }
);
impl_query_select!(
    SelectCustom<E, Act, L>,
    SelectProjected<E, Act, L>,
    |this| SelectProjected {
        query: this.query,
        entity: PhantomData,
        refused: this.refused,
        purpose: this.purpose,
    },
    |this| SelectCustom {
        query: this.query,
        entity: PhantomData,
        refused: this.refused,
        purpose: this.purpose,
    }
);
impl_query_select!(
    SelectProjected<E, Act, L>,
    Self,
    |this| this,
    |this| SelectProjected {
        query: this.query,
        entity: PhantomData,
        refused: this.refused,
        purpose: this.purpose,
    }
);

impl<C> IntoSimpleExpr for C
where
    C: Column,
{
    fn into_simple_expr(self) -> SimpleExpr {
        SimpleExpr::Column(self.as_column_ref().into_column_ref())
    }
}

/// The column-position conversion and the projection item, for each type
/// that is an expression in its own right: the implementors of
/// [`Expression`](pgorm_query::Expression), which a blanket impl cannot name beside the one for
/// columns.
macro_rules! expression_items {
    ($($ty:ty),* $(,)?) => {
        $(
            impl IntoSimpleExpr for $ty {
                fn into_simple_expr(self) -> SimpleExpr {
                    self.into()
                }
            }

            impl SelectItem for $ty {
                fn into_select_expr(self) -> SelectExpr {
                    SelectExpr::new(self)
                }
            }
        )*
    };
}

expression_items!(
    Expr,
    SimpleExpr,
    FunctionCall,
    CaseStatement,
    SimpleCaseStatement,
    Grouping,
    SqlJson,
    JsonExists,
    JsonValue,
    JsonQuery,
    JsonObject,
    JsonArray,
    JsonArrayQuery,
    JsonObjectAgg,
    JsonArrayAgg,
    JsonParse,
    JsonSerialize,
);

/// One item of a projection list.
///
/// A column projects through `col.select_as(col.into_expr())`, so an
/// enum-typed column is cast to text exactly as it is in the default select
/// list and in [`column`](QuerySelect::column). An [`Expr`] or [`SimpleExpr`]
/// projects as written, an [`AliasName`] as a bare reference to a name some
/// earlier clause bound, and a [`SelectExpr`] carries its own alias — which is
/// how an aliased item joins a list, though
/// [`column_as`](QuerySelect::column_as) chained after
/// [`select`](Select::select) reads better.
// [spec:pgorm:sem:query.build.modifiers+12]
pub trait SelectItem {
    /// The item as a select expression.
    fn into_select_expr(self) -> SelectExpr;
}

impl<C> SelectItem for C
where
    C: Column,
{
    fn into_select_expr(self) -> SelectExpr {
        SelectExpr::new(self.select_as(self.into_expr()))
    }
}

impl SelectItem for SelectExpr {
    fn into_select_expr(self) -> SelectExpr {
        self
    }
}

impl SelectItem for AliasName {
    fn into_select_expr(self) -> SelectExpr {
        SelectExpr::new(Expr::col(self))
    }
}

/// A projection list, as [`select`](Select::select) takes one.
///
/// The shapes are the pipeline's ([`Pipeline::select`](crate::pipeline::Pipeline::select)):
/// a single item needs no wrapper, a homogeneous list is an array or a `Vec`,
/// and a mixed list — a column of one entity beside a column of another,
/// beside an alias token — is a tuple, because an array of two different
/// column enums has no element type.
///
/// ```
/// use pgorm::{entity::*, query::*, tests_cfg::{cake, fruit}};
///
/// assert_eq!(
///     cake::Entity::find()
///         .left_join_rel(cake::Relation::Fruit)
///         .select((cake::Column::Name, fruit::Column::Name))
///         .as_query()
///         .to_string(),
///     [
///         r#"SELECT "cake"."name", "fruit"."name" FROM "cake""#,
///         r#"LEFT JOIN "fruit" ON "cake"."id" = "fruit"."cake_id""#,
///     ]
///     .join(" ")
/// );
/// ```
///
/// A list computed at run time is an iterator, which no tuple arity can cover;
/// that stays [`select_only`](Select::select_only) plus
/// [`columns`](QuerySelect::columns).
// [spec:pgorm:sem:query.build.modifiers+12]
pub trait SelectList {
    /// The items, in the order written.
    fn into_select_exprs(self) -> Vec<SelectExpr>;
}

impl<C> SelectList for C
where
    C: Column,
{
    fn into_select_exprs(self) -> Vec<SelectExpr> {
        vec![self.into_select_expr()]
    }
}

macro_rules! impl_select_list_single {
    ( $item: ty ) => {
        impl SelectList for $item {
            fn into_select_exprs(self) -> Vec<SelectExpr> {
                vec![self.into_select_expr()]
            }
        }
    };
}

impl_select_list_single!(SelectExpr);
impl_select_list_single!(SimpleExpr);
impl_select_list_single!(Expr);
impl_select_list_single!(AliasName);

impl<T, const N: usize> SelectList for [T; N]
where
    T: SelectItem,
{
    fn into_select_exprs(self) -> Vec<SelectExpr> {
        self.into_iter().map(SelectItem::into_select_expr).collect()
    }
}

impl<T> SelectList for Vec<T>
where
    T: SelectItem,
{
    fn into_select_exprs(self) -> Vec<SelectExpr> {
        self.into_iter().map(SelectItem::into_select_expr).collect()
    }
}

macro_rules! impl_select_list_tuple {
    ( $( $name: ident ),+ ) => {
        impl< $( $name ),+ > SelectList for ( $( $name, )+ )
        where
            $( $name: SelectItem, )+
        {
            #[allow(non_snake_case)]
            fn into_select_exprs(self) -> Vec<SelectExpr> {
                let ( $( $name, )+ ) = self;
                vec![ $( $name.into_select_expr() ),+ ]
            }
        }
    };
}

impl_select_list_tuple!(A, B);
impl_select_list_tuple!(A, B, C);
impl_select_list_tuple!(A, B, C, D);
impl_select_list_tuple!(A, B, C, D, E);
impl_select_list_tuple!(A, B, C, D, E, F);
impl_select_list_tuple!(A, B, C, D, E, F, G);
impl_select_list_tuple!(A, B, C, D, E, F, G, H);
impl_select_list_tuple!(A, B, C, D, E, F, G, H, I);
impl_select_list_tuple!(A, B, C, D, E, F, G, H, I, J);
impl_select_list_tuple!(A, B, C, D, E, F, G, H, I, J, K);
impl_select_list_tuple!(A, B, C, D, E, F, G, H, I, J, K, L);

impl<E, Act: ?Sized> Select<E, Act>
where
    E: Entity,
{
    // [spec:pgorm:sem:query.build.select-defaults+2]
    pub(crate) fn new() -> Self {
        Self::read(&E::default())
    }

    /// Every row of the table `entity` names, under the default select list:
    /// what [`Entity::find_in`] reads, held to no scope.
    // [spec:pgorm:sem:query.build.select-defaults+2]
    pub(crate) fn read(entity: &E) -> Self {
        let mut select = Self::projected();
        select.query.from(entity_table(entity));
        select
    }

    /// [`read`](Self::read) held to the scopes and personal-data gates `cx`
    /// holds: what every `_for` read starts from, and what a read pgorm
    /// makes for itself under a context whose type it cannot check starts
    /// from, refused when `cx` does not hold a scope or activity `E`
    /// declares.
    // [spec:pgorm:sem:scope.read]
    // [spec:pgorm:req:personal.gated]
    // [spec:pgorm:req:personal.purpose]
    pub(crate) fn scoped(entity: &E, cx: &dyn DynScopeContext) -> Self {
        let mut select = Self::read(entity);
        select.hold_to(cx);
        select
    }

    /// `E`'s scopes and gates under `cx`, ANDed into the `WHERE` for the rows
    /// read under `E`'s own name, or the refusal held.
    // [spec:pgorm:sem:scope.read]
    // [spec:pgorm:req:personal.gated]
    // [spec:pgorm:req:personal.purpose]
    pub(crate) fn hold_to(&mut self, cx: &dyn DynScopeContext) {
        self.purpose.record_entity::<E>(cx, None);
        if let Some(scopes) = E::scopes() {
            match scopes.condition(cx, Name::new(E::default())) {
                Ok(Some(condition)) => {
                    self.query.cond_where(condition);
                }
                Ok(None) => {}
                Err(refusal) => QuerySelect::refuse(self, refusal),
            }
        }
        match gate_condition::<E>(cx, Name::new(E::default())) {
            Ok(Some(condition)) => {
                self.query.cond_where(condition);
            }
            Ok(None) => {}
            Err(refusal) => QuerySelect::refuse(self, refusal),
        }
    }

    /// The default select list, every column under its read cast, with no
    /// `FROM` yet: what [`Entity::find_in`] adds its table to.
    // [spec:pgorm:sem:query.build.select-defaults+2]
    pub(crate) fn projected() -> Self {
        Self {
            query: SelectStatement::new(),
            entity: PhantomData,
            refused: None,
            purpose: PurposeCheck::none(),
            per_parent: PerParentSlice::default(),
        }
        .prepare_select()
    }

    fn prepare_select(mut self) -> Self {
        self.query.exprs(self.column_list());
        self
    }

    fn column_list(&self) -> Vec<SimpleExpr> {
        E::Column::iter()
            .map(|col| col.select_as(col.into_expr()))
            .collect()
    }
}

impl<E, Act: ?Sized, L> Select<E, Act, L>
where
    E: Entity,
{
    /// Clear the selection list, moving to the projection-less
    /// [`SelectCustom<E>`] state.
    ///
    /// ```
    /// use pgorm::{entity::*, query::*, tests_cfg::cake};
    ///
    /// assert_eq!(
    ///     cake::Entity::find()
    ///         .select_only()
    ///         .column(cake::Column::Name)
    ///         .as_query()
    ///         .to_string(),
    ///     r#"SELECT "cake"."name" FROM "cake""#
    /// );
    /// ```
    ///
    /// A cleared select list has nothing to decode, so no execution path
    /// exists until a column or expression is re-added:
    ///
    /// ```compile_fail,E0599
    /// # use pgorm::{entity::*, error::*, query::*, tests_cfg::cake, DatabaseConnection};
    /// # async fn example(db: &DatabaseConnection) -> Result<(), Error> {
    /// cake::Entity::find().select_only().all(db).await?;
    /// # Ok(())
    /// # }
    /// ```
    // [spec:pgorm:sem:query.build.modifiers+12]
    pub fn select_only(mut self) -> SelectCustom<E, Act, L> {
        self.query.clear_selects();
        SelectCustom {
            query: self.query,
            entity: PhantomData,
            refused: self.refused,
            purpose: self.purpose,
        }
    }

    /// Project exactly these columns, replacing `E`'s own select list.
    ///
    /// This is [`select_only`](Select::select_only) and
    /// [`columns`](QuerySelect::columns) in one call, and the same verb the
    /// pipeline projects with
    /// ([`Pipeline::select`](crate::pipeline::Pipeline::select)). See
    /// [`SelectList`] for the shapes a list can take.
    ///
    /// ```
    /// use pgorm::{entity::*, query::*, tests_cfg::cake};
    ///
    /// assert_eq!(
    ///     cake::Entity::find()
    ///         .select([cake::Column::Id, cake::Column::Name])
    ///         .as_query()
    ///         .to_string(),
    ///     r#"SELECT "cake"."id", "cake"."name" FROM "cake""#
    /// );
    /// ```
    ///
    /// An aliased item chains after it, since the projection is now the
    /// caller's:
    ///
    /// ```
    /// use pgorm::{alias, entity::*, query::*, tests_cfg::cake};
    ///
    /// assert_eq!(
    ///     cake::Entity::find()
    ///         .select(cake::Column::Name)
    ///         .column_as(cake::Column::Id.count(), alias("count"))
    ///         .as_query()
    ///         .to_string(),
    ///     r#"SELECT "cake"."name", COUNT("cake"."id") AS "count" FROM "cake""#
    /// );
    /// ```
    ///
    /// The rows are no longer `E::Model`'s shape, so — exactly as after
    /// `select_only` — the decode target has to be named:
    ///
    /// ```compile_fail,E0599
    /// # use pgorm::{entity::*, error::*, query::*, tests_cfg::cake, DatabaseConnection};
    /// # async fn example(db: &DatabaseConnection) -> Result<(), Error> {
    /// cake::Entity::find().select(cake::Column::Name).all(db).await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// An empty list projects nothing at all, which the execution-boundary
    /// guard catches for the same reason `columns([])` does.
    // [spec:pgorm:sem:query.build.modifiers+12]
    pub fn select<S>(mut self, items: S) -> SelectProjected<E, Act, L>
    where
        S: SelectList,
    {
        self.query.clear_selects();
        self.query.exprs(items.into_select_exprs());
        SelectProjected {
            query: self.query,
            entity: PhantomData,
            refused: self.refused,
            purpose: self.purpose,
        }
    }
}

impl<E, Act: ?Sized, L> SelectCustom<E, Act, L>
where
    E: Entity,
{
    /// Project exactly these items. See [`Select::select`].
    // [spec:pgorm:sem:query.build.modifiers+12]
    pub fn select<S>(mut self, items: S) -> SelectProjected<E, Act, L>
    where
        S: SelectList,
    {
        self.query.clear_selects();
        self.query.exprs(items.into_select_exprs());
        SelectProjected {
            query: self.query,
            entity: PhantomData,
            refused: self.refused,
            purpose: self.purpose,
        }
    }
}

impl<E, Act: ?Sized, L> SelectProjected<E, Act, L>
where
    E: Entity,
{
    /// Project exactly these items, discarding the projection built so far.
    /// See [`Select::select`].
    // [spec:pgorm:sem:query.build.modifiers+12]
    pub fn select<S>(mut self, items: S) -> SelectProjected<E, Act, L>
    where
        S: SelectList,
    {
        self.query.clear_selects();
        self.query.exprs(items.into_select_exprs());
        self
    }

    /// Discard the projection built so far and start over from
    /// [`SelectCustom<E>`].
    // [spec:pgorm:sem:query.build.modifiers+12]
    pub fn select_only(mut self) -> SelectCustom<E, Act, L> {
        self.query.clear_selects();
        SelectCustom {
            query: self.query,
            entity: PhantomData,
            refused: self.refused,
            purpose: self.purpose,
        }
    }
}

macro_rules! impl_query_trait {
    ( $selector: ident < $param: ident, $act: ident, $lock: ident > ) => {
        impl<$param, $act: ?Sized, $lock> Statement for $selector<$param, $act, $lock>
        where
            $param: Entity,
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
    };
}

impl_query_trait!(Select<E, Act, L>);
impl_query_trait!(SelectCustom<E, Act, L>);
impl_query_trait!(SelectProjected<E, Act, L>);
