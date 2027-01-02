//! Subquery predicates (`EXISTS`, `NOT EXISTS`, `IN (subquery)`) and recursive
//! `loop_step` / `loop_step_with` (`WITH RECURSIVE`) transforms on [`Pipeline`].

use std::marker::PhantomData;
use std::sync::atomic::{AtomicU64, Ordering};

use pgorm_query::{AliasName, Value, Values};

use super::adapter::{self, Piece};
use super::builder::{IntoSource, JoinSide, Pipeline};
use super::census;
use super::error::PipelineError;
use super::expr::{Expr, ExprList, branded, nodes_and_subqueries};
use super::naming;
use crate::{ScopeContext, ScopedIn};

static NEXT_SUBQ_ID: AtomicU64 = AtomicU64::new(1);

/// A sub-pipeline carried inside an [`Expr`] until its enclosing [`Pipeline`]
/// absorbs it and substitutes its compiled SQL at [`Pipeline::into_sql`].
// [spec:pgorm:sem:pipeline-ext.subquery-preds]
#[derive(Debug, Clone)]
pub(super) struct EmbeddedSubquery {
    pub(super) id: u64,
    pub(super) pipeline: Box<Pipeline>,
}

impl EmbeddedSubquery {
    pub(super) fn sentinel(id: u64) -> String {
        format!("__pgorm_subq_{id}__")
    }
}

fn next_subquery(sub: Pipeline) -> (String, EmbeddedSubquery) {
    let id = NEXT_SUBQ_ID.fetch_add(1, Ordering::Relaxed);
    let sentinel = EmbeddedSubquery::sentinel(id);
    (
        sentinel,
        EmbeddedSubquery {
            id,
            pipeline: Box::new(sub),
        },
    )
}

/// `EXISTS (<subpipeline>)` predicate, supporting both uncorrelated and
/// correlated sub-pipelines.
// [spec:pgorm:sem:pipeline-ext.subquery-preds]
pub fn exists<'brand>(subpipeline: Pipeline) -> Expr<'brand> {
    exists_expr(subpipeline, "EXISTS (")
}

/// `NOT EXISTS (<subpipeline>)` predicate, supporting both uncorrelated and
/// correlated sub-pipelines.
// [spec:pgorm:sem:pipeline-ext.subquery-preds]
pub fn not_exists<'brand>(subpipeline: Pipeline) -> Expr<'brand> {
    exists_expr(subpipeline, "NOT EXISTS (")
}

fn exists_expr<'brand>(subpipeline: Pipeline, prefix: &str) -> Expr<'brand> {
    let (sentinel, embedded) = next_subquery(subpipeline);
    let mut expr = branded(adapter::assembled(
        vec![Piece::Text(format!("{prefix}{sentinel})"))],
        None,
    ));
    expr.subqueries.push(embedded);
    expr
}

/// Build `(<lhs> [NOT ]IN (<subpipeline>))`, carrying `subpipeline` and
/// preserving enum/domain casts on `lhs`.
// [spec:pgorm:sem:pipeline-ext.subquery-preds]
pub(super) fn in_subquery_expr<'brand>(
    lhs: Expr<'brand>,
    subpipeline: Pipeline,
    negated: bool,
) -> Expr<'brand> {
    let mut subqueries = lhs.subqueries.clone();
    let lhs_node = lhs.compared();
    let (sentinel, embedded) = next_subquery(subpipeline);
    subqueries.push(embedded);
    let op = if negated { " NOT IN (" } else { " IN (" };
    let mut expr = branded(adapter::assembled(
        vec![
            Piece::Text("(".to_owned()),
            Piece::Node(lhs_node),
            Piece::Text(format!("{op}{sentinel}))")),
        ],
        None,
    ));
    expr.subqueries = subqueries;
    expr
}

/// Compile every embedded subquery of `pipeline` (rewriting correlated outer
/// references safely), check every subquery's scopes/purpose/errors, shift its
/// `$N` parameters past `values.len()`, and substitute its SQL for its sentinel.
// [spec:pgorm:sem:pipeline-ext.subquery-preds]
pub(super) fn substitute_subqueries(
    mut sql: String,
    values: &mut Vec<Value>,
    subqueries: Vec<EmbeddedSubquery>,
    outer_settled: &naming::Settled,
    outer_purpose: &mut crate::personal::gate::PurposeCheck,
) -> Result<String, PipelineError> {
    for EmbeddedSubquery { id, pipeline } in subqueries {
        let mut sub = *pipeline;
        if let Some(refused) = sub.refused.take() {
            return Err(PipelineError::Scope(refused));
        }
        if let Some(err) = sub.deferred_error.take() {
            return Err(err);
        }
        outer_purpose.merge(&sub.purpose);

        let sentinel = EmbeddedSubquery::sentinel(id);
        let (sub_sql, Values(sub_values)) = sub.compile_as_subquery(outer_settled)?;
        if sql.contains(&sentinel) {
            let shifted = census::shift_params(&sub_sql, values.len());
            values.extend(sub_values);
            sql = sql.replace(&sentinel, &shifted);
        }
    }
    Ok(sql)
}

