//! The catalog: the declarations as tables of the layer's schema, created
//! where they are not and their rows replaced whole by each file, so the
//! catalog states the declarations its file was frozen from and no other.

use super::super::super::{
    ActivityDef, CategoryDef, Erase, RecipientDef, RegimeFacts, Retain, Source, WhenRestricted,
};
use super::super::{FunctionSecurity, Inventory};
use super::model::{Model, Table, interval};
use super::sql::{literal, nullable, qualified, text_array};
use crate::TableColumn;
use crate::entity::table_label_of;

/// Each catalog table and its columns, in the order the file creates them.
const TABLES: &[(&str, &str)] = &[
    ("regimes", "\"name\" text PRIMARY KEY"),
    (
        "classification",
        "\"scheme\" text NOT NULL, \"level\" text NOT NULL, \"label\" text NOT NULL, \"rank\" \
         integer NOT NULL, PRIMARY KEY (\"scheme\", \"level\")",
    ),
    (
        "subjects",
        "\"name\" text PRIMARY KEY, \"label\" text NOT NULL, \"home_schema\" text, \"home_table\" \
         text, \"key_type\" text NOT NULL",
    ),
    (
        "recipients",
        "\"name\" text PRIMARY KEY, \"label\" text NOT NULL, \"kind\" text NOT NULL, \"countries\" \
         text[] NOT NULL, \"facts\" jsonb NOT NULL",
    ),
    (
        "activities",
        "\"name\" text PRIMARY KEY, \"label\" text NOT NULL, \"purposes\" text[] NOT NULL, \
         \"recipients\" text[] NOT NULL, \"gate\" text NOT NULL, \"automated_decisions\" text[] NOT \
         NULL, \"when_restricted\" text NOT NULL, \"processor\" boolean NOT NULL, \"facts\" jsonb \
         NOT NULL",
    ),
    (
        "holds",
        "\"name\" text PRIMARY KEY, \"label\" text NOT NULL, \"facts\" jsonb NOT NULL",
    ),
    (
        "categories",
        "\"name\" text PRIMARY KEY, \"label\" text NOT NULL, \"personal\" boolean NOT NULL, \
         \"activities\" text[] NOT NULL, \"level\" text, \"retain_for\" interval, \"retain_from\" \
         text, \"erasure\" text NOT NULL, \"replacement\" text, \"hold\" text, \"source\" text NOT \
         NULL, \"facts\" jsonb NOT NULL",
    ),
    (
        "scopes",
        "\"name\" text NOT NULL, \"parameter\" text NOT NULL, \"table_schema\" text, \
         \"table_name\" text, \"column_name\" text",
    ),
    (
        "columns",
        "\"table_schema\" text NOT NULL, \"table_name\" text NOT NULL, \"column_name\" text NOT \
         NULL, \"subject\" text, \"category\" text, \"link\" text, \"label\" text, \"clock\" boolean \
         NOT NULL, PRIMARY KEY (\"table_schema\", \"table_name\", \"column_name\")",
    ),
    ("layer", "\"digest\" text, \"security\" text NOT NULL"),
];

/// The catalog's statements: each table created where it is not, then
/// each emptied and given the declarations' rows, the `layer` row's digest
/// left for the file's last statement to write.
// [spec:pgorm:def:personal.catalog]
pub(super) fn catalog<R, Cx>(inventory: &Inventory<R, Cx>, model: &Model<'_>) -> Vec<String> {
    let layer = model.layer;
    let mut statements: Vec<String> = TABLES
        .iter()
        .map(|(table, columns)| {
            format!(
                "CREATE TABLE IF NOT EXISTS {} ({columns})",
                qualified(layer, table)
            )
        })
        .collect();
    let rows = [
        ("regimes", "\"name\"", regimes(inventory)),
        (
            "classification",
            "\"scheme\", \"level\", \"label\", \"rank\"",
            classification(inventory),
        ),
        (
            "subjects",
            "\"name\", \"label\", \"home_schema\", \"home_table\", \"key_type\"",
            subjects(model),
        ),
        (
            "recipients",
            "\"name\", \"label\", \"kind\", \"countries\", \"facts\"",
            inventory.recipients.iter().map(recipient).collect(),
        ),
        (
            "activities",
            "\"name\", \"label\", \"purposes\", \"recipients\", \"gate\", \"automated_decisions\", \
             \"when_restricted\", \"processor\", \"facts\"",
            inventory.activities.iter().map(activity).collect(),
        ),
        (
            "holds",
            "\"name\", \"label\", \"facts\"",
            inventory
                .holds
                .iter()
                .map(|hold| {
                    format!(
                        "({}, {}, {})",
                        literal(hold.name()),
                        literal(hold.label()),
                        facts(hold.facts())
                    )
                })
                .collect(),
        ),
        (
            "categories",
            "\"name\", \"label\", \"personal\", \"activities\", \"level\", \"retain_for\", \
             \"retain_from\", \"erasure\", \"replacement\", \"hold\", \"source\", \"facts\"",
            inventory.categories.iter().map(category).collect(),
        ),
        (
            "scopes",
            "\"name\", \"parameter\", \"table_schema\", \"table_name\", \"column_name\"",
            scopes(model),
        ),
        (
            "columns",
            "\"table_schema\", \"table_name\", \"column_name\", \"subject\", \"category\", \
             \"link\", \"label\", \"clock\"",
            columns(model),
        ),
        (
            "layer",
            "\"security\"",
            vec![format!(
                "({})",
                literal(match inventory.security {
                    FunctionSecurity::Definer => "definer",
                    FunctionSecurity::Invoker => "invoker",
                })
            )],
        ),
    ];
    for (table, columns, values) in rows {
        let table = qualified(layer, table);
        statements.push(format!("DELETE FROM {table}"));
        if !values.is_empty() {
            statements.push(format!(
                "INSERT INTO {table} ({columns}) VALUES\n  {}",
                values.join(",\n  ")
            ));
        }
    }
    statements
}

