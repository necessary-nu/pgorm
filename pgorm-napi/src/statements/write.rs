//! INSERT, UPDATE and DELETE over pgorm-query's statements, with the state
//! the binding tracks beside each to refuse one that cannot run: an INSERT's
//! columns before its rows, an UPDATE's assignments, and the predicate or
//! explicit `allRows()` an UPDATE or DELETE needs.

use std::collections::HashSet;

use neon::prelude::*;
use pgorm::pgorm_query::{
    ConflictSelect, DeleteStatement, InsertStatement, Name, Overriding, Query, ReturningClause,
    UpdateStatement, Values,
};

use super::{
    Node,
    args::{arg, choice, items, list, name, operand, predicate_at, refuse, select_at, this},
    returning, table, with,
};

pub(super) const EXPORTS: &[(&str, super::Build)] = &[
    ("insertNew", insert_new),
    ("insertColumns", insert_columns),
    ("insertValues", insert_values),
    ("insertRows", insert_rows),
    ("insertSelect", insert_select),
    ("insertDefaults", insert_defaults),
    ("insertOverriding", insert_overriding),
    ("insertOnConflict", insert_on_conflict),
    ("updateNew", update_new),
    ("updateSet", update_set),
    ("updateSets", update_sets),
    ("deleteNew", delete_new),
    ("writeWhere", write_where),
    ("writeAllRows", write_all_rows),
    ("writeFrom", write_from),
    ("writeReturning", write_returning),
    ("writeWith", write_with),
];

/// Where an INSERT's rows come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rows {
    None,
    Values,
    Select,
    Defaults,
}

#[derive(Debug, Clone)]
pub(crate) struct Insert {
    pub(crate) inner: InsertStatement,
    columns: Vec<String>,
    rows: Rows,
    returning: Option<Box<ReturningClause>>,
    pending_select: Option<Box<ConflictSelect>>,
}

#[derive(Debug, Clone)]
pub(crate) struct Update {
    pub(crate) inner: UpdateStatement,
    guarded: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct Delete {
    pub(crate) inner: DeleteStatement,
    guarded: bool,
}

impl Insert {
    pub(crate) fn check(&self) -> Result<(), &'static str> {
        if self.rows == Rows::None {
            return Err("an INSERT needs rows: values(..), select(..) or defaultValues()");
        }
        if self.pending_select.is_some() {
            return Err("ON CONFLICT DO SELECT requires returning(..)");
        }
        Ok(())
    }
}

impl Update {
    pub(crate) fn check(&self) -> Result<(), &'static str> {
        if self.inner.get_values().is_empty() {
            Err("an UPDATE needs at least one set(column, value)")
        } else if !self.guarded {
            Err("an UPDATE needs where(..), or allRows() to say it means every row")
        } else {
            Ok(())
        }
    }
}

impl Delete {
    pub(crate) fn check(&self) -> Result<(), &'static str> {
        if self.guarded {
            Ok(())
        } else {
            Err("a DELETE needs where(..), or allRows() to say it means every row")
        }
    }
}

/// The SQL and values a write builds, or why it cannot run: its `check()`,
/// which a WITH clause reading the write as a body refuses it by too.
// [spec:pgorm:req:bindings.writes+2]
pub(crate) fn built(node: &Node) -> Option<Result<(String, Values), &'static str>> {
    Some(match node {
        Node::Insert(insert) => insert.check().map(|()| insert.inner.build()),
        Node::Update(update) => update.check().map(|()| update.inner.build()),
        Node::Delete(delete) => delete.check().map(|()| delete.inner.build()),
        _ => return None,
    })
}

fn insert_receiver<'cx>(cx: &mut FunctionContext<'cx>) -> NeonResult<Insert> {
    match this(cx, 0)? {
        Node::Insert(insert) => Ok(insert),
        other => cx.throw_type_error(format!("expected an INSERT, got {}", other.describe())),
    }
}

