use crate::errors::Raise as _;
use pgorm::personal::PurposeCheck;
use pgorm::pipeline as pl;
use pgorm_bindings::personal::check_statement_sql;
use pyo3::{exceptions::PyTypeError, prelude::*, types::PyTuple};

use pgorm_bindings::pipeline::{self as stages, BoundPipeline, Stage};

use super::{
    construct::integer,
    expression::PyPipelineExpr,
    ext::{PyGrouped, join_side, lock_strength, lock_wait, typed},
    scope::{self, callback},
    source::pipeline_source,
    window::{PyOver, plan},
};
use crate::{
    entities::PyEntity,
    errors::ConstructionError,
    execution::Executor,
    expressions::Compiled,
    results,
    schema::read_type,
    scopes::PyScopeContext,
    statements::{Join, PyLockStrength, PyLockWait},
};
use pgorm::pgorm_query::Name;

// [spec:pgorm:req:bindings.pipeline+1]
/// An immutable wrapper owning the real Rust Pipeline, including its bound values.
#[pyclass(name = "Pipeline", module = "pgorm.pipeline", frozen, from_py_object)]
#[derive(Clone, Debug)]
pub struct PyPipeline {
    pub inner: BoundPipeline,
    pub(crate) purpose: Option<PurposeCheck>,
}

impl PyPipeline {
    pub(crate) fn unlocked(inner: pl::Pipeline) -> Self {
        Self {
            inner: BoundPipeline::Unlocked(inner),
            purpose: None,
        }
    }

    pub(crate) fn with_purpose(inner: BoundPipeline, purpose: PurposeCheck) -> Self {
        Self {
            inner,
            purpose: Some(purpose),
        }
    }

    pub(crate) fn is_locked(&self) -> bool {
        self.inner.is_locked()
    }

    pub(crate) fn merged_purpose(&self, other: Option<&PurposeCheck>) -> Option<PurposeCheck> {
        match (&self.purpose, other) {
            (None, None) => None,
            (Some(a), None) => Some(a.clone()),
            (None, Some(b)) => Some(b.clone()),
            (Some(a), Some(b)) => {
                let mut merged = a.clone();
                merged.merge(b);
                Some(merged)
            }
        }
    }

    fn join_for_entity(
        &self,
        entity: &PyEntity,
        cx: &Bound<'_, PyAny>,
        plan: pgorm_bindings::pipeline::Plan,
        kind: Join,
    ) -> PyResult<Self> {
        let scoping =
            PyScopeContext::scoping(Some(PyScopeContext::read(cx)?.get()), entity.backend.info())?;
        let next = entity
            .backend
            .join_pipeline(self.inner.clone(), &scoping, join_side(kind), &plan)
            .py()?;
        let mut extra = None;
        if let Some(gate) = &entity.backend.info().gate {
            let mut purpose = PurposeCheck::new();
            purpose.record_shape(gate, scoping.as_ref(), None);
            extra = Some(purpose);
        }
        Ok(Self {
            inner: next,
            purpose: self.merged_purpose(extra.as_ref()),
        })
    }

    fn next(&self, inner: BoundPipeline) -> Self {
        Self {
            inner,
            purpose: self.purpose.clone(),
        }
    }
}

impl PyPipeline {
    pub(crate) fn compile(&self, terminal: &str) -> PyResult<Compiled> {
        let pipeline = match terminal {
            "all" => self.inner.clone(),
            "one" | "optional" => self.inner.clone().take(1),
            _ => return Err(PyTypeError::new_err("unknown pipeline terminal")),
        };
        let read_only = !pipeline.is_locked();
        let (sql, values) = pipeline
            .into_sql()
            .map_err(|error| ConstructionError::new_err(error.to_string()))?;
        pgorm_bindings::parameter_count(values.0.len()).py()?;
        if let Some(purpose) = &self.purpose {
            check_statement_sql(purpose, &sql).py()?;
        }
        Ok(Compiled::new(sql, values).with_read_only(read_only))
    }

