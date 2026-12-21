//! The optional pgAudit access-record migration an inventory generates:
//! column-level `SELECT`, `INSERT` and `UPDATE` grants and table-level
//! `DELETE` grants for the configured non-login role on every table holding
//! a personal or classified column, the same privileges on the layer's
//! records' tables, a `DO` block revoking what an earlier file granted the
//! role on tables or columns no longer classified, and a closing comment
//! stating the server configuration pgorm does not set.

use std::path::Path;

use sha2::{Digest, Sha256};

use super::super::super::{LayerSource, PersonalError};
use super::super::Inventory;
use super::frozen_digest_with;
use super::model::Model;
use super::sql::{dollar_quoted, ident, literal, qualified, text_array};
use crate::MigrationFile;

/// The start of the line a frozen access record's text opens with, the
/// digest following it.
// [spec:pgorm:req:personal.access-record]
pub const PERSONAL_DATA_AUDIT_LINE: &str = "-- pgorm: personal-data-audit ";

impl<R, Cx> Inventory<R, Cx> {
    /// The access-record migration `name` for pgAudit's object audit
    /// logging, frozen with [`freeze`](MigrationFile::freeze) and never
    /// rewritten: its text opens with `-- pgorm: personal-data-audit <digest>`,
    /// grants `SELECT`, `INSERT` and `UPDATE` on every personal and
    /// classified column and `DELETE` on each table holding one, grants the
    /// same privileges on the layer's records' tables (`choices_<subject>`
    /// and `disclosed_<subject>`), revokes what an earlier file granted the
    /// role on tables or columns no longer classified, and closes with a
    /// comment stating the server configuration pgorm does not set.
    ///
    /// Refused with [`PersonalError::NoAccessRecord`] when the inventory
    /// named no role through
    /// [`access_record`](super::super::InventoryBuilder::access_record).
    ///
    /// ```
    /// use pgorm::personal::{
    ///     FunctionSecurity, HoldDef, Inventory, PERSONAL_DATA_AUDIT_LINE, Period, PersonalError,
    /// };
    ///
    /// let plain: Inventory = Inventory::new()
    ///     .functions(FunctionSecurity::Invoker)
    ///     .evidence(Period::Years(3), HoldDef::new("consent_records"))
    ///     .build()?;
    /// assert_eq!(
    ///     plain.access_record_file("m2_audit").unwrap_err(),
    ///     PersonalError::NoAccessRecord,
    /// );
    ///
    /// let audited: Inventory = Inventory::new()
    ///     .functions(FunctionSecurity::Invoker)
    ///     .evidence(Period::Years(3), HoldDef::new("consent_records"))
    ///     .access_record("pgorm_audit")
    ///     .build()?;
    /// let file = audited.access_record_file("m2_audit")?;
    /// let digest = audited.access_record_digest().expect("a digest");
    /// assert!(file.text().starts_with(&format!("{PERSONAL_DATA_AUDIT_LINE}{digest}\n")));
    /// # Ok::<(), pgorm::Error>(())
    /// ```
    // [spec:pgorm:req:personal.access-record]
    pub fn access_record_file(
        &self,
        name: impl Into<String>,
    ) -> Result<MigrationFile, PersonalError> {
        let role = self
            .access_record
            .as_deref()
            .ok_or(PersonalError::NoAccessRecord)?;
        let (body, digest) = self.access_record_body(role);
        let text = format!("{PERSONAL_DATA_AUDIT_LINE}{digest}\n{body}");
        Ok(MigrationFile::from_text(name, text))
    }

    /// The digest of the access-record file
    /// [`access_record_file`](Self::access_record_file) writes, `None` when
    /// the inventory names no access record's role.
    // [spec:pgorm:req:personal.access-record]
    pub fn access_record_digest(&self) -> Option<String> {
        self.access_record
            .as_deref()
            .map(|role| self.access_record_body(role).1)
    }

