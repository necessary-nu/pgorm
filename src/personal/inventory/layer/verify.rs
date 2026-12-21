//! What [`Inventory::verify`] reads of the database's catalogs: the layer's
//! digest, the foreign keys into the inventory's home tables and into the
//! tables it deletes from, the personal and classified columns, pgcrypto
//! where the layer pseudonymises, and pgAudit's extension, role and
//! settings where the inventory names an access record's role.

use pgorm_query::ForeignKeyAction;

use super::super::super::Erase;
use super::super::gap::Gap;
use super::super::tables::{Tables, home};
use super::super::{Inventory, Regimes};
use super::model::Table;
use super::sql::{ident, qualified};
use crate::database::LayerSql;
use crate::entity::table_label_of;
use crate::{Connection, Error, Reads, ScopeContext, TableShape};

/// Every foreign key outside the layer's schema and PostgreSQL's own, one
/// per constraint a partition does not inherit: its table, name, the table
/// it references, its `ON DELETE` action and its columns and theirs.
const FOREIGN_KEYS: &str = "SELECT cn.nspname::text, c.relname::text, k.conname::text, \
     fn.nspname::text, f.relname::text, k.confdeltype::text, ARRAY(SELECT a.attname::text FROM \
     pg_catalog.unnest(k.conkey) WITH ORDINALITY AS u(n, i) JOIN pg_catalog.pg_attribute AS a ON \
     a.attrelid = k.conrelid AND a.attnum = u.n ORDER BY u.i), ARRAY(SELECT a.attname::text FROM \
     pg_catalog.unnest(k.confkey) WITH ORDINALITY AS u(n, i) JOIN pg_catalog.pg_attribute AS a ON \
     a.attrelid = k.confrelid AND a.attnum = u.n ORDER BY u.i) FROM pg_catalog.pg_constraint AS k \
     JOIN pg_catalog.pg_class AS c ON c.oid = k.conrelid JOIN pg_catalog.pg_namespace AS cn ON \
     cn.oid = c.relnamespace JOIN pg_catalog.pg_class AS f ON f.oid = k.confrelid JOIN \
     pg_catalog.pg_namespace AS fn ON fn.oid = f.relnamespace WHERE k.contype = 'f' AND \
     k.conparentid = 0 AND cn.nspname <> $1 AND cn.nspname NOT IN ('pg_catalog', \
     'information_schema') ORDER BY 1, 2, 3";

/// Each column `$1`..`$4` name, schema, table, column and declared type,
/// with the type the database holds it under and the declared type as the
/// database spells it, `NULL` where it holds no such column or type.
const COLUMNS: &str = "SELECT pg_catalog.format_type(a.atttypid, a.atttypmod), \
     pg_catalog.format_type(pg_catalog.to_regtype(w.d), pg_catalog.to_regtypemod(w.d)) FROM ROWS \
     FROM (pg_catalog.unnest($1::text[]), pg_catalog.unnest($2::text[]), \
     pg_catalog.unnest($3::text[]), pg_catalog.unnest($4::text[])) WITH ORDINALITY AS w(s, t, c, d, \
     n) LEFT JOIN pg_catalog.pg_namespace AS ns ON ns.nspname = w.s LEFT JOIN \
     pg_catalog.pg_class AS r ON r.relnamespace = ns.oid AND r.relname = w.t AND r.relkind IN \
     ('r', 'p') LEFT JOIN pg_catalog.pg_attribute AS a ON a.attrelid = r.oid AND a.attname = w.c \
     AND a.attnum > 0 AND NOT a.attisdropped ORDER BY w.n";

/// The schema the database holds pgcrypto in.
const PGCRYPTO: &str = "SELECT n.nspname::text FROM pg_catalog.pg_extension AS e JOIN \
     pg_catalog.pg_namespace AS n ON n.oid = e.extnamespace WHERE e.extname = 'pgcrypto'";

