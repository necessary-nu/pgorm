//! PostgreSQL pipeline extensions: `DISTINCT ON`, subquery predicates,
//! recursive `loop_step`, and row-level locks.

use super::adapter;
use super::builder::Pipeline;
use super::error::PipelineError;
use super::expr::{ExprList, nodes_of};
use super::naming;

impl Pipeline {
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
        let mut keys = nodes_of(keys);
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
                adapter::nested(vec![
                    sort_stage,
                    adapter::call("take", vec![adapter::lit_int(1)]),
                ])
            }
            None => adapter::call("take", vec![adapter::lit_int(1)]),
        };
        self.bare_star_key = false;
        let mut out = self.stage(adapter::call("group", vec![adapter::tuple(keys), body]));
        out.deduped = true;
        out.has_distinct_on = true;
        out.distinct_on_owed = true;
        out
    }
}
