use crate::{FunctionCall, expr::*, query::*, types::*};
use inherent::inherent;

pub trait OverStatement {
    #[doc(hidden)]
    // Implementation for the trait.
    fn add_partition_by(&mut self, partition: SimpleExpr) -> &mut Self;

    /// Partition by column.
    fn partition_by<T>(&mut self, col: T) -> &mut Self
    where
        T: IntoColumnRef,
    {
        self.add_partition_by(SimpleExpr::Column(col.into_column_ref()))
    }

    /// Partition by vector of columns.
    fn partition_by_columns<I, T>(&mut self, cols: I) -> &mut Self
    where
        T: IntoColumnRef,
        I: IntoIterator<Item = T>,
    {
        cols.into_iter().for_each(|c| {
            self.add_partition_by(SimpleExpr::Column(c.into_column_ref()));
        });
        self
    }
}

/// Window expression
///
/// # Reference
///
/// <https://www.postgresql.org/docs/current/tutorial-window.html>
// [spec:pgorm:def:sql.ast.window-statement+8]
#[derive(Default, Debug, Clone, PartialEq)]
pub struct WindowStatement {
    pub(crate) partition_by: Vec<SimpleExpr>,
    pub(crate) order_by: Vec<OrderExpr>,
    pub(crate) frame: Option<FrameClause>,
}

/// How one of PostgreSQL's five value-extracting window functions (`lag`,
/// `lead`, `first_value`, `last_value`, `nth_value`) handles `NULL` values
/// within its partition or frame.
///
/// PostgreSQL 19 accepts `IGNORE NULLS` and `RESPECT NULLS` only on these
/// five functions, placed between the call and `OVER`; aggregates and all
/// other window functions refuse it (`42809` / `0A000`).
// [spec:pgorm:def:sql.ast.window-statement+8]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NullTreatment {
    /// `IGNORE NULLS`: skip rows whose evaluated argument is `NULL`.
    IgnoreNulls,
    /// `RESPECT NULLS`: include `NULL` rows (PostgreSQL's default).
    RespectNulls,
}

/// A call to one of PostgreSQL's five value-extracting window functions
/// (`lag`, `lead`, `first_value`, `last_value`, `nth_value`), which alone
/// accept [`NullTreatment`] before `OVER`.
///
/// Built by [`Func::lag`], [`Func::lag_with_offset`],
/// [`Func::lag_with_default`], [`Func::lead`], [`Func::lead_with_offset`],
/// [`Func::lead_with_default`], [`Func::first_value`], [`Func::last_value`],
/// and [`Func::nth_value`]. It implements [`WindowFunction`] and deliberately
/// does not convert into [`SimpleExpr`], so it cannot be projected without
/// `OVER`, nor can `IGNORE NULLS` be attached to aggregates or ranking
/// functions:
///
/// ```compile_fail,E0277
/// use pgorm_query::{tests_cfg::*, *};
///
/// Query::select().expr(Func::lag(Expr::col(Char::Id)));
/// ```
///
/// ```compile_fail,E0599
/// use pgorm_query::{tests_cfg::*, *};
///
/// Func::sum(Expr::col(Char::SizeW)).ignore_nulls();
/// ```
///
/// ```
/// use pgorm_query::{tests_cfg::*, *};
///
/// let w = WindowStatement::new().order_by(Char::Id, Order::Asc).take();
/// assert_eq!(
///     Query::select()
///         .expr_window(Func::lag(Expr::col(Char::SizeW)).ignore_nulls(), w)
///         .from(Char::Table)
///         .to_string(),
///     r#"SELECT lag("size_w") IGNORE NULLS OVER (  ORDER BY "id" ASC ) FROM "character""#
/// );
/// ```
// [spec:pgorm:def:sql.ast.window-statement+8]
#[derive(Debug, Clone, PartialEq)]
pub struct ValueWindowFunc {
    pub(crate) call: FunctionCall,
    pub(crate) null_treatment: Option<NullTreatment>,
}

impl ValueWindowFunc {
    pub(crate) fn new(call: FunctionCall) -> Self {
        Self {
            call,
            null_treatment: None,
        }
    }

