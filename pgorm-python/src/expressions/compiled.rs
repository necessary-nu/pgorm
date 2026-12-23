use pgorm::pgorm_query::Values;
use pgorm_bindings::personal::Mask;
use pyo3::prelude::*;

use crate::{errors::ConstructionError, personal::parse_mask, values::PyValue};

/// A Rust-built SQL statement and its independently owned, ordered parameters,
/// plus optional masked column metadata for PostgreSQL error scrubbing.
#[pyclass(name = "Compiled", module = "pgorm", frozen, from_py_object)]
#[derive(Clone, Debug)]
pub struct Compiled {
    #[pyo3(get)]
    pub sql: String,
    pub values: Values,
    pub masked: Vec<(String, Mask)>,
    pub(crate) read_only: bool,
}

impl Compiled {
    pub(crate) fn new(sql: String, values: Values) -> Self {
        Self {
            sql,
            values,
            masked: Vec::new(),
            read_only: false,
        }
    }

    pub(crate) fn with_read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }
}

#[pymethods]
impl Compiled {
    #[getter]
    fn params(&self) -> Vec<PyValue> {
        self.values
            .0
            .iter()
            .cloned()
            .map(PyValue::from_rust)
            .collect()
    }

    /// Return a copy of this compiled statement carrying `(column_name, mask)`
    /// entries so PostgreSQL errors and metrics hooks scrub those columns via
    /// pgorm's `ScrubbedSql`.
    // [spec:pgorm:req:bindings.personal-masking]
    fn _with_masked(&self, columns: Vec<(String, String)>) -> PyResult<Self> {
        let masked = columns
            .into_iter()
            .map(|(col, kind)| Ok((col, parse_mask(&kind)?)))
            .collect::<PyResult<Vec<_>>>()?;
        Ok(Self {
            sql: self.sql.clone(),
            values: self.values.clone(),
            masked,
            read_only: self.read_only,
        })
    }

    // [spec:pgorm:req:python.truth-testing+5]
    fn __bool__(&self) -> PyResult<bool> {
        Err(ConstructionError::new_err(
            "compiled SQL cannot be tested as Python booleans",
        ))
    }
    fn __repr__(&self) -> String {
        format!("Compiled(parameters={})", self.values.0.len())
    }
}
