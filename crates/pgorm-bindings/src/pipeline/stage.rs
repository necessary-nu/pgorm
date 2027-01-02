//! A pipeline's stages over recipes. A stage whose expressions bind nothing
//! takes them as pgorm's plain transform does; one that binds, a value an
//! operand was given or a binder function's placeholders, takes them through
//! the transform's `_with` form, lowering them inside the binder closure.

use std::{ops::RangeInclusive, sync::Arc};

use pgorm::{
    Locked, Unlocked,
    pgorm_query::{TypeName, Value, Values},
    pipeline as pl,
};

use super::{Lowering, Recipe};
use crate::Failure;

/// A pipeline carrying either [`Unlocked`] or [`Locked`] lock type-state for
/// dynamic language bindings that enforce writable-handle requirements at the
/// boundary.
// [spec:pgorm:req:pipeline-ext.bindings]
#[derive(Debug, Clone)]
pub enum BoundPipeline {
    /// An unlocked read pipeline.
    Unlocked(pl::Pipeline<Unlocked>),
    /// A row-locking pipeline requiring a writable handle at execution.
    Locked(pl::Pipeline<Locked>),
}

/// A grouped pipeline carrying either [`Unlocked`] or [`Locked`] lock state.
#[derive(Debug, Clone)]
pub enum BoundGrouped {
    /// An unlocked grouped pipeline.
    Unlocked(pl::Grouped<Unlocked>),
    /// A locked grouped pipeline.
    Locked(pl::Grouped<Locked>),
}

impl From<pl::Pipeline<Unlocked>> for BoundPipeline {
    fn from(pipeline: pl::Pipeline<Unlocked>) -> Self {
        Self::Unlocked(pipeline)
    }
}

impl From<pl::Pipeline<Locked>> for BoundPipeline {
    fn from(pipeline: pl::Pipeline<Locked>) -> Self {
        Self::Locked(pipeline)
    }
}

impl BoundPipeline {
    /// Whether this pipeline carries a row-locking clause.
    pub fn is_locked(&self) -> bool {
        matches!(self, Self::Locked(_))
    }

    /// Unwrap an unlocked pipeline, refusing locked pipelines where only an
    /// unlocked relation (CTE source, subquery, or recursive step) is valid.
    pub fn into_unlocked(self) -> Result<pl::Pipeline<Unlocked>, Failure> {
        match self {
            Self::Unlocked(p) => Ok(p),
            Self::Locked(_) => Err(Failure::Construction(
                "a locked pipeline cannot be embedded as a source, subquery, or recursive step"
                    .to_owned(),
            )),
        }
    }

    /// Compile this pipeline into SQL and bound values.
    pub fn into_sql(self) -> Result<(String, Values), pl::PipelineError> {
        match self {
            Self::Unlocked(p) => p.into_sql(),
            Self::Locked(p) => p.into_sql(),
        }
    }

    /// `take(rows)`.
    pub fn take(self, rows: i64) -> Self {
        match self {
            Self::Unlocked(p) => Self::Unlocked(p.take(rows)),
            Self::Locked(p) => Self::Locked(p.take(rows)),
        }
    }

    /// `take_range(range)`.
    pub fn take_range(self, range: RangeInclusive<i64>) -> Self {
        match self {
            Self::Unlocked(p) => Self::Unlocked(p.take_range(range)),
            Self::Locked(p) => Self::Locked(p.take_range(range)),
        }
    }

    /// `distinct()`.
    pub fn distinct(self) -> Self {
        match self {
            Self::Unlocked(p) => Self::Unlocked(p.distinct()),
            Self::Locked(p) => Self::Locked(p.distinct()),
        }
    }

    /// `append(other)`.
    pub fn append(self, other: pl::Source) -> Self {
        match self {
            Self::Unlocked(p) => Self::Unlocked(p.append(other)),
            Self::Locked(p) => Self::Locked(p.append(other)),
        }
    }

    /// `intersect(other)`.
    pub fn intersect(self, other: pl::Source) -> Self {
        match self {
            Self::Unlocked(p) => Self::Unlocked(p.intersect(other)),
            Self::Locked(p) => Self::Locked(p.intersect(other)),
        }
    }