    /// `Pipeline::all`, `one` or `one_opt`: the latter two compile with the
    /// `take 1` Rust appends, and every row decodes as a statement's does.
    // [spec:pgorm:req:bindings.pipeline-terminals+1]
    // [spec:pgorm:req:pipeline-ext.bindings]
    fn read<'py>(
        &self,
        py: Python<'py>,
        connection: &Bound<'_, PyAny>,
        terminal: &str,
    ) -> PyResult<Bound<'py, PyAny>> {
        let executor = if self.is_locked() {
            Executor::extract_writable(py, connection)?
        } else {
            Executor::extract(py, connection)?
        };
        let compiled = Py::new(py, self.compile(terminal)?)?
            .into_bound(py)
            .into_any();
        results::fetch(py, executor, &compiled, terminal)
    }
}

#[pymethods]
impl PyPipeline {
    #[new]
    fn new(source: &Bound<'_, PyAny>) -> PyResult<Self> {
        Ok(Self::unlocked(pipeline_source(source)?.pipeline()))
    }

    fn filter(&self, condition: &Bound<'_, PyAny>) -> PyResult<Self> {
        let plan = scope::plain(vec![PyPipelineExpr::coerce(condition)?])?;
        Ok(self.next(stages::filter(self.inner.clone(), plan).py()?))
    }

    fn filter_with(&self, function: &Bound<'_, PyAny>) -> PyResult<Self> {
        Ok(self.next(stages::filter(self.inner.clone(), callback(function, true)?).py()?))
    }

    #[pyo3(signature = (*columns))]
    fn derive(&self, columns: &Bound<'_, PyTuple>) -> PyResult<Self> {
        Ok(self.next(stages::list(self.inner.clone(), Stage::Derive, plan(columns)?).py()?))
    }

    fn derive_with(&self, function: &Bound<'_, PyAny>) -> PyResult<Self> {
        Ok(self.next(
            stages::list(
                self.inner.clone(),
                Stage::Derive,
                callback(function, false)?,
            )
            .py()?,
        ))
    }

    #[pyo3(signature = (*columns))]
    fn select(&self, columns: &Bound<'_, PyTuple>) -> PyResult<Self> {
        let next = self.next(stages::list(self.inner.clone(), Stage::Select, plan(columns)?).py()?);
        if next.purpose.is_some() {
            next.compile("all")?;
        }
        Ok(next)
    }

    fn select_with(&self, function: &Bound<'_, PyAny>) -> PyResult<Self> {
        let next = self.next(
            stages::list(
                self.inner.clone(),
                Stage::Select,
                callback(function, false)?,
            )
            .py()?,
        );
        if next.purpose.is_some() {
            next.compile("all")?;
        }
        Ok(next)
    }

    #[pyo3(signature = (*keys))]
    fn group(&self, keys: &Bound<'_, PyTuple>) -> PyResult<PyGrouped> {
        Ok(PyGrouped {
            inner: stages::group(self.inner.clone(), plan(keys)?).py()?,
            purpose: self.purpose.clone(),
        })
    }

    fn group_with(&self, function: &Bound<'_, PyAny>) -> PyResult<PyGrouped> {
        Ok(PyGrouped {
            inner: stages::group(self.inner.clone(), callback(function, false)?).py()?,
            purpose: self.purpose.clone(),
        })
    }

    #[pyo3(signature = (*columns, over))]
    fn window(&self, columns: &Bound<'_, PyTuple>, over: PyRef<'_, PyOver>) -> PyResult<Self> {
        Ok(self.next(
            stages::list(
                self.inner.clone(),
                Stage::Window(over.inner.clone()),
                plan(columns)?,
            )
            .py()?,
        ))
    }

    fn window_with(&self, over: PyRef<'_, PyOver>, function: &Bound<'_, PyAny>) -> PyResult<Self> {
        Ok(self.next(
            stages::list(
                self.inner.clone(),
                Stage::Window(over.inner.clone()),
                callback(function, false)?,
            )
            .py()?,
        ))
    }