/// A declaration's facts as the `jsonb` object from each regime's name to
/// its facts: the regimes' JSON, which the inventory read as objects,
/// written into a literal of the core's.
// [spec:pgorm:def:personal.catalog]
// [spec:pgorm:req:personal.regime-sql]
fn facts(facts: &RegimeFacts) -> String {
    let each: Vec<String> = facts
        .iter()
        .map(|(regime, facts)| {
            let name = serde_json::Value::String(regime.to_owned());
            format!("{name}:{facts}")
        })
        .collect();
    format!("{}::jsonb", literal(&format!("{{{}}}", each.join(","))))
}

fn regimes<R, Cx>(inventory: &Inventory<R, Cx>) -> Vec<String> {
    let mut names: Vec<&str> = inventory.applied_regimes();
    names.sort_unstable();
    names
        .iter()
        .map(|name| format!("({})", literal(name)))
        .collect()
}

fn classification<R, Cx>(inventory: &Inventory<R, Cx>) -> Vec<String> {
    let Some(scheme) = &inventory.scheme else {
        return Vec::new();
    };
    scheme
        .levels()
        .iter()
        .enumerate()
        .map(|(rank, level)| {
            format!(
                "({}, {}, {}, {rank})",
                literal(scheme.name()),
                literal(level.name()),
                literal(level.label())
            )
        })
        .collect()
}

fn subjects(model: &Model<'_>) -> Vec<String> {
    model
        .subjects
        .iter()
        .map(|subject| {
            let home = subject
                .home
                .as_ref()
                .map(|(index, _)| &model.tables[*index]);
            format!(
                "({}, {}, {}, {}, {})",
                literal(subject.def.name()),
                literal(subject.def.label()),
                nullable(home.map(|table| table.schema.as_str())),
                nullable(home.map(|table| table.name.as_str())),
                literal(&subject.key_type),
            )
        })
        .collect()
}

fn recipient(recipient: &RecipientDef) -> String {
    format!(
        "({}, {}, {}, {}, {})",
        literal(recipient.name()),
        literal(recipient.label()),
        literal(recipient.kind().as_str()),
        text_array(recipient.countries()),
        facts(recipient.facts()),
    )
}

fn activity(activity: &ActivityDef) -> String {
    let recipients: Vec<&str> = activity
        .recipients()
        .iter()
        .map(RecipientDef::name)
        .collect();
    let when_restricted = match activity.when_restricted() {
        WhenRestricted::Stop => "stop",
        WhenRestricted::Continue => "continue",
    };
    format!(
        "({}, {}, {}, {}, {}, {}, {}, {}, {})",
        literal(activity.name()),
        literal(activity.label()),
        text_array(activity.purposes()),
        text_array(&recipients),
        literal(activity.gate().as_str()),
        text_array(activity.automated_decisions()),
        literal(when_restricted),
        activity.is_processor(),
        facts(activity.facts()),
    )
}

