//! `<layer>.opt_out_<subject>` and `<layer>.opt_in_<subject>`: append an
//! entry to `<layer>.choices_<subject>` under the call's scope values,
//! never updating an existing row, and return the recorded entry beside
//! the recipients the subject's data reached under that activity.
//!
//! The report is one `jsonb` object:
//!
//! ```text
//! {
//!   "subject": {"name": "customer", "label": "Customers", "id": 1},
//!   "digest": "<the catalog's layer digest>",
//!   "entry": {"seq": 1, "at": "..", "activity": "newsletter",
//!             "kind": "opt_out", "statement": "privacy-v2", "by": "customer",
//!             "scopes": {"bakery_id": 1}},
//!   "recipients": [<catalog row>, ..],
//!   "disclosures": [<as the export's, for that activity>]
//! }
//! ```

use super::export::{digest, disclosures, entries, recipients_of, scopes_of, subject_object};
use super::functions::{Function, Volatility, checks, declare_scopes, raise_if};
use super::model::{Model, Subject};
use super::sql::{any_of, ident, literal, qualified};

/// `<layer>.opt_out_<subject>`: record an opt-out or withdrawal of consent
/// for a gated activity.
// [spec:pgorm:req:personal.choices]
pub(super) fn opt_out(model: &Model<'_>, subject: &Subject<'_>) -> Function {
    choice(model, subject, "opt_out", "an opt-out")
}

/// `<layer>.opt_in_<subject>`: record an opt-in or consent for a gated
/// activity.
// [spec:pgorm:req:personal.choices]
pub(super) fn opt_in(model: &Model<'_>, subject: &Subject<'_>) -> Function {
    choice(model, subject, "opt_in", "an opt-in")
}

/// `<layer>.restrict_<subject>`: record a restriction on processing of the
/// subject's data.
// [spec:pgorm:req:personal.restriction]
pub(super) fn restrict(model: &Model<'_>, subject: &Subject<'_>) -> Function {
    restriction(model, subject, "restrict", "a restriction")
}

/// `<layer>.unrestrict_<subject>`: lift a restriction on processing of the
/// subject's data.
// [spec:pgorm:req:personal.restriction]
pub(super) fn unrestrict(model: &Model<'_>, subject: &Subject<'_>) -> Function {
    restriction(model, subject, "unrestrict", "lifting a restriction")
}

fn restriction(model: &Model<'_>, subject: &Subject<'_>, kind: &str, label: &str) -> Function {
    let builder = Function::of_subject_with(
        model,
        subject,
        kind,
        &[],
        &[
            ("statement", "text", Some("NULL")),
            ("by", "text", Some("NULL")),
        ],
    );
    let function = builder.name().to_owned();
    let mut body = String::from("#variable_conflict use_variable\nDECLARE\n");
    body.push_str(&declare_scopes(model));
    body.push_str("  _entry jsonb;\n  _categories text[] := ARRAY[]::text[];\nBEGIN\n");
    body.push_str(&checks(model, &function));
    body.push_str(&insert_entry(model, subject, "NULL", kind));
    for table in &subject.tables {
        let info = &model.tables[table.table];
        let mut by_category: Vec<(&str, Vec<String>)> = Vec::new();
        for field in &table.fields {
            let name = field.category.name();
            match by_category.iter_mut().find(|(seen, _)| *seen == name) {
                Some((_, matches)) => matches.push(field.matches.clone()),
                None => by_category.push((name, vec![field.matches.clone()])),
            }
        }
        body.push_str(&format!("  IF {} THEN\n", model.reach(table.table)));
        for (category, matches) in by_category {
            body.push_str(&format!(
                "    IF EXISTS (SELECT 1 FROM {} AS r WHERE ({}) AND ({})) THEN\n      \
                 _categories := pg_catalog.array_append(_categories, {});\n    END IF;\n",
                qualified(&info.schema, &info.name),
                any_of(&matches),
                model.scoped(table.table, "r"),
                literal(category),
            ));
        }
        body.push_str("  END IF;\n");
    }
    body.push_str(&format!(
        "  RETURN pg_catalog.jsonb_build_object(\n    'subject', {},\n    'digest', {},\n    \
         'entry', _entry,\n    'recipients', {},\n    'disclosures', {}\n  );\nEND;\n",
        subject_object(subject),
        digest(model),
        entries(model, "recipients", &recipients_of(model)),
        disclosures(model, subject),
    ));
    builder.with_body(
        Volatility::Volatile,
        format!("{label} of the subject {}", subject.def.name()),
        body,
    )
}

