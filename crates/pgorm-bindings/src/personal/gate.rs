//! Statement gating, derived consent, restriction, and purpose limitation for
//! declared models (`TableShape`) and registered entities, decided once by
//! `pgorm-bindings` through pgorm's own `ShapeGate` and `PurposeCheck`.
// [spec:pgorm:req:bindings.personal-gates]

use pgorm::TableShape;
use pgorm::personal::{PurposeCheck, ShapeGate};
use pgorm::pgorm_query::{Condition, Name, Value};
use pgorm::pipeline::{Binder, Expr as PipelineExpr, Pipeline};

use crate::scope::{Context, Scoping};
use crate::{Dialect, Failure};

/// Refusal of a statement on gated `table` built without a context or under a
/// context holding no processing activity, worded as Rust's compile error
/// (`[spec:pgorm:req:bindings.personal-gates]`).
// [spec:pgorm:req:bindings.personal-gates]
pub fn gate_no_activity(table: &str, label: Option<&str>, dialect: Dialect) -> Failure {
    Failure::Construction(match label {
        Some(label) => format!(
            "`{table}` holds data whose processing a subject's choice gates, and `{label}` holds \
             no processing activity"
        ),
        None => format!(
            "`{table}` holds data whose processing a subject's choice gates, which a statement \
             taking no context does not hold: start from a `{}` form given a processing activity \
             or a context holding one: `{}(activity)`, `{}(cx, values)`, `{}(cx, values)`",
            dialect.option("_for"),
            dialect.option("find_for"),
            dialect.option("insert_for"),
            dialect.option("update_for"),
        ),
    })
}

/// Refusal of a join into gated `table` without a processing activity, worded
/// as Rust's `ScopeError::NoActivity`.
// [spec:pgorm:req:bindings.personal-gates]
pub fn ungated_join(table: &str, dialect: Dialect) -> Failure {
    Failure::Construction(format!(
        "`{table}` holds data whose processing a subject's choice gates; join it with a form \
         taking a context that holds an activity, such as `{}`",
        dialect.option("join_for"),
    ))
}

/// Runtime gate and purpose-limitation helper for a declared model's
/// [`TableShape`] (and any `via` target models it references).
// [spec:pgorm:req:bindings.personal-gates]
#[derive(Clone, Debug)]
pub struct ModelGate {
    inner: ShapeGate,
}

impl ModelGate {
    /// Collect gate and purpose metadata from `shape` and any `via` target
    /// shapes it references; `None` when `shape` is neither `gated` nor holds
    /// any personal column.
    pub fn new(shape: &TableShape, via_targets: &[&TableShape]) -> Option<Self> {
        ShapeGate::of_shape(shape, via_targets).map(|inner| Self { inner })
    }

    /// Whether the model is gated (`gated = true` or any personal category
    /// whose activities include an `opt_out` or `opt_in` gate).
    pub fn is_gated(&self) -> bool {
        self.inner.is_gated()
    }

    /// Bare table name.
    pub fn table(&self) -> &str {
        self.inner.table()
    }

    /// Refuse if the model is gated and `cx` is `None`, holds no processing
    /// activity, or its activity serves none of the model's personal
    /// categories.
    pub fn check_context<V>(
        &self,
        cx: Option<&Context<V>>,
        dialect: Dialect,
    ) -> Result<(), Failure> {
        if !self.is_gated() {
            return Ok(());
        }
        match cx {
            None => Err(gate_no_activity(self.table(), None, dialect)),
            Some(cx) => match cx.activity() {
                None => Err(gate_no_activity(self.table(), Some(cx.label()), dialect)),
                Some(activity) => self
                    .inner
                    .check_serves(activity)
                    .map_err(|err| Failure::Construction(err.to_string())),
            },
        }
    }

    /// Build the gate `Condition` for SELECT, UPDATE, or DELETE on `table`
    /// under `cx`, applying activity gates (`opt_out`/`opt_in`), derived
    /// consent (`source = derived` carrying `opt_in`), and restriction checks
    /// (unless `when_restricted = continue`), under `cx`'s scope values
    /// (`NULL` for `Every`).
    pub fn gate_condition(
        &self,
        cx: Option<&Context<Value>>,
        table: Name,
        dialect: Dialect,
    ) -> Result<Option<Condition>, Failure> {
        self.check_context(cx, dialect)?;
        let Some(cx) = cx else {
            return Ok(None);
        };
        let scoping = Scoping::from_context(cx);
        self.inner
            .gate_condition(&scoping, table)
            .map_err(|err| Failure::Construction(err.to_string()))
    }

