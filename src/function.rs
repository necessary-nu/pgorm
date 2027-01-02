//! Typed PostgreSQL stored function and `SECURITY DEFINER` door runtime.
//!
//! Functions declared via [`#[pgorm::function]`](crate::function) or
//! [`pgorm::db_fn!`](crate::db_fn) build [`DbFunctionCall`] values carrying
//! their return-shape marker ([`Void`], [`Scalar`], [`OptScalar`], [`Row`],
//! [`OptRow`], [`Rows`]) and access mode ([`Reads`] vs [`Writes`]). Every
//! execution routes through the connection's prepared-statement cache, wraps
//! parameters with [`ScrubbedSql`] for [`Redacted`](crate::Redacted)
//! scrubbing, counts against attached [`QueryBudget`](crate::metric::QueryBudget)
//! / metrics collectors, and refuses native Turso connections explicitly before
//! sending SQL.

use std::any::TypeId;
use std::fmt;
use std::marker::PhantomData;

use pgorm_driver::types::ToSql;
use pgorm_query::{Mask, Value};

use crate::database::{Kinded, ScrubbedSql};
use crate::entity::scope_name;
use crate::{
    Connection, ConnectionMut, Error, FromQueryResult, Held, Provides, QueryResult, Reads, Scope,
    ScopeError, TryGetable, ValueHolder, Writes,
};

/// Return marker for `RETURNS VOID` functions (`Output = ()`).
// [spec:pgorm:def:db-fn.declare]
#[derive(Debug, Clone, Copy)]
pub struct Void;

/// Return marker for functions returning exactly one scalar value (`Output = T`).
// [spec:pgorm:def:db-fn.declare]
pub struct Scalar<T>(PhantomData<fn() -> T>);

impl<T> fmt::Debug for Scalar<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Scalar")
    }
}

/// Return marker for functions returning zero or one scalar value (`Output = Option<T>`).
// [spec:pgorm:def:db-fn.declare]
pub struct OptScalar<T>(PhantomData<fn() -> T>);

impl<T> fmt::Debug for OptScalar<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("OptScalar")
    }
}

/// Return marker for `RETURNS TABLE(...)` / composite functions returning
/// exactly one row decoded via [`FromQueryResult`] (`Output = M`).
// [spec:pgorm:def:db-fn.declare]
pub struct Row<M>(PhantomData<fn() -> M>);

impl<M> fmt::Debug for Row<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Row")
    }
}

/// Return marker for `RETURNS TABLE(...)` / composite functions returning
/// zero or one row decoded via [`FromQueryResult`] (`Output = Option<M>`).
// [spec:pgorm:def:db-fn.declare]
pub struct OptRow<M>(PhantomData<fn() -> M>);

impl<M> fmt::Debug for OptRow<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("OptRow")
    }
}

/// Return marker for `RETURNS TABLE(...)` / `SETOF` functions returning
/// zero or more rows decoded via [`FromQueryResult`] (`Output = Vec<M>`).
// [spec:pgorm:def:db-fn.declare]
pub struct Rows<M>(PhantomData<fn() -> M>);

impl<M> fmt::Debug for Rows<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Rows")
    }
}

mod sealed {
    pub trait Sealed {}
    impl Sealed for super::Void {}
    impl<T> Sealed for super::Scalar<T> {}
    impl<T> Sealed for super::OptScalar<T> {}
    impl<M> Sealed for super::Row<M> {}
    impl<M> Sealed for super::OptRow<M> {}
    impl<M> Sealed for super::Rows<M> {}
    impl Sealed for crate::Reads {}
    impl Sealed for crate::Writes {}
}

