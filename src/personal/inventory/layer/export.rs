//! `<layer>.export_<subject>`: every personal field of the subject within
//! the call's reach, row by row, with the catalog's entries for what they
//! name, and the subject's choices and disclosures.
//!
//! The export is one `jsonb` object:
//!
//! ```text
//! {
//!   "subject": {"name": "educator", "label": "Educators", "id": 7},
//!   "digest": "<the catalog's layer digest>",
//!   "categories": [<catalog row>, ..], "activities": [..],
//!   "recipients": [..], "holds": [..],
//!   "tables": [{"schema": "public", "table": "cv_answer", "rows": [
//!     {"key": {"id": 1}, "fields": [
//!       {"column": "qualifications", "label": "CV answer: qualifications",
//!        "category": "cv_answer", "value": ".."}]}]}],
//!   "choices": [{"seq": 1, "at": "..", "activity": "marketing",
//!                "kind": "opt_out", "statement": null, "by": null,
//!                "scopes": {"company_id": 7}}],
//!   "disclosures": [{"seq": 1, "at": "..", "recipient": "..",
//!                    "activity": "..", "categories": [".."],
//!                    "source": "..", "authority": "..", "scopes": {..}}]
//! }
//! ```
//!
//! Each catalog entry is its row as `to_jsonb` writes it, its `facts` among
//! its columns; the categories are those of the fields exported, the
//! activities theirs, the recipients the activities', the holds the
//! categories'. A table holding none of the subject's fields within reach
//! is absent, and so is a row none of whose fields' links names the
//! subject.

use super::functions::{Function, Volatility, checks, declare_scopes};
use super::model::{Field, Model, Subject};
use super::sql::{ident, literal, qualified};

// [spec:pgorm:sem:personal.export-function]
pub(super) fn export(model: &Model<'_>, subject: &Subject<'_>) -> Function {
    let builder = Function::of_subject(model, subject, "export", &[]);
    let mut body = String::from("#variable_conflict use_variable\nDECLARE\n");
    body.push_str(&declare_scopes(model));
    body.push_str("  _tables jsonb := '[]';\n  _rows jsonb;\n  _categories text[];\nBEGIN\n");
    body.push_str(&checks(model, builder.name()));
    for table in &subject.tables {
        body.push_str(&rows(model, table.table, &table.fields));
    }
    body.push_str(
        "  SELECT pg_catalog.array_agg(DISTINCT f.v ->> 'category' ORDER BY f.v ->> 'category')\n    \
         INTO _categories\n    FROM pg_catalog.jsonb_array_elements(_tables) AS t(v),\n      \
         pg_catalog.jsonb_array_elements(t.v -> 'rows') AS r(v),\n      \
         pg_catalog.jsonb_array_elements(r.v -> 'fields') AS f(v);\n",
    );
    body.push_str(&format!(
        "  RETURN pg_catalog.jsonb_build_object(\n    'subject', {},\n    'digest', {},\n{}    \
         'tables', _tables,\n    'choices', {},\n    'disclosures', {}\n  );\nEND;\n",
        subject_object(subject),
        digest(model),
        named(model),
        choices(model, subject),
        disclosures(model, subject),
    ));
    builder.with_body(
        Volatility::Stable,
        format!("the export of the subject {}", subject.def.name()),
        body,
    )
}

/// The subject's rows of the table at `index`, each with its key and the
/// fields whose links name the subject, appended to `_tables` where any is.
fn rows(model: &Model<'_>, index: usize, fields: &[Field<'_>]) -> String {
    let table = &model.tables[index];
    let key: Vec<String> = table
        .shape
        .key()
        .map(|column| {
            let name = column.name.to_string();
            format!(
                "{}, pg_catalog.to_jsonb(r.{})",
                literal(&name),
                ident(&name)
            )
        })
        .collect();
    let order: Vec<String> = table
        .shape
        .key()
        .map(|column| format!("r.{}", ident(&column.name.to_string())))
        .collect();
    let order = match order.is_empty() {
        true => String::new(),
        false => format!(" ORDER BY {}", order.join(", ")),
    };
    let each: Vec<String> = fields
        .iter()
        .map(|field| {
            format!(
                "CASE WHEN {} THEN pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object(\
                 'column', {}, 'label', {}, 'category', {}, 'value', pg_catalog.to_jsonb(r.{}))) \
                 ELSE '[]'::jsonb END",
                field.matches,
                literal(&field.name),
                literal(&field.label),
                literal(field.category.name()),
                ident(&field.name),
            )
        })
        .collect();
    let linked: Vec<String> = fields.iter().map(|field| field.matches.clone()).collect();
    format!(
        "  IF {} THEN\n    SELECT pg_catalog.jsonb_agg(pg_catalog.jsonb_build_object('key', \
         pg_catalog.jsonb_build_object({}), 'fields', {}){order})\n      INTO _rows\n      FROM {} AS \
         r\n      WHERE ({}) AND ({});\n    IF _rows IS NOT NULL THEN\n      _tables := _tables || \
         pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('schema', {}, 'table', {}, \
         'rows', _rows));\n    END IF;\n  END IF;\n",
        model.reach(index),
        key.join(", "),
        each.join(" || "),
        qualified(&table.schema, &table.name),
        super::sql::any_of(&linked),
        model.scoped(index, "r"),
        literal(&table.schema),
        literal(&table.name),
    )
}

