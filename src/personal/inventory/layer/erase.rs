//! `<layer>.erase_<subject>`: every personal field of the subject within
//! the call's reach erased as its category says, table by table, each
//! before every table it references, and the report of what it did.
//!
//! The report is one `jsonb` object, of counts, names and dates and never a
//! value or a key:
//!
//! ```text
//! {
//!   "subject": {"name": "educator", "label": "Educators", "id": 7},
//!   "digest": "<the catalog's layer digest>",
//!   "tables": [{"schema": "public", "table": "cv_answer",
//!     "deleted": 1, "updated": 0,
//!     "erased": [{"column": "qualifications", "category": "cv_answer",
//!                 "erasure": "delete_row", "rows": 1}],
//!     "pseudonymised": [{"column": "email", "category": "contact", "rows": 1}],
//!     "held": [{"column": "amount", "category": "invoice",
//!               "hold": "tax_records", "rows": 2, "until": ".."}],
//!     "shared": [{"column": "note", "category": "joint_note", "rows": 1,
//!                 "links": ["teacher_id"]}]}],
//!   "outside": [{"schema": "public", "table": "login"}],
//!   "categories": ["contact", "cv_answer"],
//!   "recipients": [<catalog row>, ..],
//!   "disclosures": [<as the export's>],
//!   "records": {"hold": "consent_records", "choices": 3, "disclosures": 1,
//!               "until": ".."}
//! }
//! ```
//!
//! A table is reported where the call changed, held or shared something of
//! it; `until` is `null` while a held row's period has not started; the
//! categories are those of every field reported, the recipients their
//! activities'. A second erasure of the same person changes nothing, so
//! its tables report no row deleted, updated, erased or pseudonymised.

use super::super::super::{Erase, Period};
use super::export::{digest, disclosures, entries, recipients_of, subject_object};
use super::functions::{Function, Volatility, checks, declare_scopes, raise_if};
use super::model::{Field, Model, Subject, interval};
use super::sql::{all_of, any_of, arrays, ident, literal, qualified};

// [spec:pgorm:sem:personal.erase-function]
// [spec:pgorm:sem:personal.erasure]
pub(super) fn erase(
    model: &Model<'_>,
    subject: &Subject<'_>,
    pgcrypto: &str,
    evidence: (Period, &str),
) -> Function {
    let builder = Function::of_subject(model, subject, "erase", &[("key", "bytea", Some("NULL"))]);
    let mut body = String::from("#variable_conflict use_variable\nDECLARE\n");
    body.push_str(&declare_scopes(model));
    body.push_str(
        "  _tables jsonb := '[]';\n  _outside jsonb := '[]';\n  _deleted bigint;\n  _updated \
         bigint;\n  _erased jsonb;\n  _pseudonymised jsonb;\n  _held jsonb;\n  _shared jsonb;\n  \
         _categories text[];\n  _choices bigint;\n  _disclosures bigint;\nBEGIN\n",
    );
    body.push_str(&checks(model, builder.name()));
    body.push_str(&key_check(subject, builder.name()));
    if let Some((index, key)) = &subject.home {
        let home = &model.tables[*index];
        body.push_str(&format!(
            "  PERFORM FROM {} AS h WHERE h.{} = \"id\" FOR UPDATE;\n",
            qualified(&home.schema, &home.name),
            ident(key)
        ));
    }
    for table in &subject.tables {
        body.push_str(&erase_table(model, table.table, &table.fields, pgcrypto));
    }
    body.push_str(&record(model, subject));
    body.push_str(&report(model, subject, evidence));
    builder.with_body(
        Volatility::Volatile,
        format!("the erasure of the subject {}", subject.def.name()),
        body,
    )
}

