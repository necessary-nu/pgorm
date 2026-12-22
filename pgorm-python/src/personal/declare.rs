//! Thin PyO3 wrappers around `pgorm_bindings::personal` declaration builders
//! (`bindings.personal-data`, `python.personal-data`).
// [spec:pgorm:req:python.personal-data]

use std::collections::BTreeMap;
use std::sync::Arc;

use pgorm::pgorm_query::{ColumnType, Name, TableName};
use pgorm_bindings::personal::{
    ActivityDef, ActivitySpec, CategoryDef, ClassificationDef, ClassifiedCategorySpec, ColumnLink,
    Erase, HoldDef, HoldSpec, Level, Period, PersonalCategorySpec, RecipientDef, RecipientSpec,
    RegimeFacts, Retain, SubjectDef, SubjectSpec, SubjectValue, build_activity,
    build_classification, build_classified_category, build_hold, build_personal_category,
    build_recipient, build_subject, period, pick_erase, pick_gate, pick_recipient_kind,
    pick_retain, pick_source, pick_when_restricted, retain_for,
};
use pyo3::{prelude::*, types::PyDict};

use crate::{
    config::DIALECT,
    errors::{ConstructionError, Raise},
    schema,
    values::{PyValue, Tag, TagPy},
};

/// Native handle for a validated [`SubjectDef`], carrying its declared `Tag`
/// so subject values convert cleanly into [`SubjectValue`].
// [spec:pgorm:req:python.personal-data]
#[derive(Clone, Debug)]
#[pyclass(name = "_SubjectDef", module = "pgorm._native", frozen, from_py_object)]
pub struct PySubjectDef {
    pub(crate) inner: Arc<SubjectDef>,
    pub(crate) kind: Tag,
}

#[pymethods]
impl PySubjectDef {
    #[new]
    #[pyo3(signature = (name, kind, *, label=None, layer=None))]
    fn new(
        name: String,
        kind: &Bound<'_, PyAny>,
        label: Option<String>,
        layer: Option<String>,
    ) -> PyResult<Self> {
        let tag = Tag::parse(kind)?;
        let key_type: ColumnType = schema::model::column_type(&tag, None, None)?;
        let def = build_subject(SubjectSpec {
            name,
            key_type,
            label,
            layer,
        })
        .py()?;
        Ok(Self {
            inner: Arc::new(def),
            kind: tag,
        })
    }

    #[getter]
    fn name(&self) -> &str {
        self.inner.name()
    }

    #[getter]
    fn label(&self) -> &str {
        self.inner.label()
    }

    #[getter]
    fn layer(&self) -> &str {
        self.inner.layer()
    }

    #[getter]
    fn key_type(&self) -> String {
        self.inner.key_type().to_sql_string()
    }
}

impl PySubjectDef {
    pub(crate) fn subject_value(&self, value: &Bound<'_, PyAny>) -> PyResult<SubjectValue> {
        if value.is_none() {
            return Err(ConstructionError::new_err(format!(
                "a `{}` subject value cannot be None",
                self.inner.name()
            )));
        }
        let converted = if let Ok(v) = value.extract::<PyRef<'_, PyValue>>() {
            v.rust_value().clone()
        } else {
            PyValue::convert(value, self.kind.clone())?
                .rust_value()
                .clone()
        };
        Ok(SubjectValue::new(self.inner.name(), converted))
    }
}

/// Native handle for one level in a validated [`ClassificationDef`].
// [spec:pgorm:req:python.personal-data]
#[derive(Clone, Debug)]
#[pyclass(name = "_Level", module = "pgorm._native", frozen, from_py_object)]
pub struct PyLevel {
    pub(crate) inner: Level,
}

#[pymethods]
impl PyLevel {
    #[getter]
    fn scheme(&self) -> &str {
        self.inner.scheme().name()
    }

    #[getter]
    fn name(&self) -> &str {
        self.inner.name()
    }