/// Whether pgAudit is installed, what `pgaudit.role` is set to, whether the
/// inventory's access-record role exists and can log in, and what
/// `pgaudit.log_parameter` is set to.
const PGAUDIT: &str = "SELECT EXISTS (SELECT 1 FROM pg_catalog.pg_extension WHERE extname = \
     'pgaudit'), pg_catalog.current_setting('pgaudit.role', true), (SELECT r.rolcanlogin FROM \
     pg_catalog.pg_roles AS r WHERE r.rolname = $1), \
     pg_catalog.current_setting('pgaudit.log_parameter', true)";

/// One foreign key the database holds.
struct ForeignKey {
    schema: String,
    table: String,
    name: String,
    references: (String, String),
    action: String,
    columns: Vec<String>,
    referenced: Vec<String>,
}

impl<R: Regimes, Cx: ScopeContext> Inventory<R, Cx> {
    /// What the database holds that the inventory cannot see alone, as
    /// [`Gap`]s read from its catalogs on any [`Connection`]: the layer
    /// missing or at another digest, which a deployment whose migrations are
    /// behind or ahead of the program's shows; a table outside the layer's
    /// schema that the inventory lacks with a foreign key into a subject's
    /// home table; a personal or classified column the database lacks or
    /// holds under another type; a foreign key into a table erasure, the
    /// sweep or a disposal deletes from that the inventory's relations do
    /// not declare, or declare with another `ON DELETE` action, since
    /// `build`'s order and refusals were computed from the relations; and
    /// pgcrypto missing from its schema where the layer pseudonymises; and,
    /// where the inventory names an access record's role, pgAudit missing,
    /// `pgaudit.role` unset or set to another role, the role missing or
    /// able to log in, and `pgaudit.log_parameter` enabled.
    ///
    /// Beside [`completeness`](Self::completeness), an empty list is what a
    /// program's test against a database migrated to its head asserts.
    // [spec:pgorm:req:personal.verify]
    // [spec:pgorm:req:personal.access-record]
    pub async fn verify<C: Connection>(&self, conn: &C) -> Result<Vec<Gap>, Error> {
        let mut gaps = self.layer_gaps(conn).await?;
        let rows = conn
            .query_all(
                &LayerSql::<Reads>::new(FOREIGN_KEYS),
                &[&self.layer().to_owned()],
            )
            .await?;
        let mut keys = Vec::with_capacity(rows.len());
        for row in rows {
            keys.push(ForeignKey {
                schema: row.try_get(0)?,
                table: row.try_get(1)?,
                name: row.try_get(2)?,
                references: (row.try_get(3)?, row.try_get(4)?),
                action: row.try_get(5)?,
                columns: row.try_get(6)?,
                referenced: row.try_get(7)?,
            });
        }
        gaps.extend(self.key_gaps(&keys));
        gaps.extend(self.column_gaps(conn).await?);
        if self
            .categories
            .iter()
            .any(|category| matches!(category.erase(), Erase::Pseudonymise))
        {
            let found: Option<String> = match conn
                .query_opt(&LayerSql::<Reads>::new(PGCRYPTO), &[])
                .await?
            {
                Some(row) => Some(row.try_get(0)?),
                None => None,
            };
            if found.as_deref() != Some(self.pgcrypto_schema.as_str()) {
                gaps.push(Gap::Pgcrypto {
                    schema: self.pgcrypto_schema.clone(),
                    found,
                });
            }
        }
        gaps.extend(self.access_record_gaps(conn).await?);
        Ok(gaps)
    }