    /// The drift test for the access-record file: whether the last `.sql`
    /// file in `dir` opening with [`PERSONAL_DATA_AUDIT_LINE`], in the
    /// order the runner applies them, is the text
    /// [`access_record_file`](Self::access_record_file) writes from the
    /// declarations as they stand.
    ///
    /// Refused with [`PersonalError::NoAccessRecord`] when the inventory
    /// names no access record's role, [`PersonalError::Drift`] when no file
    /// freezes one or the last differs, and [`PersonalError::Unreadable`]
    /// when `dir` cannot be read.
    // [spec:pgorm:req:personal.access-record]
    pub fn check_frozen_access_record(&self, dir: impl AsRef<Path>) -> Result<(), PersonalError> {
        let role = self
            .access_record
            .as_deref()
            .ok_or(PersonalError::NoAccessRecord)?;
        let dir = dir.as_ref();
        let files = MigrationFile::read_dir(dir).map_err(|error| PersonalError::Unreadable {
            dir: dir.display().to_string(),
            error: error.to_string(),
        })?;
        let (body, digest) = self.access_record_body(role);
        let current = format!("{PERSONAL_DATA_AUDIT_LINE}{digest}\n{body}");
        let frozen = files.iter().rev().find_map(|file| {
            let digest = frozen_digest_with(PERSONAL_DATA_AUDIT_LINE, file.text())?;
            Some((file, digest))
        });
        match frozen {
            Some((file, _)) if file.text() == current => Ok(()),
            frozen => Err(PersonalError::Drift {
                from: LayerSource::File(frozen.map(|(file, _)| format!("{}.sql", file.name()))),
                frozen: frozen.map(|(_, digest)| digest.to_owned()),
                current: digest,
            }),
        }
    }

