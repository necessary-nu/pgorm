//! PyO3 bridge for [`pgorm_bindings::SharedBudget`]: `_QueryBudget`,
//! `_BudgetExemption`, and `_BudgetReport`.
// [spec:pgorm:req:n-plus-one.budget.bindings]

use std::sync::Mutex;

use pgorm::metric::{BudgetExemptionGuard, BudgetReport};
use pgorm_bindings::{BudgetReportData, SharedBudget, parse_policy, policy_name};
use pyo3::{
    exceptions::PyTypeError,
    prelude::*,
    types::{PyDict, PyList},
};

use crate::{config::DIALECT, errors::Raise as _, metrics::Fingerprint};

fn extract_optional_int(value: Option<&Bound<'_, PyAny>>, name: &str) -> PyResult<Option<i64>> {
    let Some(val) = value else {
        return Ok(None);
    };
    if val.is_none() {
        return Ok(None);
    }
    if val.is_instance_of::<pyo3::types::PyBool>() {
        return Err(PyTypeError::new_err(format!(
            "{name} must be an int, not bool"
        )));
    }
    if !val.is_instance_of::<pyo3::types::PyInt>() {
        return Err(PyTypeError::new_err(format!("{name} must be an int")));
    }
    val.extract::<i64>().map(Some)
}

fn extract_required_int(value: &Bound<'_, PyAny>, name: &str) -> PyResult<i64> {
    if value.is_instance_of::<pyo3::types::PyBool>()
        || !value.is_instance_of::<pyo3::types::PyInt>()
    {
        return Err(PyTypeError::new_err(format!("{name} must be an int")));
    }
    value.extract::<i64>()
}

/// Native RAII exemption guard released explicitly on context-manager exit (or
/// on drop as a backstop).
#[pyclass(name = "_BudgetExemption", module = "pgorm._native")]
pub(crate) struct NativeBudgetExemption {
    guard: Mutex<Option<BudgetExemptionGuard>>,
}

#[pymethods]
impl NativeBudgetExemption {
    fn release(&self) {
        if let Ok(mut slot) = self.guard.lock() {
            drop(slot.take());
        }
    }
}

/// Native wrapper over [`BudgetReport`] exposing structured counts,
/// fingerprints, violations, and `assert_within`.
#[pyclass(name = "_BudgetReport", module = "pgorm._native", frozen)]
pub(crate) struct NativeBudgetReport {
    report: BudgetReport,
}

#[pymethods]
impl NativeBudgetReport {
    #[getter]
    fn total_queries(&self) -> usize {
        self.report.total_queries()
    }

    #[getter]
    fn fingerprints<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let data = BudgetReportData::from_report(&self.report);
        let items = PyList::empty(py);
        for (raw, summary) in self
            .report
            .per_fingerprint()
            .iter()
            .zip(data.fingerprints.iter())
        {
            let entry = PyDict::new(py);
            match raw.fingerprint {
                Some(fp) => entry.set_item("fingerprint", Fingerprint::new(fp))?,
                None => entry.set_item("fingerprint", py.None())?,
            }
            entry.set_item("sql_preview", &summary.sql_preview)?;
            entry.set_item("count", summary.count)?;
            items.append(entry)?;
        }
        Ok(items)
    }

    #[getter]
    fn violations<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let data = BudgetReportData::from_report(&self.report);
        let items = PyList::empty(py);
        for (raw, summary) in self.report.violations().iter().zip(data.violations.iter()) {
            let entry = PyDict::new(py);
            entry.set_item("kind", summary.kind)?;
            entry.set_item("observed", summary.observed)?;
            entry.set_item("limit", summary.limit)?;
            entry.set_item("operation", &summary.operation)?;
            match raw.fingerprint {
                Some(fp) => entry.set_item("fingerprint", Fingerprint::new(fp))?,
                None => entry.set_item("fingerprint", py.None())?,
            }
            entry.set_item("sql_preview", summary.sql_preview.as_deref())?;
            items.append(entry)?;
        }
        Ok(items)
    }

    #[pyo3(signature = (*, max_queries=None, max_repeated_fingerprint=None))]
    fn assert_within(
        &self,
        max_queries: Option<&Bound<'_, PyAny>>,
        max_repeated_fingerprint: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<()> {
        let max_q = pgorm_bindings::validate_limit(
            extract_optional_int(max_queries, "max_queries")?,
            "max_queries",
            DIALECT,
        )
        .py()?;
        let max_rep = pgorm_bindings::validate_limit(
            extract_optional_int(max_repeated_fingerprint, "max_repeated_fingerprint")?,
            "max_repeated_fingerprint",
            DIALECT,
        )
        .py()?;
        BudgetReportData::assert_within(&self.report, max_q, max_rep).py()
    }
}