    /// Skip rows whose evaluated value is `NULL` (`IGNORE NULLS`).
    pub fn ignore_nulls(mut self) -> Self {
        self.null_treatment = Some(NullTreatment::IgnoreNulls);
        self
    }

    /// Include `NULL` rows explicitly (`RESPECT NULLS`, PostgreSQL's default).
    pub fn respect_nulls(mut self) -> Self {
        self.null_treatment = Some(NullTreatment::RespectNulls);
        self
    }

    /// Set the null treatment clause explicitly.
    pub fn null_treatment(mut self, treatment: NullTreatment) -> Self {
        self.null_treatment = Some(treatment);
        self
    }

    /// The configured null treatment, if any.
    pub fn get_null_treatment(&self) -> Option<NullTreatment> {
        self.null_treatment
    }

    /// The underlying function call.
    pub fn get_call(&self) -> &FunctionCall {
        &self.call
    }

    /// Attach an inline [`WindowStatement`] or [`ExtendedWindow`], yielding a
    /// [`SelectExpr`].
    pub fn over<W>(self, window: W) -> SelectExpr
    where
        W: Into<WindowDefinition>,
    {
        SelectExpr {
            expr: self.call.into(),
            alias: None,
            window: Some(WindowSelectType::from(window.into())),
            null_treatment: self.null_treatment,
        }
    }

    /// Attach an inline window and column alias, yielding a [`SelectExpr`].
    pub fn over_as<W, A>(self, window: W, alias: A) -> SelectExpr
    where
        W: Into<WindowDefinition>,
        A: IntoName,
    {
        SelectExpr {
            expr: self.call.into(),
            alias: Some(alias.into_name()),
            window: Some(WindowSelectType::from(window.into())),
            null_treatment: self.null_treatment,
        }
    }

    /// Attach a named window from the statement's `WINDOW` clause, yielding a
    /// [`SelectExpr`].
    pub fn over_name<W>(self, window: W) -> SelectExpr
    where
        W: IntoName,
    {
        SelectExpr {
            expr: self.call.into(),
            alias: None,
            window: Some(WindowSelectType::Name(window.into_name())),
            null_treatment: self.null_treatment,
        }
    }

    /// Attach a named window and column alias, yielding a [`SelectExpr`].
    pub fn over_name_as<W, A>(self, window: W, alias: A) -> SelectExpr
    where
        W: IntoName,
        A: IntoName,
    {
        SelectExpr {
            expr: self.call.into(),
            alias: Some(alias.into_name()),
            window: Some(WindowSelectType::Name(window.into_name())),
            null_treatment: self.null_treatment,
        }
    }
}

/// What `OVER` may follow: a function call, one of SQL/JSON's two aggregates,
/// or a [`ValueWindowFunc`] carrying an optional [`NullTreatment`]. Sealed,
/// because the grammar fixes the set.
// [spec:pgorm:def:sql.ast.window-statement+8]
pub trait WindowFunction: sealed::Sealed {}

mod sealed {
    use crate::{NullTreatment, SimpleExpr};

    pub trait Sealed {
        fn into_window_expr(self) -> (SimpleExpr, Option<NullTreatment>);
    }

    impl Sealed for crate::FunctionCall {
        fn into_window_expr(self) -> (SimpleExpr, Option<NullTreatment>) {
            (self.into(), None)
        }
    }

    impl Sealed for crate::JsonArrayAgg {
        fn into_window_expr(self) -> (SimpleExpr, Option<NullTreatment>) {
            (self.into(), None)
        }
    }

    impl Sealed for crate::JsonObjectAgg {
        fn into_window_expr(self) -> (SimpleExpr, Option<NullTreatment>) {
            (self.into(), None)
        }
    }

    impl Sealed for super::ValueWindowFunc {
        fn into_window_expr(self) -> (SimpleExpr, Option<NullTreatment>) {
            (self.call.into(), self.null_treatment)
        }
    }
}

impl WindowFunction for crate::FunctionCall {}
impl WindowFunction for crate::JsonArrayAgg {}
impl WindowFunction for crate::JsonObjectAgg {}
impl WindowFunction for ValueWindowFunc {}

