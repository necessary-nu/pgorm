//! `pgorm.Redacted`: an immutable generic wrapper around a secret value that
//! masks itself in `repr`, `str` and `format`, refuses `json.dumps`, and binds
//! into pgorm statements as `Value::Redacted`.

use pyo3::{basic::CompareOp, prelude::*};

/// A wrapper around a secret value that prints `<redacted>` in `repr`, `str`,
/// and formatted strings, refuses `json.dumps` with `TypeError`, and binds
/// into pgorm queries as `Value::Redacted` so errors and metrics scrub it.
#[pyclass(name = "Redacted", module = "pgorm", frozen, generic)]
#[derive(Debug)]
pub struct PyRedacted {
    pub(crate) inner: Py<PyAny>,
}

#[pymethods]
impl PyRedacted {
    #[new]
    fn new(value: Py<PyAny>) -> Self {
        Self { inner: value }
    }

    /// Return the wrapped value explicitly.
    fn expose(&self, py: Python<'_>) -> Py<PyAny> {
        self.inner.clone_ref(py)
    }

    fn __repr__(&self) -> &'static str {
        "<redacted>"
    }

    fn __str__(&self) -> &'static str {
        "<redacted>"
    }

    fn __format__(&self, spec: &str) -> &'static str {
        let _ = spec;
        "<redacted>"
    }

    fn __richcmp__(&self, other: &Bound<'_, PyAny>, op: CompareOp) -> PyResult<Py<PyAny>> {
        let py = other.py();
        let Ok(other) = other.cast::<Self>() else {
            return Ok(py.NotImplemented());
        };
        match op {
            CompareOp::Eq => {
                let equal = self.inner.bind(py).eq(other.get().inner.bind(py))?;
                Ok(equal.into_pyobject(py)?.to_owned().into_any().unbind())
            }
            CompareOp::Ne => {
                let equal = self.inner.bind(py).eq(other.get().inner.bind(py))?;
                Ok((!equal).into_pyobject(py)?.to_owned().into_any().unbind())
            }
            _ => Ok(py.NotImplemented()),
        }
    }

    fn __hash__(&self, py: Python<'_>) -> PyResult<isize> {
        self.inner.bind(py).hash()
    }
}
