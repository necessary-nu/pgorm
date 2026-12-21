//! How a personal field's subjects are found, and a column's part.

use std::sync::Arc;

use pgorm_query::TableName;

use super::CategoryDef;

/// How a personal field's subjects are found from its row.
// [spec:pgorm:def:personal.field]
// [spec:pgorm:def:personal.as-data]
#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    /// No `of`: the column itself where it is a subject column, and
    /// otherwise the row's one subject column.
    Row,
    /// `of = <column>`: the subject the column, a subject column of the same
    /// row, identifies.
    Column(String),
    /// `of = via(E)`: the subject of the row in the table a belongs-to
    /// relation of the row reaches, a row which itself links exactly one
    /// subject.
    Via(TableName),
    /// `of = any(<link>, ..)`: each subject its links name, the field
    /// exported to each and erased when any of them is erased. Each link is
    /// a [`Column`](Self::Column) or a [`Via`](Self::Via).
    Any(Vec<Link>),
    /// `of = all(<column>, ..)`: each subject its subject columns name, the
    /// field exported to each and erased only when the last of them is.
    All(Vec<String>),
}

#[doc(hidden)]
impl Link {
    /// `Via` the table `table` gives, or [`Row`](Self::Row) where it gives
    /// none: what the `Entity` derive writes for `of = via(E)`, `E` refused
    /// as the crate compiles where it is no entity.
    pub fn via_probe(table: Option<fn() -> TableName>) -> Self {
        match table {
            Some(table) => Self::Via(table()),
            None => Self::Row,
        }
    }
}

/// A personal or classified column's part of its
/// [`ColumnDef`](crate::ColumnDef).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ColumnData {
    Personal {
        category: Arc<CategoryDef>,
        link: Link,
        label: Option<String>,
        field: Option<String>,
    },
    Classified {
        category: Arc<CategoryDef>,
        label: Option<String>,
        field: Option<String>,
    },
}

impl ColumnData {
    pub(crate) fn category(&self) -> &CategoryDef {
        match self {
            Self::Personal { category, .. } | Self::Classified { category, .. } => category,
        }
    }

    pub(crate) fn label(&self) -> Option<&str> {
        match self {
            Self::Personal { label, .. } | Self::Classified { label, .. } => label.as_deref(),
        }
    }

    pub(crate) fn field(&self) -> Option<&str> {
        match self {
            Self::Personal { field, .. } | Self::Classified { field, .. } => field.as_deref(),
        }
    }
}

/// The default label of a personal or classified field: its category's
/// label and the field's name, `CV answer: qualifications`.
// [spec:pgorm:def:personal.field]
pub(crate) fn default_label(category: &CategoryDef, field: &str) -> String {
    format!("{}: {field}", category.label())
}
