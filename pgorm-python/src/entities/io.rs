use crate::panics::future_into_py;
use pyo3::{IntoPyObjectExt, prelude::*};

use pgorm_bindings::{
    entity::{Active, Read as Terminal, Select, Write, Written},
    scope::Scoping,
};
use std::sync::Arc;

use super::PyEntityModel;
use crate::{
    errors::{InternalError, Raise},
    execution::{Executor, listed},
    transactions::work::{Output, Work},
};

pub(crate) fn select<'py>(
    py: Python<'py>,
    connection: &Bound<'_, PyAny>,
    query: Select,
    terminal: Terminal,
) -> PyResult<Bound<'py, PyAny>> {
    let (sql, values) = query.compile(terminal);
    pgorm_bindings::parameter_count(values.0.len()).py()?;
    let target = Executor::extract(py, connection)?;
    if target.is_read_only()
        && !matches!(
            pgorm::sql_check::classify_sql(&sql),
            Ok(pgorm::sql_check::Effect::Reads)
        )
    {
        return Err(pyo3::exceptions::PyTypeError::new_err(
            "read-only connection cannot execute a query that writes or locks rows",
        ));
    }
    models_on(py, target, Work::Entity(query, terminal), terminal)
}

/// The models `work`, a read of a registration's, gives on `target`: a
/// list for `all`, and one or `None` otherwise.
pub(crate) fn models_on<'py>(
    py: Python<'py>,
    target: Executor,
    work: Work,
    terminal: Terminal,
) -> PyResult<Bound<'py, PyAny>> {
    listed(
        py,
        target,
        work,
        !matches!(terminal, Terminal::All),
        "entity",
        |output| match output {
            Output::Models(models) => Some(models),
            _ => None,
        },
        |py, inner| {
            let model = PyEntityModel { inner };
            model.validate(py)?;
            model.into_py_any(py)
        },
    )
}

pub(crate) fn write<'py>(
    py: Python<'py>,
    connection: &Bound<'_, PyAny>,
    active: Active,
    write: Write,
    cx: Arc<Scoping>,
) -> PyResult<Bound<'py, PyAny>> {
    let target = Executor::extract_writable(py, connection)?;
    future_into_py(py, async move {
        let Output::Written(result) = target.run(Work::Write(active, write, cx)).await? else {
            return Err(InternalError::new_err("unexpected model write result"));
        };
        Python::attach(|py| match result {
            Written::Count(count) => count.into_py_any(py),
            Written::Model(inner) => {
                let model = PyEntityModel { inner };
                model.validate(py)?;
                model.into_py_any(py)
            }
        })
    })
}
