//! `<layer>.export_scope` and `<layer>.dispose_scope`: exporting and
//! disposing of every row and record a customer's scope values hold when
//! its contract ends, generated only for an inventory whose context holds
//! scopes.
//!
//! `export_scope` returns one `jsonb` object:
//!
//! ```text
//! {
//!   "digest": "<the catalog's layer digest>",
//!   "scopes": {"bakery_id": 1},
//!   "tables": [{"schema": "public", "table": "message", "rows": [{..}, ..]}],
//!   "choices": [{"subject": "customer", "id": 1, "seq": 1, "at": "..",
//!                "activity": "newsletter", "kind": "opt_in",
//!                "statement": null, "by": null, "scopes": {"bakery_id": 1}}],
//!   "disclosures": [{"subject": "customer", "id": 1, "seq": 1, "at": "..",
//!                    "recipient": "hosting", "activity": "messaging",
//!                    "categories": ["message"], "source": null,
//!                    "authority": null, "scopes": {"bakery_id": 1}}]
//! }
//! ```
//!
//! `dispose_scope` returns one `jsonb` object, of counts, names and dates
//! and never a value or a key:
//!
//! ```text
//! {
//!   "digest": "<the catalog's layer digest>",
//!   "scopes": {"bakery_id": 1},
//!   "tables": [{"schema": "public", "table": "invoice",
//!     "deleted": 1, "updated": 1,
//!     "erased": [{"column": "note", "category": "contact",
//!                 "erasure": "null", "rows": 1}],
//!     "pseudonymised": [{"column": "email", "category": "email", "rows": 1}],
//!     "held": [{"column": "amount", "category": "invoice",
//!               "hold": "bookkeeping", "rows": 1, "until": ".."}]}],
//!   "outside": [{"schema": "public", "table": "customer"}],
//!   "records": {"choices": 2, "disclosures": 1}
//! }
//! ```

use super::super::super::{CategoryDef, Erase};
use super::erase::{changed_of, erased_value_of, left_of};
use super::export::{digest, scopes_of};
use super::functions::{Function, Volatility, raise_if, scope_checks};
use super::model::{Held, Model, held};
use super::sql::{all_of, any_of, arrays, ident, literal, qualified};

/// One personal or classified column of a scoped table, as `dispose_scope`
/// reads it when a row is kept for a hold.
struct CategoryColumn<'a> {
    name: String,
    category: &'a CategoryDef,
    held: Option<Held>,
}

/// The personal and classified columns of the table at `index`.
fn category_columns<'a>(model: &'a Model<'a>, index: usize) -> Vec<CategoryColumn<'a>> {
    let shape = model.tables[index].shape;
    shape
        .columns
        .iter()
        .filter_map(|column| {
            let category = column.def.get_category()?;
            Some(CategoryColumn {
                name: column.name.to_string(),
                category,
                held: held(shape, category),
            })
        })
        .collect()
}

/// The categories that `dispose_scope` can pseudonymise on kept rows, by
/// name, each once: any personal or classified category with
/// [`Erase::Pseudonymise`] on a scoped table that also holds at least one
/// held category.
// [spec:pgorm:req:personal.offboarding]
pub(super) fn disposal_pseudonymised(model: &Model<'_>) -> Vec<String> {
    let mut names = Vec::new();
    for index in 0..model.tables.len() {
        if model.tables[index].scopes.is_empty() {
            continue;
        }
        let columns = category_columns(model, index);
        if !columns.iter().any(|column| column.held.is_some()) {
            continue;
        }
        for column in columns {
            if matches!(column.category.erase(), Erase::Pseudonymise) {
                names.push(column.category.name().to_owned());
            }
        }
    }
    names.sort_unstable();
    names.dedup();
    names
}

/// The scope parameters as a `jsonb` object, each keyed by its parameter
/// name.
fn scope_params_object(model: &Model<'_>) -> String {
    let each: Vec<String> = model
        .scopes
        .iter()
        .map(|scope| {
            format!(
                "{}, pg_catalog.to_jsonb({})",
                literal(&scope.parameter),
                ident(&scope.parameter)
            )
        })
        .collect();
    format!("pg_catalog.jsonb_build_object({})", each.join(", "))
}

