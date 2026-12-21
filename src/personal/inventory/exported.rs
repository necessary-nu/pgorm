//! A subject's export, as [`Inventory::export`] reads it from the layer's
//! `export_<subject>` function: the subject's own data, whose `Debug`
//! masks every value and whose serialization writes them.

use std::fmt;

use serde::{Deserialize, Serialize};

use super::super::{ActivityDef, CategoryDef, HoldDef, RecipientDef};
use super::records::{ChoiceRecord, DisclosureRecord};
use super::{Inventory, PERSONAL};
use crate::Error;

/// The person a call named: their subject's name and label and the
/// identifier the call was given, which `Debug` masks.
// [spec:pgorm:req:personal.export]
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Person {
    /// The name of the person's subject, `customer`.
    pub name: String,
    /// The subject's label, the category of data subjects a record names.
    pub label: String,
    /// The identifier the call was given, as `to_jsonb` writes it.
    pub id: serde_json::Value,
}

impl fmt::Debug for Person {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Person")
            .field("name", &self.name)
            .field("label", &self.label)
            .field("id", &PERSONAL)
            .finish()
    }
}

/// Everything the inventory holds of one person within the call's reach:
/// the declarations their fields name, table by table each row's key and
/// fields, their choices as a history and the disclosures recorded of them.
///
/// It is the subject's own data, for handing to them: serializing it
/// (`serde::Serialize`) writes every value, and its `Debug` masks each as
/// `<personal>`, so a debug print does not show one.
// [spec:pgorm:req:personal.export]
#[derive(Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct SubjectExport {
    /// Whom the call exported: their subject and the identifier it was
    /// given.
    pub subject: Person,
    /// The digest of the layer that exported them, the inventory's.
    pub digest: String,
    /// The categories the fields exported name, by name, each once, with
    /// every key they were declared with and their facts under each regime
    /// the inventory applies.
    pub categories: Vec<CategoryDef>,
    /// The activities serving those categories, each once.
    pub activities: Vec<ActivityDef>,
    /// The recipients those activities disclose to.
    pub recipients: Vec<RecipientDef>,
    /// The holds keeping those categories past an erasure.
    pub holds: Vec<HoldDef>,
    /// Each table holding a field of theirs within reach, in the order the
    /// layer reads them.
    pub tables: Vec<ExportedTable>,
    /// Their choices under the call's scope values, oldest first.
    pub choices: Vec<ChoiceRecord>,
    /// The disclosures recorded of them under the call's scope values.
    pub disclosures: Vec<DisclosureRecord>,
}

impl fmt::Debug for SubjectExport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names = |names: Vec<&str>| names.join(", ");
        f.debug_struct("SubjectExport")
            .field("subject", &self.subject)
            .field("digest", &self.digest)
            .field(
                "categories",
                &names(self.categories.iter().map(CategoryDef::name).collect()),
            )
            .field(
                "activities",
                &names(self.activities.iter().map(ActivityDef::name).collect()),
            )
            .field(
                "recipients",
                &names(self.recipients.iter().map(RecipientDef::name).collect()),
            )
            .field(
                "holds",
                &names(self.holds.iter().map(HoldDef::name).collect()),
            )
            .field("tables", &self.tables)
            .field("choices", &self.choices)
            .field("disclosures", &self.disclosures)
            .finish()
    }
}

/// The rows of one table an export holds.
// [spec:pgorm:req:personal.export]
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct ExportedTable {
    /// The table's schema, `public` for a table the inventory names with
    /// none.
    pub schema: String,
    /// The table's name, unqualified.
    pub table: String,
    /// Its rows holding a field of the subject, in the order of their keys.
    pub rows: Vec<ExportedRow>,
}

/// One row of an export: its primary key and the subject's fields on it.
// [spec:pgorm:req:personal.export]
#[derive(Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct ExportedRow {
    /// The row's primary key, each column's value by its name.
    pub key: serde_json::Map<String, serde_json::Value>,
    /// The subject's fields on the row, each linked to them by its own
    /// link.
    pub fields: Vec<ExportedField>,
}