fn choice(model: &Model<'_>, subject: &Subject<'_>, kind: &str, label: &str) -> Function {
    let builder = Function::of_subject_with(
        model,
        subject,
        kind,
        &[("activity", "text")],
        &[
            ("statement", "text", Some("NULL")),
            ("by", "text", Some("NULL")),
        ],
    );
    let function = builder.name().to_owned();
    let mut body = String::from("#variable_conflict use_variable\nDECLARE\n");
    body.push_str(&declare_scopes(model));
    body.push_str("  _gate text;\n  _entry jsonb;\nBEGIN\n");
    body.push_str(&checks(model, &function));
    body.push_str(&raise_if(
        "\"activity\" IS NULL",
        "22004",
        &format!("pgorm: {function} was given no activity"),
    ));
    body.push_str(&format!(
        "  SELECT a.\"gate\" INTO _gate FROM {} AS a WHERE a.\"name\" = \"activity\";\n",
        qualified(model.layer, "activities"),
    ));
    body.push_str(&format!(
        "  IF _gate IS NULL THEN\n    RAISE EXCEPTION USING ERRCODE = '22023', MESSAGE = \
         pg_catalog.format({}, \"activity\");\n  END IF;\n",
        literal(&format!("pgorm: {function} holds no activity %L")),
    ));
    body.push_str(&format!(
        "  IF _gate = 'none' THEN\n    RAISE EXCEPTION USING ERRCODE = '22023', MESSAGE = \
         pg_catalog.format({}, \"activity\");\n  END IF;\n",
        literal(&format!("pgorm: {function}'s activity %L has gate none")),
    ));
    body.push_str(&insert_entry(model, subject, &ident("activity"), kind));
    let activity_recipients = format!(
        "SELECT pg_catalog.unnest(a.\"recipients\") FROM {} AS a WHERE a.\"name\" = \"activity\"",
        qualified(model.layer, "activities"),
    );
    body.push_str(&format!(
        "  RETURN pg_catalog.jsonb_build_object(\n    'subject', {},\n    'digest', {},\n    \
         'entry', _entry,\n    'recipients', {},\n    'disclosures', {}\n  );\nEND;\n",
        subject_object(subject),
        digest(model),
        entries(model, "recipients", &activity_recipients),
        activity_disclosures(model, subject),
    ));
    builder.with_body(
        Volatility::Volatile,
        format!("{label} of the subject {}", subject.def.name()),
        body,
    )
}

/// Append the entry to `<layer>.choices_<subject>` under the call's scope
/// values (`NULL` for each under `every`), capturing the inserted row into
/// `_entry`.
fn insert_entry(model: &Model<'_>, subject: &Subject<'_>, activity: &str, kind: &str) -> String {
    let mut columns = vec![ident("id")];
    let mut values = vec![ident("id")];
    for (index, scope) in model.scopes.iter().enumerate() {
        columns.push(ident(&scope.parameter));
        values.push(format!(
            "CASE WHEN NOT {} THEN {} END",
            model.every(index),
            ident(&scope.parameter),
        ));
    }
    columns.extend([
        ident("activity"),
        ident("kind"),
        ident("statement"),
        ident("by"),
    ]);
    values.extend([
        activity.to_owned(),
        literal(kind),
        ident("statement"),
        ident("by"),
    ]);
    format!(
        "  INSERT INTO {} AS c ({}) VALUES ({})\n    RETURNING pg_catalog.jsonb_build_object(\
         'seq', c.\"seq\", 'at', c.\"at\", 'activity', c.\"activity\", 'kind', c.\"kind\", \
         'statement', c.\"statement\", 'by', c.\"by\", 'scopes', {})\n    INTO _entry;\n",
        qualified(model.layer, &format!("choices_{}", subject.def.name())),
        columns.join(", "),
        values.join(", "),
        scopes_of(model, "c"),
    )
}

/// Disclosures recorded of `subject` for `"activity"` under the call's
/// scope values.
fn activity_disclosures(model: &Model<'_>, subject: &Subject<'_>) -> String {
    format!(
        "(SELECT COALESCE(pg_catalog.jsonb_agg(pg_catalog.jsonb_build_object('seq', d.\"seq\", \
         'at', d.\"at\", 'recipient', d.\"recipient\", 'activity', d.\"activity\", 'categories', \
         d.\"categories\", 'source', d.\"source\", 'authority', d.\"authority\", 'scopes', {}) \
         ORDER BY d.\"seq\"), '[]'::jsonb) FROM {} AS d WHERE d.\"id\" = \"id\" AND d.\"activity\" \
         = \"activity\" AND ({}))",
        scopes_of(model, "d"),
        qualified(model.layer, &format!("disclosed_{}", subject.def.name())),
        model.scoped_records("d"),
    )
}