    /// `remove(other)`.
    pub fn remove(self, other: pl::Source) -> Self {
        match self {
            Self::Unlocked(p) => Self::Unlocked(p.remove(other)),
            Self::Locked(p) => Self::Locked(p.remove(other)),
        }
    }

    /// `select_described(sources)`.
    pub fn select_described(
        self,
        sources: Vec<pl::DescribedSource>,
    ) -> Result<Self, pl::PipelineError> {
        match self {
            Self::Unlocked(p) => p.select_described(sources).map(Self::Unlocked),
            Self::Locked(p) => p.select_described(sources).map(Self::Locked),
        }
    }

    /// `read_columns(columns)`.
    pub fn read_columns(self, columns: Vec<(String, Option<TypeName>)>) -> Self {
        match self {
            Self::Unlocked(p) => Self::Unlocked(p.read_columns(columns)),
            Self::Locked(p) => Self::Locked(p.read_columns(columns)),
        }
    }

    /// `lock_shared()`.
    pub fn lock_shared(self) -> Self {
        Self::Locked(match self {
            Self::Unlocked(p) => p.lock_shared(),
            Self::Locked(p) => p.lock_shared(),
        })
    }

    /// `lock_exclusive()`.
    pub fn lock_exclusive(self) -> Self {
        Self::Locked(match self {
            Self::Unlocked(p) => p.lock_exclusive(),
            Self::Locked(p) => p.lock_exclusive(),
        })
    }

    /// `lock_with(strength, wait)`.
    pub fn lock_with(self, strength: pl::LockStrength, wait: pl::LockWait) -> Self {
        Self::Locked(match self {
            Self::Unlocked(p) => p.lock_with(strength, wait),
            Self::Locked(p) => p.lock_with(strength, wait),
        })
    }

    /// `loop_step(step)`.
    pub fn loop_step(self, step: impl FnOnce(pl::Pipeline) -> pl::Pipeline) -> Self {
        match self {
            Self::Unlocked(p) => Self::Unlocked(p.loop_step(step)),
            Self::Locked(p) => Self::Locked(p.loop_step(step)),
        }
    }
}

/// The most expressions a stage that binds takes: pgorm's `_with` closures
/// return a fixed-size array, which a binding dispatches up to this size.
pub const BOUND_LIST: usize = 32;

/// A stage's expressions and the values its binder function bound, if it had
/// one.
#[derive(Debug, Default)]
pub struct Plan {
    /// The stage's expressions, in order.
    pub recipes: Vec<Arc<Recipe>>,
    /// What the stage's binder function bound, in the order it bound them.
    pub values: Vec<Value>,
}

/// The list-taking stages that give a pipeline back.
#[derive(Debug)]
pub enum Stage {
    /// `derive`: the expressions added as columns.
    Derive,
    /// `select`: the expressions as the whole projection.
    Select,
    /// `sort`: the rows ordered by the expressions.
    Sort,
    /// `window`: the expressions computed over the window given.
    Window(pl::Over),
}

/// A lowering that could not finish, which no input should cause.
fn unlowered() -> Failure {
    Failure::Internal("a pipeline expression could not be lowered".to_owned())
}

impl Plan {
    /// Whether lowering the plan binds anything, so the stage needs its
    /// binder form.
    pub fn binds(&self) -> bool {
        !self.values.is_empty() || self.recipes.iter().any(|recipe| recipe.binds())
    }