impl WindowStatement {
    /// Construct a new [`WindowStatement`]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn take(&mut self) -> Self {
        Self {
            partition_by: std::mem::take(&mut self.partition_by),
            order_by: std::mem::take(&mut self.order_by),
            frame: self.frame.take(),
        }
    }

    /// Construct a new [`WindowStatement`] with PARTITION BY column
    pub fn partition_by<T>(col: T) -> Self
    where
        T: IntoColumnRef,
    {
        let mut window = Self::new();
        window.add_partition_by(SimpleExpr::Column(col.into_column_ref()));
        window
    }

    /// Sets the window's frame, replacing any frame already set.
    ///
    /// A frame is begun from its [`FrameType`] and takes its end from the
    /// [`FrameStart`] that returns, so only the frames PostgreSQL's grammar
    /// admits are built; a preceding or current-row start stands alone. See
    /// [`FrameClause`] for the `EXCLUDE` clause.
    ///
    /// # Examples
    ///
    /// ```
    /// use pgorm_query::{tests_cfg::*, *};
    ///
    /// let query = Query::select()
    ///     .from(Char::Table)
    ///     .expr_window_as(
    ///         Func::count(Expr::col(Char::Id)),
    ///         WindowStatement::partition_by(Char::FontSize)
    ///             .frame(FrameType::Rows.unbounded_preceding())
    ///             .take(),
    ///         Name::runtime("C"))
    ///     .to_owned();
    ///
    /// assert_eq!(
    ///     query.to_string(),
    ///     r#"SELECT COUNT("id") OVER ( PARTITION BY "font_size" ROWS UNBOUNDED PRECEDING ) AS "C" FROM "character""#
    /// );
    ///
    /// let query = Query::select()
    ///     .from(Char::Table)
    ///     .expr_window_as(
    ///         Func::count(Expr::col(Char::Id)),
    ///         WindowStatement::partition_by(Char::FontSize)
    ///             .frame(FrameType::Rows.unbounded_preceding().and_unbounded_following())
    ///             .take(),
    ///         Name::runtime("C"))
    ///     .to_owned();
    ///
    /// assert_eq!(
    ///     query.to_string(),
    ///     r#"SELECT COUNT("id") OVER ( PARTITION BY "font_size" ROWS BETWEEN UNBOUNDED PRECEDING AND UNBOUNDED FOLLOWING ) AS "C" FROM "character""#
    /// );
    /// ```
    // [spec:pgorm:def:sql.ast.window-statement+8]
    pub fn frame<F>(&mut self, frame: F) -> &mut Self
    where
        F: Into<FrameClause>,
    {
        self.frame = Some(frame.into());
        self
    }
}

impl OverStatement for WindowStatement {
    fn add_partition_by(&mut self, partition: SimpleExpr) -> &mut Self {
        self.partition_by.push(partition);
        self
    }
}

#[inherent]
impl OrderedStatement for WindowStatement {
    pub fn add_order_by(&mut self, order: OrderExpr) -> &mut Self {
        self.order_by.push(order);
        self
    }

    pub fn clear_order_by(&mut self) -> &mut Self {
        self.order_by = Vec::new();
        self
    }

    pub fn order_by<T>(&mut self, col: T, order: Order) -> &mut Self
    where
        T: IntoColumnRef;

    pub fn order_by_expr(&mut self, expr: SimpleExpr, order: Order) -> &mut Self;
    pub fn order_by_columns<I, T>(&mut self, cols: I) -> &mut Self
    where
        T: IntoColumnRef,
        I: IntoIterator<Item = (T, Order)>;
    pub fn order_by_with_nulls<T>(
        &mut self,
        col: T,
        order: Order,
        nulls: NullOrdering,
    ) -> &mut Self
    where
        T: IntoColumnRef;
    pub fn order_by_expr_with_nulls(
        &mut self,
        expr: SimpleExpr,
        order: Order,
        nulls: NullOrdering,
    ) -> &mut Self;
    pub fn order_by_columns_with_nulls<I, T>(&mut self, cols: I) -> &mut Self
    where
        T: IntoColumnRef,
        I: IntoIterator<Item = (T, Order, NullOrdering)>;
}
