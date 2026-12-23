//! Thin PyO3 wrapper around `pgorm_bindings::personal::BindingInventory` and
//! `BindingInventoryBuilder` (`bindings.personal-inventory`,
//! `python.personal-data`).
// [spec:pgorm:req:python.personal-data]

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use pgorm::pgorm_query::Value;
use pgorm_bindings::personal::{
    BindingInventory, BindingInventoryBuilder, BindingRegime, BuiltInRegime, Customer,
    pick_function_security,
};
use pgorm_bindings::scope::Context;
use pyo3::{
    exceptions::PyTypeError,
    prelude::*,
    types::{PyDict, PyString},
};
use serde_json::Value as Json;

use super::declare::{PyHoldDef, PyPeriod, PySubjectDef};
use super::gate::{collect_scope_tags, context_values};
use super::reports::{
    PyDisclosure, PyHostRegime, PyPseudonymKey, PySubjectExport, gap_to_json, serialize_report,
};
use crate::{
    config::DIALECT,
    entities::PyEntity,
    errors::{ConstructionError, Failure, InternalError, Raise},
    execution::Executor,
    panics::future_into_py,
    schema::{PyMigrationFile, model::shape_of_with_relations},
    scopes::PyScopeContext,
    transactions::work::{Output, PersonalWork, Work},
    values::Tag,
};

enum ChoiceOp {
    OptOut(String),
    OptIn(String),
    Restrict,
    Unrestrict,
}

fn parse_regime(item: &Bound<'_, PyAny>) -> PyResult<BindingRegime> {
    if let Ok(name) = item.cast::<PyString>() {
        let name = name.to_str()?;
        return match name {
            "gdpr" => Ok(BindingRegime::BuiltIn(BuiltInRegime::Gdpr)),
            "uk_gdpr" => Ok(BindingRegime::BuiltIn(BuiltInRegime::UkGdpr)),
            "ccpa" => Ok(BindingRegime::BuiltIn(BuiltInRegime::Ccpa)),
            "app" => Ok(BindingRegime::BuiltIn(BuiltInRegime::App)),
            other => Err(ConstructionError::new_err(format!(
                "unknown built-in regime {other:?}"
            ))),
        };
    }
    let name: String = item
        .getattr("name")
        .map_err(|_| {
            PyTypeError::new_err("a regime must be a built-in regime or a Regime subclass")
        })?
        .extract()?;
    Ok(BindingRegime::Host(Arc::new(PyHostRegime {
        name,
        obj: item.clone().unbind(),
    })))
}

fn run_json<'py>(
    py: Python<'py>,
    connection: &Bound<'_, PyAny>,
    work: PersonalWork,
) -> PyResult<Bound<'py, PyAny>> {
    let executor = Executor::extract(py, connection)?;
    future_into_py(py, async move {
        match executor.run(Work::Personal(work)).await? {
            Output::Json(text) => Ok(text),
            _ => Err(InternalError::new_err("unexpected personal-data result")),
        }
    })
}

fn run_json_writable<'py>(
    py: Python<'py>,
    connection: &Bound<'_, PyAny>,
    work: PersonalWork,
) -> PyResult<Bound<'py, PyAny>> {
    let executor = Executor::extract_writable(py, connection)?;
    future_into_py(py, async move {
        match executor.run(Work::Personal(work)).await? {
            Output::Json(text) => Ok(text),
            _ => Err(InternalError::new_err("unexpected personal-data result")),
        }
    })
}

fn run_export<'py>(
    py: Python<'py>,
    connection: &Bound<'_, PyAny>,
    work: PersonalWork,
) -> PyResult<Bound<'py, PyAny>> {
    let executor = Executor::extract(py, connection)?;
    future_into_py(py, async move {
        match executor.run(Work::Personal(work)).await? {
            Output::Export(export) => Ok(PySubjectExport { inner: *export }),
            _ => Err(InternalError::new_err(
                "unexpected personal-data export result",
            )),
        }
    })
}