    /// The expressions, lowered with no binder, for a plan that binds
    /// nothing.
    pub fn plain(&self) -> Result<Vec<pl::Expr<'static>>, Failure> {
        let mut with = Lowering {
            binder: None,
            bound: &[],
        };
        self.recipes
            .iter()
            .map(|recipe| recipe.lower(&mut with))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(unlowered)
    }

    /// The expressions as the `[Expr; N]` a `_with` closure returns, lowered
    /// in the stage's binder closure: the binder function's values bound
    /// first, in the order it bound them, then each operand's own value as
    /// the expression reaches it. `failed` notes a lowering that could not
    /// finish, which one scope minting both rules out.
    // [spec:pgorm:req:bindings.pipeline-binder]
    // [spec:pgorm:req:bindings.operands]
    fn lower<'brand, const N: usize>(
        &self,
        binder: &mut pl::Binder<'brand>,
        failed: &mut bool,
    ) -> [pl::Expr<'brand>; N] {
        let bound: Vec<_> = self
            .values
            .iter()
            .map(|value| binder.bind(value.clone()))
            .collect();
        let mut with = Lowering {
            binder: Some(binder),
            bound: &bound,
        };
        self.recipes
            .iter()
            .map(|recipe| recipe.lower(&mut with))
            .collect::<Option<Vec<_>>>()
            .and_then(|all| <[_; N]>::try_from(all).ok())
            .unwrap_or_else(|| {
                *failed = true;
                std::array::from_fn(|_| pl::null())
            })
    }

    /// Lower this plan's one expression inside `binder`.
    pub fn lower_one<'brand>(
        &self,
        binder: &mut pl::Binder<'brand>,
        failed: &mut bool,
    ) -> pl::Expr<'brand> {
        let [expr] = self.lower::<1>(binder, failed);
        expr
    }

    /// The plan's one expression, for a stage that takes one.
    fn single(&self) -> Result<[pl::Expr<'static>; 1], Failure> {
        <[_; 1]>::try_from(self.plain()?).map_err(|_| unlowered())
    }
}

/// `$call::<N>(..)` for the plan's length `N`, up to [`BOUND_LIST`]; `None`
/// past it.
macro_rules! arity {
    ($len:expr, $call:ident, $arguments:tt) => {
        arity!(@sizes $len, $call, $arguments; 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14,
            15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32)
    };
    (@sizes $len:expr, $call:ident, $arguments:tt; $($size:literal),+) => {
        match $len {
            $($size => Some($call::<_, $size> $arguments),)+
            _ => None,
        }
    };
}

/// The stage's result: a list past the dispatched bound refused, and a
/// lowering that could not finish reported.
// [spec:pgorm:req:bindings.pipeline-binder]
fn finished<T>(result: Option<T>, failed: bool, count: usize) -> Result<T, Failure> {
    match result {
        None => Err(Failure::Construction(format!(
            "a pipeline stage that binds takes at most {BOUND_LIST} expressions, not {count}"
        ))),
        Some(_) if failed => Err(unlowered()),
        Some(result) => Ok(result),
    }
}

fn list_n<L, const N: usize>(
    pipeline: pl::Pipeline<L>,
    stage: Stage,
    plan: &Plan,
    failed: &mut bool,
) -> pl::Pipeline<L> {
    match stage {
        Stage::Derive => pipeline.derive_with(|binder| plan.lower::<N>(binder, failed)),
        Stage::Select => pipeline.select_with(|binder| plan.lower::<N>(binder, failed)),
        Stage::Sort => pipeline.sort_with(|binder| plan.lower::<N>(binder, failed)),
        Stage::Window(over) => pipeline.window_with(over, |binder| plan.lower::<N>(binder, failed)),
    }
}

fn list_inner<L>(
    pipeline: pl::Pipeline<L>,
    stage: Stage,
    plan: Plan,
) -> Result<pl::Pipeline<L>, Failure> {
    if !plan.binds() {
        let plain = plan.plain()?;
        return Ok(match stage {
            Stage::Derive => pipeline.derive(plain),
            Stage::Select => pipeline.select(plain),
            Stage::Sort => pipeline.sort(plain),
            Stage::Window(over) => pipeline.window(plain, over),
        });
    }
    let mut failed = false;
    let count = plan.recipes.len();
    let result = arity!(count, list_n, (pipeline, stage, &plan, &mut failed));
    finished(result, failed, count)
}

/// `derive`, `select`, `sort` or `window` of the plan's expressions.
pub fn list(pipeline: BoundPipeline, stage: Stage, plan: Plan) -> Result<BoundPipeline, Failure> {
    match pipeline {
        BoundPipeline::Unlocked(p) => list_inner(p, stage, plan).map(BoundPipeline::Unlocked),
        BoundPipeline::Locked(p) => list_inner(p, stage, plan).map(BoundPipeline::Locked),
    }
}

