//! The line of its classification a personal or classified column's comment
//! ends with, which `create_comments_from_entity` and the generated layer
//! both write.

use super::{CategoryDef, Link, Period, Retain};
use crate::entity::table_label_of;
use crate::{TableColumn, TableShape};

impl TableColumn {
    /// Whether the column is a subject column personal in its own right, its
    /// subject its own value.
    pub(crate) fn is_own_link(&self) -> bool {
        self.def.get_subject().is_some()
            && match self.def.get_personal() {
                Some((_, Link::Row)) => true,
                Some((_, Link::Column(name))) => *name == self.name.to_string(),
                _ => false,
            }
    }
}

impl TableShape {
    /// The comment the table writes on its column `name`: the comment the
    /// column declares, if any, followed for a personal or classified column
    /// by a line of its classification, `personal data: cv_answer of
    /// educator; classified restricted; erased by delete_row; kept until
    /// erasure`, its level's clause absent where its category names none.
    /// `None` for a column the table lacks, and for one declaring no comment
    /// and holding neither personal nor classified data.
    ///
    /// A personal field's subjects are named as its row holds them: a
    /// subject column's subject, and for a link `via` another table, that
    /// table's subject, `of invoice's subject`. Several links of an `any` are
    /// joined by `or`, those of an `all` by `and`.
    // [spec:pgorm:def:personal.catalog]
    pub fn column_comment(&self, name: &str) -> Option<String> {
        let column = self
            .columns
            .iter()
            .find(|column| column.name.to_string() == name)?;
        column_comment(self, column)
    }
}

/// The comment `shape` writes on `column`, as [`TableShape::column_comment`]
/// describes it.
// [spec:pgorm:def:personal.catalog]
pub(crate) fn column_comment(shape: &TableShape, column: &TableColumn) -> Option<String> {
    let line = classification(shape, column);
    match (&column.def.comment, line) {
        (Some(comment), Some(line)) => Some(format!("{comment}\n{line}")),
        (Some(comment), None) => Some(comment.clone()),
        (None, line) => line,
    }
}

/// The line of `column`'s classification, where it is personal or
/// classified.
fn classification(shape: &TableShape, column: &TableColumn) -> Option<String> {
    let category = column.def.get_category()?;
    let mut clauses = Vec::new();
    match column.def.get_personal() {
        Some((_, link)) => {
            let of = subjects(shape, column, link);
            clauses.push(match of {
                Some(of) => format!("personal data: {} of {of}", category.name()),
                None => format!("personal data: {}", category.name()),
            });
        }
        None => clauses.push(format!("classified data: {}", category.name())),
    }
    if let Some(level) = category.level() {
        clauses.push(format!("classified {}", level.name()));
    }
    clauses.push(format!("erased by {}", category.erase().as_str()));
    clauses.push(kept(shape, category));
    Some(clauses.join("; "))
}

/// The subjects `link`, `column`'s, names, as its row holds them: `None`
/// where the row holds none it names, which the shape's checks refuse.
fn subjects(shape: &TableShape, column: &TableColumn, link: &Link) -> Option<String> {
    if column.is_own_link() {
        return column
            .def
            .get_subject()
            .map(|subject| subject.name().to_owned());
    }
    let (items, joined): (Vec<String>, &str) = match link {
        Link::Any(links) => (links.iter().filter_map(|l| one(shape, l)).collect(), " or "),
        Link::All(columns) => (
            columns
                .iter()
                .filter_map(|name| one(shape, &Link::Column(name.clone())))
                .collect(),
            " and ",
        ),
        link => (one(shape, link).into_iter().collect(), ""),
    };
    let mut named: Vec<String> = Vec::new();
    for item in items {
        if !named.contains(&item) {
            named.push(item);
        }
    }
    (!named.is_empty()).then(|| named.join(joined))
}

/// The subject one link of a row names: its subject column's subject, or a
/// related table's.
fn one(shape: &TableShape, link: &Link) -> Option<String> {
    match link {
        Link::Row => {
            let mut subjects = shape.columns.iter().filter_map(|c| c.def.get_subject());
            match (subjects.next(), subjects.next()) {
                (Some(subject), None) => Some(subject.name().to_owned()),
                _ => None,
            }
        }
        Link::Column(name) => shape
            .columns
            .iter()
            .find(|column| column.name.to_string() == *name)
            .and_then(|column| column.def.get_subject())
            .map(|subject| subject.name().to_owned()),
        Link::Via(table) => Some(format!("{}'s subject", table_label_of(table))),
        Link::Any(_) | Link::All(_) => None,
    }
}

/// How long the category's fields are kept on the table's rows: `kept until
/// erasure`, `kept until deleted`, `kept 90 days from created_at`.
fn kept(shape: &TableShape, category: &CategoryDef) -> String {
    match category.retain() {
        Retain::UntilErasure => "kept until erasure".to_owned(),
        Retain::UntilDeleted => "kept until deleted".to_owned(),
        Retain::For { period, from } => {
            let clock = shape
                .columns
                .iter()
                .find(|column| column.def.is_retain_from())
                .map(|column| column.name.to_string())
                .or_else(|| from.clone());
            match clock {
                Some(clock) => format!("kept {} from {clock}", period_words(*period)),
                None => format!("kept {}", period_words(*period)),
            }
        }
    }
}

/// `1 day`, `90 days`, `6 years`.
pub(crate) fn period_words(period: Period) -> String {
    let (amount, unit) = match period {
        Period::Days(n) => (n, "day"),
        Period::Months(n) => (n, "month"),
        Period::Years(n) => (n, "year"),
    };
    match amount {
        1 => format!("1 {unit}"),
        n => format!("{n} {unit}s"),
    }
}