fn category(category: &CategoryDef) -> String {
    let activities: Vec<&str> = category
        .activities()
        .iter()
        .map(ActivityDef::name)
        .collect();
    let (retain_for, retain_from) = match category.retain() {
        Retain::For { period, from } => (interval(*period), nullable(from.as_deref())),
        Retain::UntilErasure | Retain::UntilDeleted => ("NULL".to_owned(), "NULL".to_owned()),
    };
    let replacement = match category.erase() {
        Erase::Replace(value) => format!("({value})::text"),
        _ => "NULL".to_owned(),
    };
    let source = match category.source() {
        Source::Subject => "subject".to_owned(),
        Source::Derived => "derived".to_owned(),
        Source::ThirdParty(name) => format!("third_party: {name}"),
    };
    format!(
        "({}, {}, {}, {}, {}, {retain_for}, {retain_from}, {}, {replacement}, {}, {}, {})",
        literal(category.name()),
        literal(category.label()),
        category.is_personal(),
        text_array(&activities),
        nullable(category.level().map(|level| level.name())),
        literal(category.erase().as_str()),
        nullable(category.hold().map(|hold| hold.name())),
        literal(&source),
        facts(category.facts()),
    )
}

/// Each scope of the context, once for each table it scopes, in the order
/// of their names, and once with no table where it scopes none.
fn scopes(model: &Model<'_>) -> Vec<String> {
    let mut rows = Vec::new();
    for (index, scope) in model.scopes.iter().enumerate() {
        let name = literal(&scope.name);
        let parameter = literal(&scope.parameter);
        let mut scoped = false;
        for table in &model.tables {
            for (_, column) in table.scopes.iter().filter(|(of, _)| *of == index) {
                scoped = true;
                rows.push(format!(
                    "({name}, {parameter}, {}, {}, {})",
                    literal(&table.schema),
                    literal(&table.name),
                    literal(column)
                ));
            }
        }
        if !scoped {
            rows.push(format!("({name}, {parameter}, NULL, NULL, NULL)"));
        }
    }
    rows
}

/// A row for each column of each table linking a subject or holding a
/// personal or classified field, the tables in the order of their names.
fn columns(model: &Model<'_>) -> Vec<String> {
    let homes: Vec<String> = model
        .subjects
        .iter()
        .filter_map(|subject| subject.home.as_ref())
        .map(|(index, _)| table_label_of(&model.tables[*index].shape.table))
        .collect();
    let mut rows = Vec::new();
    for table in &model.tables {
        let shape = table.shape;
        let links = shape.columns.iter().any(|column| {
            column.def.get_subject().is_some() || column.def.get_category().is_some()
        }) || shape.relations.iter().any(|relation| {
            relation
                .def
                .to_tbl
                .table_name()
                .map(table_label_of)
                .is_some_and(|target| homes.contains(&target))
        });
        if !links {
            continue;
        }
        for column in &shape.columns {
            rows.push(column_row(table, column));
        }
    }
    rows
}

fn column_row(table: &Table<'_>, column: &TableColumn) -> String {
    let def = &column.def;
    let link = def
        .get_personal()
        .map(|(_, link)| link_text(table, column, link));
    format!(
        "({}, {}, {}, {}, {}, {}, {}, {})",
        literal(&table.schema),
        literal(&table.name),
        literal(&column.name.to_string()),
        nullable(def.get_subject().map(|subject| subject.name())),
        nullable(def.get_category().map(CategoryDef::name)),
        nullable(link.as_deref()),
        nullable(column.personal_label().as_deref()),
        is_clock(table, column),
    )
}

/// A personal column's link as its `of` writes it, `educator_id`,
/// `via(public.invoice)`, `any(student_id, teacher_id)`, the row's own
/// subject column named where it gives none.
fn link_text(table: &Table<'_>, column: &TableColumn, link: &super::super::super::Link) -> String {
    use super::super::super::Link;
    if column.is_own_link() {
        return column.name.to_string();
    }
    match link {
        Link::Row => table
            .shape
            .columns
            .iter()
            .find(|c| c.def.get_subject().is_some())
            .map(|c| c.name.to_string())
            .unwrap_or_default(),
        Link::Column(name) => name.clone(),
        Link::Via(target) => format!("via({})", table_label_of(target)),
        Link::Any(links) => {
            let each: Vec<String> = links
                .iter()
                .map(|link| link_text(table, column, link))
                .collect();
            format!("any({})", each.join(", "))
        }
        Link::All(names) => format!("all({})", names.join(", ")),
    }
}

/// Whether `column` is its row's clock: the table's `retain_from` column,
/// or, where it has none, the column a timed category of the table counts
/// from.
fn is_clock(table: &Table<'_>, column: &TableColumn) -> bool {
    let columns = &table.shape.columns;
    if columns.iter().any(|c| c.def.is_retain_from()) {
        return column.def.is_retain_from();
    }
    let name = column.name.to_string();
    columns.iter().any(|c| {
        matches!(
            c.def.get_category().map(CategoryDef::retain),
            Some(Retain::For { from: Some(from), .. }) if *from == name
        )
    })
}
