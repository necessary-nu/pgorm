//! Public binding facade over [`EntityGate`]: lets `pgorm-bindings` enforce
//! statement gating, derived consent, restriction, and purpose limitation for
//! declared models (`TableShape`) and registered entities through pgorm's own
//! SQL builder and AST checker.

use pgorm_query::{Condition, Name};

use super::ActivityDef;
use super::gate::{EntityGate, gate_condition_of, gate_piped_of};
use crate::entity::{DynScopeContext, ScopeError};
use crate::pipeline::{Binder, Expr as PipelineExpr};
use crate::{Entity, TableShape};

/// Public binding facade over [`EntityGate`].
#[doc(hidden)]
#[derive(Clone, Debug)]
pub struct ShapeGate(pub(crate) EntityGate);

impl ShapeGate {
    /// Collect gate and purpose metadata from a declared model's [`TableShape`].
    pub fn of_shape(shape: &TableShape, via_shapes: &[&TableShape]) -> Option<Self> {
        EntityGate::of_shape(shape, via_shapes).map(Self)
    }

    /// Collect gate and purpose metadata from a registered Rust [`Entity`].
    pub fn of_entity<E: Entity>() -> Option<Self> {
        EntityGate::of::<E>().map(Self)
    }

    /// Whether the table is gated.
    pub fn is_gated(&self) -> bool {
        self.0.is_gated()
    }

    /// Bare table name.
    pub fn table(&self) -> &str {
        self.0.table()
    }

    /// Refuse if the table is gated and `activity` serves none of its personal
    /// categories.
    pub fn check_serves(&self, activity: &ActivityDef) -> Result<(), ScopeError> {
        self.0.check_serves(activity)
    }

    /// Refuse if any personal column of the table does not serve `activity`
    /// (whole-model read/write purpose check).
    pub fn check_whole_model(&self, activity: &ActivityDef) -> Result<(), ScopeError> {
        if let Some(entry) = self.0.purpose_entry(activity, None)
            && let Some(col) = entry.table.disallowed.first()
        {
            return Err(ScopeError::Purpose {
                table: entry.table.table,
                field: Some(col.field.clone()),
                category: Some(col.category.clone()),
                activity: entry.activity,
            });
        }
        Ok(())
    }

    /// Refuse if any column/field in `columns` is personal and does not serve
    /// `activity`.
    pub fn check_columns(
        &self,
        activity: &ActivityDef,
        columns: &[&str],
    ) -> Result<(), ScopeError> {
        let Some(entry) = self.0.purpose_entry(activity, None) else {
            return Ok(());
        };
        for requested in columns {
            if let Some(col) = entry
                .table
                .disallowed
                .iter()
                .find(|d| d.column == *requested || d.field == *requested)
            {
                return Err(ScopeError::Purpose {
                    table: entry.table.table,
                    field: Some(col.field.clone()),
                    category: Some(col.category.clone()),
                    activity: entry.activity,
                });
            }
        }
        Ok(())
    }

    /// Build the gate `Condition` for this table read/updated/deleted under
    /// `table` and `cx`.
    pub fn gate_condition(
        &self,
        cx: &dyn DynScopeContext,
        table: Name,
    ) -> Result<Option<Condition>, ScopeError> {
        gate_condition_of(&self.0, cx, table)
    }

    /// Build the gate pipeline filter expression for this table under
    /// `qualifier` and `cx`.
    pub fn gate_piped<'brand>(
        &self,
        cx: &dyn DynScopeContext,
        qualifier: &str,
        binder: &mut Binder<'brand>,
    ) -> Result<Option<PipelineExpr<'brand>>, ScopeError> {
        gate_piped_of(&self.0, cx, qualifier, binder)
    }
}
