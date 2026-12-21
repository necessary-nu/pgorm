//! `<layer>.sweep`: erase each timed category's fields (personal and
//! classified alike, held categories' included) on every row within the
//! call's reach whose clock plus its period has passed, and delete expired
//! choices and disclosure records (`personal.evidence`), at most `batch`
//! rows of each table and category (and each records table) per call, in
//! erasure order.
//!
//! The report is one `jsonb` object, of counts, names and booleans and
//! never a value or a key:
//!
//! ```text
//! {
//!   "digest": "<the catalog's layer digest>",
//!   "tables": [{"schema": "public", "table": "invoice",
//!     "categories": [{"category": "invoice", "erasure": "null", "rows": 2}]}],
//!   "records": {"choices": 3, "disclosures": 1},
//!   "more": false
//! }
//! ```

use super::super::super::{CategoryDef, Erase, Period};
use super::erase::{erased_value_of, left_of};
use super::export::digest;
use super::functions::{Function, Volatility, declare_scopes, raise_if, sweep_checks};
use super::model::{Held, Model, Subject, interval, period_of};
use super::sql::{all_of, any_of, ident, literal, qualified};

/// One timed category on a table, together with every column of that table
/// belonging to it and the row clock's expiry predicate.
struct TimedGroup<'a> {
    category: &'a CategoryDef,
    columns: Vec<String>,
    period: Held,
}

/// The timed categories that `sweep` can pseudonymise, by name, each once:
/// any timed personal or classified category with [`Erase::Pseudonymise`]
/// held by any table in the inventory.
// [spec:pgorm:sem:personal.sweep]
pub(super) fn sweep_pseudonymised(model: &Model<'_>) -> Vec<String> {
    let mut names: Vec<String> = model
        .tables
        .iter()
        .flat_map(|table| &table.shape.columns)
        .filter_map(|column| column.def.get_category())
        .filter(|category| {
            category.retain().is_timed() && matches!(category.erase(), Erase::Pseudonymise)
        })
        .map(|category| category.name().to_owned())
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// `<layer>.sweep(batch integer, <scopes>, [every text[] DEFAULT '{}',]
/// key bytea DEFAULT NULL) RETURNS jsonb` (`VOLATILE`).
// [spec:pgorm:sem:personal.sweep]
// [spec:pgorm:req:personal.evidence]
pub(super) fn sweep(model: &Model<'_>, pgcrypto: &str, evidence_retain: Period) -> Function {
    let builder = Function::of_sweep(model);
    let mut body = String::from("#variable_conflict use_variable\nDECLARE\n");
    body.push_str(&declare_scopes(model));
    body.push_str(
        "  _tables jsonb := '[]';\n  _cats jsonb;\n  _rows bigint;\n  _choices bigint := 0;\n  \
         _disclosures bigint := 0;\n  _more boolean := FALSE;\nBEGIN\n",
    );
    body.push_str(&sweep_checks(model, builder.name()));
    let pseudonymised = sweep_pseudonymised(model);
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
        body.push_str(&sweep_table(model, index, pgcrypto));
    }
    for subject in &model.subjects {
        body.push_str(&sweep_records(model, subject, evidence_retain));
    }
    body.push_str(&format!(
        "  RETURN pg_catalog.jsonb_build_object(\n    'digest', {},\n    'tables', _tables,\n    \
         'records', pg_catalog.jsonb_build_object('choices', _choices, 'disclosures', \
         _disclosures),\n    'more', _more\n  );\nEND;\n",
        digest(model),
    ));
    builder.with_body(
        Volatility::Volatile,
        "the retention sweep of expired data and records".to_owned(),
        body,
    )
}

/// All timed categories on the table at `index`, deleting categories first
/// and then updating categories, each sorted by category name.
fn timed_groups<'a>(model: &'a Model<'a>, index: usize) -> Vec<TimedGroup<'a>> {
    let shape = model.tables[index].shape;
    let mut groups: Vec<TimedGroup<'a>> = Vec::new();
    for column in &shape.columns {
        let Some(category) = column.def.get_category() else {
            continue;
        };
        let Some(period) = period_of(shape, category) else {
            continue;
        };
        if let Some(existing) = groups
            .iter_mut()
            .find(|group| group.category.name() == category.name())
        {
            existing.columns.push(column.name.to_string());
        } else {
            groups.push(TimedGroup {
                category,
                columns: vec![column.name.to_string()],
                period,
            });
        }
    }
    groups.sort_by(|a, b| {
        let a_del = matches!(a.category.erase(), Erase::DeleteRow);
        let b_del = matches!(b.category.erase(), Erase::DeleteRow);
        b_del
            .cmp(&a_del)
            .then_with(|| a.category.name().cmp(b.category.name()))
    });
    groups
}

