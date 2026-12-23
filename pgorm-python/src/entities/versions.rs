//! The registered-entity updates that read a written row's two versions:
//! `UpdateOne::exec_returning_change` and `UpdateMany::exec_returning_changes`.
//! They are statement terminals, as in Rust, so no ActiveModel hook runs
//! around them; an insert's, its upserts' among them, are in `inserts`.

use std::sync::Arc;

use crate::panics::future_into_py;
use pgorm::pgorm_query::Condition;
use pyo3::{IntoPyObjectExt, exceptions::PyTypeError, prelude::*, types::PyList};

use pgorm_bindings::{
    entity::{Active, Assignment, EntityBackend, Model, VersionWrite, Versions},
    scope::Scoping,
};

use super::{PyActiveModel, PyEntityModel, input};
use crate::{
    errors::{ConstructionError, InternalError, Raise},
    execution::Executor,
    expressions::PyExpr,
    statements::condition,
    transactions::work::{Output, Work},
};

/// Each terminal's capability name and the Rust API it calls.
pub(crate) const TERMINALS: [(&str, &str); 2] = [
    (
        "entity.update.returning_change",
        "pgorm::Update::one, UpdateOne::exec_returning_change, pgorm::Change",
    ),
    (
        "entity.update_many.returning_changes",
        "pgorm::Update::many, UpdateMany::{col_expr, filter, exec_returning_changes}, Column::save_as",
    ),
];

// [spec:pgorm:req:bindings.entity-versions+3]
// [spec:pgorm:req:python.records+1]
/// A row as it was before a write and as the write left it: a registered
/// entity's two `EntityModel`s, a declared model's two `ModelRecord`s, or a
/// generated view's two models, each the record its write reads rows as.
#[pyclass(name = "Change", module = "pgorm", frozen, get_all, generic)]
#[derive(Debug)]
pub struct PyChange {
    old: Py<PyAny>,
    new: Py<PyAny>,
}

#[pymethods]
impl PyChange {
    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!("Change({})", self.new.bind(py).repr()?))
    }
}

// [spec:pgorm:req:bindings.entity-versions+3]
// [spec:pgorm:req:python.records+1]
/// What an upsert did with a row it wrote: `Inserted(model)`, or
/// `Updated(change)` for the row its `ON CONFLICT DO UPDATE` updated, the
/// rows the record its write reads rows as.
#[pyclass(name = "Upserted", module = "pgorm", frozen)]
#[derive(Debug)]
pub enum PyUpserted {
    Inserted { model: Py<PyAny> },
    Updated { change: Py<PyChange> },
}

#[pymethods]
impl PyUpserted {
    /// The row as the statement left it, whichever it did.
    #[pyo3(name = "into_model")]
    fn left(&self, py: Python<'_>) -> Py<PyAny> {
        match self {
            Self::Inserted { model } => model.clone_ref(py),
            Self::Updated { change } => change.get().new.clone_ref(py),
        }
    }

    /// `Upserted[M]` at run time, a `types.GenericAlias` as `Change[M]` is:
    /// PyO3 makes no enum generic itself.
    #[classmethod]
    fn __class_getitem__<'py>(
        cls: &Bound<'py, pyo3::types::PyType>,
        rows: &Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, PyAny>> {
        cls.py()
            .import("types")?
            .getattr("GenericAlias")?
            .call1((cls, rows))
    }
}

/// `_change(old, new)`: the `Change` a declared model's or a generated
/// view's write answers, of the records it reads rows as.
// [spec:pgorm:req:python.records+1]
#[pyfunction(name = "_change")]
pub(crate) fn make_change(old: Py<PyAny>, new: Py<PyAny>) -> PyChange {
    PyChange { old, new }
}

/// `_inserted(model)`: the `Upserted.Inserted` such a write answers.
// [spec:pgorm:req:python.records+1]
#[pyfunction(name = "_inserted")]
pub(crate) fn make_inserted(model: Py<PyAny>) -> PyUpserted {
    PyUpserted::Inserted { model }
}