/// Branded builder passed to [`Pipeline::loop_step_with`] so bound `$N`
/// parameters can be minted directly inside a recursive `WITH RECURSIVE` step
/// alongside scoped joins and filters.
// [spec:pgorm:sem:pipeline-ext.recursive-loop]
#[derive(Debug)]
pub struct LoopStep<'brand> {
    pipeline: Pipeline,
    _brand: PhantomData<fn(&'brand ()) -> &'brand ()>,
}

impl<'brand> LoopStep<'brand> {
    pub(super) fn new() -> Self {
        Self {
            pipeline: Pipeline::empty_step(),
            _brand: PhantomData,
        }
    }

    /// Bind a runtime value for use inside this recursive step.
    // [spec:pgorm:sem:pipeline-ext.recursive-loop]
    pub fn bind(&mut self, value: impl Into<Value>) -> Expr<'brand> {
        self.pipeline.values.push(value.into());
        branded(adapter::param(self.pipeline.values.len()))
    }

    /// Keep rows matching `condition` in this recursive step.
    pub fn filter(mut self, condition: impl Into<Expr<'brand>>) -> Self {
        let expr = condition.into();
        self.pipeline.absorb_subqueries(expr.subqueries);
        let nodes = super::window::written_aggregates(vec![expr.node], "");
        self.pipeline = self.pipeline.stage(adapter::call("filter", nodes));
        self
    }

    /// Add computed columns in this recursive step.
    pub fn derive(mut self, columns: impl ExprList<'brand>) -> Self {
        let (nodes, subqueries) = nodes_and_subqueries(columns);
        self.pipeline.absorb_subqueries(subqueries);
        self.pipeline = self.pipeline.derive_nodes(nodes);
        self
    }

    /// Project columns in this recursive step.
    pub fn select(mut self, columns: impl ExprList<'brand>) -> Self {
        let (nodes, subqueries) = nodes_and_subqueries(columns);
        self.pipeline.absorb_subqueries(subqueries);
        self.pipeline = self.pipeline.select_nodes(nodes);
        self
    }

    /// Join another relation inside this recursive step.
    pub fn join(
        mut self,
        side: JoinSide,
        relation: impl IntoSource,
        on: impl Into<Expr<'brand>>,
    ) -> Self {
        let expr = on.into();
        self.pipeline.absorb_subqueries(expr.subqueries);
        self.pipeline = self.pipeline.join_node(side, relation, expr.node);
        self
    }

    /// Join a scoped entity directly inside this recursive step under `cx`.
    pub fn join_for<Cx: ScopeContext, E: ScopedIn<Cx>>(
        mut self,
        cx: &Cx,
        side: JoinSide,
        entity: E,
        on: impl Into<Expr<'brand>>,
    ) -> Self {
        let expr = on.into();
        self.pipeline.absorb_subqueries(expr.subqueries);
        self.pipeline = self
            .pipeline
            .join_scoped_expr(cx, side, entity, None, expr.node);
        self
    }

    /// Join a scoped entity under `cx` and `alias` inside this recursive step.
    pub fn join_as_for<Cx: ScopeContext, E: ScopedIn<Cx>>(
        mut self,
        cx: &Cx,
        side: JoinSide,
        entity: E,
        alias: impl Into<AliasName>,
        on: impl Into<Expr<'brand>>,
    ) -> Self {
        let expr = on.into();
        self.pipeline.absorb_subqueries(expr.subqueries);
        self.pipeline =
            self.pipeline
                .join_scoped_expr(cx, side, entity, Some(alias.into()), expr.node);
        self
    }

    /// Limit rows per iteration.
    pub fn take(mut self, rows: i64) -> Self {
        self.pipeline = self.pipeline.take(rows);
        self
    }
}

