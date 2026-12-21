//! The records' tables: each subject's choices and the disclosures recorded
//! of it, created where they are not and kept with their rows by every
//! later file, which adds a column for each scope the context comes to
//! hold and rebuilds their indexes over the scopes it holds.
//!
//! `<layer>.choices_<subject>` is append-only: an entry's `seq`, the
//! subject's `id`, the call's scope values, `NULL` for a scope under
//! `every`, its time `at`, its `activity`, `NULL` for a restriction's and an
//! erasure's, its `kind`, `opt_in`, `opt_out`, `restrict`, `unrestrict` or
//! `erased`, and the `statement` and `by` the program states. A gate reads
//! a subject's latest entry through its index on the subject, the scope
//! columns, the activity and the sequence.
//!
//! `<layer>.disclosed_<subject>` holds an entry's `seq`, the subject's `id`,
//! the call's scope values, its time `at`, the `recipient`, the `activity`
//! it served, the `categories`' names, and the `source` and `authority` the
//! program states, and never a value.

use crate::executor::result_name::bounded_identifier;

use super::model::{Model, Subject};
use super::sql::{ident, qualified};

/// The kinds of a choices entry, and those that name no activity.
const KINDS: &str = "'opt_in', 'opt_out', 'restrict', 'unrestrict', 'erased'";
const NO_ACTIVITY: &str = "'restrict', 'unrestrict', 'erased'";

/// The statements creating `subject`'s records' tables and their indexes.
// [spec:pgorm:req:personal.frozen+1]
// [spec:pgorm:sem:personal.scoped-functions]
// [spec:pgorm:req:personal.choices]
pub(super) fn records(model: &Model<'_>, subject: &Subject<'_>) -> Vec<String> {
    let name = subject.def.name();
    let key = &subject.key_type;
    let choices = format!("choices_{name}");
    let disclosed = format!("disclosed_{name}");
    let mut statements = vec![format!(
        "CREATE TABLE IF NOT EXISTS {} (\"seq\" bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, \
         \"id\" {key} NOT NULL, \"at\" timestamp with time zone NOT NULL DEFAULT pg_catalog.now(), \
         \"activity\" text, \"kind\" text NOT NULL CHECK (\"kind\" IN ({KINDS})), \"statement\" \
         text, \"by\" text, CHECK ((\"activity\" IS NULL) = (\"kind\" IN ({NO_ACTIVITY}))))",
        qualified(model.layer, &choices)
    )];
    statements.extend(scoped(model, &choices, &["activity", "seq"], "latest"));
    statements.push(format!(
        "CREATE TABLE IF NOT EXISTS {} (\"seq\" bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, \
         \"id\" {key} NOT NULL, \"at\" timestamp with time zone NOT NULL DEFAULT pg_catalog.now(), \
         \"recipient\" text NOT NULL, \"activity\" text NOT NULL, \"categories\" text[] NOT NULL, \
         \"source\" text, \"authority\" text)",
        qualified(model.layer, &disclosed)
    ));
    statements.extend(scoped(model, &disclosed, &["at"], "at"));
    statements
}

/// The records' table `table` given a column for each scope of the context
/// and an index, named `<table>_<suffix>`, on the subject, the scopes, then
/// `after`, rebuilt over the scopes the context holds.
fn scoped(model: &Model<'_>, table: &str, after: &[&str], suffix: &str) -> Vec<String> {
    let qualified_table = qualified(model.layer, table);
    let mut statements: Vec<String> = model
        .scopes
        .iter()
        .map(|scope| {
            format!(
                "ALTER TABLE {qualified_table} ADD COLUMN IF NOT EXISTS {} {}",
                ident(&scope.parameter),
                scope.sql_type()
            )
        })
        .collect();
    let index = bounded_identifier(format!("{table}_{suffix}"));
    let mut columns = vec![ident("id")];
    columns.extend(model.scopes.iter().map(|scope| ident(&scope.parameter)));
    columns.extend(after.iter().map(|column| ident(column)));
    statements.push(format!(
        "DROP INDEX IF EXISTS {}",
        qualified(model.layer, &index)
    ));
    statements.push(format!(
        "CREATE INDEX {} ON {qualified_table} ({})",
        ident(&index),
        columns.join(", ")
    ));
    statements
}