impl fmt::Debug for ExportedRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let key: Vec<(&String, &str)> = self.key.keys().map(|name| (name, PERSONAL)).collect();
        f.debug_struct("ExportedRow")
            .field("key", &key)
            .field("fields", &self.fields)
            .finish()
    }
}

/// One field of an export: the field and the column it is read from, its
/// label and category, and its value as JSON.
// [spec:pgorm:req:personal.export]
#[derive(Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct ExportedField {
    /// The field the column is read into, its column's name for a table
    /// described as data naming none.
    pub field: String,
    /// The column the layer read.
    pub column: String,
    /// The label exports and the reports name it by.
    pub label: String,
    /// The name of its category, which the export's `categories` hold
    /// whole.
    pub category: String,
    /// Its value as `to_jsonb` writes it, which `Debug` masks.
    pub value: serde_json::Value,
}

impl fmt::Debug for ExportedField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExportedField")
            .field("field", &self.field)
            .field("column", &self.column)
            .field("label", &self.label)
            .field("category", &self.category)
            .field("value", &PERSONAL)
            .finish()
    }
}

/// A catalog entry the layer names, by its name.
#[derive(Deserialize)]
pub(super) struct Named {
    pub(super) name: String,
}

/// The export as the layer's function writes it.
#[derive(Deserialize)]
struct Written {
    subject: Person,
    digest: String,
    categories: Vec<Named>,
    activities: Vec<Named>,
    recipients: Vec<Named>,
    holds: Vec<Named>,
    tables: Vec<WrittenTable>,
    choices: Vec<ChoiceRecord>,
    disclosures: Vec<DisclosureRecord>,
}

#[derive(Deserialize)]
struct WrittenTable {
    schema: String,
    table: String,
    rows: Vec<WrittenRow>,
}

#[derive(Deserialize)]
struct WrittenRow {
    key: serde_json::Map<String, serde_json::Value>,
    fields: Vec<WrittenField>,
}

#[derive(Deserialize)]
struct WrittenField {
    column: String,
    label: String,
    category: String,
    value: serde_json::Value,
}

/// The declarations `named` names, each the inventory's own, refused where
/// the inventory holds none of that name.
pub(super) fn declared<T: Clone>(
    named: &[Named],
    held: &[T],
    name: fn(&T) -> &str,
    kind: &str,
) -> Result<Vec<T>, Error> {
    named
        .iter()
        .map(|named| {
            held.iter()
                .find(|declared| name(declared) == named.name)
                .cloned()
                .ok_or_else(|| {
                    Error::Json(format!(
                        "the layer names the {kind} `{}`, which the inventory does not declare",
                        named.name
                    ))
                })
        })
        .collect()
}

impl<R, Cx> Inventory<R, Cx> {
    /// The export the layer wrote as `json`, its declarations the
    /// inventory's and each field named by its field beside its column.
    // [spec:pgorm:req:personal.export]
    pub(super) fn exported(&self, json: serde_json::Value) -> Result<SubjectExport, Error> {
        let written: Written = serde_json::from_value(json)
            .map_err(|error| Error::Json(format!("the layer's export cannot be read: {error}")))?;
        let tables = written
            .tables
            .into_iter()
            .map(|table| ExportedTable {
                rows: table
                    .rows
                    .into_iter()
                    .map(|row| ExportedRow {
                        key: row.key,
                        fields: row
                            .fields
                            .into_iter()
                            .map(|field| ExportedField {
                                field: self.field_name(&table.schema, &table.table, &field.column),
                                column: field.column,
                                label: field.label,
                                category: field.category,
                                value: field.value,
                            })
                            .collect(),
                    })
                    .collect(),
                schema: table.schema,
                table: table.table,
            })
            .collect();
        Ok(SubjectExport {
            subject: written.subject,
            digest: written.digest,
            categories: declared(
                &written.categories,
                &self.categories,
                CategoryDef::name,
                "category",
            )?,
            activities: declared(
                &written.activities,
                &self.activities,
                ActivityDef::name,
                "activity",
            )?,
            recipients: declared(
                &written.recipients,
                &self.recipients,
                RecipientDef::name,
                "recipient",
            )?,
            holds: declared(&written.holds, &self.holds, HoldDef::name, "hold")?,
            tables,
            choices: written.choices,
            disclosures: written.disclosures,
        })
    }
}
