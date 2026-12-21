//! A retention sweep's report, as [`Inventory::sweep`] and
//! [`Inventory::sweep_for`] read it from `<layer>.sweep`: counts, names and
//! whether any expired rows or records remain, never a value or a key.

use serde::{Deserialize, Serialize};

use super::Inventory;
use crate::Error;

/// What one call of [`Inventory::sweep`] or [`Inventory::sweep_for`] did:
/// the layer's digest, the rows changed for each table and timed category
/// (in erasure order), the expired choices and disclosure records deleted,
/// and whether any expired rows or records remain within the call's reach.
///
/// Call `sweep` in a loop while `report.more` is `true` to drain all
/// expired data. Holds counts, names and booleans only, never a value or a
/// key.
// [spec:pgorm:sem:personal.sweep]
// [spec:pgorm:req:personal.evidence]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SweepReport {
    /// The digest of the layer that ran the sweep, the inventory's.
    pub digest: String,
    /// Each table that had rows deleted or updated, in erasure order
    /// (children before parents).
    pub tables: Vec<SweptTable>,
    /// The expired choices and disclosure records deleted within the call's
    /// reach.
    pub records: SweptRecords,
    /// Whether any expired rows or records remain within the call's reach
    /// for a later call to sweep.
    pub more: bool,
}

/// What a sweep did to one table: each timed category that changed rows on
/// it.
// [spec:pgorm:sem:personal.sweep]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SweptTable {
    /// The table's schema, `public` for a table the inventory names with
    /// none.
    pub schema: String,
    /// The table's name, unqualified.
    pub table: String,
    /// Each timed category that changed rows on this table, deleting
    /// categories first and then updating categories in name order.
    pub categories: Vec<SweptCategory>,
}

/// One timed category's share of a [`SweptTable`].
// [spec:pgorm:sem:personal.sweep]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SweptCategory {
    /// Machine identifier of the swept timed category.
    pub category: String,
    /// The category's erasure strategy: `null`, `replace`, `pseudonymise`
    /// or `delete_row`.
    pub erasure: String,
    /// The rows changed (deleted or updated) for this category, at most
    /// `batch`.
    pub rows: u64,
}

/// The counts of expired choices and disclosure records a sweep deleted.
// [spec:pgorm:sem:personal.sweep]
// [spec:pgorm:req:personal.evidence]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SweptRecords {
    /// Expired choices entries deleted across the inventory's subjects.
    pub choices: u64,
    /// Expired disclosure records deleted across the inventory's subjects.
    pub disclosures: u64,
}

impl<R, Cx> Inventory<R, Cx> {
    /// The sweep report the layer wrote as `json`.
    // [spec:pgorm:sem:personal.sweep]
    pub(super) fn swept(&self, json: serde_json::Value) -> Result<SweepReport, Error> {
        serde_json::from_value(json).map_err(|error| {
            Error::Json(format!("the layer's sweep report cannot be read: {error}"))
        })
    }
}