/// The refusal of a call given no key for a subject one of whose fields is
/// pseudonymised, before anything changes.
// [spec:pgorm:sem:personal.erase-function]
// [spec:pgorm:req:personal.pseudonymise]
fn key_check(subject: &Subject<'_>, function: &str) -> String {
    let mut pseudonymised: Vec<&str> = subject
        .tables
        .iter()
        .flat_map(|table| &table.fields)
        .filter(|field| matches!(field.category.erase(), Erase::Pseudonymise))
        .map(|field| field.category.name())
        .collect();
    pseudonymised.sort_unstable();
    pseudonymised.dedup();
    match pseudonymised.is_empty() {
        true => String::new(),
        false => raise_if(
            "\"key\" IS NULL",
            "22004",
            &format!(
                "pgorm: {function} pseudonymises {} and was given no key",
                pseudonymised.join(", ")
            ),
        ),
    }
}

/// What erasing `column` of `category` writes in place of its value on the
/// row `r`.
// [spec:pgorm:sem:personal.erasure]
// [spec:pgorm:req:personal.pseudonymise]
pub(super) fn erased_value_of(
    column: &str,
    category: &super::super::super::CategoryDef,
    pgcrypto: &str,
) -> String {
    let column = format!("r.{}", ident(column));
    match category.erase() {
        Erase::Null | Erase::DeleteRow => "NULL".to_owned(),
        Erase::Replace(value) => value.to_string(),
        Erase::Pseudonymise => format!(
            "'pseudonym:' || pg_catalog.encode({}(pg_catalog.convert_to({column}, 'UTF8'), \
             \"key\", 'sha256'), 'hex')",
            qualified(pgcrypto, "hmac")
        ),
    }
}

/// Whether `column` of `category` still holds something to erase on the row
/// `r`: a value where it erases to `NULL`, another value where it replaces,
/// a value not yet a pseudonym where it pseudonymises, and the row where it
/// deletes.
// [spec:pgorm:sem:personal.erase-function]
// [spec:pgorm:req:personal.pseudonymise]
pub(super) fn left_of(column: &str, category: &super::super::super::CategoryDef) -> String {
    let column = format!("r.{}", ident(column));
    match category.erase() {
        Erase::Null => format!("{column} IS NOT NULL"),
        Erase::Replace(value) => format!("{column} IS DISTINCT FROM {value}"),
        Erase::Pseudonymise => {
            format!("{column} IS NOT NULL AND {column} !~ '^pseudonym:[0-9a-f]{{64}}$'")
        }
        Erase::DeleteRow => "TRUE".to_owned(),
    }
}

/// Whether, once the call erases the subject's own links of the row `r`,
/// every link of the field's `all` is `NULL`; true for a field of another
/// link.
// [spec:pgorm:sem:personal.erasure]
fn last(field: &Field<'_>) -> String {
    let Some(links) = &field.all else {
        return "TRUE".to_owned();
    };
    let each: Vec<String> = links
        .iter()
        .map(|link| format!("r.{} IS NULL OR {}", ident(&link.column), link.erased))
        .collect();
    all_of(&each)
}

/// Whether the call erases `field` on the row `r`: it names the subject,
/// it is the last of an `all`, its period does not run where its category
/// is held, and something is left to erase.
// [spec:pgorm:sem:personal.erasure]
fn erases(field: &Field<'_>) -> String {
    let mut each = vec![field.matches.clone(), last(field)];
    if let Some(held) = &field.held {
        each.push(format!("NOT ({})", held.runs));
    }
    each.push(left_of(&field.name, field.category));
    all_of(&each)
}