/// `distinct_on` of the plan's key expressions (keys must not bind runtime
/// parameters).
// [spec:pgorm:req:pipeline-ext.bindings]
pub fn distinct_on(pipeline: BoundPipeline, plan: Plan) -> Result<BoundPipeline, Failure> {
    if plan.binds() {
        return Err(Failure::Construction(
            "distinct_on keys take no bound values: write columns or expressions".to_owned(),
        ));
    }
    let keys = plan.plain()?;
    Ok(match pipeline {
        BoundPipeline::Unlocked(p) => BoundPipeline::Unlocked(p.distinct_on(keys)),
        BoundPipeline::Locked(p) => BoundPipeline::Locked(p.distinct_on(keys)),
    })
}

fn group_n<L, const N: usize>(
    pipeline: pl::Pipeline<L>,
    plan: &Plan,
    failed: &mut bool,
) -> pl::Grouped<L> {
    pipeline.group_with(|binder| plan.lower::<N>(binder, failed))
}

fn group_inner<L>(pipeline: pl::Pipeline<L>, plan: Plan) -> Result<pl::Grouped<L>, Failure> {
    if !plan.binds() {
        return Ok(pipeline.group(plan.plain()?));
    }
    let mut failed = false;
    let count = plan.recipes.len();
    let result = arity!(count, group_n, (pipeline, &plan, &mut failed));
    finished(result, failed, count)
}

/// The pipeline grouped by the plan's keys: pgorm's `group`, or
/// `group_with` when a key binds a value.
pub fn group(pipeline: BoundPipeline, plan: Plan) -> Result<BoundGrouped, Failure> {
    match pipeline {
        BoundPipeline::Unlocked(p) => group_inner(p, plan).map(BoundGrouped::Unlocked),
        BoundPipeline::Locked(p) => group_inner(p, plan).map(BoundGrouped::Locked),
    }
}

fn aggregate_n<L, const N: usize>(
    group: pl::Grouped<L>,
    plan: &Plan,
    failed: &mut bool,
) -> pl::Pipeline<L> {
    group.aggregate_with(|binder| plan.lower::<N>(binder, failed))
}

fn aggregate_inner<L>(group: pl::Grouped<L>, plan: Plan) -> Result<pl::Pipeline<L>, Failure> {
    if !plan.binds() {
        return Ok(group.aggregate(plan.plain()?));
    }
    let mut failed = false;
    let count = plan.recipes.len();
    let result = arity!(count, aggregate_n, (group, &plan, &mut failed));
    finished(result, failed, count)
}

/// The group's aggregates: pgorm's `aggregate`, or `aggregate_with` when
/// one binds a value.
pub fn aggregate(group: BoundGrouped, plan: Plan) -> Result<BoundPipeline, Failure> {
    match group {
        BoundGrouped::Unlocked(g) => aggregate_inner(g, plan).map(BoundPipeline::Unlocked),
        BoundGrouped::Locked(g) => aggregate_inner(g, plan).map(BoundPipeline::Locked),
    }
}

fn filter_inner<L>(pipeline: pl::Pipeline<L>, plan: Plan) -> Result<pl::Pipeline<L>, Failure> {
    if !plan.binds() {
        let [predicate] = plan.single()?;
        return Ok(pipeline.filter(predicate));
    }
    let mut failed = false;
    let filtered = pipeline.filter_with(|binder| plan.lower_one(binder, &mut failed));
    finished(Some(filtered), failed, 1)
}

/// The pipeline's rows the plan's one predicate keeps: pgorm's `filter`,
/// or `filter_with` when it binds a value; a plan of any other length is
/// refused.
pub fn filter(pipeline: BoundPipeline, plan: Plan) -> Result<BoundPipeline, Failure> {
    match pipeline {
        BoundPipeline::Unlocked(p) => filter_inner(p, plan).map(BoundPipeline::Unlocked),
        BoundPipeline::Locked(p) => filter_inner(p, plan).map(BoundPipeline::Locked),
    }
}