    #[getter]
    fn label(&self) -> &str {
        self.inner.label()
    }

    #[getter]
    fn rank(&self) -> usize {
        self.inner.rank()
    }
}

/// Native handle for a validated [`ClassificationDef`].
// [spec:pgorm:req:python.personal-data]
#[derive(Clone, Debug)]
#[pyclass(
    name = "_ClassificationDef",
    module = "pgorm._native",
    frozen,
    from_py_object
)]
pub struct PyClassificationDef {
    pub(crate) inner: Arc<ClassificationDef>,
}

#[pymethods]
impl PyClassificationDef {
    #[new]
    fn new(name: String, levels: Vec<(String, Option<String>)>) -> PyResult<Self> {
        let def = build_classification(name, levels).py()?;
        Ok(Self {
            inner: Arc::new(def),
        })
    }

    #[getter]
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn levels(&self) -> Vec<PyLevel> {
        (0..self.inner.levels().len())
            .filter_map(|rank| self.inner.level_at(rank).map(|inner| PyLevel { inner }))
            .collect()
    }
}

/// Native handle for a validated [`Retain`].
// [spec:pgorm:req:python.personal-data]
#[derive(Clone, Debug)]
#[pyclass(name = "_Retain", module = "pgorm._native", frozen, from_py_object)]
pub struct PyRetain {
    pub(crate) inner: Retain,
}

#[pymethods]
impl PyRetain {
    #[staticmethod]
    fn choice(value: &str, personal: bool) -> PyResult<Self> {
        Ok(Self {
            inner: pick_retain(Some(value), personal, DIALECT).py()?,
        })
    }

    #[staticmethod]
    #[pyo3(signature = (*, days=None, months=None, years=None, from_=None))]
    fn for_period(
        days: Option<u32>,
        months: Option<u32>,
        years: Option<u32>,
        from_: Option<String>,
    ) -> PyResult<Self> {
        Ok(Self {
            inner: retain_for(days, months, years, from_, DIALECT).py()?,
        })
    }
}

/// Native handle for a validated [`Period`] (used by `pgorm.personal.evidence`).
// [spec:pgorm:req:python.personal-data]
#[derive(Clone, Debug)]
#[pyclass(name = "_Period", module = "pgorm._native", frozen, from_py_object)]
pub struct PyPeriod {
    pub(crate) inner: Period,
}

#[pymethods]
impl PyPeriod {
    #[new]
    #[pyo3(signature = (*, days=None, months=None, years=None))]
    fn new(days: Option<u32>, months: Option<u32>, years: Option<u32>) -> PyResult<Self> {
        Ok(Self {
            inner: period(days, months, years, DIALECT).py()?,
        })
    }
}

/// Native handle for a validated [`Erase`].
// [spec:pgorm:req:python.personal-data]
#[derive(Clone, Debug)]
#[pyclass(name = "_Erase", module = "pgorm._native", frozen, from_py_object)]
pub struct PyErase {
    pub(crate) inner: Erase,
}

#[pymethods]
impl PyErase {
    #[staticmethod]
    fn choice(value: &str) -> PyResult<Self> {
        Ok(Self {
            inner: pick_erase(Some(value), DIALECT).py()?,
        })
    }

    #[staticmethod]
    fn replace(value: &Bound<'_, PyAny>) -> PyResult<Self> {
        if value.is_none() {
            return Err(ConstructionError::new_err(
                "replace(value) requires a non-None literal value; use Erase.Null to erase to NULL",
            ));
        }
        let val = PyValue::coerce(value)?;
        Ok(Self {
            inner: Erase::Replace(val.rust_value().clone()),
        })
    }
}

/// Native handle for a column's `of` link (`ColumnLink`).
// [spec:pgorm:req:python.personal-data]
#[derive(Clone, Debug)]
#[pyclass(name = "_ColumnLink", module = "pgorm._native", frozen, from_py_object)]
pub struct PyColumnLink {
    pub(crate) inner: ColumnLink,
}

