//! Generated DDL frozen as a migration written as a `.sql` file, so a
//! history of migrations runs as it was written on a database that has none
//! of it, whatever the declarations it was generated from say by then.

use super::{DisjointChange, DisjointStep};
use std::{
    fmt,
    fs::OpenOptions,
    io::{self, Write},
    path::Path,
};

/// Statements a program generates, as the text of a migration written as a
/// `.sql` file, which pgorm-migration's `sql_migration!` runs.
///
/// DDL generated from a declaration, by
/// [`create_table_from_entity`](crate::Schema::create_table_from_entity) or a
/// disjoint change, describes the declaration as it stands when it is
/// generated. A migration that generated it each time it ran would follow the
/// declaration as it changed, and a database built from the history would get
/// today's tables from the first migration and then the later migrations'
/// changes to them again. So the DDL is generated once, when the change is
/// made, and [`freeze`](Self::freeze) writes it to a file the migrations
/// list, which nothing rewrites.
///
/// ```
/// use pgorm::MigrationFile;
/// use pgorm::pgorm_query::{ColumnDef, Name, Table};
///
/// let table = Table::create(Name::runtime("note"))
///     .col(ColumnDef::new(Name::runtime("id")).integer().not_null())
///     .to_owned();
/// let file = MigrationFile::new("m20260101_000001_create_note", [table]);
/// assert_eq!(
///     file.text(),
///     "CREATE TABLE \"note\" ( \"id\" integer NOT NULL );\n"
/// );
/// ```
// [spec:pgorm:def:migration.frozen]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationFile {
    name: String,
    text: String,
}

impl MigrationFile {
    /// The line a migration file opens with to commit, with its ledger row,
    /// before the next migration of the batch runs: pgorm-migration's
    /// `SqlMigration` reads it as its `commits_after()`.
    // [spec:pgorm:req:migration.sql-file.commits-after]
    pub const COMMITS_AFTER: &str = "-- pgorm: commits-after";

    /// The migration `name` running `statements` in order, each ending `;` on
    /// a line of its own. `name` is the file's stem, and the migration's name
    /// in the ledger.
    // [spec:pgorm:def:migration.frozen]
    pub fn new<S: fmt::Display>(
        name: impl Into<String>,
        statements: impl IntoIterator<Item = S>,
    ) -> Self {
        let text = statements
            .into_iter()
            .map(|statement| format!("{statement};\n"))
            .collect();
        Self {
            name: name.into(),
            text,
        }
    }

    /// The same migration, opening with [`COMMITS_AFTER`](Self::COMMITS_AFTER) so that it commits
    /// before the next migration of its batch runs, as an
    /// `ALTER TYPE .. ADD VALUE` whose value a later migration uses must.
    // [spec:pgorm:req:migration.sql-file.commits-after]
    pub fn committing_after(mut self) -> Self {
        if !self.commits_after() {
            self.text = format!("{}\n{}", Self::COMMITS_AFTER, self.text);
        }
        self
    }

    /// Whether the migration commits before the next one runs.
    // [spec:pgorm:req:migration.sql-file.commits-after]
    pub fn commits_after(&self) -> bool {
        Self::opens_with_commits_after(&self.text)
    }

    /// Whether `text`'s first line is [`COMMITS_AFTER`](Self::COMMITS_AFTER),
    /// ended by a line break or by the text's end: what
    /// [`commits_after`](Self::commits_after) asks of a file's text, and
    /// pgorm-migration's `SqlMigration` of the text it runs.
    ///
    /// A carriage return before the line break is not a line break, so text
    /// with CRLF line endings opens with something else; the `.sql` files
    /// pgorm-migration reads have theirs read as LF first.
    ///
    /// It is a `const fn`, so a constant can ask it, as pgorm-migration's
    /// `SqlMigration::from_static` does of a migration built in one:
    ///
    /// ```
    /// use pgorm::MigrationFile;
    ///
    /// const COMMITS: bool = MigrationFile::opens_with_commits_after(
    ///     "-- pgorm: commits-after\nALTER TYPE kind ADD VALUE 'van';\n",
    /// );
    /// assert!(COMMITS);
    /// assert!(!MigrationFile::opens_with_commits_after("-- pgorm: commits-after soon\n"));
    /// assert!(!MigrationFile::opens_with_commits_after("SELECT 1;\n-- pgorm: commits-after\n"));
    /// ```
    // [spec:pgorm:req:migration.sql-file.commits-after]
    // [spec:pgorm:req:migration.sql-file.const]    one test, evaluable in a constant
    pub const fn opens_with_commits_after(text: &str) -> bool {
        let mut directive = Self::COMMITS_AFTER.as_bytes();
        let mut text = text.as_bytes();
        while let ([expected, directive_rest @ ..], [byte, text_rest @ ..]) = (directive, text) {
            if *expected != *byte {
                return false;
            }
            directive = directive_rest;
            text = text_rest;
        }
        directive.is_empty() && matches!(text, [] | [b'\n', ..])
    }