    /// Build the gate `ON` condition for joining this table under `cx`,
    /// refusing plain joins or contexts without an activity when gated.
    pub fn join_condition(
        &self,
        cx: Option<&Context<Value>>,
        table: Name,
        dialect: Dialect,
    ) -> Result<Option<Condition>, Failure> {
        if self.is_gated() && cx.and_then(Context::activity).is_none() {
            return Err(ungated_join(self.table(), dialect));
        }
        let Some(cx) = cx else {
            return Ok(None);
        };
        let scoping = Scoping::from_context(cx);
        self.inner
            .gate_condition(&scoping, table)
            .map_err(|err| Failure::Construction(err.to_string()))
    }

    /// Build the gate filter stage for a pipeline over this table under
    /// `qualifier` and `cx`.
    pub fn gate_piped<'brand>(
        &self,
        cx: Option<&Context<Value>>,
        qualifier: &str,
        binder: &mut Binder<'brand>,
        dialect: Dialect,
    ) -> Result<Option<PipelineExpr<'brand>>, Failure> {
        self.check_context(cx, dialect)?;
        let Some(cx) = cx else {
            return Ok(None);
        };
        let scoping = Scoping::from_context(cx);
        self.inner
            .gate_piped(&scoping, qualifier, binder)
            .map_err(|err| Failure::Construction(err.to_string()))
    }

    /// Apply this table's gate filter directly onto `pipeline` under `cx` and
    /// `qualifier`, refusing missing/unserving activities or missing `via`
    /// scopes before anything is sent.
    pub fn filter_pipeline(
        &self,
        pipeline: Pipeline,
        cx: Option<&Context<Value>>,
        qualifier: &str,
        dialect: Dialect,
    ) -> Result<Pipeline, Failure> {
        self.check_context(cx, dialect)?;
        let Some(cx) = cx else {
            return Ok(pipeline);
        };
        let scoping = Scoping::from_context(cx);
        // Validate gate plan and `via` scopes before mutating the pipeline.
        let needs_gate = self
            .inner
            .gate_condition(&scoping, Name::runtime(qualifier))
            .map_err(|err| Failure::Construction(err.to_string()))?
            .is_some();
        if !needs_gate {
            return Ok(pipeline);
        }
        let inner = self.inner.clone();
        let qualifier = qualifier.to_owned();
        let mut refused: Option<Failure> = None;
        let filtered =
            pipeline.filter_with(
                |binder| match inner.gate_piped(&scoping, &qualifier, binder) {
                    Ok(Some(expr)) => expr,
                    Ok(None) => binder.bind(true),
                    Err(err) => {
                        refused = Some(Failure::Construction(err.to_string()));
                        binder.bind(false)
                    }
                },
            );
        if let Some(err) = refused {
            return Err(err);
        }
        Ok(filtered)
    }

    /// Join a gated table directly onto `pipeline` under `cx` and `qualifier`
    /// without wrapping the right-hand side in a CTE, ANDing the caller's `on`
    /// expression with this model's personal-data visibility gate predicate.
    // [spec:pgorm:req:pipeline-ext.bindings]
    pub fn join_pipeline(
        &self,
        pipeline: crate::pipeline::BoundPipeline,
        side: pgorm::pipeline::JoinSide,
        source: pgorm::pipeline::Source,
        plan: crate::pipeline::Plan,
        cx: Option<&Context<Value>>,
        qualifier: &str,
        dialect: Dialect,
    ) -> Result<crate::pipeline::BoundPipeline, Failure> {
        self.check_context(cx, dialect)?;
        let Some(cx) = cx else {
            return crate::pipeline::join(pipeline, side, source, plan);
        };
        let scoping = Scoping::from_context(cx);
        let needs_gate = self
            .inner
            .gate_condition(&scoping, Name::runtime(qualifier))
            .map_err(|err| Failure::Construction(err.to_string()))?
            .is_some();
        if !needs_gate {
            return crate::pipeline::join(pipeline, side, source, plan);
        }
        #[allow(clippy::too_many_arguments)]
        fn join_inner<L>(
            p: pgorm::pipeline::Pipeline<L>,
            side: pgorm::pipeline::JoinSide,
            source: pgorm::pipeline::Source,
            plan: &crate::pipeline::Plan,
            inner: &ShapeGate,
            scoping: &Scoping,
            qualifier: &str,
            refused: &mut Option<Failure>,
            failed: &mut bool,
        ) -> pgorm::pipeline::Pipeline<L> {
            use pgorm::pipeline::ExprOps as _;

            p.join_with(side, source, |binder| {
                let on = plan.lower_one(binder, failed);
                match inner.gate_piped(scoping, qualifier, binder) {
                    Ok(Some(gate_expr)) => on.and(gate_expr),
                    Ok(None) => on,
                    Err(err) => {
                        *refused = Some(Failure::Construction(err.to_string()));
                        on
                    }
                }
            })
        }

        let mut refused: Option<Failure> = None;
        let mut failed = false;
        let joined = match pipeline {
            crate::pipeline::BoundPipeline::Unlocked(p) => {
                crate::pipeline::BoundPipeline::Unlocked(join_inner(
                    p,
                    side,
                    source,
                    &plan,
                    &self.inner,
                    &scoping,
                    qualifier,
                    &mut refused,
                    &mut failed,
                ))
            }
            crate::pipeline::BoundPipeline::Locked(p) => {
                crate::pipeline::BoundPipeline::Locked(join_inner(
                    p,
                    side,
                    source,
                    &plan,
                    &self.inner,
                    &scoping,
                    qualifier,
                    &mut refused,
                    &mut failed,
                ))
            }
        };
        if let Some(err) = refused {
            return Err(err);
        }
        if failed {
            return Err(Failure::Internal(
                "a pipeline join condition could not be lowered".to_owned(),
            ));
        }
        Ok(joined)
    }

    /// Refuse a whole-model read or write under `cx` when `cx` holds an
    /// activity and any personal column of this table does not serve it.
    pub fn check_whole_model<V>(&self, cx: Option<&Context<V>>) -> Result<(), Failure> {
        if let Some(activity) = cx.and_then(Context::activity) {
            self.inner
                .check_whole_model(activity)
                .map_err(|err| Failure::Construction(err.to_string()))?;
        }
        Ok(())
    }

    /// Refuse a statement touching `columns` (projections, conditions,
    /// orderings, assignments) when any named column is personal and does not
    /// serve `cx`'s activity.
    pub fn check_columns<V>(
        &self,
        cx: Option<&Context<V>>,
        columns: &[&str],
    ) -> Result<(), Failure> {
        if let Some(activity) = cx.and_then(Context::activity) {
            self.inner
                .check_columns(activity, columns)
                .map_err(|err| Failure::Construction(err.to_string()))?;
        }
        Ok(())
    }

    /// Build a [`PurposeCheck`] recording this table's disallowed personal
    /// columns under `cx` (read under optional `alias`), for checking rendered
    /// SQL with [`check_statement_sql`].
    pub fn purpose_check(
        &self,
        cx: Option<&Context<Value>>,
        alias: Option<String>,
    ) -> PurposeCheck {
        let mut check = PurposeCheck::new();
        if let Some(cx) = cx {
            let scoping = Scoping::from_context(cx);
            check.record_shape(&self.inner, &scoping, alias);
        }
        check
    }
}

/// Check rendered SQL text against `check` using pgorm's PostgreSQL 19
/// parser (`PurposeCheck`), refusing any projection, condition, ordering,
/// grouping, join condition, written column, conflict clause, or `RETURNING`
/// referencing a disallowed personal column while skipping pgorm's internal
/// `_pgorm_gate` / `_pgorm_via` subqueries.
// [spec:pgorm:req:bindings.personal-gates]
pub fn check_statement_sql(check: &PurposeCheck, sql: &str) -> Result<(), Failure> {
    check
        .check_sql(sql)
        .map_err(|err| Failure::Construction(err.to_string()))
}