#[pymethods]
impl PyColumnLink {
    #[staticmethod]
    fn column(name: String) -> Self {
        Self {
            inner: ColumnLink::Column(name),
        }
    }

    #[staticmethod]
    #[pyo3(signature = (table, schema=None))]
    fn via(table: String, schema: Option<String>) -> Self {
        let target = match schema {
            Some(schema) => TableName::SchemaTable(Name::runtime(schema), Name::runtime(table)),
            None => TableName::Table(Name::runtime(table)),
        };
        Self {
            inner: ColumnLink::Via(target),
        }
    }

    #[staticmethod]
    fn any_of(links: Vec<PyRef<'_, PyColumnLink>>) -> Self {
        Self {
            inner: ColumnLink::Any(links.iter().map(|link| link.inner.clone()).collect()),
        }
    }

    #[staticmethod]
    fn all_of(columns: Vec<String>) -> Self {
        Self {
            inner: ColumnLink::All(columns),
        }
    }
}

fn read_regime_facts(facts: Option<&Bound<'_, PyDict>>) -> PyResult<RegimeFacts> {
    let Some(dict) = facts else {
        return Ok(RegimeFacts::new());
    };
    let mut map = BTreeMap::new();
    for (k, v) in dict.iter() {
        let regime: String = k.extract()?;
        let json: String = v.extract()?;
        map.insert(regime, json);
    }
    let mut out = RegimeFacts::new();
    for (regime, json) in map {
        out = out.with(regime, json);
    }
    Ok(out)
}

/// Native handle for a validated [`RecipientDef`].
// [spec:pgorm:req:python.personal-data]
#[derive(Clone, Debug)]
#[pyclass(
    name = "_RecipientDef",
    module = "pgorm._native",
    frozen,
    from_py_object
)]
pub struct PyRecipientDef {
    pub(crate) inner: Arc<RecipientDef>,
}

#[pymethods]
impl PyRecipientDef {
    #[new]
    #[pyo3(signature = (name, *, kind, countries, label=None, facts=None))]
    fn new(
        name: String,
        kind: &str,
        countries: Vec<String>,
        label: Option<String>,
        facts: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Self> {
        let kind = pick_recipient_kind(Some(kind), DIALECT).py()?;
        let facts = read_regime_facts(facts)?;
        let def = build_recipient(RecipientSpec {
            name,
            label,
            kind,
            countries,
            facts,
        })
        .py()?;
        Ok(Self {
            inner: Arc::new(def),
        })
    }

    #[getter]
    fn name(&self) -> &str {
        self.inner.name()
    }

    #[getter]
    fn label(&self) -> &str {
        self.inner.label()
    }
}

/// Native handle for a validated [`ActivityDef`].
// [spec:pgorm:req:python.personal-data]
#[derive(Clone, Debug)]
#[pyclass(
    name = "_ActivityDef",
    module = "pgorm._native",
    frozen,
    from_py_object
)]
pub struct PyActivityDef {
    pub(crate) inner: Arc<ActivityDef>,
}

#[pymethods]
impl PyActivityDef {
    #[new]
    #[pyo3(signature = (name, *, purposes, recipients, gate, automated_decisions, when_restricted="stop", processor=false, label=None, facts=None))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        name: String,
        purposes: Vec<String>,
        recipients: Vec<PyRef<'_, PyRecipientDef>>,
        gate: &str,
        automated_decisions: Vec<String>,
        when_restricted: &str,
        processor: bool,
        label: Option<String>,
        facts: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Self> {
        let gate = pick_gate(Some(gate), DIALECT).py()?;
        let when_restricted = pick_when_restricted(Some(when_restricted), DIALECT).py()?;
        let facts = read_regime_facts(facts)?;
        let recipients = recipients.into_iter().map(|r| (*r.inner).clone()).collect();
        let def = build_activity(ActivitySpec {
            name,
            label,
            purposes,
            recipients,
            gate,
            automated_decisions,
            when_restricted,
            processor,
            facts,
        })
        .py()?;
        Ok(Self {
            inner: Arc::new(def),
        })
    }