/// Connection capability required by a DB function's access mode:
/// [`Reads`] runs on any [`Connection`], while [`Writes`] requires
/// [`ConnectionMut`].
// [spec:pgorm:sem:db-fn.execution]
#[async_trait::async_trait]
pub trait FunctionAccessRunsOn<C: ?Sized>: sealed::Sealed {
    #[doc(hidden)]
    async fn run_opt(
        db: &C,
        sql: &str,
        holders: &[ValueHolder],
        masked: &[(String, Mask)],
    ) -> Result<Option<pgorm_driver::Row>, Error>;

    #[doc(hidden)]
    async fn run_all(
        db: &C,
        sql: &str,
        holders: &[ValueHolder],
        masked: &[(String, Mask)],
    ) -> Result<Vec<pgorm_driver::Row>, Error>;
}

// [spec:pgorm:sem:db-fn.execution]
#[async_trait::async_trait]
impl<C: Connection + ?Sized> FunctionAccessRunsOn<C> for Reads {
    async fn run_opt(
        db: &C,
        sql: &str,
        holders: &[ValueHolder],
        masked: &[(String, Mask)],
    ) -> Result<Option<pgorm_driver::Row>, Error> {
        let kinded = Kinded::read(sql);
        let stmt = ScrubbedSql::new(&kinded, holders, masked);
        let params: Vec<&(dyn ToSql + Sync)> = holders.iter().map(|v| v as _).collect();
        db.query_opt(&stmt, &params).await
    }

    async fn run_all(
        db: &C,
        sql: &str,
        holders: &[ValueHolder],
        masked: &[(String, Mask)],
    ) -> Result<Vec<pgorm_driver::Row>, Error> {
        let kinded = Kinded::read(sql);
        let stmt = ScrubbedSql::new(&kinded, holders, masked);
        let params: Vec<&(dyn ToSql + Sync)> = holders.iter().map(|v| v as _).collect();
        db.query_all(&stmt, &params).await
    }
}

// [spec:pgorm:sem:db-fn.execution]
#[async_trait::async_trait]
impl<C: ConnectionMut + ?Sized> FunctionAccessRunsOn<C> for Writes {
    async fn run_opt(
        db: &C,
        sql: &str,
        holders: &[ValueHolder],
        masked: &[(String, Mask)],
    ) -> Result<Option<pgorm_driver::Row>, Error> {
        let stmt = ScrubbedSql::new(sql, holders, masked);
        let params: Vec<&(dyn ToSql + Sync)> = holders.iter().map(|v| v as _).collect();
        db.query_opt(&stmt, &params).await
    }

    async fn run_all(
        db: &C,
        sql: &str,
        holders: &[ValueHolder],
        masked: &[(String, Mask)],
    ) -> Result<Vec<pgorm_driver::Row>, Error> {
        let stmt = ScrubbedSql::new(sql, holders, masked);
        let params: Vec<&(dyn ToSql + Sync)> = holders.iter().map(|v| v as _).collect();
        db.query_all(&stmt, &params).await
    }
}

/// Sealed return-shape strategy for [`DbFunctionCall`].
// [spec:pgorm:sem:db-fn.execution]
#[async_trait::async_trait]
pub trait FunctionReturn: sealed::Sealed {
    /// Rust output type decoded from the PostgreSQL function call.
    type Output: Send;

    /// Build the parameterized SQL calling `qualified_fn` with `args_sql`.
    #[doc(hidden)]
    fn build_sql(qualified_fn: &str, args_sql: &str) -> String;

    #[doc(hidden)]
    async fn execute<Access, C>(
        sql: &str,
        holders: &[ValueHolder],
        masked: &[(String, Mask)],
        db: &C,
    ) -> Result<Self::Output, Error>
    where
        C: Connection + ?Sized,
        Access: FunctionAccessRunsOn<C>;
}