/// Native personal-data inventory over declared models and registered Rust
/// entities, backed by [`BindingInventory`].
// [spec:pgorm:req:bindings.personal-inventory]
// [spec:pgorm:req:python.personal-data]
#[derive(Debug)]
#[pyclass(name = "_Inventory", module = "pgorm._native", frozen)]
pub struct PyInventory {
    pub(crate) inner: Arc<BindingInventory>,
    scope_tags: HashMap<String, Tag>,
}

impl PyInventory {
    fn do_export<'py>(
        &self,
        py: Python<'py>,
        conn: &Bound<'_, PyAny>,
        context: Option<Context<Value>>,
        subject_def: &PySubjectDef,
        value: &Bound<'_, PyAny>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let subject = subject_def.subject_value(value)?;
        let inv = self.inner.clone();
        run_export(
            py,
            conn,
            Box::new(move |db, secrets| {
                Box::pin(async move {
                    let export = match context.as_ref() {
                        Some(cx) => inv.export_for(db, cx, &subject, secrets).await?,
                        None => inv.export(db, &subject, secrets).await?,
                    };
                    Ok(Output::Export(Box::new(export)))
                })
            }),
        )
    }

    fn do_erase<'py>(
        &self,
        py: Python<'py>,
        conn: &Bound<'_, PyAny>,
        context: Option<Context<Value>>,
        subject_def: &PySubjectDef,
        value: &Bound<'_, PyAny>,
        key: Option<PyRef<'_, PyPseudonymKey>>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let subject = subject_def.subject_value(value)?;
        let key = key.map(|k| k.inner.clone());
        let inv = self.inner.clone();
        run_json_writable(
            py,
            conn,
            Box::new(move |db, secrets| {
                Box::pin(async move {
                    let report = match (context.as_ref(), key.as_deref()) {
                        (Some(cx), Some(k)) => {
                            inv.key(k).erase_for(db, cx, &subject, secrets).await?
                        }
                        (Some(cx), None) => inv.erase_for(db, cx, &subject, secrets).await?,
                        (None, Some(k)) => inv.key(k).erase(db, &subject, secrets).await?,
                        (None, None) => inv.erase(db, &subject, secrets).await?,
                    };
                    Ok(Output::Json(serialize_report!(&report)?))
                })
            }),
        )
    }

    fn do_sweep<'py>(
        &self,
        py: Python<'py>,
        conn: &Bound<'_, PyAny>,
        context: Option<Context<Value>>,
        batch: u32,
        key: Option<PyRef<'_, PyPseudonymKey>>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let key = key.map(|k| k.inner.clone());
        let inv = self.inner.clone();
        run_json_writable(
            py,
            conn,
            Box::new(move |db, secrets| {
                Box::pin(async move {
                    let report = match (context.as_ref(), key.as_deref()) {
                        (Some(cx), Some(k)) => inv.key(k).sweep_for(db, cx, batch, secrets).await?,
                        (Some(cx), None) => inv.sweep_for(db, cx, batch, secrets).await?,
                        (None, Some(k)) => inv.key(k).sweep(db, batch, secrets).await?,
                        (None, None) => inv.sweep(db, batch, secrets).await?,
                    };
                    Ok(Output::Json(serialize_report!(&report)?))
                })
            }),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn do_choice<'py>(
        &self,
        py: Python<'py>,
        conn: &Bound<'_, PyAny>,
        context: Option<Context<Value>>,
        subject_def: &PySubjectDef,
        value: &Bound<'_, PyAny>,
        op: ChoiceOp,
        statement: Option<String>,
        by: Option<String>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let subject = subject_def.subject_value(value)?;
        let inv = self.inner.clone();
        run_json_writable(
            py,
            conn,
            Box::new(move |db, secrets| {
                Box::pin(async move {
                    let report =
                        tokio::task::block_in_place(|| {
                            let handle = tokio::runtime::Handle::current();
                            let choice = inv.choice(statement.as_deref(), by.as_deref());
                            match (op, context.as_ref()) {
                                (ChoiceOp::OptOut(act), Some(cx)) => handle
                                    .block_on(choice.opt_out_for(db, cx, &subject, &act, secrets)),
                                (ChoiceOp::OptOut(act), None) => {
                                    handle.block_on(choice.opt_out(db, &subject, &act, secrets))
                                }
                                (ChoiceOp::OptIn(act), Some(cx)) => handle
                                    .block_on(choice.opt_in_for(db, cx, &subject, &act, secrets)),
                                (ChoiceOp::OptIn(act), None) => {
                                    handle.block_on(choice.opt_in(db, &subject, &act, secrets))
                                }
                                (ChoiceOp::Restrict, Some(cx)) => {
                                    handle.block_on(choice.restrict_for(db, cx, &subject, secrets))
                                }
                                (ChoiceOp::Restrict, None) => {
                                    handle.block_on(choice.restrict(db, &subject, secrets))
                                }
                                (ChoiceOp::Unrestrict, Some(cx)) => handle
                                    .block_on(choice.unrestrict_for(db, cx, &subject, secrets)),
                                (ChoiceOp::Unrestrict, None) => {
                                    handle.block_on(choice.unrestrict(db, &subject, secrets))
                                }
                            }
                        })?;
                    Ok(Output::Json(serialize_report!(&report)?))
                })
            }),
        )
    }

    fn do_disclose<'py>(
        &self,
        py: Python<'py>,
        conn: &Bound<'_, PyAny>,
        context: Option<Context<Value>>,
        subject_def: &PySubjectDef,
        value: &Bound<'_, PyAny>,
        disclosure: PyRef<'_, PyDisclosure>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let subject = subject_def.subject_value(value)?;
        let disclosure = disclosure.inner.clone();
        let inv = self.inner.clone();
        run_json_writable(
            py,
            conn,
            Box::new(move |db, secrets| {
                Box::pin(async move {
                    let record = match context.as_ref() {
                        Some(cx) => {
                            inv.disclose_for(db, cx, &subject, &disclosure, secrets)
                                .await?
                        }
                        None => inv.disclose(db, &subject, &disclosure, secrets).await?,
                    };
                    Ok(Output::Json(serialize_report!(&record)?))
                })
            }),
        )
    }

    fn do_recipients<'py>(
        &self,
        py: Python<'py>,
        conn: &Bound<'_, PyAny>,
        context: Option<Context<Value>>,
        subject_def: &PySubjectDef,
        value: &Bound<'_, PyAny>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let subject = subject_def.subject_value(value)?;
        let inv = self.inner.clone();
        run_json(
            py,
            conn,
            Box::new(move |db, secrets| {
                Box::pin(async move {
                    let result = match context.as_ref() {
                        Some(cx) => inv.recipients_for(db, cx, &subject, secrets).await?,
                        None => inv.recipients(db, &subject, secrets).await?,
                    };
                    Ok(Output::Json(serialize_report!(&result)?))
                })
            }),
        )
    }
}