    /// The text after the opening line and its SHA-256 digest.
    fn access_record_body(&self, role: &str) -> (String, String) {
        let model = Model::of(self);
        let quoted_role = ident(role);
        let mut grants = Vec::new();
        let mut table_schemas: Vec<String> = Vec::new();
        let mut table_names: Vec<String> = Vec::new();
        let mut col_schemas: Vec<String> = Vec::new();
        let mut col_tables: Vec<String> = Vec::new();
        let mut col_names: Vec<String> = Vec::new();

        for table in &model.tables {
            let columns: Vec<String> = table
                .shape
                .columns
                .iter()
                .filter(|column| column.def.get_category().is_some())
                .map(|column| column.name.to_string())
                .collect();
            if columns.is_empty() {
                continue;
            }
            table_schemas.push(table.schema.clone());
            table_names.push(table.name.clone());
            for column in &columns {
                col_schemas.push(table.schema.clone());
                col_tables.push(table.name.clone());
                col_names.push(column.clone());
            }
            let column_list: String = columns
                .iter()
                .map(|column| ident(column))
                .collect::<Vec<_>>()
                .join(", ");
            let target = qualified(&table.schema, &table.name);
            grants.push(format!(
                "GRANT SELECT ({column_list}), INSERT ({column_list}), UPDATE ({column_list}) ON \
                 {target} TO {quoted_role}"
            ));
            grants.push(format!("GRANT DELETE ON {target} TO {quoted_role}"));
        }

        for subject in &model.subjects {
            for record_table in [
                format!("choices_{}", subject.def.name()),
                format!("disclosed_{}", subject.def.name()),
            ] {
                table_schemas.push(model.layer.to_owned());
                table_names.push(record_table.clone());
                let target = qualified(model.layer, &record_table);
                grants.push(format!(
                    "GRANT SELECT, INSERT, UPDATE ON {target} TO {quoted_role}"
                ));
                grants.push(format!("GRANT DELETE ON {target} TO {quoted_role}"));
            }
        }

        let revoke = revoke_unclassified(
            role,
            (&table_schemas, &table_names),
            (&col_schemas, &col_tables, &col_names),
        );
        let sections = [
            ("the access record's grants", grants),
            (
                "grants on tables and columns no longer classified",
                vec![revoke],
            ),
        ];
        let mut body: String = sections
            .iter()
            .map(|(section, statements)| {
                let statements: String = statements
                    .iter()
                    .map(|statement| format!("{statement};\n"))
                    .collect();
                format!("-- {section}\n{statements}")
            })
            .collect();
        body.push_str(&closing_comment(role));
        let digest = Sha256::digest(body.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        (body, digest)
    }
}

/// The `DO` block revoking from `role` every table or column privilege not
/// held by the current inventory's classified tables, records' tables and
/// classified columns.
// [spec:pgorm:req:personal.access-record]
fn revoke_unclassified(
    role: &str,
    allowed_tables: (&[String], &[String]),
    allowed_columns: (&[String], &[String], &[String]),
) -> String {
    let role_literal = literal(role);
    let table_schemas = text_array(allowed_tables.0);
    let table_names = text_array(allowed_tables.1);
    let col_schemas = text_array(allowed_columns.0);
    let col_tables = text_array(allowed_columns.1);
    let col_names = text_array(allowed_columns.2);
    let body = format!(
        "DECLARE\n  _role oid;\n  _table record;\n  _column record;\nBEGIN\n  SELECT r.oid INTO \
         _role\n    FROM pg_catalog.pg_roles AS r\n    WHERE r.rolname = {role_literal};\n  IF \
         _role IS NULL THEN\n    RAISE EXCEPTION USING ERRCODE = '42704', MESSAGE = \
         pg_catalog.format('role %I does not exist', {role_literal});\n  END IF;\n  FOR _table \
         IN\n    SELECT n.nspname, c.relname\n      FROM pg_catalog.pg_class AS c\n      JOIN \
         pg_catalog.pg_namespace AS n ON n.oid = c.relnamespace\n      WHERE c.relkind IN ('r', \
         'p', 'v', 'm', 'f')\n        AND n.nspname NOT IN ('pg_catalog', 'information_schema')\n  \
               AND NOT pg_catalog.starts_with(n.nspname, 'pg_toast')\n        AND NOT \
         pg_catalog.starts_with(n.nspname, 'pg_temp')\n        AND EXISTS (\n          SELECT 1\n  \
                 FROM pg_catalog.aclexplode(c.relacl) AS acl\n            WHERE acl.grantee = \
         _role\n              AND acl.privilege_type IN ('SELECT', 'INSERT', 'UPDATE', 'DELETE')\n \
                )\n        AND NOT EXISTS (\n          SELECT 1\n            FROM \
         ROWS FROM (pg_catalog.unnest({table_schemas}), pg_catalog.unnest({table_names})) AS k(s, t)\n            WHERE k.s = \
         n.nspname AND k.t = c.relname\n        )\n      ORDER BY n.nspname, c.relname\n  LOOP\n   \
          EXECUTE pg_catalog.format(\n      'REVOKE SELECT, INSERT, UPDATE, DELETE ON TABLE %I.%I \
         FROM %I',\n      _table.nspname, _table.relname, {role_literal}\n    );\n  END LOOP;\n  \
         FOR _column IN\n    SELECT n.nspname, c.relname, a.attname\n      FROM \
         pg_catalog.pg_attribute AS a\n      JOIN pg_catalog.pg_class AS c ON c.oid = a.attrelid\n \
              JOIN pg_catalog.pg_namespace AS n ON n.oid = c.relnamespace\n      WHERE a.attnum > \
         0\n        AND NOT a.attisdropped\n        AND c.relkind IN ('r', 'p', 'v', 'm', 'f')\n   \
              AND n.nspname NOT IN ('pg_catalog', 'information_schema')\n        AND NOT \
         pg_catalog.starts_with(n.nspname, 'pg_toast')\n        AND NOT \
         pg_catalog.starts_with(n.nspname, 'pg_temp')\n        AND EXISTS (\n          SELECT 1\n  \
                 FROM pg_catalog.aclexplode(a.attacl) AS acl\n            WHERE acl.grantee = \
         _role\n              AND acl.privilege_type IN ('SELECT', 'INSERT', 'UPDATE')\n        )\n  \
               AND NOT EXISTS (\n          SELECT 1\n            FROM \
         ROWS FROM (pg_catalog.unnest({col_schemas}), pg_catalog.unnest({col_tables}), pg_catalog.unnest({col_names})) AS k(s, t, a)\n            \
         WHERE k.s = n.nspname AND k.t = c.relname AND k.a = a.attname\n        )\n      ORDER BY \
         n.nspname, c.relname, a.attnum\n  LOOP\n    EXECUTE pg_catalog.format(\n      'REVOKE \
         SELECT (%I), INSERT (%I), UPDATE (%I) ON TABLE %I.%I FROM %I',\n      _column.attname, \
         _column.attname, _column.attname,\n      _column.nspname, _column.relname, \
         {role_literal}\n    );\n  END LOOP;\nEND;\n"
    );
    format!("DO {}", dollar_quoted(&body))
}

/// The closing comment stating the server configuration the access record
/// needs and pgorm does not set.
// [spec:pgorm:req:personal.access-record]
fn closing_comment(role: &str) -> String {
    let quoted = ident(role);
    let role_literal = literal(role);
    format!(
        "-- configuration pgorm does not set:\n\
         --   1. add `pgaudit` to `shared_preload_libraries` (requires a server restart) and run `CREATE EXTENSION pgaudit;`\n\
         --   2. create the audit role {quoted} with `NOLOGIN` (it cannot log in, since it holds read grants on every classified column)\n\
         --   3. set `pgaudit.role = {role_literal}` as a superuser\n\
         --   4. leave `pgaudit.log_parameter = off` so bound parameter values stay out of the audit log\n\
         -- object audit logging leaves `TRUNCATE` out, which only session logging's `write` class records\n"
    )
}