fn format_table_projection<M: FromQueryResult>(qualified_fn: &str, args_sql: &str) -> String {
    match M::expected_columns() {
        Some(cols) if !cols.is_empty() => {
            let projected = cols
                .iter()
                .map(|col| {
                    let quoted = quote_ident(col.name());
                    match col.read_cast() {
                        Some(cast) => {
                            format!("CAST({quoted} AS {}) AS {quoted}", cast.to_sql_string())
                        }
                        None => quoted,
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            format!("SELECT {projected} FROM {qualified_fn}({args_sql})")
        }
        _ => format!("SELECT * FROM {qualified_fn}({args_sql})"),
    }
}

// [spec:pgorm:sem:db-fn.execution]
#[async_trait::async_trait]
impl FunctionReturn for Void {
    type Output = ();

    fn build_sql(qualified_fn: &str, args_sql: &str) -> String {
        format!("SELECT {qualified_fn}({args_sql})")
    }

    async fn execute<Access, C>(
        sql: &str,
        holders: &[ValueHolder],
        masked: &[(String, Mask)],
        db: &C,
    ) -> Result<(), Error>
    where
        C: Connection + ?Sized,
        Access: FunctionAccessRunsOn<C>,
    {
        let _ = Access::run_opt(db, sql, holders, masked).await?;
        Ok(())
    }
}

// [spec:pgorm:sem:db-fn.execution]
#[async_trait::async_trait]
impl<T: TryGetable + Send> FunctionReturn for Scalar<T> {
    type Output = T;

    fn build_sql(qualified_fn: &str, args_sql: &str) -> String {
        format!("SELECT {qualified_fn}({args_sql})")
    }

    async fn execute<Access, C>(
        sql: &str,
        holders: &[ValueHolder],
        masked: &[(String, Mask)],
        db: &C,
    ) -> Result<T, Error>
    where
        C: Connection + ?Sized,
        Access: FunctionAccessRunsOn<C>,
    {
        let row = Access::run_opt(db, sql, holders, masked)
            .await?
            .ok_or(Error::RecordNotFound)?;
        let qr = QueryResult::from(row);
        T::try_get_by(&qr, 0_usize).map_err(Error::from)
    }
}

// [spec:pgorm:sem:db-fn.execution]
#[async_trait::async_trait]
impl<T: TryGetable + Send> FunctionReturn for OptScalar<T> {
    type Output = Option<T>;

    fn build_sql(qualified_fn: &str, args_sql: &str) -> String {
        format!("SELECT {qualified_fn}({args_sql})")
    }

    async fn execute<Access, C>(
        sql: &str,
        holders: &[ValueHolder],
        masked: &[(String, Mask)],
        db: &C,
    ) -> Result<Option<T>, Error>
    where
        C: Connection + ?Sized,
        Access: FunctionAccessRunsOn<C>,
    {
        let Some(row) = Access::run_opt(db, sql, holders, masked).await? else {
            return Ok(None);
        };
        let qr = QueryResult::from(row);
        <Option<T> as TryGetable>::try_get_by(&qr, 0_usize).map_err(Error::from)
    }
}

// [spec:pgorm:sem:db-fn.execution]
#[async_trait::async_trait]
impl<M: FromQueryResult + Send> FunctionReturn for Row<M> {
    type Output = M;

    fn build_sql(qualified_fn: &str, args_sql: &str) -> String {
        format_table_projection::<M>(qualified_fn, args_sql)
    }

    async fn execute<Access, C>(
        sql: &str,
        holders: &[ValueHolder],
        masked: &[(String, Mask)],
        db: &C,
    ) -> Result<M, Error>
    where
        C: Connection + ?Sized,
        Access: FunctionAccessRunsOn<C>,
    {
        let row = Access::run_opt(db, sql, holders, masked)
            .await?
            .ok_or(Error::RecordNotFound)?;
        let qr = QueryResult::from(row);
        M::from_query_result(&qr, "")
    }
}

// [spec:pgorm:sem:db-fn.execution]
#[async_trait::async_trait]
impl<M: FromQueryResult + Send> FunctionReturn for OptRow<M> {
    type Output = Option<M>;

    fn build_sql(qualified_fn: &str, args_sql: &str) -> String {
        format_table_projection::<M>(qualified_fn, args_sql)
    }

    async fn execute<Access, C>(
        sql: &str,
        holders: &[ValueHolder],
        masked: &[(String, Mask)],
        db: &C,
    ) -> Result<Option<M>, Error>
    where
        C: Connection + ?Sized,
        Access: FunctionAccessRunsOn<C>,
    {
        let Some(row) = Access::run_opt(db, sql, holders, masked).await? else {
            return Ok(None);
        };
        let qr = QueryResult::from(row);
        M::from_query_result(&qr, "").map(Some)
    }
}

// [spec:pgorm:sem:db-fn.execution]
#[async_trait::async_trait]
impl<M: FromQueryResult + Send> FunctionReturn for Rows<M> {
    type Output = Vec<M>;

    fn build_sql(qualified_fn: &str, args_sql: &str) -> String {
        format_table_projection::<M>(qualified_fn, args_sql)
    }

    async fn execute<Access, C>(
        sql: &str,
        holders: &[ValueHolder],
        masked: &[(String, Mask)],
        db: &C,
    ) -> Result<Vec<M>, Error>
    where
        C: Connection + ?Sized,
        Access: FunctionAccessRunsOn<C>,
    {
        let rows = Access::run_all(db, sql, holders, masked).await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let qr = QueryResult::from(row);
            out.push(M::from_query_result(&qr, "")?);
        }
        Ok(out)
    }
}

/// A staged typed PostgreSQL stored function or `SECURITY DEFINER` door call.
///
/// Returned by generated `prepare` / `prepare_for` methods so `reads` calls
/// can be queued directly onto [`ReadBatch::call_function`](crate::ReadBatch::call_function)
/// or executed standalone via [`exec`](Self::exec).
// [spec:pgorm:def:db-fn.declare]
// [spec:pgorm:sem:db-fn.execution]
pub struct DbFunctionCall<R, Access = Writes> {
    sql: String,
    values: Vec<Value>,
    masked_columns: Vec<(String, Mask)>,
    refused: Option<ScopeError>,
    _return: PhantomData<fn() -> R>,
    _access: PhantomData<fn() -> Access>,
}

impl<R, Access> fmt::Debug for DbFunctionCall<R, Access> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DbFunctionCall")
            .field("sql", &self.sql)
            .field("values_len", &self.values.len())
            .field("refused", &self.refused)
            .finish()
    }
}

