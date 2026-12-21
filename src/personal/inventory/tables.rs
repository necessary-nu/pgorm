//! The inventory's tables as its checks read them: by their names, their
//! subject columns, their home subjects, and the subjects each personal
//! column is linked to.

use pgorm_query::TableName;

use super::super::{Erase, Link, SubjectDef};
use crate::entity::table_label_of;
use crate::{RelationDef, TableColumn, TableShape};

/// The subject whose home table `table` is: the subject of its primary
/// key's one column, where that is a subject column.
pub(super) fn home(table: &TableShape) -> Option<&SubjectDef> {
    match table.key.as_slice() {
        [index] => table.columns[*index].def.get_subject(),
        _ => None,
    }
}

/// The table a relation references, as an inventory names a table.
pub(super) fn target(relation: &RelationDef) -> Option<String> {
    relation.to_tbl.table_name().map(table_label_of)
}

/// Which of an inventory's tables erasure, the sweep and a disposal delete
/// rows from, by the tables' positions.
pub(super) struct Deleting {
    /// Erasure deletes from it: a personal field's category deletes the
    /// row.
    pub(super) erased: Vec<bool>,
    /// The sweep deletes from it: a timed category, personal or classified,
    /// deletes the row.
    pub(super) swept: Vec<bool>,
    /// A disposal deletes from it: it is scoped, under a context holding
    /// scopes.
    pub(super) disposed: Vec<bool>,
}

impl Deleting {
    /// Whether anything deletes from the table at `index`.
    pub(super) fn any(&self, index: usize) -> bool {
        self.erased[index] || self.swept[index] || self.disposed[index]
    }
}

/// The tables of an inventory, each by the name its refusals give it.
pub(super) struct Tables<'a> {
    pub(super) shapes: &'a [TableShape],
    pub(super) labels: Vec<String>,
}

impl<'a> Tables<'a> {
    pub(super) fn new(shapes: &'a [TableShape]) -> Self {
        Self {
            shapes,
            labels: shapes
                .iter()
                .map(|shape| table_label_of(&shape.table))
                .collect(),
        }
    }

    /// Which tables erasure, the sweep and a disposal delete from, a
    /// disposal only where the context holds scopes.
    pub(super) fn deleting(&self, scoped: bool) -> Deleting {
        let deletes = |column: &TableColumn, swept: bool| {
            column.def.get_category().is_some_and(|category| {
                matches!(category.erase(), Erase::DeleteRow)
                    && match swept {
                        true => category.retain().is_timed(),
                        false => category.is_personal(),
                    }
            })
        };
        Deleting {
            erased: self
                .shapes
                .iter()
                .map(|shape| shape.columns.iter().any(|column| deletes(column, false)))
                .collect(),
            swept: self
                .shapes
                .iter()
                .map(|shape| shape.columns.iter().any(|column| deletes(column, true)))
                .collect(),
            disposed: self
                .shapes
                .iter()
                .map(|shape| scoped && !shape.scopes().is_empty())
                .collect(),
        }
    }

    /// The first table named `label`.
    pub(super) fn index(&self, label: &str) -> Option<usize> {
        self.labels.iter().position(|seen| seen == label)
    }

    /// The table `table` names, where the inventory holds it.
    pub(super) fn find(&self, table: &TableName) -> Option<usize> {
        self.index(&table_label_of(table))
    }

    /// The table `relation` references, where the inventory holds it.
    pub(super) fn referenced(&self, relation: &RelationDef) -> Option<usize> {
        target(relation).and_then(|label| self.index(&label))
    }

    pub(super) fn subject_columns(&self, index: usize) -> Vec<(&'a TableColumn, &'a SubjectDef)> {
        self.shapes[index]
            .columns
            .iter()
            .filter_map(|column| column.def.get_subject().map(|subject| (column, subject)))
            .collect()
    }

    /// The table's one subject column, where it holds exactly one.
    fn row_subject(&self, index: usize) -> Option<(&'a TableColumn, &'a SubjectDef)> {
        match self.subject_columns(index).as_slice() {
            [one] => Some(*one),
            _ => None,
        }
    }

    fn column(&self, index: usize, name: &str) -> Option<&'a TableColumn> {
        self.shapes[index]
            .columns
            .iter()
            .find(|column| column.name.to_string() == name)
    }

    /// The subjects `column`, a personal column of the table at `index`, is
    /// linked to, each once: none where its link names what the table or
    /// the inventory lacks, which a refusal names.
    pub(super) fn subjects_of(&self, index: usize, column: &'a TableColumn) -> Vec<&'a SubjectDef> {
        let Some((_, link)) = column.def.get_personal() else {
            return Vec::new();
        };
        let found = match column.is_own_link() {
            true => column.def.get_subject().into_iter().collect(),
            false => self.link_subjects(index, link),
        };
        let mut subjects: Vec<&SubjectDef> = Vec::new();
        for subject in found {
            if !subjects.iter().any(|seen| seen.name() == subject.name()) {
                subjects.push(subject);
            }
        }
        subjects
    }

    fn link_subjects(&self, index: usize, link: &Link) -> Vec<&'a SubjectDef> {
        match link {
            Link::Row => self
                .row_subject(index)
                .map(|(_, subject)| subject)
                .into_iter()
                .collect(),
            Link::Column(name) => self
                .column(index, name)
                .and_then(|column| column.def.get_subject())
                .into_iter()
                .collect(),
            Link::Via(table) => self
                .find(table)
                .and_then(|target| self.row_subject(target))
                .map(|(_, subject)| subject)
                .into_iter()
                .collect(),
            Link::Any(links) => links
                .iter()
                .flat_map(|link| self.link_subjects(index, link))
                .collect(),
            Link::All(names) => names
                .iter()
                .filter_map(|name| self.column(index, name))
                .filter_map(|column| column.def.get_subject())
                .collect(),
        }
    }

    /// Whether erasing a subject through the subject column `through` of
    /// the table at `index` deletes its rows first: a personal column of a
    /// category deleting the row, with no hold, is erased through it, its
    /// own value or the column its link names.
    pub(super) fn deleted_through(&self, index: usize, through: &str) -> bool {
        let row = self
            .row_subject(index)
            .map(|(column, _)| column.name.to_string());
        let names = |link: &Link| match link {
            Link::Column(name) => name == through,
            Link::Row => row.as_deref() == Some(through),
            _ => false,
        };
        self.shapes[index].columns.iter().any(|column| {
            let Some((category, link)) = column.def.get_personal() else {
                return false;
            };
            if !matches!(category.erase(), Erase::DeleteRow) || category.hold().is_some() {
                return false;
            }
            match (column.is_own_link(), link) {
                (true, _) => column.name.to_string() == through,
                (false, Link::Any(links)) => links.iter().any(names),
                (false, link) => names(link),
            }
        })
    }
}
