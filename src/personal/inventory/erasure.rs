//! A subject's erasure report, as [`Inventory::erase`] reads it from the
//! layer's `erase_<subject>` function: counts, categories, holds, links and
//! dates, never a value or a key.

use std::fmt;

use serde::{Deserialize, Serialize};

use super::super::{CategoryDef, RecipientDef};
use super::Inventory;
use super::exported::{Named, Person, declared};
use super::records::{DisclosureRecord, Recipients};
use crate::Error;

/// What erasing one person did, within the call's reach: table by table
/// the rows deleted and updated and each field erased, pseudonymised, held
/// or shared; the tables kept outside the call's context; the categories
/// reached; the recipients the person's data reached, whom the erasure is
/// passed on to; and the records of their choices and disclosures kept.
///
/// A pseudonymised field is reported as pseudonymised and never as erased:
/// whoever holds the key can test a guessed value against its pseudonym. A
/// second erasure of the same person changes nothing and reports no row
/// changed. Rows the database deletes by a foreign key's `CASCADE` are the
/// database's, and are not counted.
// [spec:pgorm:req:personal.erase]
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct ErasureReport {
    /// Whom the call erased: their subject and the identifier it was
    /// given.
    pub subject: Person,
    /// The digest of the layer that erased them, the inventory's.
    pub digest: String,
    /// Each table the erasure changed, held or shared something of, in the
    /// order it took them, each before every table it references.
    pub tables: Vec<ErasedTable>,
    /// The tables outside the call's context, which it neither read nor
    /// changed.
    pub outside: Vec<OutsideTable>,
    /// The categories of every field reported, each once, with every key
    /// they were declared with and their facts.
    pub categories: Vec<CategoryDef>,
    /// The recipients the person's data of those categories reached.
    pub recipients: Recipients,
    /// The records of the person's choices and disclosures, which erasure
    /// keeps.
    pub records: KeptRecords,
}

/// What an erasure did to one table.
// [spec:pgorm:req:personal.erase]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ErasedTable {
    /// The table's schema, `public` for a table the inventory names with
    /// none.
    pub schema: String,
    /// The table's name, unqualified.
    pub table: String,
    /// The rows deleted, a field of each erased by a category deleting the
    /// row.
    pub deleted: u64,
    /// The rows updated, each counted once however many of its fields the
    /// erasure wrote.
    pub updated: u64,
    /// Each field erased, `NULL`ed, replaced or deleted with its row.
    pub erased: Vec<ErasedField>,
    /// Each field pseudonymised, which stays linked to the person.
    pub pseudonymised: Vec<PseudonymisedField>,
    /// Each field kept while its hold's period runs.
    pub held: Vec<HeldField>,
    /// Each field of an `all` another link still holds a subject on.
    pub shared: Vec<SharedField>,
}

/// A field an erasure erased.
// [spec:pgorm:req:personal.erase]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ErasedField {
    /// The field the column is read into.
    pub field: String,
    /// The column.
    pub column: String,
    /// The name of its category, which the report's `categories` hold
    /// whole.
    pub category: String,
    /// The category's erasure: `null`, `replace` or `delete_row`.
    pub erasure: String,
    /// The rows whose value it changed, none already erased among them.
    pub rows: u64,
}

/// A field an erasure pseudonymised: still personal data, linked to the
/// person by whoever holds the key.
// [spec:pgorm:req:personal.erase]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct PseudonymisedField {
    /// The field the column is read into.
    pub field: String,
    /// The column.
    pub column: String,
    /// The name of its category, which the report's `categories` hold
    /// whole.
    pub category: String,
    /// The rows whose value became a pseudonym, none already one among
    /// them.
    pub rows: u64,
}

/// A field an erasure kept for its hold, until the sweep erases it.
// [spec:pgorm:req:personal.erase]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct HeldField {
    /// The field the column is read into.
    pub field: String,
    /// The column.
    pub column: String,
    /// The name of its category, which the report's `categories` hold
    /// whole.
    pub category: String,
    /// The hold keeping it, by name.
    pub hold: String,
    /// The rows whose period still runs, or has not started.
    pub rows: u64,
    /// When the last of their periods ends, `None` while one has not
    /// started, its row's clock being `NULL`.
    pub until: Option<PeriodEnd>,
}