/// Sweep every timed category of the table at `index` within the call's
/// reach, at most `"batch"` rows per category.
fn sweep_table(model: &Model<'_>, index: usize, pgcrypto: &str) -> String {
    let groups = timed_groups(model, index);
    if groups.is_empty() {
        return String::new();
    }
    let table = &model.tables[index];
    let qualified_table = qualified(&table.schema, &table.name);
    let scoped = model.scoped(index, "r");
    let key_cols: Vec<String> = table
        .shape
        .key()
        .map(|column| column.name.to_string())
        .collect();
    let (pick_select, pick_order, pick_join) = match key_cols.is_empty() {
        false => {
            let select: Vec<String> = key_cols
                .iter()
                .enumerate()
                .map(|(n, col)| format!("r.{} AS _k{n}", ident(col)))
                .collect();
            let order: Vec<String> = key_cols
                .iter()
                .map(|col| format!("r.{}", ident(col)))
                .collect();
            let join: Vec<String> = key_cols
                .iter()
                .enumerate()
                .map(|(n, col)| format!("r.{} = _pick._k{n}", ident(col)))
                .collect();
            (select.join(", "), order.join(", "), join.join(" AND "))
        }
        true => (
            "r.tableoid AS _tableoid, r.ctid AS _ctid".to_owned(),
            "r.tableoid, r.ctid".to_owned(),
            "r.tableoid = _pick._tableoid AND r.ctid = _pick._ctid".to_owned(),
        ),
    };

    let mut out = format!("  IF {} THEN\n    _cats := '[]';\n", model.reach(index));
    for group in &groups {
        let mut conds = Vec::new();
        if scoped != "TRUE" {
            conds.push(scoped.clone());
        }
        conds.push(group.period.expired.clone());
        if !matches!(group.category.erase(), Erase::DeleteRow) {
            let left: Vec<String> = group
                .columns
                .iter()
                .map(|col| left_of(col, group.category))
                .collect();
            conds.push(any_of(&left));
        }
        let eligible = all_of(&conds);

        let action = match group.category.erase() {
            Erase::DeleteRow => format!(
                "    WITH _pick AS (\n      SELECT {pick_select}\n        FROM {qualified_table} \
                 AS r\n        WHERE {eligible}\n        ORDER BY {pick_order}\n        LIMIT \
                 \"batch\"\n    )\n    DELETE FROM {qualified_table} AS r\n      USING _pick\n      \
                 WHERE {pick_join};\n"
            ),
            _ => {
                let set: Vec<String> = group
                    .columns
                    .iter()
                    .map(|col| {
                        let q = ident(col);
                        format!(
                            "{q} = CASE WHEN {} THEN {} ELSE r.{q} END",
                            left_of(col, group.category),
                            erased_value_of(col, group.category, pgcrypto),
                        )
                    })
                    .collect();
                format!(
                    "    WITH _pick AS (\n      SELECT {pick_select}\n        FROM \
                     {qualified_table} AS r\n        WHERE {eligible}\n        ORDER BY \
                     {pick_order}\n        LIMIT \"batch\"\n    )\n    UPDATE {qualified_table} \
                     AS r\n      SET {}\n      FROM _pick\n      WHERE {pick_join};\n",
                    set.join(",\n        "),
                )
            }
        };
        out.push_str(&action);
        out.push_str(&format!(
            "    GET DIAGNOSTICS _rows = ROW_COUNT;\n    IF _rows > 0 THEN\n      _cats := _cats \
             || pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('category', {}, \
             'erasure', {}, 'rows', _rows));\n    END IF;\n    IF _rows = \"batch\" THEN\n      IF \
             EXISTS (SELECT FROM {qualified_table} AS r WHERE {eligible}) THEN\n        _more := \
             TRUE;\n      END IF;\n    END IF;\n",
            literal(group.category.name()),
            literal(group.category.erase().as_str()),
        ));
    }
    out.push_str(&format!(
        "    IF _cats <> '[]' THEN\n      _tables := _tables || \
         pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('schema', {}, 'table', {}, \
         'categories', _cats));\n    END IF;\n  END IF;\n",
        literal(&table.schema),
        literal(&table.name),
    ));
    out
}

