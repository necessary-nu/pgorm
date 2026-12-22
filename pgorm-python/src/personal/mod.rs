//! Thin PyO3 glue for personal and classified data declarations, first-party
//! and host-language regimes, statement gates and purpose limitation, record
//! masking, and the personal-data inventory (`python.personal-data`).
// [spec:pgorm:req:python.personal-data]

pub(crate) mod declare;
pub(crate) mod gate;
pub(crate) mod inventory;
pub(crate) mod regimes;
pub(crate) mod reports;

pub(crate) use declare::{
    PyActivityDef, PyCategoryDef, PyClassificationDef, PyColumnLink, PyErase, PyHoldDef, PyLevel,
    PyPeriod, PyRecipientDef, PyRetain, PySubjectDef,
};
pub(crate) use gate::{PyModelGate, parse_mask};
pub(crate) use inventory::PyInventory;
pub(crate) use reports::{PyDisclosure, PyPseudonymKey, PySubjectExport};

use pyo3::prelude::*;

pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<PySubjectDef>()?;
    module.add_class::<PyClassificationDef>()?;
    module.add_class::<PyLevel>()?;
    module.add_class::<PyRetain>()?;
    module.add_class::<PyPeriod>()?;
    module.add_class::<PyErase>()?;
    module.add_class::<PyColumnLink>()?;
    module.add_class::<PyRecipientDef>()?;
    module.add_class::<PyActivityDef>()?;
    module.add_class::<PyHoldDef>()?;
    module.add_class::<PyCategoryDef>()?;
    module.add_class::<PyModelGate>()?;
    module.add_class::<PyPseudonymKey>()?;
    module.add_class::<PyDisclosure>()?;
    module.add_class::<PySubjectExport>()?;
    module.add_class::<PyInventory>()?;

    module.add_function(wrap_pyfunction!(regimes::py_gdpr_recipient_facts, module)?)?;
    module.add_function(wrap_pyfunction!(regimes::py_gdpr_activity_facts, module)?)?;
    module.add_function(wrap_pyfunction!(regimes::py_gdpr_category_facts, module)?)?;
    module.add_function(wrap_pyfunction!(regimes::py_gdpr_hold_facts, module)?)?;
    module.add_function(wrap_pyfunction!(regimes::py_ccpa_recipient_facts, module)?)?;
    module.add_function(wrap_pyfunction!(regimes::py_ccpa_activity_facts, module)?)?;
    module.add_function(wrap_pyfunction!(regimes::py_ccpa_category_facts, module)?)?;
    module.add_function(wrap_pyfunction!(regimes::py_ccpa_hold_facts, module)?)?;
    module.add_function(wrap_pyfunction!(regimes::py_app_recipient_facts, module)?)?;
    module.add_function(wrap_pyfunction!(regimes::py_app_activity_facts, module)?)?;
    module.add_function(wrap_pyfunction!(regimes::py_app_category_facts, module)?)?;
    module.add_function(wrap_pyfunction!(regimes::py_app_hold_facts, module)?)?;
    module.add_function(wrap_pyfunction!(regimes::py_json_dumps, module)?)?;

    module.add_function(wrap_pyfunction!(gate::py_check_purpose_sql, module)?)?;
    module.add_function(wrap_pyfunction!(gate::py_format_record_text, module)?)?;

    module.add_function(wrap_pyfunction!(reports::py_gdpr_records, module)?)?;
    module.add_function(wrap_pyfunction!(
        reports::py_gdpr_processor_records,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(reports::py_gdpr_portable, module)?)?;
    module.add_function(wrap_pyfunction!(reports::py_ccpa_disclosures, module)?)?;
    module.add_function(wrap_pyfunction!(reports::py_app_policy_facts, module)?)?;
    Ok(())
}
