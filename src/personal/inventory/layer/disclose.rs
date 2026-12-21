//! `<layer>.disclose_<subject>` and `<layer>.recipients_<subject>`:
//! recording that a subject's categories went to a declared recipient, and
//! reading every recipient a subject's data reached, declared and
//! disclosed.
//!
//! `disclose_<subject>` returns one `jsonb` object, the row appended to
//! `<layer>.disclosed_<subject>`:
//!
//! ```text
//! {
//!   "seq": 1, "at": "..", "recipient": "hosting", "activity": "teaching",
//!   "categories": ["contact"], "source": "support desk",
//!   "authority": "ticket #42", "scopes": {"company_id": 7}
//! }
//! ```
//!
//! `recipients_<subject>` returns one `jsonb` object, the catalog's entries
//! for the declared recipients of every activity serving a category the
//! subject holds a field of within reach, and the subject's disclosures
//! under the call's scope values:
//!
//! ```text
//! {
//!   "recipients": [<catalog row>, ..],
//!   "disclosures": [<as the export's>]
//! }
//! ```

use super::export::{disclosures, entries, recipients_of, scopes_of};
use super::functions::{Function, Volatility, checks, declare_scopes, raise_if};
use super::model::{Field, Model, Subject};
use super::sql::{ident, literal, qualified, text_array};

/// `<layer>.disclose_<subject>(id <key type>, recipient text, activity text,
/// categories text[], source text, authority text, <scopes>) RETURNS jsonb`:
/// appends an entry to `<layer>.disclosed_<subject>` under the call's scope
/// values (`NULL` for each scope under `every`) and returns it.
// [spec:pgorm:req:personal.disclose]
// [spec:pgorm:sem:personal.scoped-functions]
pub(super) fn disclose(model: &Model<'_>, subject: &Subject<'_>) -> Function {
    let builder = Function::of_subject_args(
        model,
        subject,
        "disclose",
        &[
            ("recipient", "text"),
            ("activity", "text"),
            ("categories", "text[]"),
            ("source", "text"),
            ("authority", "text"),
        ],
        &[],
    );
    let function = builder.name();
    let mut body = String::from("#variable_conflict use_variable\nDECLARE\n");
    body.push_str(&declare_scopes(model));
    body.push_str("  _record jsonb;\nBEGIN\n");
    body.push_str(&checks(model, function));
    body.push_str(&raise_if(
        "\"recipient\" IS NULL",
        "22004",
        &format!("pgorm: {function} was given no recipient"),
    ));
    body.push_str(&raise_if(
        "\"activity\" IS NULL",
        "22004",
        &format!("pgorm: {function} was given no activity"),
    ));
    body.push_str(&raise_if(
        "\"categories\" IS NULL OR pg_catalog.cardinality(\"categories\") = 0",
        "22004",
        &format!("pgorm: {function} was given no category"),
    ));
    body.push_str(&format!(
        "  IF NOT EXISTS (SELECT FROM {} AS a WHERE a.\"name\" = \"activity\" AND \"recipient\" = \
         ANY (a.\"recipients\")) THEN\n    RAISE EXCEPTION USING ERRCODE = '22023', MESSAGE = \
         pg_catalog.format({}, \"recipient\", \"activity\");\n  END IF;\n",
        qualified(model.layer, "activities"),
        literal(&format!(
            "pgorm: {function}: the recipient %s is not declared for the activity %s"
        )),
    ));
    body.push_str(&format!(
        "  IF EXISTS (SELECT FROM pg_catalog.unnest(\"categories\") AS u(c) WHERE u.c IS NULL OR \
         NOT EXISTS (SELECT FROM {} AS cat WHERE cat.\"name\" = u.c AND cat.\"personal\" AND \
         \"activity\" = ANY (cat.\"activities\"))) THEN\n    RAISE EXCEPTION USING ERRCODE = \
         '22023', MESSAGE = pg_catalog.format({}, \"activity\");\n  END IF;\n",
        qualified(model.layer, "categories"),
        literal(&format!(
            "pgorm: {function}: a category is not personal or not served by the activity %s"
        )),
    ));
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
    for name in ["recipient", "activity", "categories", "source", "authority"] {
        columns.push(ident(name));
        values.push(ident(name));
    }
    body.push_str(&format!(
        "  INSERT INTO {} AS d ({})\n    VALUES ({})\n    RETURNING \
         pg_catalog.jsonb_build_object('seq', d.\"seq\", 'at', d.\"at\", 'recipient', \
         d.\"recipient\", 'activity', d.\"activity\", 'categories', d.\"categories\", 'source', \
         d.\"source\", 'authority', d.\"authority\", 'scopes', {})\n    INTO _record;\n  RETURN \
         _record;\nEND;\n",
        qualified(model.layer, &format!("disclosed_{}", subject.def.name())),
        columns.join(", "),
        values.join(", "),
        scopes_of(model, "d"),
    ));
    builder.with_body(
        Volatility::Volatile,
        format!("a disclosure of the subject {}", subject.def.name()),
        body,
    )
}

/// `<layer>.recipients_<subject>(id <key type>, <scopes>) RETURNS jsonb`:
/// the declared recipients of every activity serving a category the subject
/// holds a field of within reach, and the disclosures recorded of the
/// subject under the call's scope values.
// [spec:pgorm:req:personal.recipients]
// [spec:pgorm:sem:personal.scoped-functions]
pub(super) fn recipients(model: &Model<'_>, subject: &Subject<'_>) -> Function {
    let builder = Function::of_subject(model, subject, "recipients", &[]);
    let mut body = String::from("#variable_conflict use_variable\nDECLARE\n");
    body.push_str(&declare_scopes(model));
    body.push_str("  _categories text[] := '{}';\nBEGIN\n");
    body.push_str(&checks(model, builder.name()));
    for table in &subject.tables {
        body.push_str(&categories_held(model, table.table, &table.fields));
    }
    body.push_str(&format!(
        "  RETURN pg_catalog.jsonb_build_object(\n    'recipients', {},\n    'disclosures', {}\n  \
         );\nEND;\n",
        entries(model, "recipients", &recipients_of(model)),
        disclosures(model, subject),
    ));
    builder.with_body(
        Volatility::Stable,
        format!("the recipients of the subject {}", subject.def.name()),
        body,
    )
}

/// Append to `_categories` each category of `fields` on the table at
/// `index` for which the subject holds at least one matching row within the
/// call's reach, grouped by identical link condition.
fn categories_held(model: &Model<'_>, index: usize, fields: &[Field<'_>]) -> String {
    let table = &model.tables[index];
    let mut groups: Vec<(&str, Vec<&str>)> = Vec::new();
    for field in fields {
        let category = field.category.name();
        match groups
            .iter_mut()
            .find(|(matches, _)| *matches == field.matches)
        {
            Some((_, categories)) => {
                if !categories.contains(&category) {
                    categories.push(category);
                }
            }
            None => groups.push((&field.matches, vec![category])),
        }
    }
    let qualified_table = qualified(&table.schema, &table.name);
    let scoped = model.scoped(index, "r");
    let mut checks = String::new();
    for (matches, categories) in groups {
        checks.push_str(&format!(
            "    IF EXISTS (SELECT FROM {qualified_table} AS r WHERE ({matches}) AND ({scoped})) \
             THEN\n      _categories := _categories || {};\n    END IF;\n",
            text_array(&categories),
        ));
    }
    format!("  IF {} THEN\n{checks}  END IF;\n", model.reach(index))
}
