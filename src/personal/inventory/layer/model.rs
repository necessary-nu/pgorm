//! The inventory as the layer's functions read it: its tables in the order
//! of their names, its context's scopes as parameters, and each subject's
//! fields, table by table in the order erasure takes them, each with the
//! condition linking its row to the person a call names.

use pgorm_query::ColumnType;

use super::super::super::shape::base;
use super::super::super::{CategoryDef, Link, Period, Retain, SubjectDef};
use super::super::Inventory;
use super::super::tables::home;
use super::sql::{all_of, any_of, ident, qualified};
use crate::entity::{ScopeValue, table_label_of};
use crate::{ScopeId, TableColumn, TableShape};

/// The parameters the layer's functions take beside a subject's key and
/// their scopes, and the columns of a subject's records, which a scope's
/// parameter is renamed past.
const TAKEN: &[&str] = &[
    "id",
    "every",
    "key",
    "seq",
    "at",
    "activity",
    "kind",
    "statement",
    "by",
    "recipient",
    "categories",
    "source",
    "authority",
    "batch",
];

/// The schema a table names none of is the one PostgreSQL creates every
/// database with, which an unqualified table lives in unless the program's
/// `search_path` says otherwise.
const DEFAULT_SCHEMA: &str = "public";

pub(super) struct Model<'a> {
    pub(super) layer: &'a str,
    pub(super) tables: Vec<Table<'a>>,
    pub(super) scopes: Vec<Scope>,
    pub(super) subjects: Vec<Subject<'a>>,
}

/// One table of the inventory, by its schema and name.
pub(super) struct Table<'a> {
    pub(super) shape: &'a TableShape,
    pub(super) schema: String,
    pub(super) name: String,
    /// Each scope of the context the table is scoped by, by its index in
    /// [`Model::scopes`], and the column holding its value.
    pub(super) scopes: Vec<(usize, String)>,
}

/// One scope the context holds, as the functions take it: typed as the
/// column holding it in the first table, by name, it scopes, and as `text`
/// where it scopes none.
pub(super) struct Scope {
    pub(super) id: ScopeId,
    pub(super) name: &'static str,
    pub(super) parameter: String,
    sql_type: Option<String>,
    /// How a context's value of it becomes the value its first table's
    /// column holds, which a call binds: `None` where it scopes no table.
    pub(super) value: Option<ScopeValue>,
}

impl Scope {
    pub(super) fn sql_type(&self) -> &str {
        self.sql_type.as_deref().unwrap_or("text")
    }
}

/// One subject, and the fields of it each table holds.
pub(super) struct Subject<'a> {
    pub(super) def: &'a SubjectDef,
    pub(super) key_type: String,
    /// The home table, by its index in [`Model::tables`], and its key column.
    pub(super) home: Option<(usize, String)>,
    /// Each table holding a field of the subject, in the order erasure takes
    /// them: each before every table it references.
    pub(super) tables: Vec<SubjectTable<'a>>,
}

pub(super) struct SubjectTable<'a> {
    pub(super) table: usize,
    pub(super) fields: Vec<Field<'a>>,
}

/// One personal field of a subject on a table's row `r`.
pub(super) struct Field<'a> {
    pub(super) name: String,
    pub(super) category: &'a CategoryDef,
    pub(super) label: String,
    /// Whether the row `r` is linked to the person `id` names by the field's
    /// link.
    pub(super) matches: String,
    /// An `all`'s links, where the field is linked by one.
    pub(super) all: Option<Vec<AllLink>>,
    /// Whether the field's period runs on the row `r`, where its category is
    /// held.
    pub(super) held: Option<Held>,
}

pub(super) struct AllLink {
    pub(super) column: String,
    /// Whether this call erases the link on the row `r`: it names the
    /// subject, the person `id` names, and its own category is not held.
    pub(super) erased: String,
}

