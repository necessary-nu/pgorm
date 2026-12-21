//! The database layer an inventory generates: its schema, the catalog of
//! its declarations, the records' tables, the columns' comments, pgcrypto
//! where it pseudonymises, and each subject's export, erase, choices,
//! disclosure and recipients functions plus the retention sweep, frozen into
//! a migration file as any other generated DDL is, alongside optional
//! PostgreSQL Anonymizer and pgAudit access-record migration files.
//!
//! Every function is the core's: a regime gives the layer its facts as
//! JSON and nothing else, which the catalog writes into literals of its
//! own, so the functions a role is granted are the same under every
//! regime.

mod access_record;
mod anonymizer;
mod call;
mod catalog;
mod choices;
mod disclose;
mod erase;
mod export;
mod functions;
mod model;
mod records;
mod scope;
mod sql;
mod sweep;
mod verify;

use std::path::Path;

use sha2::{Digest, Sha256};

pub(super) use super::super::gate::{scope_parameter, scope_parameter as parameter};
use super::super::{Erase, LayerSource, PersonalError};
use super::Inventory;
use crate::MigrationFile;
pub use access_record::PERSONAL_DATA_AUDIT_LINE;
pub use anonymizer::PERSONAL_DATA_ANON_LINE;
pub(super) use call::{Call, CallArg};
use model::Model;
use sql::{ident, literal, qualified};

/// The start of the line a frozen layer's text opens with, the digest
/// following it.
pub const PERSONAL_DATA_LINE: &str = "-- pgorm: personal-data ";

impl<R, Cx> Inventory<R, Cx> {
    /// The layer as the migration `name`, frozen with
    /// [`freeze`](MigrationFile::freeze) and never rewritten: its text
    /// opens with the line `-- pgorm: personal-data <digest>`, then holds,
    /// in order, the layer's schema, the catalog, the records' tables and
    /// their indexes, the columns' comments, pgcrypto where the layer
    /// pseudonymises, each subject's functions and their revocations from
    /// `PUBLIC`, and the drop of the layer's functions it does not declare;
    /// its last line writes the digest into the catalog's `layer` row.
    ///
    /// The digest is the lowercase hexadecimal SHA-256 of the text between
    /// those two lines. The text depends on the declarations, the regimes'
    /// facts, the function security, the context's scopes and the evidence
    /// retention alone, each in an order they fix and the tables in the order
    /// of their names, so one inventory writes one file on every machine,
    /// whatever order its tables were added in.
    ///
    /// ```
    /// use pgorm::personal::{FunctionSecurity, HoldDef, Inventory, Period};
    ///
    /// let inventory: Inventory = Inventory::new()
    ///     .functions(FunctionSecurity::Invoker)
    ///     .evidence(Period::Years(3), HoldDef::new("consent_records"))
    ///     .build()?;
    /// let file = inventory.migration_file("m20260101_000001_personal_data");
    /// let digest = inventory.digest();
    /// assert!(file.text().starts_with(&format!("-- pgorm: personal-data {digest}\n")));
    /// assert!(file.text().ends_with(&format!(
    ///     "UPDATE \"pgorm_personal\".\"layer\" SET \"digest\" = '{digest}';\n"
    /// )));
    /// # Ok::<(), pgorm::Error>(())
    /// ```
    // [spec:pgorm:req:personal.frozen+1]
    pub fn migration_file(&self, name: impl Into<String>) -> MigrationFile {
        let (body, digest) = self.layer_body();
        let text = format!(
            "{PERSONAL_DATA_LINE}{digest}\n{body}UPDATE {} SET \"digest\" = {};\n",
            qualified(self.layer(), "layer"),
            literal(&digest)
        );
        MigrationFile::from_text(name, text)
    }

    /// The digest of the layer [`migration_file`](Self::migration_file)
    /// writes, which its first line and the catalog's `layer` row hold.
    // [spec:pgorm:req:personal.frozen+1]
    pub fn digest(&self) -> String {
        self.digest.get_or_init(|| self.layer_body().1).clone()
    }

    /// The drift test: whether the last `.sql` file in `dir` opening with
    /// the personal-data line, in the order the runner applies them, is the
    /// text [`migration_file`](Self::migration_file) writes from the
    /// declarations as they stand. The files
    /// are read as pgorm-migration's `SqlMigration::read_dir` reads them,
    /// and nothing is connected to, so a program's unit test calls it.
    ///
    /// A file that is not that text, or no such file, is refused with
    /// [`PersonalError::Drift`], naming the file and both digests: a changed
    /// declaration is answered by freezing a new file, never by editing the
    /// last. A directory or a file that cannot be read is
    /// [`PersonalError::Unreadable`].
    // [spec:pgorm:req:personal.drift]
    pub fn check_frozen(&self, dir: impl AsRef<Path>) -> Result<(), PersonalError> {
        let current = self.migration_file("current");
        check_frozen_file(
            dir.as_ref(),
            PERSONAL_DATA_LINE,
            current.text(),
            self.digest(),
        )
    }