/// `_updated(change)`: the `Upserted.Updated` such a write answers.
// [spec:pgorm:req:python.records+1]
#[pyfunction(name = "_updated")]
pub(crate) fn make_updated(change: Bound<'_, PyChange>) -> PyUpserted {
    PyUpserted::Updated {
        change: change.unbind(),
    }
}

pub(super) fn model(py: Python<'_>, inner: Model) -> PyResult<PyEntityModel> {
    let model = PyEntityModel { inner };
    model.validate(py)?;
    Ok(model)
}

fn change(py: Python<'_>, versions: Versions) -> PyResult<PyChange> {
    let old = versions
        .old
        .ok_or_else(|| InternalError::new_err("an updated row returned no old row"))?;
    Ok(PyChange {
        old: model(py, old)?.into_py_any(py)?,
        new: model(py, versions.new)?.into_py_any(py)?,
    })
}

pub(super) fn upserted(py: Python<'_>, versions: Versions) -> PyResult<PyUpserted> {
    Ok(match versions.old {
        None => PyUpserted::Inserted {
            model: model(py, versions.new)?.into_py_any(py)?,
        },
        Some(old) => PyUpserted::Updated {
            change: Py::new(
                py,
                PyChange {
                    old: model(py, old)?.into_py_any(py)?,
                    new: model(py, versions.new)?.into_py_any(py)?,
                },
            )?,
        },
    })
}

/// How the terminal answers: one change, or every change.
#[derive(Clone, Copy)]
enum Answer {
    Change,
    Changes,
}

fn run<'py>(
    py: Python<'py>,
    connection: &Bound<'_, PyAny>,
    entity: Arc<dyn EntityBackend>,
    write: VersionWrite,
    answer: Answer,
    cx: Arc<Scoping>,
) -> PyResult<Bound<'py, PyAny>> {
    let target = Executor::extract_writable(py, connection)?;
    future_into_py(py, async move {
        let work = Work::Versions(entity, Box::new(write), cx);
        let Output::Versions(rows) = target.run(work).await? else {
            return Err(InternalError::new_err("unexpected versioned write result"));
        };
        Python::attach(|py| match answer {
            Answer::Change => match rows.into_iter().next() {
                Some(row) => change(py, row)?.into_py_any(py),
                None => Err(InternalError::new_err("an update by key returned no row")),
            },
            Answer::Changes => {
                let changes = rows
                    .into_iter()
                    .map(|row| change(py, row))
                    .collect::<PyResult<Vec<_>>>()?;
                Ok(PyList::new(py, changes)?.into_any().unbind())
            }
        })
    })
}

/// An ActiveModel of this registration; another's is an argument of the
/// wrong type.
// [spec:pgorm:req:bindings.entity-writes+2]
pub(super) fn owned(entity: &Arc<dyn EntityBackend>, active: &PyActiveModel) -> PyResult<Active> {
    if active.inner.info().name != entity.info().name {
        return Err(PyTypeError::new_err(format!(
            "the ActiveModel is {}'s, not {}'s",
            active.inner.info().name,
            entity.info().name
        )));
    }
    Ok(active.inner.clone())
}

// [spec:pgorm:req:bindings.entity-versions+3]
/// `Entity::update(active)`: an update by the model's key.
#[pyclass(name = "EntityUpdate", module = "pgorm", frozen, from_py_object)]
#[derive(Clone, Debug)]
pub struct PyEntityUpdate {
    entity: Arc<dyn EntityBackend>,
    active: Active,
    cx: Arc<Scoping>,
}

impl PyEntityUpdate {
    pub(super) fn new(
        entity: Arc<dyn EntityBackend>,
        active: &PyActiveModel,
        cx: Arc<Scoping>,
    ) -> PyResult<Self> {
        let active = owned(&entity, active)?;
        entity.info().check_update_active(&active).py()?;
        Ok(Self { entity, active, cx })
    }
}

#[pymethods]
impl PyEntityUpdate {
    /// The row before and after the update. With nothing set it sends nothing
    /// and both versions are the row the key reads; a key matching no row is
    /// `DatabaseError`.
    fn returning_change<'py>(
        &self,
        py: Python<'py>,
        connection: &Bound<'_, PyAny>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let write = VersionWrite::Change(self.active.clone());
        let cx = self.cx.clone();
        run(
            py,
            connection,
            self.entity.clone(),
            write,
            Answer::Change,
            cx,
        )
    }

    // [spec:pgorm:req:python.truth-testing+5]
    fn __bool__(&self) -> PyResult<bool> {
        Err(ConstructionError::new_err(
            "entity writes cannot be tested as Python booleans",
        ))
    }
}