    #[pyo3(signature = (*keys))]
    fn sort(&self, keys: &Bound<'_, PyTuple>) -> PyResult<Self> {
        Ok(self.next(stages::list(self.inner.clone(), Stage::Sort, plan(keys)?).py()?))
    }

    fn sort_with(&self, function: &Bound<'_, PyAny>) -> PyResult<Self> {
        Ok(self
            .next(stages::list(self.inner.clone(), Stage::Sort, callback(function, false)?).py()?))
    }

    fn take(&self, rows: &Bound<'_, PyAny>) -> PyResult<Self> {
        Ok(self.next(self.inner.clone().take(integer(rows)?)))
    }

    fn take_range(&self, start: &Bound<'_, PyAny>, end: &Bound<'_, PyAny>) -> PyResult<Self> {
        Ok(self.next(
            self.inner
                .clone()
                .take_range(integer(start)?..=integer(end)?),
        ))
    }

    #[pyo3(signature = (source, on, *, kind=Join::Inner))]
    fn join(&self, source: &Bound<'_, PyAny>, on: &Bound<'_, PyAny>, kind: Join) -> PyResult<Self> {
        let source = pipeline_source(source)?.source();
        let plan = scope::plain(vec![PyPipelineExpr::coerce(on)?])?;
        Ok(self.next(stages::join(self.inner.clone(), join_side(kind), source, plan).py()?))
    }

    #[pyo3(signature = (source, function, *, kind=Join::Inner))]
    fn join_with(
        &self,
        source: &Bound<'_, PyAny>,
        function: &Bound<'_, PyAny>,
        kind: Join,
    ) -> PyResult<Self> {
        let source = pipeline_source(source)?.source();
        let plan = callback(function, true)?;
        Ok(self.next(stages::join(self.inner.clone(), join_side(kind), source, plan).py()?))
    }

