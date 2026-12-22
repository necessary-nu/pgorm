//! Thin PyO3 wrappers around `pgorm_bindings::personal` first-party regime
//! fact parsers (`bindings.personal-regimes`, `python.personal-data`).
// [spec:pgorm:req:python.personal-data]

use pgorm_bindings::personal::{
    AppActivityInput, AppCategoryInput, AppHoldInput, AppRecipientInput, CcpaActivityInput,
    CcpaCategoryInput, CcpaHoldInput, CcpaRecipientInput, GdprActivityInput, GdprCategoryInput,
    GdprGroundInput, GdprHoldInput, GdprRecipientInput, app_activity_facts, app_category_facts,
    app_hold_facts, app_recipient_facts, ccpa_activity_facts, ccpa_category_facts, ccpa_hold_facts,
    ccpa_recipient_facts, gdpr_activity_facts, gdpr_category_facts, gdpr_hold_facts,
    gdpr_recipient_facts,
};
use pyo3::{exceptions::PyTypeError, prelude::*};

use crate::{config::DIALECT, errors::Raise};

fn parse_gdpr_ground(
    kind: Option<String>,
    law: Option<String>,
) -> PyResult<Option<GdprGroundInput>> {
    match (kind, law) {
        (None, None) => Ok(None),
        (Some(k), None) => Ok(Some(GdprGroundInput::Kind(k))),
        (None, Some(l)) => Ok(Some(GdprGroundInput::AuthorisedByLaw(l))),
        (Some(_), Some(_)) => Err(PyTypeError::new_err(
            "a GDPR ground is either a bare choice or authorised_by_law(law), not both",
        )),
    }
}

#[pyfunction(name = "_gdpr_recipient_facts")]
#[pyo3(signature = (transfers, organisation, uk))]
pub(super) fn py_gdpr_recipient_facts(
    transfers: Vec<(String, String)>,
    organisation: Option<String>,
    uk: bool,
) -> PyResult<String> {
    gdpr_recipient_facts(
        &GdprRecipientInput {
            transfers,
            organisation,
        },
        uk,
        DIALECT,
    )
    .py()
}

#[pyfunction(name = "_gdpr_activity_facts")]
#[pyo3(signature = (basis, special, criminal_kind, criminal_law, direct_marketing, automated_kind, automated_law, restricted, uk))]
#[allow(clippy::too_many_arguments)]
pub(super) fn py_gdpr_activity_facts(
    basis: Option<String>,
    special: Option<String>,
    criminal_kind: Option<String>,
    criminal_law: Option<String>,
    direct_marketing: Option<bool>,
    automated_kind: Option<String>,
    automated_law: Option<String>,
    restricted: Option<String>,
    uk: bool,
) -> PyResult<String> {
    gdpr_activity_facts(
        &GdprActivityInput {
            basis,
            special,
            criminal: parse_gdpr_ground(criminal_kind, criminal_law)?,
            direct_marketing,
            automated: parse_gdpr_ground(automated_kind, automated_law)?,
            restricted,
        },
        uk,
        DIALECT,
    )
    .py()
}

#[pyfunction(name = "_gdpr_category_facts")]
#[pyo3(signature = (special, criminal))]
pub(super) fn py_gdpr_category_facts(special: Option<String>, criminal: bool) -> PyResult<String> {
    gdpr_category_facts(&GdprCategoryInput { special, criminal }, DIALECT).py()
}

#[pyfunction(name = "_gdpr_hold_facts")]
#[pyo3(signature = (ground))]
pub(super) fn py_gdpr_hold_facts(ground: Option<String>) -> PyResult<String> {
    gdpr_hold_facts(&GdprHoldInput { ground }, DIALECT).py()
}

#[pyfunction(name = "_ccpa_recipient_facts")]
#[pyo3(signature = (kind))]
pub(super) fn py_ccpa_recipient_facts(kind: Option<String>) -> PyResult<String> {
    ccpa_recipient_facts(&CcpaRecipientInput { kind }, DIALECT).py()
}

#[pyfunction(name = "_ccpa_activity_facts")]
#[pyo3(signature = (business_purposes, commercial_purposes, sold, shared, sensitive_use, significant_decisions, appeal))]
pub(super) fn py_ccpa_activity_facts(
    business_purposes: Vec<String>,
    commercial_purposes: Vec<String>,
    sold: Option<bool>,
    shared: Option<bool>,
    sensitive_use: Option<String>,
    significant_decisions: Vec<(String, String)>,
    appeal: bool,
) -> PyResult<String> {
    ccpa_activity_facts(
        &CcpaActivityInput {
            business_purposes,
            commercial_purposes,
            sold,
            shared,
            sensitive_use,
            significant_decisions,
            appeal,
        },
        DIALECT,
    )
    .py()
}

#[pyfunction(name = "_ccpa_category_facts")]
#[pyo3(signature = (category, sensitive, retention_criteria))]
pub(super) fn py_ccpa_category_facts(
    category: Option<String>,
    sensitive: Option<String>,
    retention_criteria: Option<String>,
) -> PyResult<String> {
    ccpa_category_facts(
        &CcpaCategoryInput {
            category,
            sensitive,
            retention_criteria,
        },
        DIALECT,
    )
    .py()
}

#[pyfunction(name = "_ccpa_hold_facts")]
#[pyo3(signature = (exception))]
pub(super) fn py_ccpa_hold_facts(exception: Option<String>) -> PyResult<String> {
    ccpa_hold_facts(&CcpaHoldInput { exception }, DIALECT).py()
}

#[pyfunction(name = "_app_recipient_facts")]
#[pyo3(signature = (overseas))]
pub(super) fn py_app_recipient_facts(overseas: Vec<(String, String)>) -> PyResult<String> {
    app_recipient_facts(&AppRecipientInput { overseas }, DIALECT).py()
}

#[pyfunction(name = "_app_activity_facts")]
#[pyo3(signature = (purpose, expected_relation, direct_marketing))]
pub(super) fn py_app_activity_facts(
    purpose: Option<String>,
    expected_relation: Option<String>,
    direct_marketing: Option<bool>,
) -> PyResult<String> {
    app_activity_facts(
        &AppActivityInput {
            purpose,
            expected_relation,
            direct_marketing,
        },
        DIALECT,
    )
    .py()
}

#[pyfunction(name = "_app_category_facts")]
#[pyo3(signature = (sensitive, has_sensitive_collection, sensitive_collection_exception, collected_from))]
pub(super) fn py_app_category_facts(
    sensitive: Option<String>,
    has_sensitive_collection: bool,
    sensitive_collection_exception: Option<String>,
    collected_from: Option<String>,
) -> PyResult<String> {
    let sensitive_collection = match has_sensitive_collection {
        true => Some(sensitive_collection_exception),
        false => None,
    };
    app_category_facts(
        &AppCategoryInput {
            sensitive,
            sensitive_collection,
            collected_from,
        },
        DIALECT,
    )
    .py()
}

#[pyfunction(name = "_app_hold_facts")]
#[pyo3(signature = (reason))]
pub(super) fn py_app_hold_facts(reason: Option<String>) -> PyResult<String> {
    app_hold_facts(&AppHoldInput { reason }, DIALECT).py()
}

/// Serialize a Python JSON-compatible dict into a canonical JSON string for
/// custom host-language regime facts.
#[pyfunction(name = "_json_dumps")]
pub(super) fn py_json_dumps(py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<String> {
    let json = py.import("json")?;
    json.call_method1("dumps", (value,))?.extract()
}