    /// The text between the first line and the last, and its digest.
    fn layer_body(&self) -> (String, String) {
        let model = Model::of(self);
        let layer = model.layer;
        let mut sections = vec![(
            "the layer's schema",
            vec![format!("CREATE SCHEMA IF NOT EXISTS {}", ident(layer))],
        )];
        sections.push(("the catalog", catalog::catalog(self, &model)));
        let records = model
            .subjects
            .iter()
            .flat_map(|subject| records::records(&model, subject))
            .collect();
        sections.push(("the records' tables", records));
        sections.push(("the columns' comments", comments(&model)));
        if self
            .categories
            .iter()
            .any(|category| matches!(category.erase(), Erase::Pseudonymise))
        {
            // [spec:pgorm:req:personal.pseudonymise]
            sections.push((
                "pgcrypto, which pseudonymises",
                vec![format!(
                    "CREATE EXTENSION IF NOT EXISTS \"pgcrypto\" WITH SCHEMA {}",
                    ident(&self.pgcrypto_schema)
                )],
            ));
        }
        let mut statements = Vec::new();
        let mut declared = Vec::new();
        for subject in &model.subjects {
            let mut made = vec![
                export::export(&model, subject),
                erase::erase(
                    &model,
                    subject,
                    &self.pgcrypto_schema,
                    (self.evidence.retain(), self.evidence.hold().name()),
                ),
                choices::opt_out(&model, subject),
                choices::opt_in(&model, subject),
                disclose::disclose(&model, subject),
                disclose::recipients(&model, subject),
            ];
            if self.restrictable {
                // [spec:pgorm:req:personal.restriction]
                made.push(choices::restrict(&model, subject));
                made.push(choices::unrestrict(&model, subject));
            }
            for function in made {
                declared.push(function.signature(layer));
                statements.extend(function.statements(layer, self.security));
            }
        }
        if !model.scopes.is_empty() {
            let made = [
                scope::export_scope(&model),
                scope::dispose_scope(&model, &self.pgcrypto_schema),
            ];
            for function in made {
                declared.push(function.signature(layer));
                statements.extend(function.statements(layer, self.security));
            }
        }
        let sweep_fn = sweep::sweep(&model, &self.pgcrypto_schema, self.evidence.retain());
        declared.push(sweep_fn.signature(layer));
        statements.extend(sweep_fn.statements(layer, self.security));
        sections.push(("the functions", statements));
        sections.push((
            "the layer's functions it does not declare",
            vec![functions::drop_undeclared(layer, &declared)],
        ));
        let body: String = sections
            .iter()
            .map(|(section, statements)| {
                let statements: String = statements
                    .iter()
                    .map(|statement| format!("{statement};\n"))
                    .collect();
                format!("-- {section}\n{statements}")
            })
            .collect();
        let digest = Sha256::digest(body.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        (body, digest)
    }
}

/// The comment of each personal and classified column, the tables in the
/// order of their names: what `create_comments_from_entity` writes on it.
// [spec:pgorm:def:personal.catalog]
fn comments(model: &Model<'_>) -> Vec<String> {
    let mut statements = Vec::new();
    for table in &model.tables {
        for column in &table.shape.columns {
            if column.def.get_category().is_none() {
                continue;
            }
            let Some(comment) = crate::personal::column_comment(table.shape, column) else {
                continue;
            };
            statements.push(format!(
                "COMMENT ON COLUMN {}.{} IS {}",
                qualified(&table.schema, &table.name),
                ident(&column.name.to_string()),
                literal(&comment)
            ));
        }
    }
    statements
}

/// Whether the last `.sql` file in `dir` opening with `prefix` matches
/// `current`, refusing with [`PersonalError::Drift`] or
/// [`PersonalError::Unreadable`].
pub(super) fn check_frozen_file(
    dir: &Path,
    prefix: &str,
    current: &str,
    digest: String,
) -> Result<(), PersonalError> {
    let files = MigrationFile::read_dir(dir).map_err(|error| PersonalError::Unreadable {
        dir: dir.display().to_string(),
        error: error.to_string(),
    })?;
    let frozen = files.iter().rev().find_map(|file| {
        let digest = frozen_digest(file.text(), prefix)?;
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

/// The digest `text`'s first line holds, where it opens with `prefix`.
fn frozen_digest<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let rest = text.strip_prefix(prefix)?;
    let (digest, _) = rest.split_once('\n')?;
    let hex = digest.len() == 64
        && digest
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
    hex.then_some(digest)
}
