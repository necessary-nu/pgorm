//! PostgreSQL pipeline extensions: `DISTINCT ON`, subquery predicates,
//! recursive `loop_step`, and row-level locks.

use std::marker::PhantomData;

use crate::Unlocked;
use crate::personal::gate::PurposeCheck;

use super::adapter;
use super::builder::{Columns, Pipeline};
use super::error::PipelineError;
use super::expr::{ExprList, nodes_and_subqueries};
use super::naming;
use super::subquery::EmbeddedSubquery;

impl Pipeline<Unlocked> {
    /// Blank pipeline representing the recursive step's input inside
    /// [`Pipeline::loop_step`] / [`Pipeline::loop_step_with`].
    pub(super) fn empty_step() -> Self {
        Pipeline {
            bindings: Vec::new(),
            stages: Vec::new(),
            values: Vec::new(),
            reshaped: None,
            deduped: false,
            columns: Columns::Sourced { introduced: false },
            starred: false,
            bare_star_key: false,
            ranged: false,
            settled: naming::Settled::default(),
            ordering: None,
            combined: None,
            read: None,
            refused: None,
            purpose: PurposeCheck::none(),
            has_distinct_on: false,
            distinct_on_owed: false,
            has_loop_stage: false,
            deferred_error: None,
            subqueries: Vec::new(),
            lock: None,
            lock_forbidden: None,
            _lock: PhantomData,
        }
    }
}

impl<L> Pipeline<L> {
    /// Record embedded sub-pipelines carried by an expression consumed by this
    /// pipeline, propagating `has_distinct_on` up to the outer pipeline.
    pub(super) fn absorb_subqueries(&mut self, subqueries: Vec<EmbeddedSubquery>) {
        for sub in subqueries {
            self.has_distinct_on |= sub.pipeline.has_distinct_on;
            self.subqueries.push(sub);
        }
    }

    /// Keep one row per distinct value of `keys`, emitting PostgreSQL
    /// `SELECT DISTINCT ON (<keys...>)`.
    ///
    /// A preceding [`sort`](Self::sort) chooses which row wins within each key
    /// group (`ORDER BY <keys...>, <sort...>`). Any stage appended after
    /// `distinct_on` (`sort`, `take`, `filter`, `select`) hoists the
    /// `DISTINCT ON` into a CTE binding so PostgreSQL's `ORDER BY` prefix rule
    /// is preserved and outer ordering/limits apply to the deduplicated rows.
    /// Executing on a native Turso connection refuses explicitly before
    /// sending SQL.
    // [spec:pgorm:req:pipeline-ext.distinct-on]
    pub fn distinct_on(mut self, keys: impl ExprList<'static>) -> Self {
        let (mut keys, subqueries) = nodes_and_subqueries(keys);
        self.absorb_subqueries(subqueries);
        if keys.is_empty() {
            self.deferred_error.get_or_insert_with(|| {
                PipelineError::Compile("distinct_on requires at least one key".to_owned())
            });
            return self;
        }
        let ordering = self.ordering.take();
        if self.ranged || self.combined.is_some() || self.distinct_on_owed || self.bare_star_key {
            self.settle(&naming::Naming::default(), Some("distinct_on"));
        }
        for key in &mut keys {
            self.settled.requalify(key);
        }
        let body = match ordering {
            Some(mut sort_stage) => {
                self.settled.requalify(&mut sort_stage);
                if let Some(items) = adapter::tuple_items_mut(&mut sort_stage) {
                    items.retain(|item| {
                        let (sort_expr, _) = adapter::sort_key(item);
                        let sort_path = adapter::column_path(&sort_expr);
                        !keys.iter().any(|key| {
                            sort_expr == *key
                                || (sort_path.is_some() && sort_path == adapter::column_path(key))
                        })
                    });
                }
                let has_remaining =
                    adapter::tuple_items_mut(&mut sort_stage).is_none_or(|items| !items.is_empty());
                if has_remaining {
                    adapter::nested(vec![
                        sort_stage,
                        adapter::call("take", vec![adapter::lit_int(1)]),
                    ])
                } else {
                    adapter::call("take", vec![adapter::lit_int(1)])
                }
            }
            None => adapter::call("take", vec![adapter::lit_int(1)]),
        };
        self.bare_star_key = false;
        let mut out = self.stage(adapter::call("group", vec![adapter::tuple(keys), body]));
        out.deduped = true;
        out.has_distinct_on = true;
        out.distinct_on_owed = true;
        out.lock_forbidden.get_or_insert("distinct_on");
        out
    }
}