fn target<'cx>(cx: &mut FunctionContext<'cx>) -> NeonResult<pgorm::pgorm_query::NamedTable> {
    match this(cx, 0)? {
        Node::Table(table) => Ok(table),
        other => cx.throw_type_error(format!(
            "a write's target is a Table, not {}",
            other.describe()
        )),
    }
}

/// `insertNew(table)`.
// [spec:pgorm:req:bindings.writes+2]
fn insert_new(cx: &mut FunctionContext) -> NeonResult<Node> {
    let table = target(cx)?;
    Ok(Node::Insert(Insert {
        inner: Query::insert().into_table(table).to_owned(),
        columns: Vec::new(),
        rows: Rows::None,
        returning: None,
        pending_select: None,
    }))
}

/// `insertColumns(insert, columns)`: the distinct columns the rows fill,
/// named before any row.
fn insert_columns(cx: &mut FunctionContext) -> NeonResult<Node> {
    let mut insert = insert_receiver(cx)?;
    if insert.rows != Rows::None || !insert.columns.is_empty() {
        return refuse(cx, "an INSERT names its columns once, before any row");
    }
    let mut seen = HashSet::new();
    let mut names: Vec<Name> = Vec::new();
    for column in list(cx, 1)? {
        let column = name(cx, column)?;
        if !seen.insert(column.to_string()) {
            return refuse(cx, format!("{:?} is named twice", column.to_string()));
        }
        names.push(column);
    }
    if names.is_empty() {
        return refuse(cx, "an INSERT without columns writes defaultValues()");
    }
    insert.columns = names.iter().map(|name| name.to_string()).collect();
    insert.inner.columns(names);
    Ok(Node::Insert(insert))
}

/// `insertValues(insert, row)`: one row, as many operands as columns.
fn insert_values(cx: &mut FunctionContext) -> NeonResult<Node> {
    let insert = insert_receiver(cx)?;
    let row = arg(cx, 1);
    appended(cx, insert, &[row])
}

/// `insertRows(insert, rows)`: `insertValues` of each row in turn, refused
/// as it would refuse each, the statement copied once rather than once a
/// row. A model's batch appends its rows through it.
fn insert_rows(cx: &mut FunctionContext) -> NeonResult<Node> {
    let insert = insert_receiver(cx)?;
    let rows = list(cx, 1)?;
    appended(cx, insert, &rows)
}

/// `insert` with each of `rows`, an array of as many operands as columns.
fn appended<'cx>(
    cx: &mut FunctionContext<'cx>,
    mut insert: Insert,
    rows: &[Handle<'cx, JsValue>],
) -> NeonResult<Node> {
    for &row in rows {
        if insert.columns.is_empty() || matches!(insert.rows, Rows::Select | Rows::Defaults) {
            return refuse(
                cx,
                "values(..) follows columns(..), and mixes with neither select(..) nor defaultValues()",
            );
        }
        let row = items(cx, row)?
            .into_iter()
            .map(|value| operand(cx, value))
            .collect::<NeonResult<Vec<_>>>()?;
        if let Err(error) = insert.inner.values(row) {
            return refuse(cx, error.to_string());
        }
        insert.rows = Rows::Values;
    }
    Ok(Node::Insert(insert))
}

/// `insertSelect(insert, select)`: the rows a query yields, as many columns
/// as the INSERT names.
// [spec:pgorm:req:bindings.write-sources]
fn insert_select(cx: &mut FunctionContext) -> NeonResult<Node> {
    let mut insert = insert_receiver(cx)?;
    if insert.columns.is_empty() || insert.rows != Rows::None {
        return refuse(
            cx,
            "select(..) follows columns(..), and is an INSERT's only rows",
        );
    }
    let select = select_at(cx, 1)?;
    if let Err(error) = insert.inner.select_from(select) {
        return refuse(cx, error.to_string());
    }
    insert.rows = Rows::Select;
    Ok(Node::Insert(insert))
}

