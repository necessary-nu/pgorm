//! Thin PyO3 wrappers around `pgorm_bindings::personal::ModelGate`,
//! `PurposeCheck`, `check_statement_sql`, and `format_record_text`
//! (`bindings.personal-gates`, `bindings.personal-masking`).
// [spec:pgorm:req:python.personal-data]

use std::collections::HashMap;

use pgorm::TableShape;
use pgorm::pgorm_query::{Name, Value};
use pgorm_bindings::personal::{Mask, ModelGate, check_statement_sql, format_record_text};
use pgorm_bindings::scope::{Context, Holding};
use pyo3::{exceptions::PyTypeError, prelude::*};

use crate::{
    config::DIALECT,
    errors::Raise,
    expressions::PyCondition,
    pipeline::PyPipeline,
    schema::model::shape_of_with_relations,
    scopes::PyScopeContext,
    values::{PyValue, Tag},
};

/// Convert a Python [`PyScopeContext`] into a Rust [`Context<Value>`], using
/// declared column [`Tag`]s for known scopes and falling back to
/// [`PyValue::coerce`] for any others, while preserving the context's
/// processing activity.
pub(crate) fn context_values(
    py: Python<'_>,
    cx: &PyScopeContext,
    scope_tags: &HashMap<String, Tag>,
) -> PyResult<Context<Value>> {
    let mut held = Vec::new();
    for (name, holding) in cx.inner.held() {
        let converted = match holding {
            Holding::Every => Holding::Every,
            Holding::One(obj) => {
                let bound = obj.bind(py);
                let val = if let Ok(v) = bound.extract::<PyRef<'_, PyValue>>() {
                    v.rust_value().clone()
                } else if let Some(tag) = scope_tags.get(name) {
                    PyValue::convert(bound, tag.clone())?.rust_value().clone()
                } else {
                    PyValue::coerce(bound)?.rust_value().clone()
                };
                Holding::One(val)
            }
        };
        held.push((name.to_owned(), converted));
    }
    Context::with_activity(cx.inner.label(), held, cx.inner.activity().cloned()).py()
}

/// Collect `scope_name -> Tag` from a set of [`TableShape`]s so scope values
/// convert to the exact SQL type their scope columns declare.
pub(crate) fn scope_tags_of_shapes(shapes: &[&TableShape]) -> HashMap<String, Tag> {
    let mut tags = HashMap::new();
    for shape in shapes {
        collect_scope_tags(shape, &mut tags);
    }
    tags
}

/// Collect `scope_name -> Tag` from one [`TableShape`] into `tags`.
pub(crate) fn collect_scope_tags(shape: &TableShape, tags: &mut HashMap<String, Tag>) {
    for scope in shape.scopes() {
        if let Some(col_name) = scope.column_name()
            && let Some(col) = shape
                .columns()
                .iter()
                .find(|c| c.name().to_string() == col_name)
            && let Some(tag) = Tag::of_column(col.def().get_column_type())
        {
            tags.entry(scope.scope_name().to_owned()).or_insert(tag);
        }
    }
}

/// Runtime gate and purpose-limitation helper for a declared model.
// [spec:pgorm:req:bindings.personal-gates]
// [spec:pgorm:req:python.personal-data]
#[derive(Clone, Debug)]
#[pyclass(name = "_ModelGate", module = "pgorm._native", frozen, from_py_object)]
pub struct PyModelGate {
    pub(crate) inner: ModelGate,
    pub(crate) scope_tags: HashMap<String, Tag>,
}

