//! A customer scope's export and disposal, as [`Inventory::export_scope`]
//! and [`Inventory::dispose_scope`] read them from the layer's
//! `export_scope` and `dispose_scope` functions.

use std::fmt;

use serde::{Deserialize, Serialize};

use super::erasure::{ErasedField, HeldField, OutsideTable, PeriodEnd, PseudonymisedField};
use super::records::{ChoiceRecord, DisclosureRecord};
use super::{Inventory, PERSONAL};
use crate::Error;

/// Every row and record within one customer scope's reach: every column of
/// each row as JSON, table by table in erasure order, and every choice and
/// disclosure record under those scope values, for returning the data to
/// the customer or transferring it to another processor.
///
/// Serializing it writes every value; its `Debug` masks row values and
/// subject identifiers as `<personal>`.
// [spec:pgorm:req:personal.offboarding]
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct ScopeExport {
    /// The digest of the layer that exported the scope, the inventory's.
    pub digest: String,
    /// The scope values exported, by their parameters' names.
    pub scopes: serde_json::Map<String, serde_json::Value>,
    /// Each scoped table holding rows under those scope values, in erasure
    /// order (each before every table it references).
    pub tables: Vec<ScopeExportTable>,
    /// The choices recorded under those scope values, across every subject
    /// of the inventory.
    pub choices: Vec<ScopeChoiceRecord>,
    /// The disclosures recorded under those scope values, across every
    /// subject of the inventory.
    pub disclosures: Vec<ScopeDisclosureRecord>,
}

/// One table's rows in a [`ScopeExport`], every column of each row as JSON.
// [spec:pgorm:req:personal.offboarding]
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ScopeExportTable {
    /// The table's schema, `public` for a table the inventory names with
    /// none.
    pub schema: String,
    /// The table's name, unqualified.
    pub table: String,
    /// Every matching row, all columns as `to_jsonb` writes them, in key
    /// order.
    pub rows: Vec<serde_json::Map<String, serde_json::Value>>,
}

impl fmt::Debug for ScopeExportTable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let rows: Vec<Vec<(&String, &str)>> = self
            .rows
            .iter()
            .map(|row| row.keys().map(|column| (column, PERSONAL)).collect())
            .collect();
        f.debug_struct("ScopeExportTable")
            .field("schema", &self.schema)
            .field("table", &self.table)
            .field("rows", &rows)
            .finish()
    }
}

/// One subject's choice entry in a [`ScopeExport`]: the subject's name and
/// identifier beside the [`ChoiceRecord`]. Its `Debug` masks `id` and `by`.
// [spec:pgorm:req:personal.offboarding]
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ScopeChoiceRecord {
    /// The subject whose `choices_<subject>` table holds this entry.
    pub subject: String,
    /// The subject's identifier, as `to_jsonb` writes it, masked in
    /// `Debug`.
    pub id: serde_json::Value,
    /// The choice record itself.
    #[serde(flatten)]
    pub record: ChoiceRecord,
}

impl fmt::Debug for ScopeChoiceRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScopeChoiceRecord")
            .field("subject", &self.subject)
            .field("id", &PERSONAL)
            .field("record", &self.record)
            .finish()
    }
}

/// One subject's disclosure entry in a [`ScopeExport`]: the subject's name
/// and identifier beside the [`DisclosureRecord`]. Its `Debug` masks `id`.
// [spec:pgorm:req:personal.offboarding]
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ScopeDisclosureRecord {
    /// The subject whose `disclosed_<subject>` table holds this entry.
    pub subject: String,
    /// The subject's identifier, as `to_jsonb` writes it, masked in
    /// `Debug`.
    pub id: serde_json::Value,
    /// The disclosure record itself.
    #[serde(flatten)]
    pub record: DisclosureRecord,
}

impl fmt::Debug for ScopeDisclosureRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScopeDisclosureRecord")
            .field("subject", &self.subject)
            .field("id", &PERSONAL)
            .field("record", &self.record)
            .finish()
    }
}

/// What disposing of one customer scope did: table by table the rows
/// deleted and updated, the personal and classified fields erased or
/// pseudonymised on kept rows, and the held fields keeping their rows with
/// their holds and the date the last of their periods ends; the unscoped
/// tables outside the scope's reach; and the choices and disclosure records
/// deleted.
// [spec:pgorm:req:personal.offboarding]
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct DisposalReport {
    /// The digest of the layer that disposed of the scope, the inventory's.
    pub digest: String,
    /// The scope values disposed of, by their parameters' names.
    pub scopes: serde_json::Map<String, serde_json::Value>,
    /// Each scoped table changed or holding kept rows, in erasure order
    /// (each before every table it references).
    pub tables: Vec<DisposedTable>,
    /// The unscoped tables of the inventory outside the scope's reach,
    /// neither read nor changed.
    pub outside: Vec<OutsideTable>,
    /// The choices and disclosure records deleted under those scope values.
    pub records: DisposedRecords,
}