    /// The migration `name` whose text is `text` as written, which a
    /// generator composing its own text, comments and all, gives it.
    #[cfg(feature = "with-json")]
    pub(crate) fn from_text(name: impl Into<String>, text: String) -> Self {
        Self {
            name: name.into(),
            text,
        }
    }

    /// The migration the `.sql` file at `path` holds, read back: named for
    /// the file's stem, its text the file's with every CRLF line ending read
    /// as LF, as pgorm-migration's `SqlMigration::read` reads one, which
    /// reads through this.
    ///
    /// The text is held to PostgreSQL's grammar, syntax only, so a file the
    /// server would refuse to parse is refused here rather than when its
    /// batch runs. A path naming no file stem is
    /// [`io::ErrorKind::InvalidInput`], and text that is not UTF-8, or that
    /// the grammar refuses, [`io::ErrorKind::InvalidData`], the grammar's
    /// refusal naming the file and carrying the parser's diagnostic.
    // [spec:pgorm:req:migration.sql-file.read]
    pub fn read(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref();
        let name = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{} names no file stem", path.display()),
                )
            })?
            .to_owned();
        let text = String::from_utf8(std::fs::read(path)?).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{} is not UTF-8 text", path.display()),
            )
        })?;
        let text = text.replace("\r\n", "\n");
        if let Err(refused) = pgorm_sql_check::check_sql(&text) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{}: {refused}", path.display()),
            ));
        }
        Ok(Self { name, text })
    }

    /// Every `.sql` file directly inside `directory`, each read as
    /// [`read`](Self::read) reads one, in the order of their file names: the
    /// order a directory of migrations named `m<timestamp>_<description>.sql`,
    /// as [`freeze`](Self::freeze) writes them, was written in, and the order
    /// pgorm-migration's runner applies them in.
    ///
    /// A file name that is not UTF-8 is [`io::ErrorKind::InvalidData`];
    /// subdirectories and files with another extension are passed over.
    // [spec:pgorm:req:migration.sql-file.read]
    pub fn read_dir(directory: impl AsRef<Path>) -> io::Result<Vec<Self>> {
        let mut files = Vec::new();
        for entry in std::fs::read_dir(directory)? {
            let entry = entry?;
            let path = entry.path();
            if !entry.file_type()?.is_file()
                || path.extension().and_then(|extension| extension.to_str()) != Some("sql")
            {
                continue;
            }
            let file_name = entry.file_name().into_string().map_err(|name| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{} is not a UTF-8 file name", name.display()),
                )
            })?;
            files.push((file_name, path));
        }
        files.sort();
        files
            .into_iter()
            .map(|(_, path)| Self::read(path))
            .collect()
    }

    /// The file's stem, and the migration's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The file's text, which the migration runs whole.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Write the file as `<name>.sql` in `dir` if no file of that name is
    /// there, answering whether it wrote one.
    ///
    /// A file already there is left as it is: it is the migration as it was
    /// written, which databases may have run and recorded the checksum of, so
    /// the code that froze a change can keep running after the declaration
    /// it was generated from has moved on. A name that is not a plain file
    /// stem — empty, `.` or `..`, or holding a path separator or a NUL — is
    /// refused as [`io::ErrorKind::InvalidInput`], as is a `dir` that does
    /// not exist as [`io::ErrorKind::NotFound`].
    // [spec:pgorm:def:migration.frozen]
    pub fn freeze(&self, dir: impl AsRef<Path>) -> io::Result<bool> {
        if self.name.is_empty()
            || self.name == "."
            || self.name == ".."
            || self.name.contains(['/', '\\', '\0'])
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("`{}` is not a migration file's stem", self.name),
            ));
        }
        let path = dir.as_ref().join(format!("{}.sql", self.name));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                file.write_all(self.text.as_bytes())?;
                Ok(true)
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
            Err(error) => Err(error),
        }
    }
}

impl DisjointChange {
    /// The change frozen as migration files, one per step in order: named
    /// `name` for a change of one step and `<name>_<n>` from 1 otherwise,
    /// every step but the last [committing after](MigrationFile::committing_after),
    /// and a step after which the program writes rows ending in a comment
    /// saying which, which a migration of the program's own writes before the
    /// next file runs.
    // [spec:pgorm:sem:disjoint.evolve.frozen]
    pub fn migration_files(&self, name: &str) -> Vec<MigrationFile> {
        let steps = self.steps();
        steps
            .iter()
            .enumerate()
            .map(|(index, step)| {
                let name = match steps.len() {
                    1 => name.to_owned(),
                    _ => format!("{name}_{}", index + 1),
                };
                let file = step_file(name, step);
                match index + 1 < steps.len() {
                    true => file.committing_after(),
                    false => file,
                }
            })
            .collect()
    }
}

/// One step as a file: its statements, then the rows it leaves the program
/// to write, if any.
// [spec:pgorm:sem:disjoint.evolve.frozen]
fn step_file(name: String, step: &DisjointStep) -> MigrationFile {
    let mut file = MigrationFile::new(name, step.statements());
    if let Some(gap) = step.gap() {
        file.text.push_str(&format!(
            "-- Before the next migration runs, write {gap}.\n"
        ));
    }
    file
}