fn join_inner<L>(
    pipeline: pl::Pipeline<L>,
    side: pl::JoinSide,
    source: pl::Source,
    plan: Plan,
) -> Result<pl::Pipeline<L>, Failure> {
    if !plan.binds() {
        let [on] = plan.single()?;
        return Ok(pipeline.join(side, source, on));
    }
    let mut failed = false;
    let joined = pipeline.join_with(side, source, |binder| plan.lower_one(binder, &mut failed));
    finished(Some(joined), failed, 1)
}

/// `join` of `source` on `side`, on the plan's one condition.
pub fn join(
    pipeline: BoundPipeline,
    side: pl::JoinSide,
    source: pl::Source,
    plan: Plan,
) -> Result<BoundPipeline, Failure> {
    match pipeline {
        BoundPipeline::Unlocked(p) => {
            join_inner(p, side, source, plan).map(BoundPipeline::Unlocked)
        }
        BoundPipeline::Locked(p) => join_inner(p, side, source, plan).map(BoundPipeline::Locked),
    }
}

#[cfg(test)]
mod tests {
    use pgorm::pgorm_query::Name;

    use super::*;

    #[test]
    fn bound_pipeline_distinct_on_and_read_columns() -> Result<(), String> {
        struct Observed {
            distinct_sql: String,
            read_cols_sql: String,
            locked_read_cols_sql: String,
            bound_distinct_refused: bool,
        }

        fn produce() -> Result<Observed, String> {
            let table = Name::runtime("note");
            let col_author = Name::runtime("author_id");

            let plan = Plan {
                recipes: vec![Arc::new(Recipe::Column(table.clone(), col_author))],
                values: Vec::new(),
            };
            let distinct_pipe =
                distinct_on(BoundPipeline::from(pl::Pipeline::from(table.clone())), plan)
                    .map_err(|e| format!("{e:?}"))?;
            let (distinct_sql, _) = distinct_pipe.into_sql().map_err(|e| format!("{e:?}"))?;

            let cast_cols = vec![
                ("id".to_owned(), None),
                (
                    "status".to_owned(),
                    Some(TypeName::new(Name::runtime("text"))),
                ),
            ];
            let read_cols_pipe = BoundPipeline::from(pl::Pipeline::from(table.clone()))
                .read_columns(cast_cols.clone());
            let (read_cols_sql, _) = read_cols_pipe.into_sql().map_err(|e| format!("{e:?}"))?;

            let locked_read_cols_pipe = BoundPipeline::from(pl::Pipeline::from(table.clone()))
                .lock_exclusive()
                .read_columns(cast_cols);
            let (locked_read_cols_sql, _) = locked_read_cols_pipe
                .into_sql()
                .map_err(|e| format!("{e:?}"))?;

            let bound_plan = Plan {
                recipes: vec![Arc::new(Recipe::Value(Value::from(1_i64)))],
                values: Vec::new(),
            };
            let bound_distinct_refused =
                distinct_on(BoundPipeline::from(pl::Pipeline::from(table)), bound_plan).is_err();

            Ok(Observed {
                distinct_sql,
                read_cols_sql,
                locked_read_cols_sql,
                bound_distinct_refused,
            })
        }

        fn verify(res: Result<Observed, String>) -> Result<(), String> {
            let Observed {
                distinct_sql,
                read_cols_sql,
                locked_read_cols_sql,
                bound_distinct_refused,
            } = res?;
            if !distinct_sql.contains("DISTINCT ON") {
                return Err(format!("expected DISTINCT ON in {distinct_sql}"));
            }
            if !read_cols_sql.contains("id") {
                return Err(format!("expected projected id in {read_cols_sql}"));
            }
            if !locked_read_cols_sql.ends_with(" FOR UPDATE") {
                return Err(format!("expected FOR UPDATE in {locked_read_cols_sql}"));
            }
            if !bound_distinct_refused {
                return Err("distinct_on with bound values must be refused".to_owned());
            }
            Ok(())
        }

        verify(produce())
    }
}
