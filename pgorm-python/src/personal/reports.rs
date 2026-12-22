//! Thin PyO3 wrappers for `PseudonymKey`, `Disclosure`, `SubjectExport`,
//! `HostRegime`, gap serialization, and first-party regime reports
//! (`bindings.personal-inventory`, `bindings.personal-regimes`,
//! `python.personal-data`).
// [spec:pgorm:req:python.personal-data]

use std::fmt;
use std::sync::Arc;

use pgorm::personal::PseudonymKey;
use pgorm_bindings::personal::{
    Customer, Declaration, Disclosure, Gap, HostRegime, InventoryReport, SubjectExport,
    app_policy_facts, build_disclosure, ccpa_disclosures, gdpr_portable, gdpr_processor_records,
    gdpr_records, pseudonym_key,
};
use pyo3::{exceptions::PyTypeError, prelude::*, types::PyBytes};
use serde_json::{Value as Json, json};

use super::inventory::PyInventory;
use crate::{
    config::DIALECT,
    errors::{Failure, InternalError, Raise},
};

macro_rules! serialize_report {
    ($value:expr) => {
        serde_json::to_string($value)
            .map_err(|err| Failure::Internal(format!("report serialization failed: {err}")))
    };
}
pub(super) use serialize_report;

/// A 32-byte (or longer) pseudonymisation key for keyed `erase`, `sweep`, and
/// `dispose_scope` calls. Its `repr` and `str` never show its bytes, and
/// `json.dumps` refuses it.
// [spec:pgorm:req:bindings.personal-inventory]
// [spec:pgorm:req:python.personal-data]
#[derive(Debug)]
#[pyclass(name = "PseudonymKey", module = "pgorm.personal", frozen)]
pub struct PyPseudonymKey {
    pub(crate) inner: Arc<PseudonymKey>,
}

#[pymethods]
impl PyPseudonymKey {
    #[new]
    fn new(data: &Bound<'_, PyAny>) -> PyResult<Self> {
        let bytes: Vec<u8> = if let Ok(b) = data.cast::<PyBytes>() {
            b.as_bytes().to_vec()
        } else {
            data.extract::<Vec<u8>>()
                .map_err(|_| PyTypeError::new_err("PseudonymKey requires bytes"))?
        };
        let key = pseudonym_key(bytes).py()?;
        Ok(Self {
            inner: Arc::new(key),
        })
    }

    fn __repr__(&self) -> &'static str {
        "PseudonymKey(<redacted>)"
    }

    fn __str__(&self) -> &'static str {
        "PseudonymKey(<redacted>)"
    }
}

/// Native validated [`Disclosure`] handle.
// [spec:pgorm:req:bindings.personal-inventory]
#[derive(Clone, Debug)]
#[pyclass(name = "_Disclosure", module = "pgorm._native", frozen, from_py_object)]
pub struct PyDisclosure {
    pub(crate) inner: Disclosure,
}

#[pymethods]
impl PyDisclosure {
    #[new]
    #[pyo3(signature = (activity, recipient, categories, *, source=None, authority=None))]
    fn new(
        activity: &str,
        recipient: &str,
        categories: Vec<String>,
        source: Option<String>,
        authority: Option<String>,
    ) -> PyResult<Self> {
        let inner = build_disclosure(activity, recipient, categories, source, authority).py()?;
        Ok(Self { inner })
    }
}

/// Native opaque holder for a [`SubjectExport`] so `pgorm.gdpr.portable` runs
/// pgorm's own `pgorm_gdpr::portable` directly in Rust.
// [spec:pgorm:req:bindings.personal-regimes]
#[derive(Clone, Debug)]
#[pyclass(
    name = "_SubjectExport",
    module = "pgorm._native",
    frozen,
    from_py_object
)]
pub struct PySubjectExport {
    pub(crate) inner: SubjectExport,
}

#[pymethods]
impl PySubjectExport {
    fn to_json(&self) -> PyResult<String> {
        serde_json::to_string(&self.inner)
            .map_err(|err| InternalError::new_err(format!("export serialization failed: {err}")))
    }
}

