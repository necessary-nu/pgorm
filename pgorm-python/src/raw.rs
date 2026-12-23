//! What raw SQL does beside its terminals: a script run unprepared, SQL text
//! held to the grammar, PRQL text compiled, a statement described without
//! running it, and a `SELECT` wrapped for its pages and its count. Each is
//! pgorm's own: `batch_execute`, `pgorm::sql_check`, `VerifyStatement::describe`
//! and `raw_select`.

use pgorm::{CopyColumn, Error, sql_check};
use pyo3::{exceptions::PyTypeError, prelude::*, types::PyString};
use pyo3_async_runtimes::tokio::future_into_py;

use crate::{
    errors::{ConstructionError, InternalError},
    execution::Executor,
    raw_templates,
    results::{self, Field},
    statements::{PySelect, RawSQL},
    transactions::work::{Output, Work},
    values::PyValue,
};

pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_function(wrap_pyfunction!(sql, module)?)?;
    module.add_function(wrap_pyfunction!(prql, module)?)?;
    module.add_function(wrap_pyfunction!(raw_select, module)?)?;
    module.add_function(wrap_pyfunction!(batch_execute, module)?)?;
    module.add_function(wrap_pyfunction!(describe, module)?)?;
    Ok(())
}

/// Hold SQL text to PostgreSQL 19's grammar:
/// - Given a `str`, check it statement by statement and return it unchanged,
///   as Rust's `sql!` holds a literal while its crate compiles.
/// - Given a Python 3.14 t-string (`string.templatelib.Template`), bind each
///   `{..}` interpolation as the next `$N` parameter, check the static SQL
///   once per distinct template, and return a `RawSQL`.
///
/// What the grammar rejects raises `ConstructionError` with the parser's
/// message and a caret where it stopped.
// [spec:pgorm:req:bindings.sql-check+3]
#[pyfunction]
fn sql<'py>(text: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    if let Ok(checked) = text.cast::<PyString>() {
        sql_check::check_sql(checked.to_str()?)
            .map_err(|rejection| ConstructionError::new_err(rejection.to_string()))?;
        return Ok(text.clone());
    }
    if raw_templates::is_template(text)? {
        let statement = raw_templates::sql_template(text)?;
        return Ok(Py::new(text.py(), statement)?
            .into_bound(text.py())
            .into_any());
    }
    Err(PyTypeError::new_err(
        "SQL text is a str or a t-string Template",
    ))
}

/// Compile PRQL to PostgreSQL SQL and hold the SQL to the grammar, returning a
/// `RawSQL`:
/// - Given a `str` and optional `values`, compile and bind `values` to its
///   placeholders in order, as Rust's `prql!` expands.
/// - Given a Python 3.14 t-string (`string.templatelib.Template`), bind each
///   `{..}` interpolation as the next `$N` parameter and compile once per
///   distinct template. Passing `values` beside a t-string raises `TypeError`.
// [spec:pgorm:req:bindings.prql-text]
#[pyfunction]
#[pyo3(signature = (text, values=None))]
fn prql(text: &Bound<'_, PyAny>, values: Option<&Bound<'_, PyAny>>) -> PyResult<RawSQL> {
    if let Ok(text) = text.cast::<PyString>() {
        let compiled = sql_check::compile_prql(text.to_str()?)
            .map_err(|rejection| ConstructionError::new_err(rejection.to_string()))?;
        let effect = sql_check::classify_sql(compiled.sql())
            .map_err(|rejection| ConstructionError::new_err(rejection.to_string()))?;
        let statement = RawSQL::new(compiled.sql().to_owned(), values)?;
        compiled
            .check_arity(statement.values.0.len())
            .map_err(|rejection| ConstructionError::new_err(rejection.to_string()))?;
        return RawSQL::from_checked(statement.template, statement.values.0, effect);
    }
    if raw_templates::is_template(text)? {
        if values.is_some() {
            return Err(PyTypeError::new_err(
                "a PRQL t-string binds its own interpolations and takes no values argument",
            ));
        }
        return raw_templates::prql_template(text);
    }
    Err(PyTypeError::new_err(
        "PRQL text is a str or a t-string Template",
    ))
}

/// `statement` as `SELECT * FROM (statement) AS "sub_statement"`, the select
/// a raw statement's pages and count are read through, refused unless the
/// statement is one row-returning `SELECT`.
// [spec:pgorm:req:bindings.raw-pages]
#[pyfunction(name = "_raw_select")]
fn raw_select(statement: PyRef<'_, RawSQL>) -> PyResult<PySelect> {
    pgorm::raw_select(&statement.template, statement.values.0.clone())
        .map(|inner| PySelect { inner })
        .map_err(|error| match error {
            Error::Query(refusal) => ConstructionError::new_err(refusal.to_string()),
            other => ConstructionError::new_err(other.to_string()),
        })
}

/// Run `script`, `;`-separated statements with no parameters, through the
/// simple-query protocol, preparing nothing.
// [spec:pgorm:req:bindings.batch-execute+1]
#[pyfunction(name = "_batch_execute")]
fn batch_execute<'py>(
    py: Python<'py>,
    db: &Bound<'_, PyAny>,
    script: &Bound<'_, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let script = script
        .cast::<PyString>()
        .map_err(|_| PyTypeError::new_err("a script is a str"))?
        .to_str()?
        .to_owned();
    if script.contains('\0') {
        return Err(ConstructionError::new_err("SQL text cannot contain NUL"));
    }
    let executor = Executor::extract_writable(py, db)?;
    future_into_py(py, async move {
        match executor.run(Work::Batch(script)).await? {
            Output::Finished => Ok(()),
            _ => Err(InternalError::new_err("unexpected script result")),
        }
    })
}

/// The result columns the server describes for `statement`, without running
/// it: each column's name, and a `NULL` of the kind its rows decode as.
// [spec:pgorm:req:bindings.verify]
#[pyfunction(name = "_describe")]
fn describe<'py>(
    py: Python<'py>,
    db: &Bound<'_, PyAny>,
    statement: PyRef<'_, RawSQL>,
) -> PyResult<Bound<'py, PyAny>> {
    let sql = statement.template.clone();
    let executor = Executor::extract(py, db)?;
    future_into_py(py, async move {
        let Output::Described(columns) = executor.run(Work::Describe(sql)).await? else {
            return Err(InternalError::new_err("unexpected description"));
        };
        // A type the binding reads no value of has no kind, which a
        // declared field's kind never matches.
        Ok(columns
            .into_iter()
            .enumerate()
            .map(|(index, column)| {
                let copy = CopyColumn::new(column.name(), column.type_().clone());
                let kind = results::value(Field::Copy {
                    column: &copy,
                    raw: None,
                    index,
                })
                .ok();
                (
                    column.name().to_owned(),
                    column.type_().name().to_owned(),
                    kind,
                )
            })
            .collect::<Vec<(String, String, Option<PyValue>)>>())
    })
}
