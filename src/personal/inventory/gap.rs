//! What an inventory holds and cannot account for.

use std::fmt;

use super::Inventory;
use super::refusals::listed;
use super::tables::{Tables, home, target};

/// What an inventory holds and cannot account for, which
/// [`Inventory::completeness`] lists, and what the database holds that the
/// inventory cannot see alone, which [`Inventory::verify`] lists: an empty
/// list of each is what a program's test asserts.
// [spec:pgorm:req:personal.completeness]
// [spec:pgorm:req:personal.verify]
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
    /// The database holds no personal-data layer in the layer's schema: its
    /// migrations are behind the program's.
    // [spec:pgorm:req:personal.verify]
    NoLayer {
        /// The schema the layer lives in, its subjects' one.
        schema: String,
        /// The digest the declarations write, which the file freezing them
        /// opens with.
        current: String,
    },
    /// The database's layer holds another digest than the declarations
    /// write: its migrations are behind or ahead of the program's.
    // [spec:pgorm:req:personal.verify]
    LayerDigest {
        /// The digest the catalog's `layer` row holds.
        frozen: String,
        /// The digest the declarations write, which the file freezing them
        /// opens with.
        current: String,
    },
    /// A table outside the layer's schema, which the inventory lacks, with
    /// a foreign key into a subject's home table: its rows are linked to a
    /// person and nothing says what in them is personal.
    // [spec:pgorm:req:personal.verify]
    UnlistedTable {
        /// The table, schema-qualified unless it is `public`'s.
        table: String,
        /// The foreign key, by its constraint's name.
        constraint: String,
        /// The home table it references.
        home: String,
        /// The subject whose home table it is.
        subject: String,
    },
    /// A personal or classified column the database's table lacks.
    // [spec:pgorm:req:personal.verify]
    MissingColumn {
        /// The table, as the inventory names it.
        table: String,
        /// The column the inventory declares and the table lacks.
        column: String,
        /// The column's category, by name.
        category: String,
    },
    /// A personal or classified column the database holds under another
    /// type than the inventory declares.
    // [spec:pgorm:req:personal.verify]
    ColumnType {
        /// The table, as the inventory names it.
        table: String,
        /// The column whose type differs.
        column: String,
        /// The type the inventory declares, as the database spells it.
        declared: String,
        /// The type the database holds, as `format_type` spells it.
        found: String,
    },
    /// A foreign key into a table erasure, the sweep or a disposal deletes
    /// from that the inventory's relations do not declare, which the order
    /// and the refusals of `build` were computed without.
    // [spec:pgorm:req:personal.verify]
    UndeclaredForeignKey {
        /// The table holding the foreign key.
        table: String,
        /// The foreign key, by its constraint's name.
        constraint: String,
        /// The table it references.
        references: String,
        /// Its `ON DELETE` action.
        on_delete: String,
    },
    /// A foreign key into a table erasure, the sweep or a disposal deletes
    /// from that an inventory's relation declares with another `ON DELETE`
    /// action than the database's.
    // [spec:pgorm:req:personal.verify]
    ForeignKeyAction {
        /// The table holding the foreign key.
        table: String,
        /// The foreign key, by its constraint's name.
        constraint: String,
        /// The table it references.
        references: String,
        /// The action the relation declares.
        declared: String,
        /// The action the database's foreign key takes.
        found: String,
    },
    /// pgcrypto missing from the schema the layer calls it in, where the
    /// layer pseudonymises.
    // [spec:pgorm:req:personal.verify]
    Pgcrypto {
        /// The schema the layer calls pgcrypto's functions in.
        schema: String,
        /// The schema the database holds the extension in, `None` where it
        /// holds none.
        found: Option<String>,
    },
    /// pgAudit is not installed in the database, where the inventory names
    /// an access record's role.
    // [spec:pgorm:req:personal.access-record]
    // [spec:pgorm:req:personal.verify]
    PgauditMissing {
        /// The role the inventory's access record grants to.
        role: String,
    },
    /// `pgaudit.role` is unset or set to another role than the inventory's
    /// access record names.
    // [spec:pgorm:req:personal.access-record]
    // [spec:pgorm:req:personal.verify]
    PgauditRole {
        /// The role the inventory's access record names.
        role: String,
        /// The value `pgaudit.role` holds, `None` where unset or empty.
        found: Option<String>,
    },
    /// The role the inventory's access record grants to does not exist in
    /// `pg_roles`.
    // [spec:pgorm:req:personal.access-record]
    // [spec:pgorm:req:personal.verify]
    AccessRecordRoleMissing {
        /// The role the inventory's access record names.
        role: String,
    },
    /// The role the inventory's access record grants to can log in, while
    /// it holds read grants on every classified column.
    // [spec:pgorm:req:personal.access-record]
    // [spec:pgorm:req:personal.verify]
    AccessRecordRoleCanLogin {
        /// The role the inventory's access record names.
        role: String,
    },
    /// `pgaudit.log_parameter` is enabled, which writes bound parameter
    /// values into the server's audit log.
    // [spec:pgorm:req:personal.access-record]
    // [spec:pgorm:req:personal.verify]
    PgauditLogParameter,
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
            Self::NoLayer { schema, current } => write!(
                f,
                "the database holds no personal-data layer in `{schema}`, and the declarations \
                 write the digest {current}: migrate it to the file freezing them"
            ),
            Self::LayerDigest { frozen, current } => write!(
                f,
                "the database's personal-data layer is at the digest {frozen}, and the \
                 declarations write {current}: migrate it to the file freezing them"
            ),
            Self::UnlistedTable {
                table,
                constraint,
                home,
                subject,
            } => write!(
                f,
                "`{table}` references `{home}`, the subject `{subject}`'s home table, through \
                 `{constraint}`, and the inventory lacks it: add it to the inventory and say what \
                 in it is personal"
            ),
            Self::MissingColumn {
                table,
                column,
                category,
            } => write!(
                f,
                "the database's `{table}` has no column `{column}`, which the inventory declares \
                 of the category `{category}`"
            ),
            Self::ColumnType {
                table,
                column,
                declared,
                found,
            } => write!(
                f,
                "the database holds `{table}`.`{column}` as {found}, and the inventory declares \
                 it {declared}"
            ),
            Self::UndeclaredForeignKey {
                table,
                constraint,
                references,
                on_delete,
            } => write!(
                f,
                "`{table}`'s foreign key `{constraint}` references `{references}`, which erasure, \
                 the sweep or a disposal deletes from, ON DELETE {on_delete}, and no relation of \
                 the inventory declares it"
            ),
            Self::ForeignKeyAction {
                table,
                constraint,
                references,
                declared,
                found,
            } => write!(
                f,
                "`{table}`'s foreign key `{constraint}` into `{references}` is ON DELETE {found}, \
                 and the inventory's relation declares it ON DELETE {declared}"
            ),
            Self::Pgcrypto { schema, found } => match found {
                Some(found) => write!(
                    f,
                    "the layer pseudonymises by pgcrypto in `{schema}`, and the database holds \
                     pgcrypto in `{found}`"
                ),
                None => write!(
                    f,
                    "the layer pseudonymises by pgcrypto in `{schema}`, and the database holds no \
                     pgcrypto"
                ),
            },
            Self::PgauditMissing { role } => write!(
                f,
                "the inventory's access record names the role `{role}`, and the database holds no \
                 `pgaudit` extension: add `pgaudit` to `shared_preload_libraries` and run `CREATE \
                 EXTENSION pgaudit`"
            ),
            Self::PgauditRole { role, found } => match found {
                Some(found) => write!(
                    f,
                    "the inventory's access record names the role `{role}`, and `pgaudit.role` is \
                     `{found}`"
                ),
                None => write!(
                    f,
                    "the inventory's access record names the role `{role}`, and `pgaudit.role` is \
                     unset"
                ),
            },
            Self::AccessRecordRoleMissing { role } => write!(
                f,
                "the database holds no role `{role}`, which the inventory's access record grants \
                 to: create it with `NOLOGIN`"
            ),
            Self::AccessRecordRoleCanLogin { role } => write!(
                f,
                "the access record's role `{role}` can log in (`LOGIN`), and it holds read grants \
                 on every classified column: alter it to `NOLOGIN`"
            ),
            Self::PgauditLogParameter => write!(
                f,
                "`pgaudit.log_parameter` is `on`, which writes bound parameter values into the \
                 audit log: leave it `off`"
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