impl<R, Access> DbFunctionCall<R, Access> {
    /// Construct a staged call from pre-built SQL and bound values.
    #[doc(hidden)]
    pub fn from_parts(qualified_fn: &str, casts: &[Option<&str>], values: Vec<Value>) -> Self
    where
        R: FunctionReturn,
    {
        let args_sql = casts
            .iter()
            .enumerate()
            .map(|(i, cast)| {
                let n = i + 1;
                match cast {
                    Some(ty) => format!("${n}::{ty}"),
                    None => format!("${n}"),
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let sql = R::build_sql(qualified_fn, &args_sql);
        Self {
            sql,
            values,
            masked_columns: Vec::new(),
            refused: None,
            _return: PhantomData,
            _access: PhantomData,
        }
    }

    /// Construct a refused call whose [`ScopeError`] surfaces on [`exec`](Self::exec)
    /// before any SQL is sent.
    #[doc(hidden)]
    pub fn refused(err: ScopeError) -> Self {
        Self {
            sql: String::new(),
            values: Vec::new(),
            masked_columns: Vec::new(),
            refused: Some(err),
            _return: PhantomData,
            _access: PhantomData,
        }
    }

    /// Attach additional masked column names for `ScrubbedSql` error scrubbing.
    pub fn with_masked_columns(mut self, columns: Vec<(String, Mask)>) -> Self {
        self.masked_columns = columns;
        self
    }

    /// The parameterized SQL statement this call executes.
    pub fn sql(&self) -> &str {
        &self.sql
    }

    /// Execute this staged function call against `db`.
    ///
    /// Refuses native Turso connections explicitly before sending any SQL.
    // [spec:pgorm:sem:db-fn.execution]
    // [spec:pgorm:req:db-fn.turso]
    pub async fn exec<C>(self, db: &C) -> Result<R::Output, Error>
    where
        R: FunctionReturn,
        C: Connection + ?Sized,
        Access: FunctionAccessRunsOn<C>,
    {
        if let Some(refused) = self.refused {
            return Err(Error::Scope(refused));
        }
        #[cfg(feature = "turso")]
        if db.is_turso() {
            return Err(pgorm_driver::Error::turso_unsupported(
                "PostgreSQL stored functions (db_fn / #[pgorm::function])",
            )
            .into());
        }
        let holders: Vec<ValueHolder> = self.values.into_iter().map(ValueHolder).collect();
        R::execute::<Access, C>(&self.sql, &holders, &self.masked_columns, db).await
    }
}

/// Safely double-quote a single PostgreSQL identifier.
// [spec:pgorm:def:db-fn.declare]
pub(crate) fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Safely quote an optional schema and function name (`"schema"."fn"` or `"fn"`).
// [spec:pgorm:def:db-fn.declare]
#[doc(hidden)]
pub fn quote_function_name(schema: Option<&str>, name: &str) -> String {
    match schema {
        Some(s) => format!("{}.{}", quote_ident(s), quote_ident(name)),
        None => quote_ident(name),
    }
}

/// Extract a required `#[pgorm(scope)]` parameter value from `cx`, refusing
/// both missing scopes and `Every<S>` with [`ScopeError`].
// [spec:pgorm:sem:db-fn.scoped]
#[doc(hidden)]
pub fn extract_scope<S, Cx>(
    cx: &Cx,
    fn_name: &'static str,
    param_name: &'static str,
) -> Result<Value, ScopeError>
where
    S: Scope + Into<Value>,
    Cx: Provides<S>,
{
    match cx.held(TypeId::of::<S>()) {
        Some(Held::One(any)) => match any.downcast_ref::<S>() {
            Some(val) => Ok(val.clone().into()),
            None => Err(ScopeError::NotHeld {
                table: fn_name.to_owned(),
                scope: scope_name::<S>(),
            }),
        },
        Some(Held::Every) => Err(ScopeError::Refused(format!(
            "function `{fn_name}` requires a concrete `{}` for parameter `{param_name}`, \
             but the context lifts it with `Every<{}>`",
            scope_name::<S>(),
            scope_name::<S>(),
        ))),
        None => Err(ScopeError::NotHeld {
            table: fn_name.to_owned(),
            scope: scope_name::<S>(),
        }),
    }
}

/// Extract an optional `#[pgorm(scope)]` parameter (`Option<S>`) from `cx`,
/// binding SQL `NULL` when lifted via `Every<S>`.
// [spec:pgorm:sem:db-fn.scoped]
#[doc(hidden)]
pub fn extract_opt_scope<S, Cx>(cx: &Cx, fn_name: &'static str) -> Result<Value, ScopeError>
where
    S: Scope + Into<Value>,
    Option<S>: Into<Value>,
    Cx: Provides<S>,
{
    match cx.held(TypeId::of::<S>()) {
        Some(Held::One(any)) => match any.downcast_ref::<S>() {
            Some(val) => Ok(Some(val.clone()).into()),
            None => Err(ScopeError::NotHeld {
                table: fn_name.to_owned(),
                scope: scope_name::<S>(),
            }),
        },
        Some(Held::Every) => Ok(Option::<S>::None.into()),
        None => Err(ScopeError::NotHeld {
            table: fn_name.to_owned(),
            scope: scope_name::<S>(),
        }),
    }
}
