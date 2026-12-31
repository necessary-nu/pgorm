//! The native half of the models Python declares.
//!
//! A model is Python data lowered into the statement builders. What it needs
//! from Rust is small: the name each column of a decoded source is projected
//! and found under, composed by pgorm's own `result_column_name` so a model
//! graph's aliases are the ones pgorm's graph writer mints, and the statement
//! counting a query's rows.

use pgorm::pgorm_query::{Asterisk, Expr, Func, Name, Query};
use pyo3::{exceptions::PyTypeError, prelude::*};

use crate::{config::DIALECT, errors::Raise as _, statements::PySelect};

pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_function(wrap_pyfunction!(result_names, module)?)?;
    module.add_function(wrap_pyfunction!(count, module)?)?;
    module.add_function(wrap_pyfunction!(linked_hop_aliases, module)?)?;
    module.add_function(wrap_pyfunction!(validate_attach_attr, module)?)?;
    module.add_function(wrap_pyfunction!(validate_per_parent, module)?)?;
    module.add_function(wrap_pyfunction!(parse_tree_strategy, module)?)?;
    module.add_function(wrap_pyfunction!(validate_lateral_json_columns, module)?)?;
    Ok(())
}

fn optional_py_int(value: Option<&Bound<'_, PyAny>>, name: &str) -> PyResult<Option<i64>> {
    let Some(val) = value else {
        return Ok(None);
    };
    if val.is_none() {
        return Ok(None);
    }
    if val.is_instance_of::<pyo3::types::PyBool>() || !val.is_instance_of::<pyo3::types::PyInt>() {
        return Err(PyTypeError::new_err(format!("{name} must be an int")));
    }
    val.extract::<i64>()
        .map(Some)
        .map_err(|_| PyTypeError::new_err(format!("{name} must be an int")))
}

/// Validate per-parent `limit_per_parent` and `offset_per_parent` options via
/// `pgorm-bindings`.
// [spec:pgorm:req:n-plus-one.per-parent-limit.bindings]
#[pyfunction(name = "_model_validate_per_parent")]
fn validate_per_parent(
    limit_per_parent: Option<&Bound<'_, PyAny>>,
    offset_per_parent: Option<&Bound<'_, PyAny>>,
    has_whole_batch_slice: bool,
    is_to_many: bool,
) -> PyResult<(Option<u64>, Option<u64>)> {
    let limit = optional_py_int(limit_per_parent, "limit_per_parent")?;
    let offset = optional_py_int(offset_per_parent, "offset_per_parent")?;
    pgorm_bindings::validate_per_parent_slice(
        limit,
        offset,
        has_whole_batch_slice,
        is_to_many,
        DIALECT,
    )
    .py()
}

/// Validate a declarative `include(..., strategy=...)` strategy name.
// [spec:pgorm:req:n-plus-one.tree.bindings]
#[pyfunction(name = "_model_parse_tree_strategy")]
fn parse_tree_strategy(strategy: &str) -> PyResult<&'static str> {
    pgorm_bindings::parse_tree_strategy(strategy, DIALECT).py()
}

/// Validate projected columns for `lateral_json` eager loading.
// [spec:pgorm:req:n-plus-one.tree.bindings]
#[pyfunction(name = "_model_validate_lateral_json")]
fn validate_lateral_json_columns(columns: Vec<(String, String, bool)>) -> PyResult<()> {
    pgorm_bindings::validate_lateral_json_columns(&columns).py()
}

/// Canonical SQL aliases (`r0`, `r1`, ...) for a `Linked` chain.
// [spec:pgorm:req:n-plus-one.batch-primitives.bindings]
#[pyfunction(name = "_model_linked_hop_aliases")]
fn linked_hop_aliases(hop_count: usize) -> PyResult<Vec<String>> {
    pgorm_bindings::linked_hop_aliases(hop_count).py()
}

/// Validate an `attach(...)` target attribute name via `pgorm-bindings`.
// [spec:pgorm:req:n-plus-one.batch-primitives.bindings]
#[pyfunction(name = "_model_validate_attach_attr")]
fn validate_attach_attr(name: &str) -> PyResult<String> {
    pgorm_bindings::validate_attach_attribute(name)
        .map(str::to_owned)
        .py()
}

/// The result-set name of each of `columns` under `prefix`, the plain
/// concatenation below PostgreSQL's identifier bound and the bounded spelling
/// with its hash past it.
// [spec:pgorm:req:bindings.graphs+2]
#[pyfunction(name = "_model_result_names")]
fn result_names(prefix: &str, columns: Vec<String>) -> Vec<String> {
    columns
        .iter()
        .map(|column| pgorm::result_column_name(prefix, column))
        .collect()
}

/// The statement counting the rows `select` reads: its limit, offset and
/// ordering dropped, and the rest read as a subquery,
/// `SELECT COUNT(*) AS "num_items" FROM (..) AS "sub_query"`.
// [spec:pgorm:req:bindings.pagination]
#[pyfunction(name = "_model_count")]
fn count(select: PyRef<'_, PySelect>) -> PyResult<PySelect> {
    let mut query = select.embedded()?;
    query.reset_limit().reset_offset().clear_order_by();
    Ok(PySelect {
        inner: Query::select()
            .expr_as(Func::count(Expr::col(Asterisk)), Name::runtime("num_items"))
            .from_subquery(query, Name::runtime("sub_query"))
            .to_owned(),
    })
}
