//! What an inventory holds and cannot account for.

use std::fmt;

use super::Inventory;
use super::refusals::listed;
use super::tables::{Tables, home, target};

/// What an inventory holds and cannot account for, which
/// [`Inventory::completeness`] lists: an empty list is what a program's
/// test asserts.
// [spec:pgorm:req:personal.completeness]
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Gap {
    /// A table linking a subject, by a subject column or by a belongs-to
    /// relation into the subject's home table, that holds neither a
    /// personal field nor `no_personal_data`: nobody has said what in it is
    /// personal.
    Unreviewed {
        /// The table.
        table: String,
        /// The subjects it links, by name.
        subjects: Vec<String>,
    },
    /// A belongs-to relation into a subject's home table whose column is
    /// not of the subject's type, which links the row to a person while its
    /// type says nothing of it.
    UntypedLink {
        /// The table holding the relation.
        table: String,
        /// The relation, as its table names it.
        relation: String,
        /// The column referencing the home table.
        column: String,
        /// The home table it references.
        home: String,
        /// The subject whose home table it is.
        subject: String,
    },
    /// A category naming no level, where another names one: a scheme
    /// levels all of the data or says nothing of what it leaves out.
    Unlevelled {
        /// The category.
        category: String,
        /// The scheme the other categories are levelled by.
        scheme: String,
    },
}

impl fmt::Display for Gap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreviewed { table, subjects } => {
                let named = match subjects.as_slice() {
                    [one] => format!("the subject `{one}`"),
                    _ => format!("the subjects {}", listed(subjects)),
                };
                write!(
                    f,
                    "`{table}` links {named} and holds neither a personal field nor \
                     `no_personal_data`: mark what in it is personal, or say \
                     `no_personal_data` once it is reviewed"
                )
            }
            Self::UntypedLink {
                table,
                relation,
                column,
                home,
                subject,
            } => write!(
                f,
                "relation `{relation}` of `{table}` references `{home}`, the subject \
                 `{subject}`'s home table, through `{column}`, which is not of the subject's \
                 type: the row is linked to a person while its type says nothing of it"
            ),
            Self::Unlevelled { category, scheme } => write!(
                f,
                "the category `{category}` names no level of `{scheme}`, which levels the \
                 inventory's other categories: a scheme levels all of the data"
            ),
        }
    }
}

impl<R, Cx> Inventory<R, Cx> {
    /// What the inventory holds and cannot account for: each table linking
    /// a subject that holds neither a personal field nor
    /// `no_personal_data`; each belongs-to relation into a subject's home
    /// table through a column not of the subject's type; and, where any
    /// category names a level, each category naming none. A column added to
    /// a table that links a subject is no gap, since it changes the layer;
    /// a table the inventory lacks is the database's to show.
    // [spec:pgorm:req:personal.completeness]
    pub fn completeness(&self) -> Vec<Gap> {
        let tables = Tables::new(&self.tables);
        let homes: Vec<(String, &str)> = self
            .tables
            .iter()
            .enumerate()
            .filter_map(|(index, table)| {
                home(table).map(|subject| (tables.labels[index].clone(), subject.name()))
            })
            .collect();
        let mut gaps = Vec::new();
        for (index, shape) in self.tables.iter().enumerate() {
            let label = &tables.labels[index];
            let mut subjects: Vec<String> = Vec::new();
            for (_, subject) in tables.subject_columns(index) {
                if !subjects.iter().any(|seen| seen == subject.name()) {
                    subjects.push(subject.name().to_owned());
                }
            }
            for relation in &shape.relations {
                let Some(referenced) = target(&relation.def) else {
                    continue;
                };
                let Some((home, subject)) = homes.iter().find(|(home, _)| *home == referenced)
                else {
                    continue;
                };
                if !subjects.iter().any(|seen| seen == subject) {
                    subjects.push((*subject).to_owned());
                }
                let column = relation.def.columns.first().0.to_string();
                let typed = relation.def.columns.arity() == 1
                    && shape.columns.iter().any(|candidate| {
                        candidate.name.to_string() == column
                            && candidate
                                .def
                                .get_subject()
                                .is_some_and(|of| of.name() == *subject)
                    });
                if !typed {
                    gaps.push(Gap::UntypedLink {
                        table: label.clone(),
                        relation: relation.label.clone(),
                        column,
                        home: home.clone(),
                        subject: (*subject).to_owned(),
                    });
                }
            }
            let personal = shape
                .columns
                .iter()
                .any(|column| column.def.get_personal().is_some());
            if !subjects.is_empty() && !personal && !shape.declares_no_personal_data() {
                gaps.push(Gap::Unreviewed {
                    table: label.clone(),
                    subjects,
                });
            }
        }
        if let Some(scheme) = &self.scheme {
            for category in &self.categories {
                if category.level().is_none() {
                    gaps.push(Gap::Unlevelled {
                        category: category.name().to_owned(),
                        scheme: scheme.name().to_owned(),
                    });
                }
            }
        }
        gaps
    }
}
