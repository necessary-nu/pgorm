//! A table described as data, held to what the compile-time checks hold a
//! derived entity to.

use pgorm_query::{ColumnType, TableName, Value};

use super::check::{self, ColumnFacts, DataFacts, LinkFacts, LinkItem, TableFacts, note};
use super::{ColumnData, Erase, Link, PersonalError, default_label};
use crate::entity::{ColumnDefault, table_label_of};
use crate::{TableColumn, TableShape};

/// One link of a column's `of`, owned so the facts can borrow it.
struct OwnedItem {
    name: String,
    via: bool,
    related: bool,
}

/// A personal column's link, owned so the facts can borrow it.
enum OwnedLink {
    Row,
    One(OwnedItem),
    Any(Vec<OwnedItem>),
    All(Vec<String>),
}

impl TableColumn {
    /// The name a personal or classified column is named by in exports and
    /// the reports: its `personal_label`, or its category's label and its
    /// name.
    // [spec:pgorm:def:personal.field]
    pub fn personal_label(&self) -> Option<String> {
        let data = self.def.data.as_ref()?;
        Some(match data.label() {
            Some(label) => label.to_owned(),
            None => default_label(data.category(), &self.name.to_string()),
        })
    }

    /// The field a personal or classified column is read into, which an
    /// export names beside its column: its
    /// [`personal_field`](crate::ColumnDef::personal_field), or its column's
    /// name.
    // [spec:pgorm:req:personal.export]
    pub fn personal_field(&self) -> Option<String> {
        let data = self.def.data.as_ref()?;
        Some(
            data.field()
                .map_or_else(|| self.name.to_string(), str::to_owned),
        )
    }
}

impl TableShape {
    /// Refuse what the table's declarations of personal and classified data
    /// cannot mean, in the words the compile-time checks refuse a derived
    /// entity's in: each subject's and category's name, each activity,
    /// recipient, hold and scheme a column's category reaches, and each
    /// column's category, link and clock, the refusals of `personal.checks`,
    /// `personal.retention-clock` and `personal.no-personal-data` that a
    /// table built as the program runs can earn.
    ///
    /// A shape built as the program runs has no compile time to be refused
    /// in, so an inventory refuses one reaching it for what this refuses.
    // [spec:pgorm:def:personal.as-data]
    // [spec:pgorm:req:personal.checks]
    // [spec:pgorm:req:personal.retention-clock]
    // [spec:pgorm:req:personal.no-personal-data]
    pub fn check_personal(&self) -> Result<(), PersonalError> {
        let mut refusals = Vec::new();
        for column in &self.columns {
            if let Some(subject) = column.def.get_subject() {
                subject.refusals(&mut refusals);
            }
            if let Some(category) = column.def.get_category() {
                category.refusals(&mut refusals);
            }
        }
        let owned: Vec<Option<OwnedLink>> = self
            .columns
            .iter()
            .map(|column| self.owned_link(column))
            .collect();
        let items: Vec<Vec<LinkItem<'_>>> = owned
            .iter()
            .map(|link| match link {
                Some(OwnedLink::One(item)) => vec![item.facts()],
                Some(OwnedLink::Any(items)) => items.iter().map(OwnedItem::facts).collect(),
                _ => Vec::new(),
            })
            .collect();
        let alls: Vec<Vec<&str>> = owned
            .iter()
            .map(|link| match link {
                Some(OwnedLink::All(links)) => links.iter().map(String::as_str).collect(),
                _ => Vec::new(),
            })
            .collect();
        let names: Vec<String> = self.columns.iter().map(|c| c.name.to_string()).collect();
        let columns: Vec<ColumnFacts<'_>> = self
            .columns
            .iter()
            .enumerate()
            .map(|(index, column)| {
                let of = match &owned[index] {
                    Some(OwnedLink::One(_)) => Some(LinkFacts::One(items[index][0])),
                    Some(OwnedLink::Any(_)) => Some(LinkFacts::Any(&items[index])),
                    Some(OwnedLink::All(_)) => Some(LinkFacts::All(&alls[index])),
                    Some(OwnedLink::Row) | None => None,
                };
                self.column_facts(index, column, &names[index], of)
            })
            .collect();
        let facts = TableFacts {
            model: &self.label,
            columns: &columns,
            of: None,
            no_personal_data: self.no_personal_data,
        };
        for index in 0..columns.len() {
            note(&mut refusals, check::column(&facts, index));
        }
        match refusals.is_empty() {
            true => Ok(()),
            false => Err(PersonalError::Declaration(refusals)),
        }
    }