/// Native wrapper over [`SharedBudget`] passed to pools, connections, and
/// transactions when a budget is attached for a scoped unit of work.
// [spec:pgorm:req:n-plus-one.budget.bindings]
#[pyclass(name = "_QueryBudget", module = "pgorm._native", frozen)]
#[derive(Debug, Clone)]
pub(crate) struct NativeQueryBudget {
    pub(crate) inner: SharedBudget,
}

#[pymethods]
impl NativeQueryBudget {
    #[new]
    #[pyo3(signature = (*, max_queries=None, max_repeated_fingerprint=None, policy="error"))]
    fn new(
        max_queries: Option<&Bound<'_, PyAny>>,
        max_repeated_fingerprint: Option<&Bound<'_, PyAny>>,
        policy: &str,
    ) -> PyResult<Self> {
        let policy = parse_policy(policy, DIALECT).py()?;
        let max_q = extract_optional_int(max_queries, "max_queries")?;
        let max_rep = extract_optional_int(max_repeated_fingerprint, "max_repeated_fingerprint")?;
        let inner = SharedBudget::new(policy, max_q, max_rep, DIALECT).py()?;
        Ok(Self { inner })
    }

    #[getter]
    fn policy(&self) -> &'static str {
        policy_name(self.inner.policy())
    }

    #[getter]
    fn max_queries(&self) -> Option<usize> {
        self.inner.max_queries()
    }

    #[getter]
    fn max_repeated_fingerprint(&self) -> Option<usize> {
        self.inner.max_repeated_fingerprint()
    }

    fn report(&self) -> NativeBudgetReport {
        NativeBudgetReport {
            report: self.inner.report(),
        }
    }

    #[pyo3(signature = (*, max_queries=None, max_repeated_fingerprint=None))]
    fn assert_within(
        &self,
        max_queries: Option<&Bound<'_, PyAny>>,
        max_repeated_fingerprint: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<()> {
        let max_q = extract_optional_int(max_queries, "max_queries")?;
        let max_rep = extract_optional_int(max_repeated_fingerprint, "max_repeated_fingerprint")?;
        self.inner.assert_within(max_q, max_rep, DIALECT).py()
    }

    fn allow_repeated(&self, max_repeated: &Bound<'_, PyAny>) -> PyResult<NativeBudgetExemption> {
        let value = extract_required_int(max_repeated, "max_repeated")?;
        let guard = self.inner.allow_repeated(value, DIALECT).py()?;
        Ok(NativeBudgetExemption {
            guard: Mutex::new(Some(guard)),
        })
    }

    #[pyo3(signature = (*, max_queries=None, max_repeated_fingerprint=None))]
    fn with_higher_budget(
        &self,
        max_queries: Option<&Bound<'_, PyAny>>,
        max_repeated_fingerprint: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<NativeBudgetExemption> {
        let max_q = extract_optional_int(max_queries, "max_queries")?;
        let max_rep = extract_optional_int(max_repeated_fingerprint, "max_repeated_fingerprint")?;
        let guard = self
            .inner
            .with_higher_budget(max_q, max_rep, DIALECT)
            .py()?;
        Ok(NativeBudgetExemption {
            guard: Mutex::new(Some(guard)),
        })
    }
}

pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<NativeQueryBudget>()?;
    module.add_class::<NativeBudgetExemption>()?;
    module.add_class::<NativeBudgetReport>()?;
    Ok(())
}