/// `<layer>.export_scope(<scopes>) RETURNS jsonb` (`STABLE`): every row
/// (all columns as JSON) of every scoped table in erasure order, plus the
/// choices and disclosure records under those scope values.
// [spec:pgorm:req:personal.offboarding]
pub(super) fn export_scope(model: &Model<'_>) -> Function {
    let builder = Function::of_scope(model, "export_scope", &[]);
    let mut body = String::from("#variable_conflict use_variable\nDECLARE\n");
    body.push_str(
        "  _tables jsonb := '[]';\n  _rows jsonb;\n  _choices jsonb := '[]';\n  _disclosures \
         jsonb := '[]';\n",
    );
    if !model.subjects.is_empty() {
        body.push_str("  _part jsonb;\n");
    }
    body.push_str("BEGIN\n");
    body.push_str(&scope_checks(model, builder.name()));
    for index in model.erase_order() {
        let table = &model.tables[index];
        if table.scopes.is_empty() {
            continue;
        }
        let order: Vec<String> = table
            .shape
            .key()
            .map(|column| format!("r.{}", ident(&column.name.to_string())))
            .collect();
        let order = match order.is_empty() {
            true => String::new(),
            false => format!(" ORDER BY {}", order.join(", ")),
        };
        body.push_str(&format!(
            "  SELECT pg_catalog.jsonb_agg(pg_catalog.to_jsonb(r){order})\n    INTO _rows\n    \
             FROM {} AS r\n    WHERE {};\n  IF _rows IS NOT NULL THEN\n    _tables := _tables || \
             pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('schema', {}, 'table', {}, \
             'rows', _rows));\n  END IF;\n",
            qualified(&table.schema, &table.name),
            model.exact_scoped(index, "r"),
            literal(&table.schema),
            literal(&table.name),
        ));
    }
    for subject in &model.subjects {
        let name = subject.def.name();
        body.push_str(&format!(
            "  SELECT COALESCE(pg_catalog.jsonb_agg(pg_catalog.jsonb_build_object('subject', {0}, \
             'id', pg_catalog.to_jsonb(c.\"id\"), 'seq', c.\"seq\", 'at', c.\"at\", 'activity', \
             c.\"activity\", 'kind', c.\"kind\", 'statement', c.\"statement\", 'by', c.\"by\", \
             'scopes', {1}) ORDER BY c.\"seq\"), '[]'::jsonb)\n    INTO _part\n    FROM {2} AS \
             c\n    WHERE {3};\n  _choices := _choices || _part;\n",
            literal(name),
            scopes_of(model, "c"),
            qualified(model.layer, &format!("choices_{name}")),
            model.exact_scoped_records("c"),
        ));
        body.push_str(&format!(
            "  SELECT COALESCE(pg_catalog.jsonb_agg(pg_catalog.jsonb_build_object('subject', {0}, \
             'id', pg_catalog.to_jsonb(d.\"id\"), 'seq', d.\"seq\", 'at', d.\"at\", 'recipient', \
             d.\"recipient\", 'activity', d.\"activity\", 'categories', d.\"categories\", \
             'source', d.\"source\", 'authority', d.\"authority\", 'scopes', {1}) ORDER BY \
             d.\"seq\"), '[]'::jsonb)\n    INTO _part\n    FROM {2} AS d\n    WHERE {3};\n  \
             _disclosures := _disclosures || _part;\n",
            literal(name),
            scopes_of(model, "d"),
            qualified(model.layer, &format!("disclosed_{name}")),
            model.exact_scoped_records("d"),
        ));
    }
    body.push_str(&format!(
        "  RETURN pg_catalog.jsonb_build_object(\n    'digest', {},\n    'scopes', {},\n    \
         'tables', _tables,\n    'choices', _choices,\n    'disclosures', _disclosures\n  );\n\
         END;\n",
        digest(model),
        scope_params_object(model),
    ));
    builder.with_body(
        Volatility::Stable,
        "the export of a customer scope".to_owned(),
        body,
    )
}

