//! Grouped pipelines, positional tuple reads, and lock/join conversions for
//! `pgorm.pipeline`.

use pgorm::personal::PurposeCheck;
use pgorm::pipeline as pl;
use pgorm_bindings::pipeline::{self as stages, BoundGrouped};
use pyo3::{prelude::*, types::PyTuple};

use super::{builder::PyPipeline, scope::callback, window::plan};
use crate::{
    errors::{ConstructionError, Raise as _},
    execution::Executor,
    results,
    statements::{Join, PyLockStrength, PyLockWait},
};

pub(crate) fn join_side(kind: Join) -> pl::JoinSide {
    match kind {
        Join::Inner => pl::JoinSide::Inner,
        Join::Left => pl::JoinSide::Left,
        Join::Right => pl::JoinSide::Right,
        Join::Full => pl::JoinSide::Full,
    }
}

pub(super) fn lock_strength(strength: &PyLockStrength) -> pl::LockStrength {
    match strength {
        PyLockStrength::Update => pl::LockStrength::Update,
        PyLockStrength::NoKeyUpdate => pl::LockStrength::NoKeyUpdate,
        PyLockStrength::Share => pl::LockStrength::Share,
        PyLockStrength::KeyShare => pl::LockStrength::KeyShare,
    }
}

pub(super) fn lock_wait(wait: Option<&PyLockWait>) -> pl::LockWait {
    match wait {
        None => pl::LockWait::Wait,
        Some(PyLockWait::Nowait) => pl::LockWait::NoWait,
        Some(PyLockWait::SkipLocked) => pl::LockWait::SkipLocked,
    }
}

/// The staged read `pgorm.pipeline` makes of `arguments` through its helper
/// `name`, which decodes the rows as records of the binding's models.
pub(super) fn typed<'py>(
    py: Python<'py>,
    name: &str,
    arguments: impl pyo3::call::PyCallArgs<'py>,
) -> PyResult<Bound<'py, PyAny>> {
    py.import("pgorm.pipeline._typed")?
        .getattr(name)?
        .call1(arguments)
}

/// The rows `statement` reads, each a tuple of its values in column order,
/// for a staged `into_tuple()` read.
// [spec:pgorm:req:bindings.pipeline-models+1]
#[pyfunction]
pub(super) fn pipeline_tuples<'py>(
    py: Python<'py>,
    connection: &Bound<'_, PyAny>,
    statement: &Bound<'_, PyAny>,
    terminal: &str,
) -> PyResult<Bound<'py, PyAny>> {
    let locked = statement
        .extract::<PyRef<'_, PyPipeline>>()
        .is_ok_and(|pipeline| pipeline.is_locked());
    let executor = if locked {
        Executor::extract_writable(py, connection)?
    } else {
        Executor::extract(py, connection)?
    };
    results::fetch_tuples(py, executor, statement, terminal)
}

#[pyclass(
    name = "PipelineGrouped",
    module = "pgorm.pipeline",
    frozen,
    from_py_object
)]
#[derive(Clone, Debug)]
pub struct PyGrouped {
    pub(super) inner: BoundGrouped,
    pub(super) purpose: Option<PurposeCheck>,
}

#[pymethods]
impl PyGrouped {
    #[pyo3(signature = (*columns))]
    fn aggregate(&self, columns: &Bound<'_, PyTuple>) -> PyResult<PyPipeline> {
        Ok(PyPipeline {
            inner: stages::aggregate(self.inner.clone(), plan(columns)?).py()?,
            purpose: self.purpose.clone(),
        })
    }

    fn aggregate_with(&self, function: &Bound<'_, PyAny>) -> PyResult<PyPipeline> {
        Ok(PyPipeline {
            inner: stages::aggregate(self.inner.clone(), callback(function, false)?).py()?,
            purpose: self.purpose.clone(),
        })
    }

    fn __bool__(&self) -> PyResult<bool> {
        Err(ConstructionError::new_err(
            "grouped pipelines require aggregation",
        ))
    }
}