/// `insertDefaults(insert)`: one row of defaults.
fn insert_defaults(cx: &mut FunctionContext) -> NeonResult<Node> {
    let mut insert = insert_receiver(cx)?;
    if !insert.columns.is_empty() || insert.rows != Rows::None {
        return refuse(cx, "defaultValues() mixes with neither columns nor rows");
    }
    insert.inner.or_default_values();
    insert.rows = Rows::Defaults;
    Ok(Node::Insert(insert))
}

/// `insertOverriding(insert, which)`: `OVERRIDING SYSTEM VALUE` or `USER
/// VALUE`, for identity columns.
// [spec:pgorm:req:bindings.write-sources]
fn insert_overriding(cx: &mut FunctionContext) -> NeonResult<Node> {
    let mut insert = insert_receiver(cx)?;
    let overriding = match choice(cx, 1, "overriding", &["systemValue", "userValue"])? {
        "systemValue" => Overriding::SystemValue,
        _ => Overriding::UserValue,
    };
    insert.inner.overriding(overriding);
    Ok(Node::Insert(insert))
}

/// `insertOnConflict(insert, conflict)`: a completed conflict action.
fn insert_on_conflict(cx: &mut FunctionContext) -> NeonResult<Node> {
    let mut insert = insert_receiver(cx)?;
    let conflict = arg(cx, 1);
    match super::conflict::action(cx, conflict)? {
        super::conflict::Action::Clause(clause) => {
            insert.pending_select = None;
            insert.inner.on_conflict(clause);
        }
        super::conflict::Action::Select(select) => {
            if let Some(returning) = insert.returning.as_deref().cloned() {
                insert.inner.on_conflict_do_select(select, returning);
                insert.pending_select = None;
            } else {
                insert.pending_select = Some(Box::new(select));
            }
        }
    }
    Ok(Node::Insert(insert))
}

/// `updateNew(table)`.
// [spec:pgorm:req:bindings.writes+2]
fn update_new(cx: &mut FunctionContext) -> NeonResult<Node> {
    let table = target(cx)?;
    Ok(Node::Update(Update {
        inner: Query::update().table(table).to_owned(),
        guarded: false,
    }))
}

/// `updateSet(update, column, value)`: one assignment, each column once.
fn update_set(cx: &mut FunctionContext) -> NeonResult<Node> {
    let update = update_receiver(cx)?;
    let column = arg(cx, 1);
    let value = arg(cx, 2);
    assigned(cx, update, &[(column, value)])
}

/// `updateSets(update, columns, values)`: `updateSet` of each column and
/// the value beside it in turn, refused as it would refuse each, the
/// statement copied once rather than once an assignment. A model's update
/// assigns its fields through it.
fn update_sets(cx: &mut FunctionContext) -> NeonResult<Node> {
    let update = update_receiver(cx)?;
    let columns = list(cx, 1)?;
    let values = list(cx, 2)?;
    if columns.len() != values.len() {
        return cx.throw_type_error("an assignment pairs each column with one value");
    }
    let pairs: Vec<_> = columns.into_iter().zip(values).collect();
    assigned(cx, update, &pairs)
}

fn update_receiver<'cx>(cx: &mut FunctionContext<'cx>) -> NeonResult<Update> {
    match this(cx, 0)? {
        Node::Update(update) => Ok(update),
        _ => cx.throw_type_error("expected an UPDATE"),
    }
}

/// `update` with each `(column, value)` of `pairs` assigned, each column
/// once.
fn assigned<'cx>(
    cx: &mut FunctionContext<'cx>,
    mut update: Update,
    pairs: &[(Handle<'cx, JsValue>, Handle<'cx, JsValue>)],
) -> NeonResult<Node> {
    for &(column, value) in pairs {
        let column = name(cx, column)?;
        let value = operand(cx, value)?;
        let text = column.to_string();
        if update
            .inner
            .get_values()
            .iter()
            .any(|(assigned, _)| assigned.to_string() == text)
        {
            return refuse(cx, format!("{text:?} is assigned twice"));
        }
        update.inner.value(column, value);
    }
    Ok(Node::Update(update))
}