    /// Direct scoped join of a model or registered entity under `cx` without
    /// wrapping the right-hand side in a CTE (`Pipeline::join_for`).
    // [spec:pgorm:req:pipeline-ext.bindings]
    #[pyo3(signature = (cx, source, on, *, kind=Join::Inner))]
    fn join_for(
        &self,
        py: Python<'_>,
        cx: &Bound<'_, PyAny>,
        source: &Bound<'_, PyAny>,
        on: &Bound<'_, PyAny>,
        kind: Join,
    ) -> PyResult<Self> {
        if let Ok(entity) = source.extract::<PyRef<'_, PyEntity>>() {
            let plan = scope::plain(vec![PyPipelineExpr::coerce(on)?])?;
            return self.join_for_entity(&entity, cx, plan, kind);
        }
        Ok(typed(
            py,
            "join_for_model",
            (self.clone(), cx, source, on, kind, false),
        )?
        .extract::<Self>()?)
    }

    /// Direct scoped join with a `Binder` callback (`Pipeline::join_for_with`).
    // [spec:pgorm:req:pipeline-ext.bindings]
    #[pyo3(signature = (cx, source, function, *, kind=Join::Inner))]
    fn join_for_with(
        &self,
        py: Python<'_>,
        cx: &Bound<'_, PyAny>,
        source: &Bound<'_, PyAny>,
        function: &Bound<'_, PyAny>,
        kind: Join,
    ) -> PyResult<Self> {
        if let Ok(entity) = source.extract::<PyRef<'_, PyEntity>>() {
            let plan = callback(function, true)?;
            return self.join_for_entity(&entity, cx, plan, kind);
        }
        Ok(typed(
            py,
            "join_for_model",
            (self.clone(), cx, source, function, kind, true),
        )?
        .extract::<Self>()?)
    }

    fn append(&self, source: &Bound<'_, PyAny>) -> PyResult<Self> {
        Ok(self.next(self.inner.clone().append(pipeline_source(source)?.source())))
    }

    fn intersect(&self, source: &Bound<'_, PyAny>) -> PyResult<Self> {
        Ok(self.next(
            self.inner
                .clone()
                .intersect(pipeline_source(source)?.source()),
        ))
    }

    fn remove(&self, source: &Bound<'_, PyAny>) -> PyResult<Self> {
        Ok(self.next(self.inner.clone().remove(pipeline_source(source)?.source())))
    }

    fn distinct(&self) -> Self {
        self.next(self.inner.clone().distinct())
    }

    /// PostgreSQL `SELECT DISTINCT ON (<keys...>)`.
    // [spec:pgorm:req:pipeline-ext.bindings]
    #[pyo3(signature = (*keys))]
    fn distinct_on(&self, keys: &Bound<'_, PyTuple>) -> PyResult<Self> {
        Ok(self.next(stages::distinct_on(self.inner.clone(), plan(keys)?).py()?))
    }

    /// Recursive step (`WITH RECURSIVE`), passing a blank step pipeline to `function`.
    // [spec:pgorm:req:pipeline-ext.bindings]
    fn loop_step(&self, py: Python<'_>, function: &Bound<'_, PyAny>) -> PyResult<Self> {
        if !function.is_callable() {
            return Err(PyTypeError::new_err(
                "loop_step requires a synchronous callable",
            ));
        }
        let mut error: Option<PyErr> = None;
        let mut step_purpose: Option<PurposeCheck> = None;
        let next = self.inner.clone().loop_step(|empty| {
            let result: PyResult<pl::Pipeline> = (|| {
                let step_obj = Py::new(py, Self::unlocked(empty.clone()))?;
                let returned = function.call1((step_obj,))?;
                if returned.hasattr("__await__")? {
                    if returned.hasattr("close")? {
                        returned.call_method0("close")?;
                    }
                    return Err(PyTypeError::new_err(
                        "a loop_step function returns a Pipeline directly, never an awaitable",
                    ));
                }
                let built = returned.extract::<PyRef<'_, Self>>().map_err(|_| {
                    PyTypeError::new_err("loop_step callback must return a Pipeline")
                })?;
                step_purpose = built.purpose.clone();
                built.inner.clone().into_unlocked().py()
            })();
            match result {
                Ok(built) => built,
                Err(err) => {
                    error = Some(err);
                    empty
                }
            }
        });
        if let Some(err) = error {
            return Err(err);
        }
        Ok(Self {
            inner: next,
            purpose: self.merged_purpose(step_purpose.as_ref()),
        })
    }

    /// Row-level lock (`FOR UPDATE`, `FOR SHARE`, etc.) with optional `NOWAIT`
    /// or `SKIP LOCKED`; locked pipelines require a writable connection.
    // [spec:pgorm:req:pipeline-ext.bindings]
    #[pyo3(signature = (strength, *, wait=None))]
    fn lock(&self, strength: &PyLockStrength, wait: Option<&PyLockWait>) -> Self {
        self.next(
            self.inner
                .clone()
                .lock_with(lock_strength(strength), lock_wait(wait)),
        )
    }

    /// `FOR SHARE` row lock; requires a writable connection at execution.
    // [spec:pgorm:req:pipeline-ext.bindings]
    fn lock_shared(&self) -> Self {
        self.next(self.inner.clone().lock_shared())
    }

    /// `FOR UPDATE` row lock; requires a writable connection at execution.
    // [spec:pgorm:req:pipeline-ext.bindings]
    fn lock_exclusive(&self) -> Self {
        self.next(self.inner.clone().lock_exclusive())
    }

    // [spec:pgorm:req:bindings.pipeline-terminals+1]
    #[pyo3(signature = (*, terminal="all"))]
    fn inspect(&self, terminal: &str) -> PyResult<Compiled> {
        self.compile(terminal)
    }

    /// A registered source tuple's entities (`bindings.pipeline-sources`), or
    /// declared models' records, one model or more each restating a relation
    /// the pipeline read (`bindings.pipeline-models`).
    #[pyo3(signature = (selection, *models, qualifiers=None))]
    fn select_sources<'py>(
        &self,
        py: Python<'py>,
        selection: &Bound<'py, PyAny>,
        models: &Bound<'py, PyTuple>,
        qualifiers: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Bound<'py, PyAny>> {
        if let Ok(registered) = selection.extract::<PyRef<'_, super::PySourceSelection>>() {
            if !models.is_empty() {
                return Err(PyTypeError::new_err(
                    "select_sources takes one registered source tuple, or models alone",
                ));
            }
            return Ok(Py::new(py, registered.select(self, qualifiers)?)?
                .into_bound(py)
                .into_any());
        }
        if qualifiers.is_some_and(|value| !value.is_none()) {
            return Err(PyTypeError::new_err(
                "qualifiers name a registered source tuple's relations; a model is read by its own name or alias",
            ));
        }
        let mut sources = vec![selection.clone()];
        sources.extend(models.iter());
        typed(py, "select_models", (self.clone(), sources))
    }

    /// The rows staged as a model's records or a function's results, as
    /// Rust's `into_model::<M>` stages them (`bindings.pipeline-models`).
    // [spec:pgorm:req:bindings.pipeline-models+1]
    #[pyo3(name = "into_model")]
    fn staged_model<'py>(
        &self,
        py: Python<'py>,
        target: &Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, PyAny>> {
        typed(py, "into_model", (self.clone(), target))
    }

    /// The rows staged as tuples read by position, as Rust's `into_tuple`
    /// stages them (`bindings.pipeline-models`).
    // [spec:pgorm:req:bindings.pipeline-models+1]
    #[pyo3(name = "into_tuple")]
    fn staged_tuple<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        typed(py, "into_tuple", (self.clone(),))
    }

    /// pgorm's `select_described`: the projection of each declared model
    /// `sources` describes, its qualifier and each column with what it is
    /// read as where its record reads it cast: the column's casts, or a
    /// `TypeName` and whether the column is an array of it.
    // [spec:pgorm:req:bindings.pipeline-models+1]
    #[allow(clippy::type_complexity)]
    fn _select_described(
        &self,
        sources: Vec<(String, Vec<(String, Option<Bound<'_, PyAny>>, bool)>)>,
    ) -> PyResult<Self> {
        let mut described = Vec::with_capacity(sources.len());
        for (qualifier, columns) in sources {
            let mut source = pl::DescribedSource::new(Name::runtime(qualifier));
            for (column, read, array) in columns {
                source = source.column(Name::runtime(column), read_type(read.as_ref(), array)?);
            }
            described.push(source);
        }
        let inner = self
            .inner
            .clone()
            .select_described(described)
            .map_err(|error| ConstructionError::new_err(error.to_string()))?;
        let next = self.next(inner);
        if next.purpose.is_some() {
            next.compile("all")?;
        }
        Ok(next)
    }

    /// pgorm's `read_columns`: the pipeline compiled as a declared model's
    /// record reads it, each of `columns` its SQL name and what it is read
    /// as, as `_select_described` takes them.
    // [spec:pgorm:req:bindings.pipeline-models+1]
    fn _read_columns(
        &self,
        columns: Vec<(String, Option<Bound<'_, PyAny>>, bool)>,
    ) -> PyResult<Self> {
        let columns = columns
            .into_iter()
            .map(|(column, read, array)| Ok((column, read_type(read.as_ref(), array)?)))
            .collect::<PyResult<Vec<_>>>()?;
        let next = self.next(self.inner.clone().read_columns(columns));
        if next.purpose.is_some() {
            next.compile("all")?;
        }
        Ok(next)
    }

    fn all<'py>(
        &self,
        py: Python<'py>,
        connection: &Bound<'_, PyAny>,
    ) -> PyResult<Bound<'py, PyAny>> {
        self.read(py, connection, "all")
    }

    fn one<'py>(
        &self,
        py: Python<'py>,
        connection: &Bound<'_, PyAny>,
    ) -> PyResult<Bound<'py, PyAny>> {
        self.read(py, connection, "one")
    }

    fn optional<'py>(
        &self,
        py: Python<'py>,
        connection: &Bound<'_, PyAny>,
    ) -> PyResult<Bound<'py, PyAny>> {
        self.read(py, connection, "optional")
    }

    fn __bool__(&self) -> PyResult<bool> {
        Err(ConstructionError::new_err(
            "pipelines cannot be tested as Python booleans",
        ))
    }
}