#[pymethods]
impl PyModelGate {
    /// Build a [`PyModelGate`] from a described model table, its belongs-to
    /// relations, and any `via` target models' `(table, relations)` pairs;
    /// returns `None` if the model is neither gated nor holds any personal
    /// column.
    #[staticmethod]
    #[pyo3(signature = (table, relations, via_targets))]
    fn of(
        table: &Bound<'_, PyAny>,
        relations: Vec<Bound<'_, PyAny>>,
        via_targets: Vec<(Bound<'_, PyAny>, Vec<Bound<'_, PyAny>>)>,
    ) -> PyResult<Option<Self>> {
        let shape = shape_of_with_relations(table, &relations, false)?;
        let mut via_shapes = Vec::with_capacity(via_targets.len());
        for (target_table, target_rels) in &via_targets {
            via_shapes.push(shape_of_with_relations(target_table, target_rels, false)?);
        }
        let via_refs: Vec<&TableShape> = via_shapes.iter().collect();
        let Some(inner) = ModelGate::new(&shape, &via_refs) else {
            return Ok(None);
        };
        let mut all_shapes: Vec<&TableShape> = Vec::with_capacity(1 + via_refs.len());
        all_shapes.push(&shape);
        all_shapes.extend(via_refs);
        let scope_tags = scope_tags_of_shapes(&all_shapes);
        Ok(Some(Self { inner, scope_tags }))
    }

    #[getter]
    fn is_gated(&self) -> bool {
        self.inner.is_gated()
    }

    /// Refuse if the model is gated and `cx` is `None`, has no activity, or
    /// its activity serves none of the model's categories.
    fn check_context(&self, cx: Option<PyRef<'_, PyScopeContext>>) -> PyResult<()> {
        self.inner
            .check_context(cx.as_deref().map(|c| &c.inner), DIALECT)
            .py()
    }

    /// Build the gate `Condition` for SELECT/UPDATE/DELETE on `qualifier`
    /// under `cx`.
    fn gate_condition(
        &self,
        py: Python<'_>,
        cx: Option<PyRef<'_, PyScopeContext>>,
        qualifier: &str,
    ) -> PyResult<Option<PyCondition>> {
        let converted = cx
            .as_deref()
            .map(|c| context_values(py, c, &self.scope_tags))
            .transpose()?;
        let cond = self
            .inner
            .gate_condition(converted.as_ref(), Name::runtime(qualifier), DIALECT)
            .py()?;
        Ok(cond.map(|inner| PyCondition { inner }))
    }

    /// Build the gate `ON` condition for joining this table under `cx`.
    fn join_condition(
        &self,
        py: Python<'_>,
        cx: Option<PyRef<'_, PyScopeContext>>,
        qualifier: &str,
    ) -> PyResult<Option<PyCondition>> {
        let converted = cx
            .as_deref()
            .map(|c| context_values(py, c, &self.scope_tags))
            .transpose()?;
        let cond = self
            .inner
            .join_condition(converted.as_ref(), Name::runtime(qualifier), DIALECT)
            .py()?;
        Ok(cond.map(|inner| PyCondition { inner }))
    }

    /// Apply this model's gate filter directly onto `pipeline` under `cx` and
    /// `qualifier`.
    fn filter_pipeline(
        &self,
        py: Python<'_>,
        pipeline: PyRef<'_, PyPipeline>,
        cx: Option<PyRef<'_, PyScopeContext>>,
        qualifier: &str,
    ) -> PyResult<PyPipeline> {
        let converted = cx
            .as_deref()
            .map(|c| context_values(py, c, &self.scope_tags))
            .transpose()?;
        let next = self
            .inner
            .filter_pipeline(
                pipeline.inner.clone().into_unlocked().py()?,
                converted.as_ref(),
                qualifier,
                DIALECT,
            )
            .py()?;
        let purpose = self.inner.purpose_check(
            converted.as_ref(),
            (qualifier != self.inner.table()).then(|| qualifier.to_owned()),
        );
        Ok(PyPipeline::with_purpose(
            pgorm_bindings::pipeline::BoundPipeline::Unlocked(next),
            purpose,
        ))
    }