/// A timed category's period on a row `r`: its clock column, when its
/// period ends, whether it still runs (not started or not yet elapsed), and
/// whether it has expired (started and elapsed).
pub(super) struct Held {
    pub(super) clock: String,
    pub(super) runs: String,
    pub(super) expired: String,
    pub(super) ends: String,
}

impl<'a> Model<'a> {
    pub(super) fn of<R, Cx>(inventory: &'a Inventory<R, Cx>) -> Self {
        let mut tables: Vec<Table<'a>> = inventory.tables.iter().map(Table::of).collect();
        tables.sort_by_key(Table::label);
        let mut scopes: Vec<Scope> = inventory
            .context
            .iter()
            .map(|scope| Scope {
                id: *scope,
                name: scope.name(),
                parameter: parameter(scope.name()),
                sql_type: None,
                value: None,
            })
            .collect();
        scopes.sort_by(|a, b| a.name.cmp(b.name));
        for table in &mut tables {
            table.scope_by(&mut scopes);
        }
        let mut model = Model {
            layer: inventory.layer(),
            tables,
            scopes,
            subjects: Vec::new(),
        };
        let subjects = inventory
            .subjects
            .iter()
            .map(|subject| model.subject(subject))
            .collect();
        model.subjects = subjects;
        model
    }

    /// Whether the call holds every value of the scope at `index`, as the
    /// functions name it.
    pub(super) fn every(&self, index: usize) -> String {
        format!("_every_{}", self.scopes[index].parameter)
    }

    /// Whether the table at `index` is within a call's reach: every table
    /// is where the call holds a value of no scope, and otherwise only a
    /// table scoped by a scope it holds a value of.
    // [spec:pgorm:sem:personal.scoped-functions]
    pub(super) fn reach(&self, index: usize) -> String {
        let table = &self.tables[index];
        if self.scopes.is_empty() || table.scopes.len() == self.scopes.len() {
            return "TRUE".to_owned();
        }
        let every: Vec<String> = (0..self.scopes.len()).map(|i| self.every(i)).collect();
        let mut reached = vec![all_of(&every)];
        for (scope, _) in &table.scopes {
            reached.push(format!("NOT {}", self.every(*scope)));
        }
        any_of(&reached)
    }

    /// The table at `index`'s rows under `alias` held to the call's scope
    /// values: a row holding each value the call holds of the table's
    /// scopes.
    // [spec:pgorm:sem:personal.scoped-functions]
    pub(super) fn scoped(&self, index: usize, alias: &str) -> String {
        let held: Vec<String> = self.tables[index]
            .scopes
            .iter()
            .map(|(scope, column)| {
                format!(
                    "{} OR {alias}.{} = {}",
                    self.every(*scope),
                    ident(column),
                    ident(&self.scopes[*scope].parameter)
                )
            })
            .collect();
        all_of(&held)
    }

    /// A subject's records under `alias` held to the call's scope values.
    // [spec:pgorm:sem:personal.scoped-functions]
    pub(super) fn scoped_records(&self, alias: &str) -> String {
        let held: Vec<String> = self
            .scopes
            .iter()
            .enumerate()
            .map(|(index, scope)| {
                let parameter = ident(&scope.parameter);
                format!("{} OR {alias}.{parameter} = {parameter}", self.every(index))
            })
            .collect();
        all_of(&held)
    }

    /// The table at `index`'s rows under `alias` held to exact scope values
    /// (with no `every`), for a scope's export and disposal.
    // [spec:pgorm:req:personal.offboarding]
    pub(super) fn exact_scoped(&self, index: usize, alias: &str) -> String {
        let held: Vec<String> = self.tables[index]
            .scopes
            .iter()
            .map(|(scope, column)| {
                format!(
                    "{alias}.{} = {}",
                    ident(column),
                    ident(&self.scopes[*scope].parameter)
                )
            })
            .collect();
        all_of(&held)
    }