/// A field of an `all` kept because another of its links still holds a
/// subject: not a hold, and it ends with the last of them.
// [spec:pgorm:req:personal.erase]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct SharedField {
    /// The field the column is read into.
    pub field: String,
    /// The column.
    pub column: String,
    /// The name of its category, which the report's `categories` hold
    /// whole.
    pub category: String,
    /// The rows whose other links still hold a subject.
    pub rows: u64,
    /// The links still holding a subject, by column.
    pub links: Vec<String>,
}

/// A table outside an erasure's context.
// [spec:pgorm:req:personal.erase]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct OutsideTable {
    /// The table's schema, `public` for a table the inventory names with
    /// none.
    pub schema: String,
    /// The table's name, unqualified.
    pub table: String,
}

/// The records an erasure keeps of a person's choices and disclosures, and
/// their hold.
// [spec:pgorm:req:personal.erase]
// [spec:pgorm:req:personal.evidence]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct KeptRecords {
    /// The evidence's hold, by name.
    pub hold: String,
    /// The entries of the person's choices kept, the `erased` entry the
    /// erasure appended among them.
    pub choices: u64,
    /// The disclosure records kept.
    pub disclosures: u64,
    /// When the evidence's period ends, counted from the erasure.
    pub until: jiff::Timestamp,
}

/// When a held field's period ends: an instant where its clock is a
/// timestamp with time zone, and a date and time where it is a date or a
/// timestamp without one.
// [spec:pgorm:req:personal.erase]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum PeriodEnd {
    /// An instant: the clock is a `timestamp with time zone`.
    At(jiff::Timestamp),
    /// A date and time in no time zone: the clock is a `date` or a
    /// `timestamp`.
    Local(jiff::civil::DateTime),
}

impl fmt::Display for PeriodEnd {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::At(at) => at.fmt(f),
            Self::Local(at) => at.fmt(f),
        }
    }
}

/// The report as the layer's function writes it.
#[derive(Deserialize)]
struct Written {
    subject: Person,
    digest: String,
    tables: Vec<WrittenTable>,
    outside: Vec<OutsideTable>,
    categories: Vec<String>,
    recipients: Vec<Named>,
    disclosures: Vec<DisclosureRecord>,
    records: KeptRecords,
}

#[derive(Deserialize)]
struct WrittenTable {
    schema: String,
    table: String,
    deleted: u64,
    updated: u64,
    erased: Vec<WrittenField>,
    pseudonymised: Vec<WrittenField>,
    held: Vec<WrittenField>,
    shared: Vec<WrittenField>,
}

/// One field of a table's report, its keys those its list writes.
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
    #[serde(default)]
    links: Vec<String>,
}

impl PeriodEnd {
    /// The end the layer wrote as `text`, `to_jsonb`'s spelling of a
    /// `timestamp with time zone` or a `timestamp`.
    pub(super) fn read(text: &str) -> Result<Self, Error> {
        match text.parse::<jiff::Timestamp>() {
            Ok(at) => Ok(Self::At(at)),
            Err(_) => text.parse().map(Self::Local).map_err(|error| {
                Error::Json(format!(
                    "the layer's period end `{text}` cannot be read: {error}"
                ))
            }),
        }
    }
}

impl<R, Cx> Inventory<R, Cx> {
    /// The report the layer wrote as `json`, each field named by its field
    /// beside its column and the categories and recipients the inventory's.
    // [spec:pgorm:req:personal.erase]
    pub(super) fn erased(&self, json: serde_json::Value) -> Result<ErasureReport, Error> {
        let written: Written = serde_json::from_value(json).map_err(|error| {
            Error::Json(format!(
                "the layer's erasure report cannot be read: {error}"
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
            tables.push(ErasedTable {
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
                shared: table
                    .shared
                    .into_iter()
                    .map(|written| SharedField {
                        field: field(&written.column),
                        column: written.column,
                        category: written.category,
                        rows: written.rows,
                        links: written.links,
                    })
                    .collect(),
                schema: table.schema,
                table: table.table,
            });
        }
        let named: Vec<Named> = written
            .categories
            .iter()
            .map(|name| Named { name: name.clone() })
            .collect();
        let declared_recipients = declared(
            &written.recipients,
            &self.recipients,
            RecipientDef::name,
            "recipient",
        )?;
        Ok(ErasureReport {
            subject: written.subject,
            digest: written.digest,
            tables,
            outside: written.outside,
            categories: declared(&named, &self.categories, CategoryDef::name, "category")?,
            recipients: Recipients::reached(
                declared_recipients,
                &written.disclosures,
                &written.categories,
            ),
            records: written.records,
        })
    }
}
