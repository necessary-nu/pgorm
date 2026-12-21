//! The optional PostgreSQL Anonymizer migration file: one `SECURITY LABEL`
//! statement for each personal or classified column with a masking rule,
//! and a closing comment listing every column with none.
//!
//! The file is kept apart from [`Inventory::migration_file`] because
//! PostgreSQL refuses a `SECURITY LABEL` for a provider it has not loaded,
//! and pgorm neither installs nor configures `anon`.

use std::path::Path;

use sha2::{Digest, Sha256};

use super::super::super::{CategoryDef, Erase, PersonalError};
use super::super::Inventory;
use super::check_frozen_file;
use super::model::Table;
use super::sql::{ident, literal, qualified};
use crate::MigrationFile;

/// The start of the line a frozen PostgreSQL Anonymizer file's text opens
/// with, the digest following it.
// [spec:pgorm:req:personal.anonymizer]
pub const PERSONAL_DATA_ANON_LINE: &str = "-- pgorm: personal-data-anon ";

impl<R, Cx> Inventory<R, Cx> {
    /// The PostgreSQL Anonymizer security labels as the migration `name`,
    /// frozen with [`freeze`](MigrationFile::freeze) and never rewritten:
    /// its text opens with the line `-- pgorm: personal-data-anon <digest>`,
    /// then holds one `SECURITY LABEL FOR anon ON COLUMN .. IS '..'`
    /// statement for each personal or classified column with a masking rule,
    /// tables in the order of their names and columns in each table's order,
    /// followed by a closing comment listing each personal or classified
    /// column with none.
    ///
    /// A category declaring `anon = ".."` writes that rule verbatim,
    /// overriding its erasure strategy and giving a `pseudonymise` or
    /// `delete_row` category one; otherwise a `null` category writes
    /// `MASKED WITH VALUE NULL`, a `replace(v)` category writes
    /// `MASKED WITH VALUE <v>`, and a `pseudonymise` or `delete_row`
    /// category has no rule and is listed in the closing comment.
    ///
    /// The digest is the lowercase hexadecimal SHA-256 of the text after the
    /// opening line. The file is separate from
    /// [`migration_file`](Self::migration_file) and neither installs nor
    /// configures the `anon` extension.
    ///
    /// ```
    /// use pgorm::personal::{
    ///     ActivityDef, CategoryDef, Erase, FunctionSecurity, Gate, HoldDef, Inventory, Link,
    ///     PERSONAL_DATA_ANON_LINE, Period, Retain, SubjectDef,
    /// };
    /// use pgorm::pgorm_query::{ColumnType, Name, TableName};
    /// use pgorm::{ColumnTypeExt, TableColumn, TableShape};
    ///
    /// let customer = SubjectDef::new("customer", ColumnType::BigInteger);
    /// let orders = ActivityDef::new("orders", ["fulfilment"], Gate::None, Vec::<String>::new());
    /// let contact = CategoryDef::personal("contact", [orders], Retain::UntilErasure, Erase::Null);
    /// let shape = TableShape::new(
    ///     TableName::Table(Name::runtime("customer")),
    ///     vec![
    ///         TableColumn::new("id", ColumnType::BigInteger.def().subject(customer)),
    ///         TableColumn::new("name", ColumnType::Text.def().nullable().personal(contact, Link::Row)),
    ///     ],
    /// )?
    /// .with_primary_key(&["id"])?;
    /// let inventory: Inventory = Inventory::new()
    ///     .shape(shape)
    ///     .functions(FunctionSecurity::Invoker)
    ///     .evidence(Period::Years(3), HoldDef::new("consent_records"))
    ///     .build()?;
    /// let file = inventory.anonymizer_file("m20260101_000002_personal_data_anon");
    /// let digest = inventory.anonymizer_digest();
    /// assert!(file.text().starts_with(&format!("{PERSONAL_DATA_ANON_LINE}{digest}\n")));
    /// assert!(file.text().contains(
    ///     "SECURITY LABEL FOR anon ON COLUMN \"public\".\"customer\".\"name\" IS 'MASKED WITH VALUE NULL';"
    /// ));
    /// # Ok::<(), pgorm::Error>(())
    /// ```
    // [spec:pgorm:req:personal.anonymizer]
    pub fn anonymizer_file(&self, name: impl Into<String>) -> MigrationFile {
        let (body, digest) = self.anonymizer_body();
        let text = format!("{PERSONAL_DATA_ANON_LINE}{digest}\n{body}");
        MigrationFile::from_text(name, text)
    }