    /// A subject's records under `alias` held to exact scope values (with no
    /// `every`), for a scope's export and disposal.
    // [spec:pgorm:req:personal.offboarding]
    pub(super) fn exact_scoped_records(&self, alias: &str) -> String {
        let held: Vec<String> = self
            .scopes
            .iter()
            .map(|scope| {
                let parameter = ident(&scope.parameter);
                format!("{alias}.{parameter} = {parameter}")
            })
            .collect();
        all_of(&held)
    }

    /// The table a relation or a `via` names `label`, as the inventory's
    /// refusals name its tables.
    fn index_of(&self, label: &str) -> Option<usize> {
        self.tables
            .iter()
            .position(|table| table_label_of(&table.shape.table) == label)
    }

    fn subject(&self, def: &'a SubjectDef) -> Subject<'a> {
        let home = self.tables.iter().enumerate().find_map(|(index, table)| {
            let subject = home(table.shape)?;
            (subject.name() == def.name()).then(|| {
                let key = table.shape.key().next().map(|c| c.name.to_string());
                (index, key.unwrap_or_default())
            })
        });
        let tables = self
            .erase_order()
            .into_iter()
            .filter_map(|index| {
                let fields: Vec<Field<'a>> = self.tables[index]
                    .shape
                    .columns
                    .iter()
                    .filter_map(|column| self.field(index, column, def))
                    .collect();
                (!fields.is_empty()).then_some(SubjectTable {
                    table: index,
                    fields,
                })
            })
            .collect();
        Subject {
            def,
            key_type: def.key_type().to_sql_string(),
            home,
            tables,
        }
    }

    /// The tables in the order erasure takes them: each before every table
    /// it references through a belongs-to relation, ties and cycles broken
    /// by name.
    // [spec:pgorm:sem:personal.erase-function]
    // [spec:pgorm:req:personal.offboarding]
    pub(super) fn erase_order(&self) -> Vec<usize> {
        let shapes: Vec<&TableShape> = self.tables.iter().map(|table| table.shape).collect();
        let references: Vec<Vec<usize>> = shapes
            .iter()
            .enumerate()
            .map(|(index, shape)| {
                let mut referenced: Vec<usize> = shape
                    .relations
                    .iter()
                    .filter_map(|relation| {
                        let target = relation.def.to_tbl.table_name().map(table_label_of)?;
                        self.index_of(&target)
                    })
                    .filter(|referenced| *referenced != index)
                    .collect();
                referenced.sort_unstable();
                referenced.dedup();
                referenced
            })
            .collect();
        let mut waiting: Vec<usize> = vec![0; shapes.len()];
        for referenced in &references {
            for table in referenced {
                waiting[*table] += 1;
            }
        }
        let mut taken = vec![false; shapes.len()];
        let mut order = Vec::with_capacity(shapes.len());
        while order.len() < shapes.len() {
            let next = (0..shapes.len())
                .find(|index| !taken[*index] && waiting[*index] == 0)
                .or_else(|| (0..shapes.len()).find(|index| !taken[*index]));
            let Some(next) = next else { break };
            taken[next] = true;
            order.push(next);
            for referenced in &references[next] {
                waiting[*referenced] = waiting[*referenced].saturating_sub(1);
            }
        }
        order
    }

    /// `column` of the table at `index` as a field of `subject`, where it is
    /// a personal field its link relates to the subject.
    fn field(
        &self,
        index: usize,
        column: &'a TableColumn,
        subject: &SubjectDef,
    ) -> Option<Field<'a>> {
        let (category, link) = column.def.get_personal()?;
        let shape = self.tables[index].shape;
        let matches = match column.is_own_link() {
            true => same(column, subject).then(|| equals(&column.name.to_string()))?,
            false => self.matches(index, link, subject)?,
        };
        let all = match link {
            Link::All(columns) => Some(
                columns
                    .iter()
                    .map(|name| self.all_link(index, name, subject))
                    .collect(),
            ),
            _ => None,
        };
        Some(Field {
            name: column.name.to_string(),
            category,
            label: column.personal_label().unwrap_or_default(),
            matches,
            all,
            held: held(shape, category),
        })
    }