#[pymethods]
impl PyInventory {
    #[new]
    #[pyo3(signature = (tables, *, regimes, context_label, context_scopes, functions, evidence_period, evidence_hold, pgcrypto_schema=None, restrictable=false, access_record=None))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        tables: Vec<Bound<'_, PyAny>>,
        regimes: Vec<Bound<'_, PyAny>>,
        context_label: Option<String>,
        context_scopes: Vec<String>,
        functions: Option<&str>,
        evidence_period: Option<PyRef<'_, PyPeriod>>,
        evidence_hold: Option<PyRef<'_, PyHoldDef>>,
        pgcrypto_schema: Option<String>,
        restrictable: bool,
        access_record: Option<String>,
    ) -> PyResult<Self> {
        let mut builder = BindingInventoryBuilder::new(DIALECT);
        let mut scope_tags = HashMap::new();
        for entry in &tables {
            if let Ok(entity) = entry.extract::<PyRef<'_, PyEntity>>() {
                let shape = entity.backend.table_shape();
                collect_scope_tags(&shape, &mut scope_tags);
                builder = builder.entity(&entity.backend);
            } else if let Ok((table_dict, rels)) =
                entry.extract::<(Bound<'_, PyDict>, Vec<Bound<'_, PyAny>>)>()
            {
                let shape = shape_of_with_relations(table_dict.as_any(), &rels, false)?;
                collect_scope_tags(&shape, &mut scope_tags);
                builder = builder.shape(shape);
            } else {
                return Err(PyTypeError::new_err(
                    "inventory tables must be declared Models or registered Entities",
                ));
            }
        }
        for regime in &regimes {
            builder = builder.regime(parse_regime(regime)?);
        }
        if let Some(label) = context_label {
            builder = builder.context(label, context_scopes);
        }
        if let Some(security) = functions {
            builder = builder.functions(pick_function_security(Some(security), DIALECT).py()?);
        }
        if let (Some(period), Some(hold)) = (evidence_period, evidence_hold) {
            builder = builder.evidence(period.inner, (*hold.inner).clone());
        }
        if let Some(schema) = pgcrypto_schema {
            builder = builder.pgcrypto_schema(schema);
        }
        if restrictable {
            builder = builder.restrictable();
        }
        if let Some(role) = access_record {
            builder = builder.access_record(role);
        }
        let inner = builder.build().py()?;
        Ok(Self {
            inner: Arc::new(inner),
            scope_tags,
        })
    }

    #[getter]
    fn digest(&self) -> String {
        self.inner.digest()
    }

    #[getter]
    fn regimes(&self) -> Vec<String> {
        self.inner
            .regimes()
            .into_iter()
            .map(str::to_owned)
            .collect()
    }

    #[getter]
    fn context_scopes(&self) -> Vec<String> {
        self.inner.context_scopes().to_vec()
    }

    fn completeness(&self) -> PyResult<String> {
        let gaps: Vec<Json> = self.inner.completeness().iter().map(gap_to_json).collect();
        serialize_report!(&gaps).py()
    }

    fn verify<'py>(&self, py: Python<'py>, conn: &Bound<'_, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        let inv = self.inner.clone();
        run_json(
            py,
            conn,
            Box::new(move |db, secrets| {
                Box::pin(async move {
                    let gaps = inv.verify(db, secrets).await?;
                    let payload: Vec<Json> = gaps.iter().map(gap_to_json).collect();
                    Ok(Output::Json(serialize_report!(&payload)?))
                })
            }),
        )
    }

    fn migration_file(&self, name: &str) -> PyMigrationFile {
        self.inner.migration_file(name).into()
    }

    fn anonymizer_file(&self, name: &str) -> PyMigrationFile {
        self.inner.anonymizer_file(name).into()
    }

    fn access_record_file(&self, name: &str) -> PyResult<PyMigrationFile> {
        Ok(self.inner.access_record_file(name).py()?.into())
    }

    fn check_frozen(&self, directory: PathBuf) -> PyResult<()> {
        self.inner.check_frozen(directory).py()
    }

    fn check_frozen_anonymizer(&self, directory: PathBuf) -> PyResult<()> {
        self.inner.check_frozen_anonymizer(directory).py()
    }

    fn check_frozen_access_record(&self, directory: PathBuf) -> PyResult<()> {
        self.inner.check_frozen_access_record(directory).py()
    }

    fn export<'py>(
        &self,
        py: Python<'py>,
        conn: &Bound<'_, PyAny>,
        subject_def: PyRef<'_, PySubjectDef>,
        value: &Bound<'_, PyAny>,
    ) -> PyResult<Bound<'py, PyAny>> {
        self.do_export(py, conn, None, &subject_def, value)
    }

    fn export_for<'py>(
        &self,
        py: Python<'py>,
        conn: &Bound<'_, PyAny>,
        cx: PyRef<'_, PyScopeContext>,
        subject_def: PyRef<'_, PySubjectDef>,
        value: &Bound<'_, PyAny>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let context = context_values(py, &cx, &self.scope_tags)?;
        self.do_export(py, conn, Some(context), &subject_def, value)
    }

    #[pyo3(signature = (conn, subject_def, value, key=None))]
    fn erase<'py>(
        &self,
        py: Python<'py>,
        conn: &Bound<'_, PyAny>,
        subject_def: PyRef<'_, PySubjectDef>,
        value: &Bound<'_, PyAny>,
        key: Option<PyRef<'_, PyPseudonymKey>>,
    ) -> PyResult<Bound<'py, PyAny>> {
        self.do_erase(py, conn, None, &subject_def, value, key)
    }

    #[pyo3(signature = (conn, cx, subject_def, value, key=None))]
    fn erase_for<'py>(
        &self,
        py: Python<'py>,
        conn: &Bound<'_, PyAny>,
        cx: PyRef<'_, PyScopeContext>,
        subject_def: PyRef<'_, PySubjectDef>,
        value: &Bound<'_, PyAny>,
        key: Option<PyRef<'_, PyPseudonymKey>>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let context = context_values(py, &cx, &self.scope_tags)?;
        self.do_erase(py, conn, Some(context), &subject_def, value, key)
    }

    #[pyo3(signature = (conn, batch, key=None))]
    fn sweep<'py>(
        &self,
        py: Python<'py>,
        conn: &Bound<'_, PyAny>,
        batch: u32,
        key: Option<PyRef<'_, PyPseudonymKey>>,
    ) -> PyResult<Bound<'py, PyAny>> {
        self.do_sweep(py, conn, None, batch, key)
    }

    #[pyo3(signature = (conn, cx, batch, key=None))]
    fn sweep_for<'py>(
        &self,
        py: Python<'py>,
        conn: &Bound<'_, PyAny>,
        cx: PyRef<'_, PyScopeContext>,
        batch: u32,
        key: Option<PyRef<'_, PyPseudonymKey>>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let context = context_values(py, &cx, &self.scope_tags)?;
        self.do_sweep(py, conn, Some(context), batch, key)
    }

    #[pyo3(signature = (conn, subject_def, value, activity, statement=None, by=None))]
    #[allow(clippy::too_many_arguments)]
    fn opt_out<'py>(
        &self,
        py: Python<'py>,
        conn: &Bound<'_, PyAny>,
        subject_def: PyRef<'_, PySubjectDef>,
        value: &Bound<'_, PyAny>,
        activity: String,
        statement: Option<String>,
        by: Option<String>,
    ) -> PyResult<Bound<'py, PyAny>> {
        self.do_choice(
            py,
            conn,
            None,
            &subject_def,
            value,
            ChoiceOp::OptOut(activity),
            statement,
            by,
        )
    }

    #[pyo3(signature = (conn, cx, subject_def, value, activity, statement=None, by=None))]
    #[allow(clippy::too_many_arguments)]
    fn opt_out_for<'py>(
        &self,
        py: Python<'py>,
        conn: &Bound<'_, PyAny>,
        cx: PyRef<'_, PyScopeContext>,
        subject_def: PyRef<'_, PySubjectDef>,
        value: &Bound<'_, PyAny>,
        activity: String,
        statement: Option<String>,
        by: Option<String>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let context = context_values(py, &cx, &self.scope_tags)?;
        self.do_choice(
            py,
            conn,
            Some(context),
            &subject_def,
            value,
            ChoiceOp::OptOut(activity),
            statement,
            by,
        )
    }

    #[pyo3(signature = (conn, subject_def, value, activity, statement=None, by=None))]
    #[allow(clippy::too_many_arguments)]
    fn opt_in<'py>(
        &self,
        py: Python<'py>,
        conn: &Bound<'_, PyAny>,
        subject_def: PyRef<'_, PySubjectDef>,
        value: &Bound<'_, PyAny>,
        activity: String,
        statement: Option<String>,
        by: Option<String>,
    ) -> PyResult<Bound<'py, PyAny>> {
        self.do_choice(
            py,
            conn,
            None,
            &subject_def,
            value,
            ChoiceOp::OptIn(activity),
            statement,
            by,
        )
    }

    #[pyo3(signature = (conn, cx, subject_def, value, activity, statement=None, by=None))]
    #[allow(clippy::too_many_arguments)]
    fn opt_in_for<'py>(
        &self,
        py: Python<'py>,
        conn: &Bound<'_, PyAny>,
        cx: PyRef<'_, PyScopeContext>,
        subject_def: PyRef<'_, PySubjectDef>,
        value: &Bound<'_, PyAny>,
        activity: String,
        statement: Option<String>,
        by: Option<String>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let context = context_values(py, &cx, &self.scope_tags)?;
        self.do_choice(
            py,
            conn,
            Some(context),
            &subject_def,
            value,
            ChoiceOp::OptIn(activity),
            statement,
            by,
        )
    }

    #[pyo3(signature = (conn, subject_def, value, statement=None, by=None))]
    fn restrict<'py>(
        &self,
        py: Python<'py>,
        conn: &Bound<'_, PyAny>,
        subject_def: PyRef<'_, PySubjectDef>,
        value: &Bound<'_, PyAny>,
        statement: Option<String>,
        by: Option<String>,
    ) -> PyResult<Bound<'py, PyAny>> {
        self.do_choice(
            py,
            conn,
            None,
            &subject_def,
            value,
            ChoiceOp::Restrict,
            statement,
            by,
        )
    }

    #[pyo3(signature = (conn, cx, subject_def, value, statement=None, by=None))]
    #[allow(clippy::too_many_arguments)]
    fn restrict_for<'py>(
        &self,
        py: Python<'py>,
        conn: &Bound<'_, PyAny>,
        cx: PyRef<'_, PyScopeContext>,
        subject_def: PyRef<'_, PySubjectDef>,
        value: &Bound<'_, PyAny>,
        statement: Option<String>,
        by: Option<String>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let context = context_values(py, &cx, &self.scope_tags)?;
        self.do_choice(
            py,
            conn,
            Some(context),
            &subject_def,
            value,
            ChoiceOp::Restrict,
            statement,
            by,
        )
    }

    #[pyo3(signature = (conn, subject_def, value, statement=None, by=None))]
    fn unrestrict<'py>(
        &self,
        py: Python<'py>,
        conn: &Bound<'_, PyAny>,
        subject_def: PyRef<'_, PySubjectDef>,
        value: &Bound<'_, PyAny>,
        statement: Option<String>,
        by: Option<String>,
    ) -> PyResult<Bound<'py, PyAny>> {
        self.do_choice(
            py,
            conn,
            None,
            &subject_def,
            value,
            ChoiceOp::Unrestrict,
            statement,
            by,
        )
    }

    #[pyo3(signature = (conn, cx, subject_def, value, statement=None, by=None))]
    #[allow(clippy::too_many_arguments)]
    fn unrestrict_for<'py>(
        &self,
        py: Python<'py>,
        conn: &Bound<'_, PyAny>,
        cx: PyRef<'_, PyScopeContext>,
        subject_def: PyRef<'_, PySubjectDef>,
        value: &Bound<'_, PyAny>,
        statement: Option<String>,
        by: Option<String>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let context = context_values(py, &cx, &self.scope_tags)?;
        self.do_choice(
            py,
            conn,
            Some(context),
            &subject_def,
            value,
            ChoiceOp::Unrestrict,
            statement,
            by,
        )
    }

    fn disclose<'py>(
        &self,
        py: Python<'py>,
        conn: &Bound<'_, PyAny>,
        subject_def: PyRef<'_, PySubjectDef>,
        value: &Bound<'_, PyAny>,
        disclosure: PyRef<'_, PyDisclosure>,
    ) -> PyResult<Bound<'py, PyAny>> {
        self.do_disclose(py, conn, None, &subject_def, value, disclosure)
    }

    fn disclose_for<'py>(
        &self,
        py: Python<'py>,
        conn: &Bound<'_, PyAny>,
        cx: PyRef<'_, PyScopeContext>,
        subject_def: PyRef<'_, PySubjectDef>,
        value: &Bound<'_, PyAny>,
        disclosure: PyRef<'_, PyDisclosure>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let context = context_values(py, &cx, &self.scope_tags)?;
        self.do_disclose(py, conn, Some(context), &subject_def, value, disclosure)
    }

    fn recipients<'py>(
        &self,
        py: Python<'py>,
        conn: &Bound<'_, PyAny>,
        subject_def: PyRef<'_, PySubjectDef>,
        value: &Bound<'_, PyAny>,
    ) -> PyResult<Bound<'py, PyAny>> {
        self.do_recipients(py, conn, None, &subject_def, value)
    }

    fn recipients_for<'py>(
        &self,
        py: Python<'py>,
        conn: &Bound<'_, PyAny>,
        cx: PyRef<'_, PyScopeContext>,
        subject_def: PyRef<'_, PySubjectDef>,
        value: &Bound<'_, PyAny>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let context = context_values(py, &cx, &self.scope_tags)?;
        self.do_recipients(py, conn, Some(context), &subject_def, value)
    }

    fn export_scope<'py>(
        &self,
        py: Python<'py>,
        conn: &Bound<'_, PyAny>,
        cx: PyRef<'_, PyScopeContext>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let context = context_values(py, &cx, &self.scope_tags)?;
        let inv = self.inner.clone();
        run_json(
            py,
            conn,
            Box::new(move |db, secrets| {
                Box::pin(async move {
                    let export = inv.export_scope(db, &context, secrets).await?;
                    Ok(Output::Json(serialize_report!(&export)?))
                })
            }),
        )
    }

    #[pyo3(signature = (conn, cx, key=None))]
    fn dispose_scope<'py>(
        &self,
        py: Python<'py>,
        conn: &Bound<'_, PyAny>,
        cx: PyRef<'_, PyScopeContext>,
        key: Option<PyRef<'_, PyPseudonymKey>>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let context = context_values(py, &cx, &self.scope_tags)?;
        let key = key.map(|k| k.inner.clone());
        let inv = self.inner.clone();
        run_json_writable(
            py,
            conn,
            Box::new(move |db, secrets| {
                Box::pin(async move {
                    let report = match key.as_deref() {
                        Some(k) => inv.key(k).dispose_scope(db, &context, secrets).await?,
                        None => inv.dispose_scope(db, &context, secrets).await?,
                    };
                    Ok(Output::Json(serialize_report!(&report)?))
                })
            }),
        )
    }

    fn processor_report(
        &self,
        customers: Vec<(String, String, String)>,
    ) -> PyResult<(String, String)> {
        let customers: Vec<Customer> = customers
            .into_iter()
            .map(|(name, contact, context)| Customer::new(name, contact, context))
            .collect();
        let report = self.inner.processor_report(&customers);
        Ok((serialize_report!(&report).py()?, report.to_string()))
    }

    fn report(&self) -> PyResult<(String, String)> {
        let report = self.inner.report();
        Ok((serialize_report!(&report).py()?, report.to_string()))
    }
}
