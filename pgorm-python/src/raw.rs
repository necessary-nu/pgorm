//! What raw SQL does beside its terminals: a script run unprepared, SQL text
//! held to the grammar, PRQL text compiled, a statement described without
//! running it, and a `SELECT` wrapped for its pages and its count. Each is
//! pgorm's own: `batch_execute`, `pgorm::sql_check`, `VerifyStatement::describe`
//! and `raw_select`.

use pgorm::{CopyColumn, Error, ValueHolder, sql_check};
use pgorm_bindings::{BatchItem, BatchMode, BatchResult, parse_batch_mode};
use pyo3::{
    exceptions::PyTypeError,
    prelude::*,
    types::{PyList, PyString, PyTuple},
};
use pyo3_async_runtimes::tokio::future_into_py;

use crate::{
    errors::{ConstructionError, InternalError, Raise as _},
    execution::Executor,
    raw_templates,
    results::{self, Field, Layout, PyRecord},
    statements::{self, PySelect, RawSQL},
    transactions::work::{Output, Work},
    values::PyValue,
};

pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_function(wrap_pyfunction!(sql, module)?)?;
    module.add_function(wrap_pyfunction!(prql, module)?)?;
    module.add_function(wrap_pyfunction!(raw_select, module)?)?;
    module.add_function(wrap_pyfunction!(batch_execute, module)?)?;
    module.add_function(wrap_pyfunction!(batch_run, module)?)?;
    module.add_function(wrap_pyfunction!(validate_batch_loader_size, module)?)?;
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

/// Execute a sequence of `(statement, mode)` operations on a single connection
/// or transaction via `pgorm_bindings::execute_batch`, pipelining read batches
/// on the wire.
// [spec:pgorm:req:n-plus-one.wire-pipeline.bindings]
#[pyfunction(name = "_batch_run")]
fn batch_run<'py>(
    py: Python<'py>,
    db: &Bound<'_, PyAny>,
    operations: &Bound<'_, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let executor = Executor::extract(py, db)?;
    executor.check(py)?;
    let read_only = executor.is_read_only();
    let seq: Vec<Bound<'_, PyAny>> = operations
        .try_iter()
        .map_err(|_| PyTypeError::new_err("batch operations must be a sequence"))?
        .collect::<PyResult<_>>()?;

    let mut items = Vec::with_capacity(seq.len());
    for entry in seq {
        let pair = entry
            .cast::<PyTuple>()
            .map_err(|_| PyTypeError::new_err("each batch entry must be a (statement, mode) pair"))?;
        if pair.len() != 2 {
            return Err(PyTypeError::new_err(
                "each batch entry must be a (statement, mode) pair",
            ));
        }
        let stmt_obj = pair.get_item(0)?;
        let mode_str = pair
            .get_item(1)?
            .cast::<PyString>()
            .map_err(|_| PyTypeError::new_err("batch operation mode must be a str"))?
            .to_str()?
            .to_owned();
        let mode = parse_batch_mode(&mode_str).py()?;
        if read_only && mode == BatchMode::Execute {
            return Err(PyTypeError::new_err(
                "read-only handle cannot execute write statements in batch",
            ));
        }
        let compiled = if read_only {
            statements::compile_read(&stmt_obj)?
        } else {
            statements::compile(&stmt_obj)?
        };
        let params: Vec<ValueHolder> = compiled.values.0.into_iter().map(ValueHolder).collect();
        items.push(BatchItem {
            sql: compiled.sql,
            params,
            mode,
        });
    }

    future_into_py(py, async move {
        let Output::BatchResults(results) = executor.run(Work::PipelinedBatch(items)).await? else {
            return Err(InternalError::new_err("unexpected batch result"));
        };
        enum DecodedBatchItem {
            Rows(Vec<PyRecord>),
            Row(PyRecord),
            OptionalRow(Option<PyRecord>),
            Affected(u64),
        }
        let mut decoded = Vec::with_capacity(results.len());
        for outcome in results {
            match outcome {
                BatchResult::Rows(rows) => {
                    let records = if let Some(first) = rows.first() {
                        let layout = Layout::of(first);
                        rows.iter()
                            .map(|row| PyRecord::decode(&layout, row))
                            .collect::<PyResult<Vec<_>>>()?
                    } else {
                        Vec::new()
                    };
                    decoded.push(DecodedBatchItem::Rows(records));
                }
                BatchResult::Row(row) => {
                    let layout = Layout::of(&row);
                    decoded.push(DecodedBatchItem::Row(PyRecord::decode(&layout, &row)?));
                }
                BatchResult::OptionalRow(opt) => {
                    let rec = match opt {
                        Some(row) => {
                            let layout = Layout::of(&row);
                            Some(PyRecord::decode(&layout, &row)?)
                        }
                        None => None,
                    };
                    decoded.push(DecodedBatchItem::OptionalRow(rec));
                }
                BatchResult::Affected(count) => {
                    decoded.push(DecodedBatchItem::Affected(count));
                }
            }
        }
        Python::attach(|py| {
            let out = PyList::empty(py);
            for item in decoded {
                match item {
                    DecodedBatchItem::Rows(records) => {
                        let py_rows = PyList::empty(py);
                        for rec in records {
                            py_rows.append(Py::new(py, rec)?)?;
                        }
                        out.append(py_rows)?;
                    }
                    DecodedBatchItem::Row(rec) => {
                        out.append(Py::new(py, rec)?)?;
                    }
                    DecodedBatchItem::OptionalRow(Some(rec)) => {
                        out.append(Py::new(py, rec)?)?;
                    }
                    DecodedBatchItem::OptionalRow(None) => {
                        out.append(py.None())?;
                    }
                    DecodedBatchItem::Affected(count) => {
                        out.append(count)?;
                    }
                }
            }
            Ok(out.into_any().unbind())
        })
    })
}

/// Validate `max_batch_size` for `BatchLoader` via `pgorm-bindings`.
// [spec:pgorm:req:n-plus-one.dataloader.bindings]
#[pyfunction(name = "_validate_batch_loader_size")]
fn validate_batch_loader_size(max_batch_size: Option<&Bound<'_, PyAny>>) -> PyResult<usize> {
    let parsed = match max_batch_size {
        None => None,
        Some(val) if val.is_none() => None,
        Some(val) => {
            if val.is_instance_of::<pyo3::types::PyBool>()
                || !val.is_instance_of::<pyo3::types::PyInt>()
            {
                return Err(PyTypeError::new_err("max_batch_size must be an int"));
            }
            Some(
                val.extract::<i64>()
                    .map_err(|_| PyTypeError::new_err("max_batch_size must be an int"))?,
            )
        }
    };
    pgorm_bindings::validate_batch_loader_size(parsed, crate::config::DIALECT).py()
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