/// The table at `index` erased for the subject, held and shared fields
/// read first, rows deleted before the rest are updated, all of it reported
/// into `_tables`; or the table named in `_outside` where the call cannot
/// reach it.
fn erase_table(model: &Model<'_>, index: usize, fields: &[Field<'_>], pgcrypto: &str) -> String {
    let table = &model.tables[index];
    let name = qualified(&table.schema, &table.name);
    let scoped = model.scoped(index, "r");
    let mut out = format!(
        "  IF {} THEN\n    _deleted := 0;\n    _updated := 0;\n    _erased := '[]';\n    \
         _pseudonymised := '[]';\n    _held := '[]';\n    _shared := '[]';\n",
        model.reach(index)
    );
    out.push_str(&kept(fields, &name, &scoped));
    out.push_str(&deleted(fields, &name, &scoped));
    out.push_str(&updated(fields, &name, &scoped, pgcrypto));
    out.push_str(&format!(
        "    IF _deleted > 0 OR _updated > 0 OR _held <> '[]' OR _shared <> '[]' THEN\n      \
         _tables := _tables || pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object(\
         'schema', {0}, 'table', {1}, 'deleted', _deleted, 'updated', _updated, 'erased', \
         _erased, 'pseudonymised', _pseudonymised, 'held', _held, 'shared', _shared));\n    END \
         IF;\n  ELSE\n    _outside := _outside || pg_catalog.jsonb_build_array(\
         pg_catalog.jsonb_build_object('schema', {0}, 'table', {1}));\n  END IF;\n",
        literal(&table.schema),
        literal(&table.name),
    ));
    out
}