/// Bridge from a Python `pgorm.personal.Regime` subclass into
/// `pgorm_bindings::personal::HostRegime`.
// [spec:pgorm:req:bindings.personal-regimes]
pub(super) struct PyHostRegime {
    pub(super) name: String,
    pub(super) obj: Py<PyAny>,
}

impl fmt::Debug for PyHostRegime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PyHostRegime")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl HostRegime for PyHostRegime {
    fn name(&self) -> &str {
        &self.name
    }

    fn read_facts(&self, declaration: Declaration<'_>, facts: &Json) -> Result<Json, Failure> {
        Python::attach(|py| {
            let py_json = py
                .import("json")
                .map_err(|err| Failure::Internal(err.to_string()))?;
            let raw =
                serde_json::to_string(facts).map_err(|err| Failure::Internal(err.to_string()))?;
            let py_facts = py_json
                .call_method1("loads", (raw,))
                .map_err(|err| Failure::Construction(err.to_string()))?;
            let decl_cls = py
                .import("pgorm.personal.regime")
                .and_then(|m| m.getattr("DeclarationInfo"))
                .map_err(|err| Failure::Internal(err.to_string()))?;
            let decl_label = match declaration {
                Declaration::Recipient(r) => r.label(),
                Declaration::Activity(a) => a.label(),
                Declaration::Category(c) => c.label(),
                Declaration::Hold(h) => h.label(),
            };
            let py_decl = decl_cls
                .call1((declaration.kind(), declaration.name(), decl_label))
                .map_err(|err| Failure::Internal(err.to_string()))?;
            let result = self
                .obj
                .bind(py)
                .call_method1("read_facts", (py_decl, py_facts))
                .map_err(|err| py_err_to_failure(py, err))?;
            let dumped: String = py_json
                .call_method1("dumps", (result,))
                .map_err(|err| py_err_to_failure(py, err))?
                .extract::<String>()
                .map_err(|err| Failure::Construction(err.to_string()))?;
            serde_json::from_str(&dumped)
                .map_err(|err| Failure::Construction(format!("regime facts invalid JSON: {err}")))
        })
    }

    fn check(&self, report: &InventoryReport) -> Result<(), Failure> {
        Python::attach(|py| {
            let raw =
                serde_json::to_string(report).map_err(|err| Failure::Internal(err.to_string()))?;
            let markdown = report.to_string();
            let reports_mod = py
                .import("pgorm.personal.reports")
                .map_err(|err| Failure::Internal(err.to_string()))?;
            let py_report = reports_mod
                .call_method1("_inventory_report_from_json", (raw, markdown))
                .map_err(|err| Failure::Internal(err.to_string()))?;
            self.obj
                .bind(py)
                .call_method1("check", (py_report,))
                .map_err(|err| py_err_to_failure(py, err))?;
            Ok(())
        })
    }
}

fn py_err_to_failure(py: Python<'_>, err: PyErr) -> Failure {
    let message = err
        .value(py)
        .str()
        .ok()
        .and_then(|s| s.extract::<String>().ok())
        .unwrap_or_else(|| err.to_string());
    Failure::Construction(message)
}