    /// Whether `link` of a field of the table at `index` links the row `r`
    /// to the person `id` names, `None` where it names none of `subject`'s.
    // [spec:pgorm:sem:personal.export-function]
    fn matches(&self, index: usize, link: &Link, subject: &SubjectDef) -> Option<String> {
        let shape = self.tables[index].shape;
        match link {
            Link::Row => {
                let mut columns = shape
                    .columns
                    .iter()
                    .filter(|c| c.def.get_subject().is_some());
                let column = columns.next().filter(|_| columns.next().is_none())?;
                same(column, subject).then(|| equals(&column.name.to_string()))
            }
            Link::Column(name) => {
                let column = shape.columns.iter().find(|c| c.name.to_string() == *name)?;
                same(column, subject).then(|| equals(name))
            }
            Link::Via(table) => self.via(index, table, subject),
            Link::Any(links) => {
                let each: Vec<String> = links
                    .iter()
                    .filter_map(|link| self.matches(index, link, subject))
                    .collect();
                (!each.is_empty()).then(|| any_of(&each))
            }
            Link::All(names) => {
                let each: Vec<String> = names
                    .iter()
                    .filter_map(|name| self.matches(index, &Link::Column(name.clone()), subject))
                    .collect();
                (!each.is_empty()).then(|| any_of(&each))
            }
        }
    }

    /// Whether the row of `target` the row `r` references through its
    /// belongs-to relation links the person `id` names: read from `r`'s own
    /// foreign key where the relation references the target's subject
    /// column, and otherwise from the target's row, held to the call's
    /// scopes as every statement is.
    // [spec:pgorm:sem:personal.export-function]
    fn via(
        &self,
        index: usize,
        target: &pgorm_query::TableName,
        subject: &SubjectDef,
    ) -> Option<String> {
        let label = table_label_of(target);
        let shape = self.tables[index].shape;
        let relation = shape.relations.iter().find(|relation| {
            relation
                .def
                .to_tbl
                .table_name()
                .map(table_label_of)
                .as_deref()
                == Some(&*label)
        })?;
        let referenced = self.index_of(&label)?;
        let reached = self.tables[referenced].shape;
        let mut subject_columns = reached
            .columns
            .iter()
            .filter(|c| c.def.get_subject().is_some());
        let linked = subject_columns
            .next()
            .filter(|_| subject_columns.next().is_none())?;
        if !same(linked, subject) {
            return None;
        }
        let linked = linked.name.to_string();
        let pairs: Vec<(String, String)> = relation
            .def
            .columns
            .iter()
            .map(|(from, to)| (from.to_string(), to.to_string()))
            .collect();
        if let [(from, to)] = pairs.as_slice()
            && *to == linked
        {
            return Some(equals(from));
        }
        let mut joined: Vec<String> = pairs
            .iter()
            .map(|(from, to)| format!("v.{} = r.{}", ident(to), ident(from)))
            .collect();
        joined.push(format!("v.{} = \"id\"", ident(&linked)));
        joined.push(self.scoped(referenced, "v"));
        let table = &self.tables[referenced];
        Some(format!(
            "{} AND EXISTS (SELECT FROM {} AS v WHERE {})",
            self.reach(referenced),
            qualified(&table.schema, &table.name),
            all_of(&joined)
        ))
    }

    /// The link `name` of an `all` on the table at `index`: erased by a
    /// call for `subject` where it names the person `id` names and its own
    /// category is not held on the row.
    fn all_link(&self, index: usize, name: &str, subject: &SubjectDef) -> AllLink {
        let shape = self.tables[index].shape;
        let column = shape.columns.iter().find(|c| c.name.to_string() == name);
        let erased = match column {
            Some(column) if same(column, subject) => {
                let held = column
                    .def
                    .get_personal()
                    .and_then(|(category, _)| held(shape, category));
                match held {
                    Some(held) => format!("{} AND NOT ({})", equals(name), held.runs),
                    None => equals(name),
                }
            }
            _ => "FALSE".to_owned(),
        };
        AllLink {
            column: name.to_owned(),
            erased,
        }
    }
}