    /// Join this gated model's table directly onto `pipeline` under `cx` and
    /// `qualifier` without wrapping the right-hand side in a CTE.
    // [spec:pgorm:req:pipeline-ext.bindings]
    #[pyo3(signature = (pipeline, table, on, kind, cx, qualifier, with_binder=false))]
    #[allow(clippy::too_many_arguments)]
    fn join_pipeline(
        &self,
        py: Python<'_>,
        pipeline: PyRef<'_, PyPipeline>,
        table: &Bound<'_, PyAny>,
        on: &Bound<'_, PyAny>,
        kind: crate::statements::Join,
        cx: Option<PyRef<'_, PyScopeContext>>,
        qualifier: &str,
        with_binder: bool,
    ) -> PyResult<PyPipeline> {
        let converted = cx
            .as_deref()
            .map(|c| context_values(py, c, &self.scope_tags))
            .transpose()?;
        let source = crate::pipeline::pipeline_source(table)?.source();
        let plan = crate::pipeline::join_plan(on, with_binder)?;
        let next = self
            .inner
            .join_pipeline(
                pipeline.inner.clone(),
                crate::pipeline::join_side(kind),
                source,
                plan,
                converted.as_ref(),
                qualifier,
                DIALECT,
            )
            .py()?;
        let purpose = self.inner.purpose_check(
            converted.as_ref(),
            (qualifier != self.inner.table()).then(|| qualifier.to_owned()),
        );
        Ok(PyPipeline {
            inner: next,
            purpose: pipeline.merged_purpose(Some(&purpose)),
        })
    }

    /// Refuse a whole-model read or write under `cx` when any personal column
    /// does not serve `cx`'s activity.
    fn check_whole_model(&self, cx: Option<PyRef<'_, PyScopeContext>>) -> PyResult<()> {
        self.inner
            .check_whole_model(cx.as_deref().map(|c| &c.inner))
            .py()
    }

    /// Refuse a statement touching `columns` (field or SQL column names) when
    /// any is personal and does not serve `cx`'s activity.
    fn check_columns(
        &self,
        cx: Option<PyRef<'_, PyScopeContext>>,
        columns: Vec<String>,
    ) -> PyResult<()> {
        let refs: Vec<&str> = columns.iter().map(String::as_str).collect();
        self.inner
            .check_columns(cx.as_deref().map(|c| &c.inner), &refs)
            .py()
    }
}

type PurposeEntry<'py> = (
    PyRef<'py, PyModelGate>,
    Option<String>,
    Option<PyRef<'py, PyScopeContext>>,
);

/// Check rendered `sql` against one or more `(gate, alias, cx)` entries using
/// pgorm's PostgreSQL 19 AST `PurposeCheck`.
// [spec:pgorm:req:bindings.personal-gates]
#[pyfunction(name = "_check_purpose_sql")]
pub(super) fn py_check_purpose_sql<'py>(
    py: Python<'py>,
    entries: Vec<PurposeEntry<'py>>,
    sql: &str,
) -> PyResult<()> {
    for (gate, alias, cx) in &entries {
        let Some(cx) = cx.as_deref() else {
            continue;
        };
        if cx.inner.activity().is_none() {
            continue;
        }
        let converted = context_values(py, cx, &gate.scope_tags)?;
        let check = gate.inner.purpose_check(Some(&converted), alias.clone());
        // Run per-entry check directly so every participating table's
        // disallowed columns are enforced against the full SQL AST.
        check_statement_sql(&check, sql).py()?;
    }
    Ok(())
}

/// Parse a mask string (`"personal"`, `"classified"`, `"redacted"`) into
/// [`Mask`].
pub(crate) fn parse_mask(name: &str) -> PyResult<Mask> {
    match name {
        "personal" => Ok(Mask::Personal),
        "classified" => Ok(Mask::Classified),
        "redacted" => Ok(Mask::Redacted),
        other => Err(PyTypeError::new_err(format!("unknown mask kind {other:?}"))),
    }
}

/// Format a record's `repr` text via `pgorm_bindings::personal::format_record_text`,
/// replacing personal/classified/redacted fields with `<personal>`, `<classified>`,
/// `<redacted>`.
// [spec:pgorm:req:bindings.personal-masking]
#[pyfunction(name = "_format_record_text")]
pub(super) fn py_format_record_text(
    type_name: &str,
    fields: Vec<(String, Option<String>, String)>,
) -> PyResult<String> {
    let parsed: Vec<(String, Option<Mask>, String)> = fields
        .into_iter()
        .map(|(name, mask, plain)| Ok((name, mask.as_deref().map(parse_mask).transpose()?, plain)))
        .collect::<PyResult<_>>()?;
    let refs: Vec<(&str, Option<Mask>, &str)> = parsed
        .iter()
        .map(|(name, mask, plain)| (name.as_str(), *mask, plain.as_str()))
        .collect();
    Ok(format_record_text(type_name, &refs, DIALECT))
}