    #[getter]
    fn name(&self) -> &str {
        self.inner.name()
    }

    #[getter]
    fn label(&self) -> &str {
        self.inner.label()
    }
}

/// Native handle for a validated [`HoldDef`].
// [spec:pgorm:req:python.personal-data]
#[derive(Clone, Debug)]
#[pyclass(name = "_HoldDef", module = "pgorm._native", frozen, from_py_object)]
pub struct PyHoldDef {
    pub(crate) inner: Arc<HoldDef>,
}

#[pymethods]
impl PyHoldDef {
    #[new]
    #[pyo3(signature = (name, *, label=None, facts=None))]
    fn new(
        name: String,
        label: Option<String>,
        facts: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Self> {
        let facts = read_regime_facts(facts)?;
        let def = build_hold(HoldSpec { name, label, facts }).py()?;
        Ok(Self {
            inner: Arc::new(def),
        })
    }

    #[getter]
    fn name(&self) -> &str {
        self.inner.name()
    }

    #[getter]
    fn label(&self) -> &str {
        self.inner.label()
    }
}

/// Native handle for a validated personal or classified [`CategoryDef`].
// [spec:pgorm:req:python.personal-data]
#[derive(Clone, Debug)]
#[pyclass(
    name = "_CategoryDef",
    module = "pgorm._native",
    frozen,
    from_py_object
)]
pub struct PyCategoryDef {
    pub(crate) inner: Arc<CategoryDef>,
}

#[pymethods]
impl PyCategoryDef {
    #[staticmethod]
    #[pyo3(signature = (name, *, activities, retain, erase, label=None, hold=None, level=None, source_choice=None, source_third_party=None, anon=None, facts=None))]
    #[allow(clippy::too_many_arguments)]
    fn personal(
        name: String,
        activities: Vec<PyRef<'_, PyActivityDef>>,
        retain: PyRef<'_, PyRetain>,
        erase: PyRef<'_, PyErase>,
        label: Option<String>,
        hold: Option<PyRef<'_, PyHoldDef>>,
        level: Option<PyRef<'_, PyLevel>>,
        source_choice: Option<&str>,
        source_third_party: Option<String>,
        anon: Option<String>,
        facts: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Self> {
        let source = pick_source(source_choice, source_third_party, DIALECT).py()?;
        let facts = read_regime_facts(facts)?;
        let activities = activities.into_iter().map(|a| (*a.inner).clone()).collect();
        let def = build_personal_category(PersonalCategorySpec {
            name,
            label,
            activities,
            retain: retain.inner.clone(),
            erase: erase.inner.clone(),
            hold: hold.map(|h| (*h.inner).clone()),
            level: level.map(|l| l.inner.clone()),
            source,
            anon,
            facts,
        })
        .py()?;
        Ok(Self {
            inner: Arc::new(def),
        })
    }

    #[staticmethod]
    #[pyo3(signature = (name, *, retain, erase, label=None, level=None, anon=None))]
    fn classified(
        name: String,
        retain: PyRef<'_, PyRetain>,
        erase: PyRef<'_, PyErase>,
        label: Option<String>,
        level: Option<PyRef<'_, PyLevel>>,
        anon: Option<String>,
    ) -> PyResult<Self> {
        let def = build_classified_category(ClassifiedCategorySpec {
            name,
            label,
            retain: retain.inner.clone(),
            erase: erase.inner.clone(),
            level: level.map(|l| l.inner.clone()),
            anon,
        })
        .py()?;
        Ok(Self {
            inner: Arc::new(def),
        })
    }

    #[getter]
    fn name(&self) -> &str {
        self.inner.name()
    }

    #[getter]
    fn label(&self) -> &str {
        self.inner.label()
    }

    #[getter]
    fn is_personal(&self) -> bool {
        self.inner.is_personal()
    }
}