    /// What pgAudit's extension, role and settings hold against the
    /// inventory's configured access record, or nothing when none is
    /// configured.
    // [spec:pgorm:req:personal.access-record]
    // [spec:pgorm:req:personal.verify]
    async fn access_record_gaps<C: Connection>(&self, conn: &C) -> Result<Vec<Gap>, Error> {
        let Some(role) = self.access_record.as_deref() else {
            return Ok(Vec::new());
        };
        let row = conn
            .query_one(&LayerSql::<Reads>::new(PGAUDIT), &[&role.to_owned()])
            .await?;
        let installed: bool = row.try_get(0)?;
        let pgaudit_role: Option<String> = row.try_get(1)?;
        let role_can_login: Option<bool> = row.try_get(2)?;
        let log_parameter: Option<String> = row.try_get(3)?;
        let mut gaps = Vec::new();
        if !installed {
            gaps.push(Gap::PgauditMissing {
                role: role.to_owned(),
            });
        }
        let found_role = pgaudit_role.filter(|value| !value.is_empty());
        if found_role.as_deref() != Some(role) {
            gaps.push(Gap::PgauditRole {
                role: role.to_owned(),
                found: found_role,
            });
        }
        match role_can_login {
            None => gaps.push(Gap::AccessRecordRoleMissing {
                role: role.to_owned(),
            }),
            Some(true) => gaps.push(Gap::AccessRecordRoleCanLogin {
                role: role.to_owned(),
            }),
            Some(false) => {}
        }
        if log_parameter.as_deref().is_some_and(|value| {
            matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "on" | "true" | "t" | "yes" | "y" | "1"
            )
        }) {
            gaps.push(Gap::PgauditLogParameter);
        }
        Ok(gaps)
    }

    /// The layer missing, or at another digest than the declarations write.
    async fn layer_gaps<C: Connection>(&self, conn: &C) -> Result<Vec<Gap>, Error> {
        let table = format!("{}.{}", ident(self.layer()), ident("layer"));
        let exists: bool = conn
            .query_one(
                &LayerSql::<Reads>::new("SELECT pg_catalog.to_regclass($1) IS NOT NULL"),
                &[&table],
            )
            .await?
            .try_get(0)?;
        let current = self.digest();
        let frozen: Option<String> = match exists {
            true => {
                let sql = format!(
                    "SELECT d.\"digest\" FROM {} AS d",
                    qualified(self.layer(), "layer")
                );
                match conn.query_opt(&LayerSql::<Reads>::new(&sql), &[]).await? {
                    Some(row) => row.try_get(0)?,
                    None => None,
                }
            }
            false => None,
        };
        Ok(match frozen {
            None => vec![Gap::NoLayer {
                schema: self.layer().to_owned(),
                current,
            }],
            Some(frozen) if frozen != current => vec![Gap::LayerDigest { frozen, current }],
            Some(_) => Vec::new(),
        })
    }

    /// The foreign keys `keys` the inventory does not account for: from a
    /// table it lacks into a home table, and into a table it deletes from,
    /// undeclared or declared with another action.
    fn key_gaps(&self, keys: &[ForeignKey]) -> Vec<Gap> {
        let tables = Tables::new(&self.tables);
        let deleting = tables.deleting(!self.context.is_empty());
        let mut gaps = Vec::new();
        for key in keys {
            let Some(referenced) = self.position(&key.references.0, &key.references.1) else {
                continue;
            };
            let label = |schema: &str, table: &str| match self.position(schema, table) {
                Some(index) => tables.labels[index].clone(),
                None => labelled(schema, table),
            };
            let from = label(&key.schema, &key.table);
            let references = tables.labels[referenced].clone();
            let Some(index) = self.position(&key.schema, &key.table) else {
                if let Some(subject) = home(&self.tables[referenced]) {
                    gaps.push(Gap::UnlistedTable {
                        table: from,
                        constraint: key.name.clone(),
                        home: references,
                        subject: subject.name().to_owned(),
                    });
                } else if deleting.any(referenced) {
                    gaps.push(Gap::UndeclaredForeignKey {
                        table: from,
                        constraint: key.name.clone(),
                        references,
                        on_delete: action(&key.action).to_owned(),
                    });
                }
                continue;
            };
            if !deleting.any(referenced) {
                continue;
            }
            let declared = self.tables[index].relations.iter().find(|relation| {
                let pairs: Vec<(String, String)> = relation
                    .def
                    .columns
                    .iter()
                    .map(|(from, to)| (from.to_string(), to.to_string()))
                    .collect();
                let paired: Vec<(String, String)> = key
                    .columns
                    .iter()
                    .cloned()
                    .zip(key.referenced.iter().cloned())
                    .collect();
                relation
                    .def
                    .to_tbl
                    .table_name()
                    .map(table_label_of)
                    .as_deref()
                    == Some(references.as_str())
                    && pairs == paired
            });
            match declared {
                None => gaps.push(Gap::UndeclaredForeignKey {
                    table: from,
                    constraint: key.name.clone(),
                    references,
                    on_delete: action(&key.action).to_owned(),
                }),
                Some(relation) => {
                    let declared = declared_action(relation.def.on_delete);
                    if declared != action(&key.action) {
                        gaps.push(Gap::ForeignKeyAction {
                            table: from,
                            constraint: key.name.clone(),
                            references,
                            declared: declared.to_owned(),
                            found: action(&key.action).to_owned(),
                        });
                    }
                }
            }
        }
        gaps
    }

    /// The personal and classified columns the database lacks or holds under
    /// another type, each read in one statement.
    async fn column_gaps<C: Connection>(&self, conn: &C) -> Result<Vec<Gap>, Error> {
        let mut wanted: Vec<(String, &TableShape, String, String, String)> = Vec::new();
        for shape in &self.tables {
            let named = Table::of(shape);
            for column in &shape.columns {
                let Some(category) = column.def.get_category() else {
                    continue;
                };
                wanted.push((
                    named.schema.clone(),
                    shape,
                    column.name.to_string(),
                    column.def.get_column_type().to_sql_string(),
                    category.name().to_owned(),
                ));
            }
        }
        if wanted.is_empty() {
            return Ok(Vec::new());
        }
        let schemas: Vec<String> = wanted.iter().map(|(schema, ..)| schema.clone()).collect();
        let names: Vec<String> = wanted
            .iter()
            .map(|(_, shape, ..)| Table::of(shape).name)
            .collect();
        let columns: Vec<String> = wanted
            .iter()
            .map(|(_, _, column, ..)| column.clone())
            .collect();
        let types: Vec<String> = wanted.iter().map(|(_, _, _, ty, _)| ty.clone()).collect();
        let rows = conn
            .query_all(
                &LayerSql::<Reads>::new(COLUMNS),
                &[&schemas, &names, &columns, &types],
            )
            .await?;
        let mut gaps = Vec::new();
        for (row, (_, shape, column, declared, category)) in rows.iter().zip(wanted) {
            let found: Option<String> = row.try_get(0)?;
            let spelled: Option<String> = row.try_get(1)?;
            let table = table_label_of(&shape.table);
            match found {
                None => gaps.push(Gap::MissingColumn {
                    table,
                    column,
                    category,
                }),
                Some(found) if Some(&found) != spelled.as_ref() => gaps.push(Gap::ColumnType {
                    table,
                    column,
                    declared: spelled.unwrap_or(declared),
                    found,
                }),
                Some(_) => {}
            }
        }
        Ok(gaps)
    }

    /// The inventory's table the database names `schema.table`.
    fn position(&self, schema: &str, table: &str) -> Option<usize> {
        self.tables.iter().position(|shape| {
            let named = Table::of(shape);
            named.schema == schema && named.name == table
        })
    }
}

/// A table the inventory lacks, named as the inventory names an
/// unqualified table of the default schema.
fn labelled(schema: &str, table: &str) -> String {
    match schema {
        "public" => table.to_owned(),
        _ => format!("{schema}.{table}"),
    }
}

/// The `ON DELETE` action `pg_constraint.confdeltype` writes as `code`.
fn action(code: &str) -> &'static str {
    match code {
        "r" => "RESTRICT",
        "c" => "CASCADE",
        "n" => "SET NULL",
        "d" => "SET DEFAULT",
        _ => "NO ACTION",
    }
}

/// The `ON DELETE` action a relation declares, `NO ACTION` where it sets
/// none, PostgreSQL's default.
fn declared_action(action: Option<ForeignKeyAction>) -> &'static str {
    match action {
        Some(ForeignKeyAction::Restrict) => "RESTRICT",
        Some(ForeignKeyAction::Cascade) => "CASCADE",
        Some(ForeignKeyAction::SetNull) => "SET NULL",
        Some(ForeignKeyAction::SetDefault) => "SET DEFAULT",
        _ => "NO ACTION",
    }
}