/// `deleteNew(table)`.
// [spec:pgorm:req:bindings.writes+2]
fn delete_new(cx: &mut FunctionContext) -> NeonResult<Node> {
    let table = target(cx)?;
    Ok(Node::Delete(Delete {
        inner: Query::delete().from_table(table).to_owned(),
        guarded: false,
    }))
}

/// Apply `$body` to the pgorm-query statement inside a write node, as
/// `$inner`, for the kinds of write listed; any other node is refused.
macro_rules! on_write {
    ($cx:expr, $node:expr, $inner:ident => $body:expr, $($kind:ident)|+) => {
        match &mut $node {
            $(Node::$kind(write) => {
                let $inner = write;
                $body;
            })+
            other => {
                let what = other.describe();
                return $cx.throw_type_error(format!("{what} takes no such clause"));
            }
        }
    };
}

/// `writeWhere(write, predicate)`: an UPDATE's or DELETE's predicate, ANDed to
/// any before it.
fn write_where(cx: &mut FunctionContext) -> NeonResult<Node> {
    let mut node = this(cx, 0)?;
    let predicate = predicate_at(cx, 1)?;
    on_write!(cx, node, write => {
        write.inner.cond_where(predicate);
        write.guarded = true;
    }, Update | Delete);
    Ok(node)
}

/// `writeAllRows(write)`: say an UPDATE or DELETE means every row it reaches.
/// It removes no predicate.
fn write_all_rows(cx: &mut FunctionContext) -> NeonResult<Node> {
    let mut node = this(cx, 0)?;
    on_write!(cx, node, write => write.guarded = true, Update | Delete);
    Ok(node)
}

/// `writeFrom(write, item)`: an UPDATE's FROM item or a DELETE's USING item.
// [spec:pgorm:req:bindings.write-sources]
fn write_from(cx: &mut FunctionContext) -> NeonResult<Node> {
    let mut node = this(cx, 0)?;
    let item = arg(cx, 1);
    let item = table::from_item(cx, item)?;
    match &mut node {
        Node::Update(update) => {
            update.inner.from(item);
        }
        Node::Delete(delete) => {
            delete.inner.using(item);
        }
        other => {
            let what = other.describe();
            return cx.throw_type_error(format!("{what} reads no FROM or USING item"));
        }
    }
    Ok(node)
}

/// `writeReturning(write, items, oldAs, newAs)`: the RETURNING list.
// [spec:pgorm:req:bindings.writes+2]
fn write_returning(cx: &mut FunctionContext) -> NeonResult<Node> {
    let mut node = this(cx, 0)?;
    let clause = returning::clause(cx, 1)?;
    match &mut node {
        Node::Insert(insert) => {
            insert.returning = Some(Box::new(clause.clone()));
            if let Some(select) = insert.pending_select.take() {
                insert.inner.on_conflict_do_select(*select, clause);
            } else {
                insert.inner.returning(clause);
            }
        }
        Node::Update(update) => {
            update.inner.returning(clause);
        }
        Node::Delete(delete) => {
            delete.inner.returning(clause);
        }
        other => {
            let what = other.describe();
            return cx.throw_type_error(format!("{what} takes no such clause"));
        }
    }
    Ok(node)
}

/// `writeWith(write, clause)`: the write's WITH clause, replacing any.
// [spec:pgorm:req:bindings.write-ctes]
fn write_with(cx: &mut FunctionContext) -> NeonResult<Node> {
    let mut node = this(cx, 0)?;
    let clause = with::clause_at(cx, 1)?;
    on_write!(cx, node, write => write.inner.with(clause), Insert | Update | Delete);
    Ok(node)
}