    /// The digest of the file [`anonymizer_file`](Self::anonymizer_file)
    /// writes, which its first line holds.
    // [spec:pgorm:req:personal.anonymizer]
    pub fn anonymizer_digest(&self) -> String {
        self.anonymizer_body().1
    }

    /// The drift test for the PostgreSQL Anonymizer file: whether the last
    /// `.sql` file in `dir` opening with [`PERSONAL_DATA_ANON_LINE`], in the
    /// order the runner applies them, is the text
    /// [`anonymizer_file`](Self::anonymizer_file) writes from the
    /// declarations as they stand. Files opening with
    /// [`PERSONAL_DATA_LINE`](super::PERSONAL_DATA_LINE) and other
    /// migrations are passed over.
    ///
    /// A file that is not that text, or no such file, is refused with
    /// [`PersonalError::Drift`], naming the file and both digests. A
    /// directory or a file that cannot be read is
    /// [`PersonalError::Unreadable`].
    // [spec:pgorm:req:personal.anonymizer]
    pub fn check_frozen_anonymizer(&self, dir: impl AsRef<Path>) -> Result<(), PersonalError> {
        let (body, digest) = self.anonymizer_body();
        let current = format!("{PERSONAL_DATA_ANON_LINE}{digest}\n{body}");
        check_frozen_file(dir.as_ref(), PERSONAL_DATA_ANON_LINE, &current, digest)
    }

    /// The body after the opening line, and its lowercase SHA-256 digest.
    fn anonymizer_body(&self) -> (String, String) {
        let mut tables: Vec<Table<'_>> = self.tables.iter().map(Table::of).collect();
        tables.sort_by_key(Table::label);

        let mut body = String::new();
        let mut unmasked: Vec<(String, &str, &str)> = Vec::new();

        for table in &tables {
            for column in &table.shape.columns {
                let Some(category) = column.def.get_category() else {
                    continue;
                };
                let column_name = column.name.to_string();
                match masking_rule(category) {
                    Some(rule) => {
                        body.push_str(&format!(
                            "SECURITY LABEL FOR anon ON COLUMN {}.{} IS {};\n",
                            qualified(&table.schema, &table.name),
                            ident(&column_name),
                            literal(&rule),
                        ));
                    }
                    None => {
                        unmasked.push((
                            format!("{}.{}.{}", table.schema, table.name, column_name),
                            category.name(),
                            category.erase().as_str(),
                        ));
                    }
                }
            }
        }

        if unmasked.is_empty() {
            if body.is_empty() {
                body.push_str("-- no personal or classified columns\n");
            } else {
                body.push_str(
                    "-- every personal and classified column has a PostgreSQL Anonymizer rule\n",
                );
            }
        } else {
            body.push_str(
                "-- columns with no PostgreSQL Anonymizer rule unless `anon = \"..\"` is \
                 declared:\n",
            );
            for (column, category, erase) in unmasked {
                body.push_str(&format!("--   {column} ({category}, erased by {erase})\n"));
            }
        }

        let digest = Sha256::digest(body.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        (body, digest)
    }
}

/// The PostgreSQL Anonymizer masking rule for `category`, or `None` where
/// the category has neither an explicit `anon` rule nor an erasure strategy
/// with a constant masking value.
fn masking_rule(category: &CategoryDef) -> Option<String> {
    if let Some(rule) = category.anon() {
        return Some(rule.to_owned());
    }
    match category.erase() {
        Erase::Null => Some("MASKED WITH VALUE NULL".to_owned()),
        Erase::Replace(value) => Some(format!("MASKED WITH VALUE {value}")),
        Erase::Pseudonymise | Erase::DeleteRow => None,
    }
}