/// `<layer>.dispose_scope(<scopes>, key bytea DEFAULT NULL) RETURNS jsonb`
/// (`VOLATILE`): deletes every row and record under those scope values in
/// erasure order, keeping only rows holding an active held field (whose
/// other personal and classified fields are erased by their categories).
// [spec:pgorm:req:personal.offboarding]
pub(super) fn dispose_scope(model: &Model<'_>, pgcrypto: &str) -> Function {
    let builder = Function::of_scope(model, "dispose_scope", &[("key", "bytea", Some("NULL"))]);
    let mut body = String::from("#variable_conflict use_variable\nDECLARE\n");
    body.push_str(
        "  _tables jsonb := '[]';\n  _outside jsonb := '[]';\n  _deleted bigint;\n  _updated \
         bigint;\n  _erased jsonb;\n  _pseudonymised jsonb;\n  _held jsonb;\n  _choices bigint \
         := 0;\n  _disclosures bigint := 0;\n",
    );
    if !model.subjects.is_empty() {
        body.push_str("  _n bigint;\n");
    }
    body.push_str("BEGIN\n");
    body.push_str(&scope_checks(model, builder.name()));
    let pseudonymised = disposal_pseudonymised(model);
    if !pseudonymised.is_empty() {
        body.push_str(&raise_if(
            "\"key\" IS NULL",
            "22004",
            &format!(
                "pgorm: {} pseudonymises {} and was given no key",
                builder.name(),
                pseudonymised.join(", ")
            ),
        ));
    }
    for index in model.erase_order() {
        let table = &model.tables[index];
        if table.scopes.is_empty() {
            body.push_str(&format!(
                "  _outside := _outside || pg_catalog.jsonb_build_array(\
                 pg_catalog.jsonb_build_object('schema', {}, 'table', {}));\n",
                literal(&table.schema),
                literal(&table.name),
            ));
            continue;
        }
        body.push_str(&dispose_table(model, index, pgcrypto));
    }
    for subject in &model.subjects {
        let name = subject.def.name();
        body.push_str(&format!(
            "  DELETE FROM {} AS c WHERE {};\n  GET DIAGNOSTICS _n = ROW_COUNT;\n  _choices := \
             _choices + _n;\n",
            qualified(model.layer, &format!("choices_{name}")),
            model.exact_scoped_records("c"),
        ));
        body.push_str(&format!(
            "  DELETE FROM {} AS d WHERE {};\n  GET DIAGNOSTICS _n = ROW_COUNT;\n  _disclosures \
             := _disclosures + _n;\n",
            qualified(model.layer, &format!("disclosed_{name}")),
            model.exact_scoped_records("d"),
        ));
    }
    body.push_str(&format!(
        "  RETURN pg_catalog.jsonb_build_object(\n    'digest', {},\n    'scopes', {},\n    \
         'tables', _tables,\n    'outside', _outside,\n    'records', \
         pg_catalog.jsonb_build_object('choices', _choices, 'disclosures', _disclosures)\n  );\n\
         END;\n",
        digest(model),
        scope_params_object(model),
    ));
    builder.with_body(
        Volatility::Volatile,
        "the disposal of a customer scope".to_owned(),
        body,
    )
}