/// The subject's name, label and the identifier the call was given.
pub(super) fn subject_object(subject: &Subject<'_>) -> String {
    format!(
        "pg_catalog.jsonb_build_object('name', {}, 'label', {}, 'id', pg_catalog.to_jsonb(\"id\"))",
        literal(subject.def.name()),
        literal(subject.def.label()),
    )
}

/// The digest the catalog's `layer` row holds.
pub(super) fn digest(model: &Model<'_>) -> String {
    format!(
        "(SELECT l.\"digest\" FROM {} AS l)",
        qualified(model.layer, "layer")
    )
}

/// The catalog's entries for the categories `_categories` names, their
/// activities, those activities' recipients and the categories' holds.
fn named(model: &Model<'_>) -> String {
    let categories = format!(
        "SELECT c.\"name\" FROM {} AS c WHERE c.\"name\" = ANY (_categories)",
        qualified(model.layer, "categories")
    );
    let activities = activities_of(model);
    let recipients = recipients_of(model);
    let holds = format!(
        "SELECT c.\"hold\" FROM {} AS c WHERE c.\"name\" = ANY (_categories)",
        qualified(model.layer, "categories")
    );
    [
        ("categories", categories),
        ("activities", activities),
        ("recipients", recipients),
        ("holds", holds),
    ]
    .iter()
    .map(|(table, names)| {
        format!(
            "    {}, {},\n",
            literal(table),
            entries(model, table, names)
        )
    })
    .collect()
}

/// The names of the activities serving the categories `_categories` names.
fn activities_of(model: &Model<'_>) -> String {
    format!(
        "SELECT pg_catalog.unnest(c.\"activities\") FROM {} AS c WHERE c.\"name\" = ANY \
         (_categories)",
        qualified(model.layer, "categories")
    )
}

/// The names of the recipients those activities disclose to.
pub(super) fn recipients_of(model: &Model<'_>) -> String {
    format!(
        "SELECT pg_catalog.unnest(a.\"recipients\") FROM {} AS a WHERE a.\"name\" IN ({})",
        qualified(model.layer, "activities"),
        activities_of(model)
    )
}

/// The catalog table `table`'s rows whose names `names` selects, each as
/// `to_jsonb` writes it, in the order of their names.
pub(super) fn entries(model: &Model<'_>, table: &str, names: &str) -> String {
    format!(
        "(SELECT COALESCE(pg_catalog.jsonb_agg(pg_catalog.to_jsonb(x) ORDER BY x.\"name\"), \
         '[]'::jsonb) FROM {} AS x WHERE x.\"name\" IN ({names}))",
        qualified(model.layer, table)
    )
}

/// The call's scope values a record under `alias` holds.
pub(super) fn scopes_of(model: &Model<'_>, alias: &str) -> String {
    let each: Vec<String> = model
        .scopes
        .iter()
        .map(|scope| {
            format!(
                "{}, {alias}.{}",
                literal(&scope.parameter),
                ident(&scope.parameter)
            )
        })
        .collect();
    format!("pg_catalog.jsonb_build_object({})", each.join(", "))
}

/// The subject's choices under the call's scope values, as their history.
fn choices(model: &Model<'_>, subject: &Subject<'_>) -> String {
    format!(
        "(SELECT COALESCE(pg_catalog.jsonb_agg(pg_catalog.jsonb_build_object('seq', c.\"seq\", \
         'at', c.\"at\", 'activity', c.\"activity\", 'kind', c.\"kind\", 'statement', \
         c.\"statement\", 'by', c.\"by\", 'scopes', {}) ORDER BY c.\"seq\"), '[]'::jsonb) FROM {} AS c \
         WHERE c.\"id\" = \"id\" AND ({}))",
        scopes_of(model, "c"),
        qualified(model.layer, &format!("choices_{}", subject.def.name())),
        model.scoped_records("c"),
    )
}

/// The disclosures recorded of the subject under the call's scope values.
pub(super) fn disclosures(model: &Model<'_>, subject: &Subject<'_>) -> String {
    format!(
        "(SELECT COALESCE(pg_catalog.jsonb_agg(pg_catalog.jsonb_build_object('seq', d.\"seq\", \
         'at', d.\"at\", 'recipient', d.\"recipient\", 'activity', d.\"activity\", 'categories', \
         d.\"categories\", 'source', d.\"source\", 'authority', d.\"authority\", 'scopes', {}) \
         ORDER BY d.\"seq\"), '[]'::jsonb) FROM {} AS d WHERE d.\"id\" = \"id\" AND ({}))",
        scopes_of(model, "d"),
        qualified(model.layer, &format!("disclosed_{}", subject.def.name())),
        model.scoped_records("d"),
    )
}