/// Delete expired choices/restrictions and expired disclosure records for
/// `subject` within the call's reach, at most `"batch"` rows from each
/// table.
///
/// Disclosures expire per row (`at + period <= now()`). Choices and
/// restrictions (`activity IS NULL`) expire per `(id, <scopes>, activity)`
/// group only when the group's latest entry is that old; `ORDER BY c."seq"`
/// deletes oldest entries first so a partial batch never reverts a subject's
/// active choice to an older row.
// [spec:pgorm:req:personal.evidence]
// [spec:pgorm:sem:personal.sweep]
fn sweep_records(model: &Model<'_>, subject: &Subject<'_>, evidence_retain: Period) -> String {
    let name = subject.def.name();
    let span = interval(evidence_retain);
    let choices_table = qualified(model.layer, &format!("choices_{name}"));
    let disclosed_table = qualified(model.layer, &format!("disclosed_{name}"));

    let mut group_match = vec!["latest.\"id\" = c.\"id\"".to_owned()];
    for scope in &model.scopes {
        let col = ident(&scope.parameter);
        group_match.push(format!("latest.{col} IS NOT DISTINCT FROM c.{col}"));
    }
    group_match.push("latest.\"activity\" IS NOT DISTINCT FROM c.\"activity\"".to_owned());
    group_match.push(format!("latest.\"at\" + {span} > pg_catalog.now()"));

    let mut choice_conds = Vec::new();
    let scoped_c = model.scoped_records("c");
    if scoped_c != "TRUE" {
        choice_conds.push(scoped_c);
    }
    choice_conds.push(format!("c.\"at\" + {span} <= pg_catalog.now()"));
    choice_conds.push(format!(
        "NOT EXISTS (SELECT FROM {choices_table} AS latest WHERE {})",
        all_of(&group_match),
    ));
    let choice_eligible = all_of(&choice_conds);

    let mut disc_conds = Vec::new();
    let scoped_d = model.scoped_records("d");
    if scoped_d != "TRUE" {
        disc_conds.push(scoped_d);
    }
    disc_conds.push(format!("d.\"at\" + {span} <= pg_catalog.now()"));
    let disc_eligible = all_of(&disc_conds);

    format!(
        "  WITH _pick AS (\n    SELECT c.\"seq\" AS _seq\n      FROM {choices_table} AS c\n      \
         WHERE {choice_eligible}\n      ORDER BY c.\"seq\"\n      LIMIT \"batch\"\n  )\n  DELETE \
         FROM {choices_table} AS c\n    USING _pick\n    WHERE c.\"seq\" = _pick._seq;\n  GET \
         DIAGNOSTICS _rows = ROW_COUNT;\n  _choices := _choices + _rows;\n  IF _rows = \"batch\" \
         THEN\n    IF EXISTS (SELECT FROM {choices_table} AS c WHERE {choice_eligible}) THEN\n      \
         _more := TRUE;\n    END IF;\n  END IF;\n  WITH _pick AS (\n    SELECT d.\"seq\" AS _seq\n      \
         FROM {disclosed_table} AS d\n      WHERE {disc_eligible}\n      ORDER BY d.\"seq\"\n      \
         LIMIT \"batch\"\n  )\n  DELETE FROM {disclosed_table} AS d\n    USING _pick\n    WHERE \
         d.\"seq\" = _pick._seq;\n  GET DIAGNOSTICS _rows = ROW_COUNT;\n  _disclosures := \
         _disclosures + _rows;\n  IF _rows = \"batch\" THEN\n    IF EXISTS (SELECT FROM \
         {disclosed_table} AS d WHERE {disc_eligible}) THEN\n      _more := TRUE;\n    END IF;\n  \
         END IF;\n",
    )
}
