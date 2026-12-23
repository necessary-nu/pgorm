//! Concrete SelectGraph registrations with the Rust slot and decode shape intact.

mod cursor;
mod io;
mod query;
mod registration;

pub use cursor::PyEntityGraphCursor;
pub use pgorm_bindings::entity::{GraphBindings, GraphSlots};
pub use query::PyEntityGraphQuery;

use crate::{
    errors::Raise,
    scopes::{PyScopeContext, registered},
};
use pgorm_bindings::entity::GraphBackend;
use pyo3::{exceptions::PyTypeError, prelude::*, types::PyString};
use std::sync::Arc;

#[derive(Clone, Debug)]
#[pyclass(name = "EntityGraph", module = "pgorm", frozen, from_py_object)]
pub struct PyEntityGraph {
    pub(crate) factory: Arc<dyn GraphBackend>,
}

fn read_aliases(aliases: Option<&Bound<'_, PyAny>>) -> PyResult<Option<Vec<String>>> {
    match aliases.filter(|value| !value.is_none()) {
        Some(value) if !value.is_instance_of::<PyString>() => {
            Some(value.extract::<Vec<String>>().map_err(|_| {
                PyTypeError::new_err("aliases require a sequence of joined-source names")
            })?)
            .map_or(Ok(None), |v| Ok(Some(v)))
        }
        Some(_) => Err(PyTypeError::new_err(
            "aliases require a sequence, not one string",
        )),
        None => Ok(None),
    }
}

#[pymethods]
impl PyEntityGraph {
    #[getter]
    fn name(&self) -> &str {
        &self.factory.info().name
    }

    #[getter]
    fn scopes(&self) -> Vec<&'static str> {
        self.factory.info().scopes()
    }

    fn describe<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        py.import("json")?
            .call_method1("loads", (self.factory.info().describe().to_string(),))
    }

    #[pyo3(signature = (*, aliases=None))]
    fn find(&self, aliases: Option<&Bound<'_, PyAny>>) -> PyResult<PyEntityGraphQuery> {
        let info = self.factory.info();
        let scoping = info.scoping(None).py()?;
        let aliases = info.aliases(read_aliases(aliases)?).py()?;
        Ok(PyEntityGraphQuery {
            inner: self.factory.find(aliases, &scoping),
        })
    }

    #[pyo3(signature = (cx, *, aliases=None))]
    fn find_for(
        &self,
        py: Python<'_>,
        cx: &Bound<'_, PyAny>,
        aliases: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<PyEntityGraphQuery> {
        let cx = PyScopeContext::read(cx)?;
        let info = self.factory.info();
        let values = registered(py, &cx.borrow().inner, &info.scope_list().get())?;
        let scoping = info.scoping(Some(&values)).py()?;
        let aliases = info.aliases(read_aliases(aliases)?).py()?;
        Ok(PyEntityGraphQuery {
            inner: self.factory.find(aliases, &scoping),
        })
    }
}

pub(crate) fn install(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<PyEntityGraph>()?;
    module.add_class::<PyEntityGraphQuery>()?;
    module.add_class::<PyEntityGraphCursor>()?;
    module.add_function(wrap_pyfunction!(registration::graph, module)?)?;
    Ok(())
}

pub(crate) fn capabilities() -> serde_json::Map<String, serde_json::Value> {
    [
        ("graph", "pgorm_python::entities::Registry::graph"),
        ("graphs", "pgorm_python::entities::Registry::graph"),
        ("graph.find", "application SelectGraph<E, S> factory"),
        ("graph.column", "pgorm::pgorm_query::Expr::col"),
        ("graph.where", "pgorm::QueryFilter"),
        ("graph.order_by", "pgorm::QueryOrder"),
        ("graph.inspect", "pgorm::Statement::build"),
        ("graph.all", "pgorm::SelectGraph<E, S>::all"),
        ("graph.optional", "pgorm::SelectGraph<E, S>::one_opt"),
        ("graph.cursor", "pgorm::SelectGraph<E, S>::cursor_by"),
        (
            "graph.cursor_by_on",
            "pgorm::SelectGraph<E, S>::cursor_by_on",
        ),
        (
            "graph.cursor.bounds",
            "pgorm::Cursor::{before,after,before_with,after_with,first,last,asc,desc}",
        ),
        ("graph.cursor.all", "pgorm::Cursor::all"),
        ("graph.cursor.inspect", "pgorm::Cursor::statement"),
        ("graph.stream", "pgorm::SelectGraph<E, S>::stream"),
        (
            "graph.all_grouped",
            "pgorm::SelectGraph<E, (Opt<F>,)>::all_grouped",
        ),
        ("graph.count", "pgorm::Paginate::count"),
        (
            "graph.paginate",
            "pgorm::Paginate::paginate, Paginator::{fetch_page,num_items_and_pages}",
        ),
    ]
    .into_iter()
    .map(|(name, api)| {
        (
            name.to_owned(),
            serde_json::json!({"rust_api":api, "features":[], "registration_required":true}),
        )
    })
    .collect()
}