/// The fields the call keeps on the table's rows, read before anything
/// changes: those whose period runs, each with its hold, its rows and the
/// end of the last period, and the fields of an `all` other links still
/// hold a subject on, each with those links.
// [spec:pgorm:sem:personal.erasure]
// [spec:pgorm:sem:personal.erase-function]
fn kept(fields: &[Field<'_>], name: &str, scoped: &str) -> String {
    let mut held = Vec::new();
    let mut shared = Vec::new();
    for field in fields {
        if let (Some(period), Some(hold)) = (&field.held, field.category.hold()) {
            let filter = all_of(&[
                field.matches.clone(),
                last(field),
                period.runs.clone(),
                left_of(&field.name, field.category),
            ]);
            held.push(format!(
                "CASE WHEN pg_catalog.count(*) FILTER (WHERE {filter}) > 0 THEN \
                 pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('column', {}, \
                 'category', {}, 'hold', {}, 'rows', pg_catalog.count(*) FILTER (WHERE {filter}), \
                 'until', CASE WHEN pg_catalog.bool_or({} IS NULL) FILTER (WHERE {filter}) THEN \
                 NULL ELSE pg_catalog.max({}) FILTER (WHERE {filter}) END)) ELSE '[]'::jsonb END",
                literal(&field.name),
                literal(field.category.name()),
                literal(hold.name()),
                period.clock,
                period.ends,
            ));
        }
        if let Some(links) = &field.all {
            let filter = all_of(&[
                field.matches.clone(),
                format!("NOT ({})", last(field)),
                left_of(&field.name, field.category),
            ]);
            let holding: Vec<String> = links
                .iter()
                .map(|link| {
                    format!(
                        "CASE WHEN pg_catalog.bool_or(r.{} IS NOT NULL AND NOT ({})) FILTER (WHERE \
                         {filter}) THEN {} END",
                        ident(&link.column),
                        link.erased,
                        literal(&link.column)
                    )
                })
                .collect();
            shared.push(format!(
                "CASE WHEN pg_catalog.count(*) FILTER (WHERE {filter}) > 0 THEN \
                 pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('column', {}, \
                 'category', {}, 'rows', pg_catalog.count(*) FILTER (WHERE {filter}), 'links', \
                 pg_catalog.to_jsonb(pg_catalog.array_remove(ARRAY[{}]::text[], NULL)))) ELSE \
                 '[]'::jsonb END",
                literal(&field.name),
                literal(field.category.name()),
                holding.join(", "),
            ));
        }
    }
    if held.is_empty() && shared.is_empty() {
        return String::new();
    }
    let linked: Vec<String> = fields.iter().map(|field| field.matches.clone()).collect();
    format!(
        "    SELECT {}, {}\n      INTO _held, _shared\n      FROM {name} AS r\n      WHERE ({}) AND \
         ({scoped});\n",
        arrays(&held),
        arrays(&shared),
        any_of(&linked),
    )
}

/// The rows the call deletes: those on which it erases a field of a
/// category deleting the row, each field reported with the rows it
/// deleted. Rows a foreign key's `CASCADE` deletes are not counted.
// [spec:pgorm:sem:personal.erasure]
// [spec:pgorm:sem:personal.erase-function]
fn deleted(fields: &[Field<'_>], name: &str, scoped: &str) -> String {
    let deleting: Vec<&Field<'_>> = fields
        .iter()
        .filter(|field| matches!(field.category.erase(), Erase::DeleteRow))
        .collect();
    if deleting.is_empty() {
        return String::new();
    }
    let erases_each: Vec<String> = deleting.iter().map(|field| erases(field)).collect();
    let returning: Vec<String> = erases_each
        .iter()
        .enumerate()
        .map(|(n, erases)| format!("({erases}) AS f{n}"))
        .collect();
    let reported: Vec<String> = deleting
        .iter()
        .enumerate()
        .map(|(n, field)| changed_of(&field.name, field.category, &format!("gone.f{n}"), true))
        .collect();
    format!(
        "    WITH gone AS (\n      DELETE FROM {name} AS r\n        WHERE ({scoped}) AND ({})\n        \
         RETURNING {}\n    )\n    SELECT pg_catalog.count(*), {}\n      INTO _deleted, _erased\n      \
         FROM gone;\n",
        any_of(&erases_each),
        returning.join(", "),
        arrays(&reported),
    )
}

/// The rows the call updates: each field of a category erasing to `NULL`,
/// replacing or pseudonymising written where the call erases it and left as
/// it is elsewhere, each reported with the rows it changed, a
/// pseudonymised field as pseudonymised.
// [spec:pgorm:sem:personal.erasure]
// [spec:pgorm:sem:personal.erase-function]
// [spec:pgorm:req:personal.pseudonymise]
fn updated(fields: &[Field<'_>], name: &str, scoped: &str, pgcrypto: &str) -> String {
    let updating: Vec<&Field<'_>> = fields
        .iter()
        .filter(|field| !matches!(field.category.erase(), Erase::DeleteRow))
        .collect();
    if updating.is_empty() {
        return String::new();
    }
    let erases_each: Vec<String> = updating.iter().map(|field| erases(field)).collect();
    let set: Vec<String> = updating
        .iter()
        .zip(&erases_each)
        .map(|(field, erases)| {
            let column = ident(&field.name);
            format!(
                "{column} = CASE WHEN {erases} THEN {} ELSE r.{column} END",
                erased_value_of(&field.name, field.category, pgcrypto)
            )
        })
        .collect();
    let returning: Vec<String> = updating
        .iter()
        .enumerate()
        .map(|(n, field)| {
            let column = ident(&field.name);
            format!("old.{column} IS DISTINCT FROM new.{column} AS f{n}")
        })
        .collect();
    let (erased, pseudonymised): (Vec<_>, Vec<_>) = updating
        .iter()
        .enumerate()
        .partition(|(_, field)| !matches!(field.category.erase(), Erase::Pseudonymise));
    let erased: Vec<String> = erased
        .iter()
        .map(|(n, field)| changed_of(&field.name, field.category, &format!("changed.f{n}"), true))
        .collect();
    let pseudonymised: Vec<String> = pseudonymised
        .iter()
        .map(|(n, field)| changed_of(&field.name, field.category, &format!("changed.f{n}"), false))
        .collect();
    format!(
        "    WITH changed AS (\n      UPDATE {name} AS r\n        SET {}\n        WHERE ({scoped}) AND \
         ({})\n        RETURNING {}\n    )\n    SELECT pg_catalog.count(*), _erased || {}, {}\n      \
         INTO _updated, _erased, _pseudonymised\n      FROM changed;\n",
        set.join(",\n          "),
        any_of(&erases_each),
        returning.join(", "),
        arrays(&erased),
        arrays(&pseudonymised),
    )
}

/// The report of `column` of `category`, the rows `flag` marks, where any
/// is: its category, and its erasure where `erasure` says, a pseudonymised
/// field naming none.
pub(super) fn changed_of(
    column: &str,
    category: &super::super::super::CategoryDef,
    flag: &str,
    erasure: bool,
) -> String {
    let erasure = match erasure {
        true => format!(", 'erasure', {}", literal(category.erase().as_str())),
        false => String::new(),
    };
    format!(
        "CASE WHEN pg_catalog.count(*) FILTER (WHERE {flag}) > 0 THEN pg_catalog.jsonb_build_array(\
         pg_catalog.jsonb_build_object('column', {}, 'category', {}{erasure}, 'rows', \
         pg_catalog.count(*) FILTER (WHERE {flag}))) ELSE '[]'::jsonb END",
        literal(column),
        literal(category.name()),
    )
}

/// The `erased` entry appended to the subject's choices under the call's
/// scope values, `NULL` for each the call holds every value of.
// [spec:pgorm:sem:personal.erase-function]
// [spec:pgorm:sem:personal.scoped-functions]
// [spec:pgorm:req:personal.evidence]
fn record(model: &Model<'_>, subject: &Subject<'_>) -> String {
    let mut columns = vec![ident("id")];
    let mut values = vec![ident("id")];
    for (index, scope) in model.scopes.iter().enumerate() {
        columns.push(ident(&scope.parameter));
        values.push(format!(
            "CASE WHEN NOT {} THEN {} END",
            model.every(index),
            ident(&scope.parameter)
        ));
    }
    columns.push(ident("kind"));
    values.push("'erased'".to_owned());
    format!(
        "  INSERT INTO {} ({}) VALUES ({});\n",
        qualified(model.layer, &format!("choices_{}", subject.def.name())),
        columns.join(", "),
        values.join(", ")
    )
}

/// The report: the tables, those outside the call's reach, the categories
/// reported, their activities' recipients, the subject's disclosures, and
/// the records kept with their hold and the end of their period.
// [spec:pgorm:sem:personal.erase-function]
// [spec:pgorm:req:personal.evidence]
fn report(model: &Model<'_>, subject: &Subject<'_>, (period, hold): (Period, &str)) -> String {
    let name = subject.def.name();
    format!(
        "  SELECT pg_catalog.array_agg(DISTINCT e.v ->> 'category' ORDER BY e.v ->> 'category')\n    \
         INTO _categories\n    FROM pg_catalog.jsonb_array_elements(_tables) AS t(v),\n      \
         pg_catalog.jsonb_array_elements((t.v -> 'erased') || (t.v -> 'pseudonymised') || (t.v -> \
         'held') || (t.v -> 'shared')) AS e(v);\n  SELECT pg_catalog.count(*) INTO _choices FROM {} \
         AS c WHERE c.\"id\" = \"id\" AND ({});\n  SELECT pg_catalog.count(*) INTO _disclosures FROM {} \
         AS d WHERE d.\"id\" = \"id\" AND ({});\n  RETURN pg_catalog.jsonb_build_object(\n    \
         'subject', {},\n    'digest', {},\n    'tables', _tables,\n    'outside', _outside,\n    \
         'categories', pg_catalog.to_jsonb(COALESCE(_categories, '{{}}'::text[])),\n    \
         'recipients', {},\n    'disclosures', {},\n    'records', \
         pg_catalog.jsonb_build_object('hold', {}, 'choices', _choices, 'disclosures', _disclosures, \
         'until', pg_catalog.now() + {})\n  );\nEND;\n",
        qualified(model.layer, &format!("choices_{name}")),
        model.scoped_records("c"),
        qualified(model.layer, &format!("disclosed_{name}")),
        model.scoped_records("d"),
        subject_object(subject),
        digest(model),
        entries(model, "recipients", &recipients_of(model)),
        disclosures(model, subject),
        literal(hold),
        interval(period),
    )
}