/// One scoped table disposed of: delete all rows in scope if it has no held
/// columns, or keep rows with an active held field and erase their other
/// personal and classified fields by their categories.
fn dispose_table(model: &Model<'_>, index: usize, pgcrypto: &str) -> String {
    let table = &model.tables[index];
    let name = qualified(&table.schema, &table.name);
    let scoped = model.exact_scoped(index, "r");
    let columns = category_columns(model, index);
    let held_columns: Vec<&CategoryColumn<'_>> = columns
        .iter()
        .filter(|column| column.held.is_some())
        .collect();
    if held_columns.is_empty() {
        return format!(
            "  DELETE FROM {name} AS r WHERE {scoped};\n  GET DIAGNOSTICS _deleted = ROW_COUNT;\n  \
             IF _deleted > 0 THEN\n    _tables := _tables || pg_catalog.jsonb_build_array(\
             pg_catalog.jsonb_build_object('schema', {}, 'table', {}, 'deleted', _deleted, \
             'updated', 0, 'erased', '[]'::jsonb, 'pseudonymised', '[]'::jsonb, 'held', \
             '[]'::jsonb));\n  END IF;\n",
            literal(&table.schema),
            literal(&table.name),
        );
    }

    let mut held_reports = Vec::new();
    let mut kept_conditions = Vec::new();
    for column in &held_columns {
        if let (Some(period), Some(hold)) = (&column.held, column.category.hold()) {
            let filter = all_of(&[period.runs.clone(), left_of(&column.name, column.category)]);
            kept_conditions.push(filter.clone());
            held_reports.push(format!(
                "CASE WHEN pg_catalog.count(*) FILTER (WHERE {filter}) > 0 THEN \
                 pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('column', {}, \
                 'category', {}, 'hold', {}, 'rows', pg_catalog.count(*) FILTER (WHERE {filter}), \
                 'until', CASE WHEN pg_catalog.bool_or({} IS NULL) FILTER (WHERE {filter}) THEN \
                 NULL ELSE pg_catalog.max({}) FILTER (WHERE {filter}) END)) ELSE '[]'::jsonb END",
                literal(&column.name),
                literal(column.category.name()),
                literal(hold.name()),
                period.clock,
                period.ends,
            ));
        }
    }
    let row_kept = any_of(&kept_conditions);

    let mut out = String::from(
        "  _deleted := 0;\n  _updated := 0;\n  _erased := '[]';\n  _pseudonymised := '[]';\n  \
         _held := '[]';\n",
    );
    out.push_str(&format!(
        "  SELECT {}\n    INTO _held\n    FROM {name} AS r\n    WHERE {scoped};\n",
        arrays(&held_reports),
    ));
    out.push_str(&format!(
        "  DELETE FROM {name} AS r\n    WHERE ({scoped}) AND NOT ({row_kept});\n  GET DIAGNOSTICS \
         _deleted = ROW_COUNT;\n",
    ));

    let updating: Vec<&CategoryColumn<'_>> = columns
        .iter()
        .filter(|column| !matches!(column.category.erase(), Erase::DeleteRow))
        .collect();
    if !updating.is_empty() {
        let erases_each: Vec<String> = updating
            .iter()
            .map(|column| {
                let mut parts = Vec::new();
                if let Some(period) = &column.held {
                    parts.push(format!("NOT ({})", period.runs));
                }
                parts.push(left_of(&column.name, column.category));
                all_of(&parts)
            })
            .collect();
        let set: Vec<String> = updating
            .iter()
            .zip(&erases_each)
            .map(|(column, erases)| {
                let col = ident(&column.name);
                format!(
                    "{col} = CASE WHEN {erases} THEN {} ELSE r.{col} END",
                    erased_value_of(&column.name, column.category, pgcrypto)
                )
            })
            .collect();
        let returning: Vec<String> = updating
            .iter()
            .enumerate()
            .map(|(n, column)| {
                let col = ident(&column.name);
                format!("old.{col} IS DISTINCT FROM new.{col} AS f{n}")
            })
            .collect();
        let (erased, pseudonymised): (Vec<_>, Vec<_>) = updating
            .iter()
            .enumerate()
            .partition(|(_, column)| !matches!(column.category.erase(), Erase::Pseudonymise));
        let erased: Vec<String> = erased
            .iter()
            .map(|(n, column)| {
                changed_of(
                    &column.name,
                    column.category,
                    &format!("changed.f{n}"),
                    true,
                )
            })
            .collect();
        let pseudonymised: Vec<String> = pseudonymised
            .iter()
            .map(|(n, column)| {
                changed_of(
                    &column.name,
                    column.category,
                    &format!("changed.f{n}"),
                    false,
                )
            })
            .collect();
        out.push_str(&format!(
            "  WITH changed AS (\n    UPDATE {name} AS r\n      SET {}\n      WHERE ({scoped}) \
             AND ({row_kept}) AND ({})\n      RETURNING {}\n  )\n  SELECT pg_catalog.count(*), \
             {}, {}\n    INTO _updated, _erased, _pseudonymised\n    FROM changed;\n",
            set.join(",\n        "),
            any_of(&erases_each),
            returning.join(", "),
            arrays(&erased),
            arrays(&pseudonymised),
        ));
    }

    out.push_str(&format!(
        "  IF _deleted > 0 OR _updated > 0 OR _held <> '[]' THEN\n    _tables := _tables || \
         pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('schema', {}, 'table', {}, \
         'deleted', _deleted, 'updated', _updated, 'erased', _erased, 'pseudonymised', \
         _pseudonymised, 'held', _held));\n  END IF;\n",
        literal(&table.schema),
        literal(&table.name),
    ));
    out
}