/// What a scope disposal did to one scoped table.
// [spec:pgorm:req:personal.offboarding]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct DisposedTable {
    /// The table's schema, `public` for a table the inventory names with
    /// none.
    pub schema: String,
    /// The table's name, unqualified.
    pub table: String,
    /// The rows deleted directly (rows removed by a foreign key's `CASCADE`
    /// are not counted).
    pub deleted: u64,
    /// The rows kept for a hold whose other personal or classified fields
    /// were updated.
    pub updated: u64,
    /// Each field erased on kept rows (`null` or `replace`).
    pub erased: Vec<ErasedField>,
    /// Each field pseudonymised on kept rows.
    pub pseudonymised: Vec<PseudonymisedField>,
    /// Each held field keeping rows while its period runs (or has not
    /// started).
    pub held: Vec<HeldField>,
}

/// The counts of choices and disclosure records a scope disposal deleted.
// [spec:pgorm:req:personal.offboarding]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct DisposedRecords {
    /// The choices entries deleted across the inventory's subjects.
    pub choices: u64,
    /// The disclosure records deleted across the inventory's subjects.
    pub disclosures: u64,
}

#[derive(Deserialize)]
struct WrittenExport {
    digest: String,
    scopes: serde_json::Map<String, serde_json::Value>,
    tables: Vec<ScopeExportTable>,
    choices: Vec<ScopeChoiceRecord>,
    disclosures: Vec<ScopeDisclosureRecord>,
}

#[derive(Deserialize)]
struct WrittenDisposal {
    digest: String,
    scopes: serde_json::Map<String, serde_json::Value>,
    tables: Vec<WrittenDisposedTable>,
    outside: Vec<OutsideTable>,
    records: DisposedRecords,
}

#[derive(Deserialize)]
struct WrittenDisposedTable {
    schema: String,
    table: String,
    deleted: u64,
    updated: u64,
    erased: Vec<WrittenField>,
    pseudonymised: Vec<WrittenField>,
    held: Vec<WrittenField>,
}

#[derive(Deserialize)]
struct WrittenField {
    column: String,
    category: String,
    rows: u64,
    #[serde(default)]
    erasure: Option<String>,
    #[serde(default)]
    hold: Option<String>,
    #[serde(default)]
    until: Option<String>,
}

impl<R, Cx> Inventory<R, Cx> {
    /// The scope export the layer wrote as `json`.
    // [spec:pgorm:req:personal.offboarding]
    pub(super) fn scope_exported(&self, json: serde_json::Value) -> Result<ScopeExport, Error> {
        let written: WrittenExport = serde_json::from_value(json).map_err(|error| {
            Error::Json(format!("the layer's scope export cannot be read: {error}"))
        })?;
        Ok(ScopeExport {
            digest: written.digest,
            scopes: written.scopes,
            tables: written.tables,
            choices: written.choices,
            disclosures: written.disclosures,
        })
    }

    /// The disposal report the layer wrote as `json`, each field named by
    /// its field beside its column.
    // [spec:pgorm:req:personal.offboarding]
    pub(super) fn scope_disposed(&self, json: serde_json::Value) -> Result<DisposalReport, Error> {
        let written: WrittenDisposal = serde_json::from_value(json).map_err(|error| {
            Error::Json(format!(
                "the layer's disposal report cannot be read: {error}"
            ))
        })?;
        let mut tables = Vec::with_capacity(written.tables.len());
        for table in written.tables {
            let field = |column: &str| self.field_name(&table.schema, &table.table, column);
            let mut held = Vec::with_capacity(table.held.len());
            for written in table.held {
                held.push(HeldField {
                    field: field(&written.column),
                    until: written.until.as_deref().map(PeriodEnd::read).transpose()?,
                    hold: written.hold.unwrap_or_default(),
                    column: written.column,
                    category: written.category,
                    rows: written.rows,
                });
            }
            tables.push(DisposedTable {
                deleted: table.deleted,
                updated: table.updated,
                erased: table
                    .erased
                    .into_iter()
                    .map(|written| ErasedField {
                        field: field(&written.column),
                        erasure: written.erasure.unwrap_or_default(),
                        column: written.column,
                        category: written.category,
                        rows: written.rows,
                    })
                    .collect(),
                pseudonymised: table
                    .pseudonymised
                    .into_iter()
                    .map(|written| PseudonymisedField {
                        field: field(&written.column),
                        column: written.column,
                        category: written.category,
                        rows: written.rows,
                    })
                    .collect(),
                held,
                schema: table.schema,
                table: table.table,
            });
        }
        Ok(DisposalReport {
            digest: written.digest,
            scopes: written.scopes,
            tables,
            outside: written.outside,
            records: written.records,
        })
    }
}
