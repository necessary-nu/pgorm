use pgorm::{
    pgorm_query::{Value, Values, inject_parameters},
    sql_check::Effect,
};
use pyo3::{
    exceptions::PyTypeError,
    prelude::*,
    types::{PyList, PyTuple},
};

use super::common;
use crate::{
    errors::{ConstructionError, Raise},
    expressions::Compiled,
    values::PyValue,
};

// [spec:pgorm:req:python.raw]
/// Explicit application SQL text with separately owned Rust parameters.
#[pyclass(name = "RawSQL", module = "pgorm", frozen, from_py_object)]
#[derive(Clone, Debug)]
pub struct RawSQL {
    #[pyo3(get)]
    pub template: String,
    pub values: Values,
    /// Grammar-level read/write classification when constructed from a checked
    /// SQL or PRQL t-string template; `None` for unchecked `RawSQL("...")`.
    effect: Option<Effect>,
}

impl RawSQL {
    pub fn effect(&self) -> Option<Effect> {
        self.effect
    }

    pub(crate) fn from_checked(
        template: String,
        values: Vec<Value>,
        effect: Effect,
    ) -> PyResult<Self> {
        if template.contains('\0') {
            return Err(ConstructionError::new_err("SQL text cannot contain NUL"));
        }
        pgorm_bindings::parameter_count(values.len()).py()?;
        Ok(Self {
            template,
            values: Values(values),
            effect: Some(effect),
        })
    }
}

#[pymethods]
impl RawSQL {
    #[new]
    #[pyo3(signature = (template, values=None))]
    pub(crate) fn new(template: String, values: Option<&Bound<'_, PyAny>>) -> PyResult<Self> {
        if template.contains('\0') {
            return Err(ConstructionError::new_err("SQL text cannot contain NUL"));
        }
        let values = match values {
            None => Vec::new(),
            Some(values) => {
                if !values.is_exact_instance_of::<PyList>()
                    && !values.is_exact_instance_of::<PyTuple>()
                {
                    return Err(PyTypeError::new_err(
                        "raw parameters require a list or tuple",
                    ));
                }
                values
                    .try_iter()?
                    .map(|value| PyValue::coerce(&value?).map(|value| value.rust_value().clone()))
                    .collect::<PyResult<_>>()?
            }
        };
        pgorm_bindings::parameter_count(values.len()).py()?;
        Ok(Self {
            template,
            values: Values(values),
            effect: None,
        })
    }

    pub fn inspect(&self) -> PyResult<Compiled> {
        let compiled = common::compiled((self.template.clone(), self.values.clone()))?;
        Ok(compiled.with_read_only(self.effect == Some(Effect::Reads)))
    }

    /// Inline parameters with pgorm's PostgreSQL lexer and Rust renderer.
    fn inline_sql(&self) -> PyResult<String> {
        inject_parameters(&self.template, self.values.0.iter().cloned())
            .map_err(|error| ConstructionError::new_err(error.to_string()))
    }

    fn __bool__(&self) -> PyResult<bool> {
        Err(ConstructionError::new_err(
            "SQL statements cannot be tested as Python booleans",
        ))
    }
    fn __repr__(&self) -> String {
        format!("RawSQL(parameters={})", self.values.0.len())
    }
}

/// Build a classified `RawSQL` statement for a typed DB function descriptor,
/// marking `Effect::Reads` or `Effect::Writes` so read-only handles enforce
/// access before any SQL is sent and `Redacted` parameters stay scrubbed.
// [spec:pgorm:req:db-fn.bindings]
#[pyfunction]
pub(crate) fn _db_function_sql(
    template: String,
    values: &Bound<'_, PyAny>,
    reads: bool,
) -> PyResult<RawSQL> {
    if !values.is_exact_instance_of::<PyList>() && !values.is_exact_instance_of::<PyTuple>() {
        return Err(PyTypeError::new_err(
            "DB function parameters require a list or tuple",
        ));
    }
    let mut bound = Vec::new();
    for item in values.try_iter()? {
        let item = item?;
        if item.is_none() {
            bound.push(Value::String(None));
        } else {
            bound.push(PyValue::coerce(&item)?.rust_value().clone());
        }
    }
    RawSQL::from_checked(
        template,
        bound,
        if reads { Effect::Reads } else { Effect::Writes },
    )
}