    fn owned_link(&self, column: &TableColumn) -> Option<OwnedLink> {
        let Some(ColumnData::Personal { link, .. }) = &column.def.data else {
            return None;
        };
        Some(match link {
            Link::Row => OwnedLink::Row,
            _ if column.is_own_link() => OwnedLink::Row,
            Link::Column(_) | Link::Via(_) => OwnedLink::One(self.owned_item(link)),
            Link::Any(links) => OwnedLink::Any(links.iter().map(|l| self.owned_item(l)).collect()),
            Link::All(links) => OwnedLink::All(links.clone()),
        })
    }

    fn owned_item(&self, link: &Link) -> OwnedItem {
        match link {
            Link::Column(name) => OwnedItem {
                name: name.clone(),
                via: false,
                related: false,
            },
            Link::Via(table) => OwnedItem {
                name: table_label_of(table),
                via: true,
                related: self.reaches(table),
            },
            Link::Row => OwnedItem::nested("the row's subject column"),
            Link::Any(_) => OwnedItem::nested("any(..)"),
            Link::All(_) => OwnedItem::nested("all(..)"),
        }
    }

    /// Whether one of the table's belongs-to relations reaches `table`, by
    /// its name as written: a name spelled at run time and one an entity's
    /// type spells are the same table.
    fn reaches(&self, table: &TableName) -> bool {
        let label = table_label_of(table);
        self.relations.iter().any(|relation| {
            relation
                .def
                .to_tbl
                .table_name()
                .map(table_label_of)
                .as_deref()
                == Some(&*label)
        })
    }

    fn column_facts<'a>(
        &'a self,
        index: usize,
        column: &'a TableColumn,
        name: &'a str,
        of: Option<LinkFacts<'a>>,
    ) -> ColumnFacts<'a> {
        let def = &column.def;
        let col_type = def.get_column_type();
        let data = match &def.data {
            None => DataFacts::None,
            Some(ColumnData::Personal { category, .. }) => DataFacts::Personal {
                written: category.name(),
                category: Some(category.check_facts()),
            },
            Some(ColumnData::Classified { category, .. }) => DataFacts::Classified {
                written: category.name(),
                category: Some(category.check_facts()),
            },
        };
        let replacement_fits = match def.get_category().map(super::CategoryDef::erase) {
            Some(Erase::Replace(value)) => fits(col_type, value),
            _ => true,
        };
        ColumnFacts {
            name,
            subject: def.get_subject().map(super::SubjectDef::name),
            data,
            of,
            nullable: def.is_null(),
            unique: def.unique,
            ignored: false,
            generated: matches!(
                def.default,
                Some(ColumnDefault::Identity(_) | ColumnDefault::Generated(..))
            ),
            immutable: def.is_immutable(),
            primary_key: self.key.contains(&index),
            text: is_text(col_type),
            clock: is_clock(col_type),
            retain_from: def.is_retain_from(),
            replacement_fits,
        }
    }
}

impl OwnedItem {
    fn nested(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            via: false,
            related: false,
        }
    }

    fn facts(&self) -> LinkItem<'_> {
        match self.via {
            true => LinkItem::Via {
                target: &self.name,
                related: self.related,
            },
            false => LinkItem::Column(&self.name),
        }
    }
}

pub(super) fn base(col_type: &ColumnType) -> &ColumnType {
    match col_type {
        ColumnType::Domain { base: under, .. } => base(under),
        other => other,
    }
}

fn is_text(col_type: &ColumnType) -> bool {
    matches!(base(col_type), ColumnType::Text | ColumnType::String(_))
}

/// Whether a column of `col_type` is a clock: a date, a timestamp or a
/// timestamp with time zone.
fn is_clock(col_type: &ColumnType) -> bool {
    matches!(
        base(col_type),
        ColumnType::Date | ColumnType::Timestamp | ColumnType::TimestampWithTimeZone
    )
}

/// Whether a column of `col_type` takes `value`, a `replace` category's
/// literal: text into text, a number into a number, a boolean into a
/// boolean.
fn fits(col_type: &ColumnType, value: &Value) -> bool {
    let col_type = base(col_type);
    match value {
        Value::String(_) | Value::Char(_) => {
            matches!(
                col_type,
                ColumnType::Text | ColumnType::String(_) | ColumnType::Char(_)
            )
        }
        Value::TinyInt(_)
        | Value::SmallInt(_)
        | Value::Int(_)
        | Value::BigInt(_)
        | Value::Unsigned(_)
        | Value::BigUnsigned(_) => matches!(
            col_type,
            ColumnType::SmallInteger
                | ColumnType::Integer
                | ColumnType::BigInteger
                | ColumnType::Decimal(_)
                | ColumnType::Float
                | ColumnType::Double
                | ColumnType::Money
        ),
        Value::Float(_) | Value::Double(_) => matches!(
            col_type,
            ColumnType::Float | ColumnType::Double | ColumnType::Decimal(_)
        ),
        Value::Bool(_) => matches!(col_type, ColumnType::Boolean),
        _ => false,
    }
}