// [spec:pgorm:req:bindings.entity-versions+3]
/// `Entity::update_many()`: an update of every row its filters admit, which
/// runs only once `where` or `all_rows()` has said which rows those are.
#[pyclass(name = "EntityUpdateMany", module = "pgorm", frozen, from_py_object)]
#[derive(Clone, Debug)]
pub struct PyEntityUpdateMany {
    entity: Arc<dyn EntityBackend>,
    assignments: Vec<(String, Assignment)>,
    filter: Condition,
    guarded: bool,
    cx: Arc<Scoping>,
}

impl PyEntityUpdateMany {
    pub(super) fn new(entity: Arc<dyn EntityBackend>, cx: Arc<Scoping>) -> Self {
        Self {
            entity,
            assignments: Vec::new(),
            filter: Condition::all(),
            guarded: false,
            cx,
        }
    }
}

#[pymethods]
impl PyEntityUpdateMany {
    /// Set a column to a value, converted by the column's declared type and
    /// written through its `save_as`, or to an expression.
    fn set(&self, column: &Bound<'_, PyAny>, value: &Bound<'_, PyAny>) -> PyResult<Self> {
        let name = super::column::name(column, self.entity.info())?;
        self.entity.info().check_update_column(&name).py()?;
        let assignment = if let Ok(expression) = value.extract::<PyRef<'_, PyExpr>>() {
            Assignment::Expr(expression.inner.clone())
        } else {
            let value = input::coerce(self.entity.info().column(&name).py()?, value)?;
            Assignment::Value(value.rust_value().clone())
        };
        let mut next = self.clone();
        next.assignments.push((name, assignment));
        Ok(next)
    }

    fn r#where(&self, predicate: &Bound<'_, PyAny>) -> PyResult<Self> {
        let mut next = self.clone();
        next.filter = next.filter.add(condition(predicate)?);
        next.guarded = true;
        Ok(next)
    }

    /// Every row, said outright.
    fn all_rows(&self) -> Self {
        let mut next = self.clone();
        next.guarded = true;
        next
    }

    /// Every row the update changed, before and after, in the order the
    /// server returned them. An update with neither `where` nor `all_rows()`,
    /// and one setting nothing (Rust's `NothingToSet`), are refused before
    /// anything is sent.
    // [spec:pgorm:req:bindings.entity-versions+3]
    fn returning_changes<'py>(
        &self,
        py: Python<'py>,
        connection: &Bound<'_, PyAny>,
    ) -> PyResult<Bound<'py, PyAny>> {
        if !self.guarded {
            return Err(ConstructionError::new_err(
                "an update of many rows needs where(..) or all_rows() before it runs",
            ));
        }
        let write = VersionWrite::Changes(self.assignments.clone(), self.filter.clone());
        let cx = self.cx.clone();
        run(
            py,
            connection,
            self.entity.clone(),
            write,
            Answer::Changes,
            cx,
        )
    }

    fn __bool__(&self) -> PyResult<bool> {
        Err(ConstructionError::new_err(
            "entity writes cannot be tested as Python booleans",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entities::{PyActiveModel, PyEntityInsert, Registry};
    use crate::scopes::PyScopeContext;
    use crate::statements::PyConflict;
    use pgorm::pgorm_query::Value;

    mod scoped {
        use pgorm::entity::prelude::*;

        #[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Scope)]
        pub struct CompanyId(pub i64);

        #[derive(Clone, Debug, PartialEq, Eq, Entity)]
        #[pgorm(table_name = "note")]
        pub struct Model {
            #[pgorm(primary_key, auto_increment = false)]
            pub id: i64,
            #[pgorm(scope)]
            pub company_id: CompanyId,
            pub body: String,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {}
    }

    #[test]
    fn scope_updates_refuse_at_build() -> Result<(), String> {
        struct Refusals {
            setup_err: Option<String>,
            update_one: String,
            update_many: String,
            active_write: String,
            upsert: String,
        }

        fn produce() -> Refusals {
            let run = || -> PyResult<Refusals> {
                Python::initialize();
                Python::attach(|py| {
                    let mut registry = Registry::default();
                    registry.scope::<scoped::CompanyId>()?;
                    registry.scoped::<scoped::Entity>("app.Note")?;
                    let backend = registry.0.entities()["app.Note"].clone();
                    let scoping = backend
                        .info()
                        .scoping(
                            Some(
                                &pgorm_bindings::scope::Context::new(
                                    "CompanyId",
                                    vec![(
                                        "CompanyId".to_owned(),
                                        pgorm_bindings::scope::Holding::One(Value::from(1i64)),
                                    )],
                                )
                                .py()?,
                            ),
                            crate::config::DIALECT,
                        )
                        .py()?;
                    let bad_active = PyActiveModel {
                        inner: backend
                            .active()
                            .set("id", Value::from(1i64))
                            .py()?
                            .set("company_id", Value::from(2i64))
                            .py()?,
                    };
                    let update_one =
                        PyEntityUpdate::new(backend.clone(), &bad_active, scoping.clone())
                            .err()
                            .map(|e| e.to_string())
                            .unwrap_or_default();
                    let col_name = "company_id".into_pyobject(py)?.into_any();
                    let val = 2i64.into_pyobject(py)?.into_any();
                    let update_many = PyEntityUpdateMany::new(backend.clone(), scoping.clone())
                        .set(&col_name, &val)
                        .err()
                        .map(|e| e.to_string())
                        .unwrap_or_default();
                    let cx_obj = Py::new(
                        py,
                        PyScopeContext {
                            inner: pgorm_bindings::scope::Context::new(
                                "CompanyId",
                                vec![(
                                    "CompanyId".to_owned(),
                                    pgorm_bindings::scope::Holding::One(
                                        1i64.into_pyobject(py)?.into_any().unbind(),
                                    ),
                                )],
                            )
                            .py()?,
                        },
                    )?;
                    let dummy = py.None().into_bound(py);
                    let active_write = bad_active
                        .write(
                            py,
                            Some(cx_obj.get()),
                            &dummy,
                            pgorm_bindings::entity::Write::Update,
                        )
                        .err()
                        .map(|e| e.to_string())
                        .unwrap_or_default();
                    let ok_active = Py::new(
                        py,
                        PyActiveModel {
                            inner: backend
                                .active()
                                .set("id", Value::from(1i64))
                                .py()?
                                .set("body", Value::from("hi"))
                                .py()?,
                        },
                    )?;
                    let ins = PyEntityInsert::new(backend.clone(), ok_active.borrow(py), scoping)?;
                    let action = py
                        .get_type::<PyConflict>()
                        .call_method1("on", ("id",))?
                        .call_method1("update", ("company_id",))?;
                    let upsert = ins
                        .on_conflict(&action)
                        .err()
                        .map(|e| e.to_string())
                        .unwrap_or_default();
                    Ok(Refusals {
                        setup_err: None,
                        update_one,
                        update_many,
                        active_write,
                        upsert,
                    })
                })
            };
            run().unwrap_or_else(|e| Refusals {
                setup_err: Some(e.to_string()),
                update_one: String::new(),
                update_many: String::new(),
                active_write: String::new(),
                upsert: String::new(),
            })
        }

        fn verify(
            Refusals {
                setup_err,
                update_one,
                update_many,
                active_write,
                upsert,
            }: Refusals,
        ) -> Result<(), String> {
            if let Some(err) = setup_err {
                return Err(format!("setup failed: {err}"));
            }
            let expected =
                "`note`.`company_id` is written when its row is inserted and never changed";
            for (label, msg) in [
                ("update_one", update_one),
                ("update_many", update_many),
                ("active_write", active_write),
                ("upsert", upsert),
            ] {
                if !msg.contains(expected) {
                    return Err(format!("{label}: {msg}"));
                }
            }
            Ok(())
        }

        verify(produce())
    }
}