impl<L> Pipeline<L> {
    /// Apply a recursive step (`WITH RECURSIVE`), lowering to PRQL's native
    /// `loop` transform.
    ///
    /// The closure receives a blank step pipeline representing the previous
    /// iteration's rows and appends the recursive step transforms (`filter`,
    /// `join`, `join_for`, `derive`, `select`, etc.). An empty step fails at
    /// [`into_sql`](Self::into_sql) with [`PipelineError::Compile`].
    // [spec:pgorm:sem:pipeline-ext.recursive-loop]
    pub fn loop_step<F>(self, step: F) -> Self
    where
        F: FnOnce(Pipeline) -> Pipeline,
    {
        let built = step(Pipeline::empty_step());
        self.apply_loop_step(built)
    }

    /// [`loop_step`](Self::loop_step) handing the closure a branded
    /// [`LoopStep`] whose [`bind`](LoopStep::bind) mints `$N` parameters
    /// directly for the recursive step without colliding with anchor
    /// parameters.
    // [spec:pgorm:sem:pipeline-ext.recursive-loop]
    pub fn loop_step_with<F>(self, step: F) -> Self
    where
        F: for<'brand> FnOnce(LoopStep<'brand>) -> LoopStep<'brand>,
    {
        let built = step(LoopStep::new()).pipeline;
        self.apply_loop_step(built)
    }

    // [spec:pgorm:sem:pipeline-ext.recursive-loop]
    fn apply_loop_step(mut self, step: Pipeline) -> Self {
        if let Some(refused) = step.refused {
            self.refused.get_or_insert(refused);
        }
        if let Some(err) = step.deferred_error {
            self.deferred_error.get_or_insert(err);
        }
        self.purpose.merge(&step.purpose);
        self.has_distinct_on |= step.has_distinct_on;
        self.absorb_subqueries(step.subqueries);

        if step.stages.is_empty() {
            self.deferred_error.get_or_insert_with(|| {
                PipelineError::Compile("loop_step requires at least one transform stage".to_owned())
            });
            return self;
        }

        let mut settled_for_loop = false;
        if self.has_loop_stage
            || self.distinct_on_owed
            || self.combined.is_some()
            || self.ranged
            || self.bare_star_key
        {
            self.settle(&naming::Naming::default(), Some("loop_step"));
            settled_for_loop = true;
        }

        let params = self.values.len();
        let binding_count = step.bindings.len();
        let binding_offset = self.bindings.len();
        self.values.extend(step.values);
        for mut binding in step.bindings {
            for node in &mut binding {
                adapter::rebase(node, params, binding_count, binding_offset);
            }
            self.bindings.push(binding);
        }
        let mut step_settled = self.settled.clone();
        let mut step_stages = step.stages;
        for node in &mut step_stages {
            adapter::rebase(node, params, binding_count, binding_offset);
            if adapter::stage_verb(node) == Some("join")
                && let Some(src) = adapter::stage_source_expr(node)
            {
                step_settled.rejoined(src);
            }
            step_settled.requalify(node);
        }

        if settled_for_loop
            && let Some(binding) = self.stages.first().and_then(adapter::stage_source)
            && let Some(anchor_cols) = loop_anchor_columns(&step_stages, binding)
        {
            self.stages
                .push(adapter::call("select", vec![adapter::tuple(anchor_cols)]));
        }

        self.ordering = None;
        self.deduped = false;
        self.ranged = false;
        self.reshaped.get_or_insert("loop_step");
        self.lock_forbidden.get_or_insert("loop_step");
        self.stages
            .push(adapter::call("loop", vec![adapter::nested(step_stages)]));
        self.has_loop_stage = true;
        self
    }
}

/// Mirror the recursive step's trailing `select` column list onto a freshly
/// settled `from table_N` anchor so `prqlc`'s dead-column eliminator cannot
/// narrow the `UNION ALL` anchor below the step's projection width.
// [spec:pgorm:sem:pipeline-ext.recursive-loop]
fn loop_anchor_columns(
    step_stages: &[adapter::PlExpr],
    binding: &str,
) -> Option<Vec<adapter::PlExpr>> {
    let last = step_stages.last()?;
    if adapter::stage_verb(last) != Some("select") {
        return None;
    }
    let mut copy = last.clone();
    let items = adapter::tuple_items_mut(&mut copy)?;
    let cols: Option<Vec<_>> = items
        .iter()
        .map(|item| {
            let name = adapter::exposed_name(item)?;
            Some(adapter::ident_in(vec![binding.to_owned()], name.to_owned()))
        })
        .collect();
    let cols = cols?;
    (!cols.is_empty()).then_some(cols)
}