impl<'a> Table<'a> {
    pub(super) fn of(shape: &'a TableShape) -> Self {
        Self {
            shape,
            schema: shape
                .table
                .schema()
                .map_or_else(|| DEFAULT_SCHEMA.to_owned(), |schema| schema.to_string()),
            name: shape.table.table().to_string(),
            scopes: Vec::new(),
        }
    }

    /// The table as the layer's reports and its order name it,
    /// `schema.name`.
    pub(super) fn label(&self) -> String {
        format!("{}.{}", self.schema, self.name)
    }

    /// Find the table's scopes among the context's, the first table scoped
    /// by each, in the order of their names, giving its parameter's type.
    fn scope_by(&mut self, scopes: &mut [Scope]) {
        for scope in self.shape.scopes() {
            let Some(column) = scope.column_name() else {
                continue;
            };
            let Some(index) = scopes.iter().position(|s| s.name == scope.scope().name()) else {
                continue;
            };
            if let Some(def) = self
                .shape
                .columns
                .iter()
                .find(|c| c.name.to_string() == column)
                && scopes[index].sql_type.is_none()
            {
                scopes[index].sql_type = Some(def.def.get_column_type().to_sql_string());
                scopes[index].value = scope.value();
            }
            self.scopes.push((index, column.to_owned()));
        }
        self.scopes.sort_by_key(|(index, _)| *index);
    }
}

/// The parameter a scope named `name` is taken as: its name in
/// snake_case, prefixed `scope_` where that is a name the functions or the
/// records take already.
pub(in crate::personal::inventory) fn parameter(name: &str) -> String {
    let snake = pgorm_case_style::CaseStyle::SnakeCase.convert(name);
    match TAKEN.contains(&snake.as_str()) {
        true => format!("scope_{snake}"),
        false => snake,
    }
}

/// Whether `column` is a subject column of `subject`.
fn same(column: &TableColumn, subject: &SubjectDef) -> bool {
    column
        .def
        .get_subject()
        .is_some_and(|of| of.name() == subject.name())
}

/// The row `r`'s column `name` holding the person `id` names.
fn equals(name: &str) -> String {
    format!("r.{} = \"id\"", ident(name))
}

/// A timed category's period on the row `r` of `shape`, counted from the
/// table's clock (`retain_from`, else the category's `from`).
// [spec:pgorm:sem:personal.sweep]
pub(super) fn period_of(shape: &TableShape, category: &CategoryDef) -> Option<Held> {
    let Retain::For { period, from } = category.retain() else {
        return None;
    };
    let clock = shape
        .columns
        .iter()
        .find(|column| column.def.is_retain_from())
        .or_else(|| {
            let from = from.as_deref()?;
            shape
                .columns
                .iter()
                .find(|column| column.name.to_string() == from)
        })?;
    let now = match base(clock.def.get_column_type()) {
        ColumnType::Date => "CURRENT_DATE",
        ColumnType::Timestamp => "LOCALTIMESTAMP",
        _ => "pg_catalog.now()",
    };
    let column = format!("r.{}", ident(&clock.name.to_string()));
    let ends = format!("{column} + {}", interval(*period));
    Some(Held {
        runs: format!("{column} IS NULL OR {ends} > {now}"),
        expired: format!("{column} IS NOT NULL AND {ends} <= {now}"),
        clock: column,
        ends,
    })
}

/// A held category's period on the row `r` of `shape`: counted from the
/// table's clock, running while it has not started or has not ended.
pub(super) fn held(shape: &TableShape, category: &CategoryDef) -> Option<Held> {
    category.hold()?;
    period_of(shape, category)
}

/// `period` as an `interval` literal.
pub(super) fn interval(period: Period) -> String {
    let (amount, unit) = match period {
        Period::Days(n) => (n, "days"),
        Period::Months(n) => (n, "months"),
        Period::Years(n) => (n, "years"),
    };
    format!("'{amount} {unit}'::interval")
}