pub(super) fn gap_to_json(gap: &Gap) -> Json {
    let message = gap.to_string();
    match gap {
        Gap::Unreviewed { table, subjects } => json!({
            "kind": "unreviewed",
            "message": message,
            "table": table,
            "subjects": subjects,
        }),
        Gap::UntypedLink {
            table,
            relation,
            column,
            home,
            subject,
        } => json!({
            "kind": "untyped_link",
            "message": message,
            "table": table,
            "relation": relation,
            "column": column,
            "home": home,
            "subject": subject,
        }),
        Gap::Unlevelled { category, scheme } => json!({
            "kind": "unlevelled",
            "message": message,
            "category": category,
            "scheme": scheme,
        }),
        Gap::NoLayer { schema, current } => json!({
            "kind": "no_layer",
            "message": message,
            "schema": schema,
            "current": current,
        }),
        Gap::LayerDigest { frozen, current } => json!({
            "kind": "layer_digest",
            "message": message,
            "frozen": frozen,
            "current": current,
        }),
        Gap::UnlistedTable {
            table,
            constraint,
            home,
            subject,
        } => json!({
            "kind": "unlisted_table",
            "message": message,
            "table": table,
            "constraint": constraint,
            "home": home,
            "subject": subject,
        }),
        Gap::MissingColumn {
            table,
            column,
            category,
        } => json!({
            "kind": "missing_column",
            "message": message,
            "table": table,
            "column": column,
            "category": category,
        }),
        Gap::ColumnType {
            table,
            column,
            declared,
            found,
        } => json!({
            "kind": "column_type",
            "message": message,
            "table": table,
            "column": column,
            "declared": declared,
            "found": found,
        }),
        Gap::UndeclaredForeignKey {
            table,
            constraint,
            references,
            on_delete,
        } => json!({
            "kind": "undeclared_foreign_key",
            "message": message,
            "table": table,
            "constraint": constraint,
            "references": references,
            "on_delete": on_delete,
        }),
        Gap::ForeignKeyAction {
            table,
            constraint,
            references,
            declared,
            found,
        } => json!({
            "kind": "foreign_key_action",
            "message": message,
            "table": table,
            "constraint": constraint,
            "references": references,
            "declared": declared,
            "found": found,
        }),
        Gap::Pgcrypto { schema, found } => json!({
            "kind": "pgcrypto",
            "message": message,
            "schema": schema,
            "found": found,
        }),
        Gap::PgauditMissing { role } => json!({
            "kind": "pgaudit_missing",
            "message": message,
            "role": role,
        }),
        Gap::PgauditRole { role, found } => json!({
            "kind": "pgaudit_role",
            "message": message,
            "role": role,
            "found": found,
        }),
        Gap::AccessRecordRoleMissing { role } => json!({
            "kind": "access_record_role_missing",
            "message": message,
            "role": role,
        }),
        Gap::AccessRecordRoleCanLogin { role } => json!({
            "kind": "access_record_role_can_login",
            "message": message,
            "role": role,
        }),
        Gap::PgauditLogParameter => json!({
            "kind": "pgaudit_log_parameter",
            "message": message,
        }),
        _ => json!({
            "kind": "unknown",
            "message": message,
        }),
    }
}

#[pyfunction(name = "_gdpr_records")]
pub(super) fn py_gdpr_records(inventory: PyRef<'_, PyInventory>) -> PyResult<(String, String)> {
    let rendered = gdpr_records(&inventory.inner, DIALECT).py()?;
    Ok((
        serialize_report!(&rendered.json).py()?,
        rendered.report.to_string(),
    ))
}

#[pyfunction(name = "_gdpr_processor_records")]
pub(super) fn py_gdpr_processor_records(
    inventory: PyRef<'_, PyInventory>,
    customers: Vec<(String, String, String)>,
) -> PyResult<(String, String)> {
    let customers: Vec<Customer> = customers
        .into_iter()
        .map(|(name, contact, context)| Customer::new(name, contact, context))
        .collect();
    let rendered = gdpr_processor_records(&inventory.inner, &customers, DIALECT).py()?;
    Ok((
        serialize_report!(&rendered.json).py()?,
        rendered.report.to_string(),
    ))
}

#[pyfunction(name = "_gdpr_portable")]
pub(super) fn py_gdpr_portable(export: PyRef<'_, PySubjectExport>) -> PySubjectExport {
    PySubjectExport {
        inner: gdpr_portable(&export.inner),
    }
}

#[pyfunction(name = "_ccpa_disclosures")]
pub(super) fn py_ccpa_disclosures(inventory: PyRef<'_, PyInventory>) -> PyResult<(String, String)> {
    let rendered = ccpa_disclosures(&inventory.inner, DIALECT).py()?;
    Ok((
        serialize_report!(&rendered.json).py()?,
        rendered.report.to_string(),
    ))
}

#[pyfunction(name = "_app_policy_facts")]
pub(super) fn py_app_policy_facts(inventory: PyRef<'_, PyInventory>) -> PyResult<(String, String)> {
    let rendered = app_policy_facts(&inventory.inner, DIALECT).py()?;
    Ok((
        serialize_report!(&rendered.json).py()?,
        rendered.report.to_string(),
    ))
}
