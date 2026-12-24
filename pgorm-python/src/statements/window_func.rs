//! General-purpose window functions (`row_number`, `rank`, `lag`, `lead`,
//! `first_value`, `last_value`, `nth_value`, ...) and PostgreSQL 19's
//! `IGNORE NULLS` / `RESPECT NULLS` null treatment.

use pgorm::pgorm_query::NullTreatment;
use pyo3::{prelude::*, types::PyTuple};

use super::window::{PyWindowed, WindowCall};
use crate::{errors::ConstructionError, expressions::coerce};

// [spec:pgorm:req:bindings.windows]
/// A function PostgreSQL computes only over a window, built by
/// `window_function`. Only value-extracting window functions accept
/// `ignore_nulls()` and `respect_nulls()`, and every variant requires `over`
/// so it cannot stand in a query without its window (`42809`).
#[pyclass(name = "WindowFunction", module = "pgorm", frozen, from_py_object)]
#[derive(Clone, Debug)]
pub struct PyWindowFunction {
    inner: pgorm_bindings::WindowFunc,
}

#[pymethods]
impl PyWindowFunction {
    fn ignore_nulls(&self) -> PyResult<Self> {
        self.inner
            .clone()
            .with_null_treatment(NullTreatment::IgnoreNulls, crate::config::DIALECT)
            .map(|inner| Self { inner })
            .map_err(|refusal| ConstructionError::new_err(refusal.into_message()))
    }

    fn respect_nulls(&self) -> PyResult<Self> {
        self.inner
            .clone()
            .with_null_treatment(NullTreatment::RespectNulls, crate::config::DIALECT)
            .map(|inner| Self { inner })
            .map_err(|refusal| ConstructionError::new_err(refusal.into_message()))
    }

    fn over(&self, window: &Bound<'_, PyAny>) -> PyResult<PyWindowed> {
        let call = match &self.inner {
            pgorm_bindings::WindowFunc::Plain(call) => WindowCall::Function(call.clone()),
            pgorm_bindings::WindowFunc::Value(call) => WindowCall::Value(call.clone()),
        };
        call.over(window)
    }

    fn __bool__(&self) -> PyResult<bool> {
        Err(ConstructionError::new_err(
            "SQL expressions cannot be tested as Python booleans",
        ))
    }

    fn __repr__(&self) -> &'static str {
        "WindowFunction(...)"
    }
}

/// PostgreSQL's general-purpose window functions with the argument counts
/// each takes, lowered into `Func::named` or `ValueWindowFunc` with arguments
/// bound or written as the caller built them.
#[pyfunction]
#[pyo3(signature = (name, *arguments))]
pub(crate) fn window_function(
    name: &str,
    arguments: &Bound<'_, PyTuple>,
) -> PyResult<PyWindowFunction> {
    let arguments = arguments
        .iter()
        .map(|argument| coerce(&argument).map(|argument| argument.inner))
        .collect::<PyResult<Vec<_>>>()?;
    pgorm_bindings::window_function(name, arguments, crate::config::DIALECT)
        .map(|inner| PyWindowFunction { inner })
        .map_err(|refusal| crate::UnsupportedCapabilityError::new_err(refusal.into_message()))
}
