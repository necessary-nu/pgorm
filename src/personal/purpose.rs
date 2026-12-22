//! Run-time purpose limitation for statements running under a processing
//! activity: parses the built SQL with PostgreSQL 19's grammar and refuses any
//! projection, condition, ordering, grouping, join condition, written column,
//! conflict clause, or `RETURNING` clause referencing a personal column whose
//! category does not serve the activity (skipping pgorm's own internal gate
//! subqueries).

use std::collections::HashMap;

use pgsql_syntax::protobuf::{
    BoolExprType, CommonTableExpr, DeleteStmt, InsertStmt, JoinExpr, Node, ParseResult, RangeVar,
    RawStmt, SelectStmt, UpdateStmt, WithClause,
};
use pgsql_syntax::{NodeEnum, NodeRef};

use super::gate::{EntityGate, GATE_ALIAS, VIA_ALIAS};
use crate::Entity;
use crate::entity::{DynScopeContext, ScopeError};

/// One disallowed personal column on a table under an activity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DisallowedColumn {
    pub(crate) column: String,
    pub(crate) field: String,
    pub(crate) category: String,
}

/// One table participating in a statement whose personal columns include some
/// not served by the statement's activity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PurposeTable {
    pub(crate) schema: Option<String>,
    pub(crate) table: String,
    pub(crate) alias: Option<String>,
    pub(crate) disallowed: Vec<DisallowedColumn>,
}

/// One `(activity, table)` entry tracked for run-time purpose limitation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PurposeEntry {
    pub(crate) activity: String,
    pub(crate) table: PurposeTable,
}

/// What a statement carries to enforce purpose limitation at run time: every
/// participating table that holds personal columns not serving the context's
/// activity. Empty for statements under no activity or where every personal
/// column serves the activity, making the check a zero-cost no-op.
// [spec:pgorm:req:personal.purpose]
#[doc(hidden)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PurposeCheck {
    entries: Vec<PurposeEntry>,
}

impl PurposeCheck {
    /// An empty check (no disallowed columns to watch for).
    pub(crate) fn none() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// An empty runtime purpose check (for language bindings).
    #[doc(hidden)]
    pub fn new() -> Self {
        Self::none()
    }

    /// Record a [`ShapeGate`](super::ShapeGate)'s disallowed personal columns
    /// under `cx` (for language bindings).
    #[doc(hidden)]
    pub fn record_shape(
        &mut self,
        gate: &super::ShapeGate,
        cx: &dyn DynScopeContext,
        alias: Option<String>,
    ) {
        self.record_gate(&gate.0, cx, alias);
    }

    /// Whether any table has disallowed personal columns to check.
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Record `E` (optionally read under `alias`) under `cx`, if `cx` holds an
    /// activity and `E` has personal columns that do not serve it.
    pub(crate) fn record_entity<E: Entity>(
        &mut self,
        cx: &dyn DynScopeContext,
        alias: Option<String>,
    ) {
        let Some(activity) = cx.dyn_activity() else {
            return;
        };
        let Some(gate) = EntityGate::of::<E>() else {
            return;
        };
        if let Some(entry) = gate.purpose_entry(&activity, alias)
            && !self.entries.contains(&entry)
        {
            self.entries.push(entry);
        }
    }

    /// Record `gate` (optionally read under `alias`) under `cx`.
    pub(crate) fn record_gate(
        &mut self,
        gate: &EntityGate,
        cx: &dyn DynScopeContext,
        alias: Option<String>,
    ) {
        let Some(activity) = cx.dyn_activity() else {
            return;
        };
        if let Some(entry) = gate.purpose_entry(&activity, alias)
            && !self.entries.contains(&entry)
        {
            self.entries.push(entry);
        }
    }

    /// Merge another check's entries into this one (e.g., when embedding a
    /// pipeline inside another).
    #[doc(hidden)]
    pub fn merge(&mut self, other: &Self) {
        for entry in &other.entries {
            if !self.entries.contains(entry) {
                self.entries.push(entry.clone());
            }
        }
    }

    /// Parse `sql` using PostgreSQL 19's grammar and refuse with
    /// [`ScopeError::Purpose`] if any projection, condition, ordering,
    /// grouping, join condition, written column, conflict target/update, or
    /// `RETURNING` clause references a disallowed personal column (excluding
    /// pgorm's own `_pgorm_gate` / `_pgorm_via` subqueries).
    // [spec:pgorm:req:personal.purpose]
    #[doc(hidden)]
    pub fn check_sql(&self, sql: &str) -> Result<(), ScopeError> {
        if self.entries.is_empty() {
            return Ok(());
        }
        let Ok(parsed) = pgsql_syntax::parse(sql, pgsql_syntax::ParserOptions::DEFAULT) else {
            return Ok(());
        };
        for raw in &parsed.protobuf.stmts {
            if let Some(stmt) = raw.stmt.as_ref() {
                self.check_stmt(stmt)?;
            }
        }
        Ok(())
    }

    fn check_stmt(&self, node: &Node) -> Result<(), ScopeError> {
        let Some(inner) = node.node.as_ref() else {
            return Ok(());
        };
        match inner {
            NodeEnum::SelectStmt(select) => self.check_select(select, &[]),
            NodeEnum::InsertStmt(insert) => self.check_insert(insert),
            NodeEnum::UpdateStmt(update) => self.check_update(update),
            NodeEnum::DeleteStmt(delete) => self.check_delete(delete),
            _ => Ok(()),
        }
    }

    fn check_with(&self, with: Option<&WithClause>) -> Result<(), ScopeError> {
        let Some(with) = with else {
            return Ok(());
        };
        for cte_node in &with.ctes {
            if let Some(NodeEnum::CommonTableExpr(cte)) = cte_node.node.as_ref() {
                self.check_cte(cte)?;
            }
        }
        Ok(())
    }

    fn check_cte(&self, cte: &CommonTableExpr) -> Result<(), ScopeError> {
        if let Some(query) = cte.ctequery.as_ref() {
            self.check_stmt(query)?;
        }
        Ok(())
    }

    fn check_insert(&self, insert: &InsertStmt) -> Result<(), ScopeError> {
        self.check_with(insert.with_clause.as_ref())?;
        let mut scope = ScopeBindings::default();
        let target_idx = insert
            .relation
            .as_ref()
            .and_then(|rv| self.bind_range_var(rv, &mut scope));

        if let Some(entry_idx) = target_idx {
            let entry = &self.entries[entry_idx];
            for col_node in &insert.cols {
                if let Some(NodeEnum::ResTarget(rt)) = col_node.node.as_ref() {
                    check_column_on_entry(entry, &rt.name)?;
                }
            }
            if let Some(conflict) = insert.on_conflict_clause.as_ref() {
                self.check_on_conflict(conflict, entry_idx, &scope)?;
            }
        }

        if let Some(select) = insert.select_stmt.as_ref() {
            self.check_stmt(select)?;
        }
        if let Some(returning) = insert.returning_clause.as_ref() {
            for ret in &returning.exprs {
                self.check_expr(ret, &scope)?;
            }
        }
        Ok(())
    }

    fn check_on_conflict(
        &self,
        conflict: &pgsql_syntax::protobuf::OnConflictClause,
        entry_idx: usize,
        scope: &ScopeBindings,
    ) -> Result<(), ScopeError> {
        let entry = &self.entries[entry_idx];
        if let Some(infer) = conflict.infer.as_ref() {
            for elem in &infer.index_elems {
                if let Some(NodeEnum::IndexElem(ie)) = elem.node.as_ref() {
                    if !ie.name.is_empty() {
                        check_column_on_entry(entry, &ie.name)?;
                    }
                    if let Some(expr) = ie.expr.as_ref() {
                        self.check_expr(expr, scope)?;
                    }
                }
            }
            if let Some(where_clause) = infer.where_clause.as_ref() {
                self.check_expr(where_clause, scope)?;
            }
        }
        let mut conflict_scope = scope.clone();
        conflict_scope
            .by_qualifier
            .insert("excluded".to_owned(), entry_idx);
        for rt_node in &conflict.target_list {
            if let Some(NodeEnum::ResTarget(rt)) = rt_node.node.as_ref() {
                check_column_on_entry(entry, &rt.name)?;
                if let Some(val) = rt.val.as_ref() {
                    self.check_expr(val, &conflict_scope)?;
                }
            }
        }
        if let Some(where_clause) = conflict.where_clause.as_ref() {
            self.check_expr(where_clause, &conflict_scope)?;
        }
        Ok(())
    }

    fn check_update(&self, update: &UpdateStmt) -> Result<(), ScopeError> {
        self.check_with(update.with_clause.as_ref())?;
        let mut scope = ScopeBindings::default();
        let target_idx = update
            .relation
            .as_ref()
            .and_then(|rv| self.bind_range_var(rv, &mut scope));
        self.bind_from_list(&update.from_clause, &mut scope)?;

        for rt_node in &update.target_list {
            if let Some(NodeEnum::ResTarget(rt)) = rt_node.node.as_ref() {
                if let Some(entry_idx) = target_idx {
                    check_column_on_entry(&self.entries[entry_idx], &rt.name)?;
                }
                if let Some(val) = rt.val.as_ref() {
                    self.check_expr(val, &scope)?;
                }
            }
        }
        if let Some(where_clause) = update.where_clause.as_ref() {
            self.check_expr(where_clause, &scope)?;
        }
        if let Some(returning) = update.returning_clause.as_ref() {
            for ret in &returning.exprs {
                self.check_expr(ret, &scope)?;
            }
        }
        Ok(())
    }

    fn check_delete(&self, delete: &DeleteStmt) -> Result<(), ScopeError> {
        self.check_with(delete.with_clause.as_ref())?;
        let mut scope = ScopeBindings::default();
        if let Some(rv) = delete.relation.as_ref() {
            self.bind_range_var(rv, &mut scope);
        }
        self.bind_from_list(&delete.using_clause, &mut scope)?;

        if let Some(where_clause) = delete.where_clause.as_ref() {
            self.check_expr(where_clause, &scope)?;
        }
        if let Some(returning) = delete.returning_clause.as_ref() {
            for ret in &returning.exprs {
                self.check_expr(ret, &scope)?;
            }
        }
        Ok(())
    }

    fn check_select(&self, select: &SelectStmt, outer: &[ScopeBindings]) -> Result<(), ScopeError> {
        if is_internal_gate_select(select) {
            return Ok(());
        }
        self.check_with(select.with_clause.as_ref())?;
        if let Some(larg) = select.larg.as_ref() {
            self.check_select(larg, outer)?;
        }
        if let Some(rarg) = select.rarg.as_ref() {
            self.check_select(rarg, outer)?;
        }

        let mut scope = ScopeBindings::default();
        self.bind_from_list(&select.from_clause, &mut scope)?;

        let mut all_scopes = outer.to_vec();
        all_scopes.push(scope);
        self.check_from_quals(&select.from_clause, &all_scopes)?;

        let combined = ScopeBindings::merged(&all_scopes);
        for slice in [
            &select.target_list[..],
            &select.distinct_clause[..],
            &select.group_clause[..],
            &select.window_clause[..],
            &select.sort_clause[..],
        ] {
            for item in slice {
                self.check_expr_scoped(item, &combined, &all_scopes)?;
            }
        }
        for opt in [select.where_clause.as_ref(), select.having_clause.as_ref()]
            .into_iter()
            .flatten()
        {
            self.check_expr_scoped(opt, &combined, &all_scopes)?;
        }
        Ok(())
    }

    fn bind_from_list(&self, from: &[Node], scope: &mut ScopeBindings) -> Result<(), ScopeError> {
        for item in from {
            self.bind_from_item(item, scope)?;
        }
        Ok(())
    }

    fn bind_from_item(&self, item: &Node, scope: &mut ScopeBindings) -> Result<(), ScopeError> {
        let Some(node) = item.node.as_ref() else {
            return Ok(());
        };
        match node {
            NodeEnum::RangeVar(rv) => {
                self.bind_range_var(rv, scope);
            }
            NodeEnum::JoinExpr(join) => {
                if let Some(larg) = join.larg.as_ref() {
                    self.bind_from_item(larg, scope)?;
                }
                if let Some(rarg) = join.rarg.as_ref() {
                    self.bind_from_item(rarg, scope)?;
                }
            }
            NodeEnum::RangeSubselect(sub) => {
                if let Some(query) = sub.subquery.as_ref() {
                    self.check_stmt(query)?;
                }
            }
            NodeEnum::FromExpr(from) => {
                self.bind_from_list(&from.fromlist, scope)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn check_from_quals(&self, from: &[Node], scopes: &[ScopeBindings]) -> Result<(), ScopeError> {
        let combined = ScopeBindings::merged(scopes);
        for item in from {
            if let Some(NodeEnum::JoinExpr(join)) = item.node.as_ref() {
                self.check_join_quals(join, &combined, scopes)?;
            }
        }
        Ok(())
    }

    fn check_join_quals(
        &self,
        join: &JoinExpr,
        combined: &ScopeBindings,
        scopes: &[ScopeBindings],
    ) -> Result<(), ScopeError> {
        if let Some(larg) = join.larg.as_ref()
            && let Some(NodeEnum::JoinExpr(inner)) = larg.node.as_ref()
        {
            self.check_join_quals(inner, combined, scopes)?;
        }
        if let Some(rarg) = join.rarg.as_ref()
            && let Some(NodeEnum::JoinExpr(inner)) = rarg.node.as_ref()
        {
            self.check_join_quals(inner, combined, scopes)?;
        }
        if let Some(quals) = join.quals.as_ref() {
            self.check_expr_scoped(quals, combined, scopes)?;
        }
        Ok(())
    }

    fn bind_range_var(&self, rv: &RangeVar, scope: &mut ScopeBindings) -> Option<usize> {
        let alias = rv.alias.as_ref().map(|a| a.aliasname.as_str());
        if matches!(alias, Some(GATE_ALIAS | VIA_ALIAS)) {
            return None;
        }
        let schema = (!rv.schemaname.is_empty()).then_some(rv.schemaname.as_str());
        let table = rv.relname.as_str();
        let matches_table = |entry: &PurposeEntry| {
            entry.table.table == table
                && (schema.is_none()
                    || entry.table.schema.as_deref() == schema
                    || (entry.table.schema.is_none() && schema == Some("public")))
        };
        let matched = self
            .entries
            .iter()
            .position(|entry| matches_table(entry) && entry.table.alias.as_deref() == alias)
            .or_else(|| {
                self.entries
                    .iter()
                    .position(|entry| matches_table(entry) && entry.table.alias.is_none())
            })?;
        let qualifier = alias.unwrap_or(table).to_owned();
        scope.by_qualifier.insert(qualifier, matched);
        if !scope.visible.contains(&matched) {
            scope.visible.push(matched);
        }
        Some(matched)
    }

    fn check_expr(&self, node: &Node, scope: &ScopeBindings) -> Result<(), ScopeError> {
        self.check_expr_scoped(node, scope, std::slice::from_ref(scope))
    }

    fn check_expr_scoped(
        &self,
        node: &Node,
        combined: &ScopeBindings,
        scopes: &[ScopeBindings],
    ) -> Result<(), ScopeError> {
        let Some(inner) = node.node.as_ref() else {
            return Ok(());
        };
        if is_internal_gate_expr(inner) {
            return Ok(());
        }
        match inner {
            NodeEnum::ColumnRef(col_ref) => self.check_column_ref(&col_ref.fields, combined),
            NodeEnum::SubLink(sublink) => {
                if let Some(test) = sublink.testexpr.as_ref() {
                    self.check_expr_scoped(test, combined, scopes)?;
                }
                if let Some(sub) = sublink.subselect.as_ref()
                    && let Some(NodeEnum::SelectStmt(select)) = sub.node.as_ref()
                {
                    self.check_select(select, scopes)?;
                }
                Ok(())
            }
            other => match collect_expr_children(other) {
                Some(children) => {
                    for child in children {
                        self.check_expr_scoped(child, combined, scopes)?;
                    }
                    Ok(())
                }
                None => self.check_fallback_expr(node, combined),
            },
        }
    }

    fn check_fallback_expr(&self, node: &Node, combined: &ScopeBindings) -> Result<(), ScopeError> {
        let mut err: Option<ScopeError> = None;
        visit_node(node, |child| {
            if err.is_some() {
                return;
            }
            if let NodeRef::ColumnRef(col_ref) = child
                && let Err(e) = self.check_column_ref(&col_ref.fields, combined)
            {
                err = Some(e);
            }
        });
        match err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    fn check_column_ref(&self, fields: &[Node], scope: &ScopeBindings) -> Result<(), ScopeError> {
        let mut parts: Vec<Option<&str>> = Vec::with_capacity(fields.len());
        for field in fields {
            match field.node.as_ref() {
                Some(NodeEnum::String(s)) => parts.push(Some(s.sval.as_str())),
                Some(NodeEnum::AStar(_)) => parts.push(None),
                _ => return Ok(()),
            }
        }
        match parts.as_slice() {
            [None] => {
                for &idx in &scope.visible {
                    let entry = &self.entries[idx];
                    if let Some(first) = entry.table.disallowed.first() {
                        return Err(purpose_refusal(entry, first));
                    }
                }
                Ok(())
            }
            [Some(qual), None] | [Some(_), Some(qual), None] => {
                if let Some(&idx) = scope.by_qualifier.get(*qual) {
                    let entry = &self.entries[idx];
                    if let Some(first) = entry.table.disallowed.first() {
                        return Err(purpose_refusal(entry, first));
                    }
                }
                Ok(())
            }
            [Some(qual), Some(col)] | [Some(_), Some(qual), Some(col)] => {
                if let Some(&idx) = scope.by_qualifier.get(*qual) {
                    check_column_on_entry(&self.entries[idx], col)?;
                }
                Ok(())
            }
            [Some(col)] => {
                for &idx in &scope.visible {
                    check_column_on_entry(&self.entries[idx], col)?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

/// Extract direct child expression nodes for common SQL expression variants so
/// `check_expr_scoped` traverses them while still recognizing internal gate
/// subtrees; returns `None` for exotic variants that fall back to `visit_node`.
fn collect_expr_children(inner: &NodeEnum) -> Option<Vec<&Node>> {
    let mut out = Vec::new();
    match inner {
        NodeEnum::BoolExpr(b) => out.extend(&b.args),
        NodeEnum::ResTarget(rt) => out.extend(rt.val.as_deref()),
        NodeEnum::AExpr(e) => {
            out.extend(e.lexpr.as_deref());
            out.extend(e.rexpr.as_deref());
        }
        NodeEnum::FuncCall(c) => {
            out.extend(&c.args);
            out.extend(&c.agg_order);
            out.extend(c.agg_filter.as_deref());
            if let Some(over) = c.over.as_ref() {
                out.extend(&over.partition_clause);
                out.extend(&over.order_clause);
            }
        }
        NodeEnum::SortBy(s) => out.extend(s.node.as_deref()),
        NodeEnum::TypeCast(c) => out.extend(c.arg.as_deref()),
        NodeEnum::NullTest(t) => out.extend(t.arg.as_deref()),
        NodeEnum::BooleanTest(t) => out.extend(t.arg.as_deref()),
        NodeEnum::CoalesceExpr(c) => out.extend(&c.args),
        NodeEnum::MinMaxExpr(m) => out.extend(&m.args),
        NodeEnum::CaseExpr(c) => {
            out.extend(c.arg.as_deref());
            out.extend(&c.args);
            out.extend(c.defresult.as_deref());
        }
        NodeEnum::CaseWhen(w) => {
            out.extend(w.expr.as_deref());
            out.extend(w.result.as_deref());
        }
        NodeEnum::RowExpr(r) => out.extend(&r.args),
        NodeEnum::AArrayExpr(a) => out.extend(&a.elements),
        NodeEnum::AIndirection(i) => {
            out.extend(i.arg.as_deref());
            out.extend(&i.indirection);
        }
        NodeEnum::AIndices(i) => {
            out.extend(i.lidx.as_deref());
            out.extend(i.uidx.as_deref());
        }
        NodeEnum::List(l) => out.extend(&l.items),
        NodeEnum::WindowDef(w) => {
            out.extend(&w.partition_clause);
            out.extend(&w.order_clause);
        }
        NodeEnum::GroupingSet(g) => out.extend(&g.content),
        NodeEnum::NamedArgExpr(a) => out.extend(a.arg.as_deref()),
        _ => return None,
    }
    Some(out)
}

#[derive(Clone, Default)]
struct ScopeBindings {
    by_qualifier: HashMap<String, usize>,
    visible: Vec<usize>,
}

impl ScopeBindings {
    fn merged(scopes: &[ScopeBindings]) -> Self {
        let mut out = Self::default();
        for scope in scopes {
            for (k, &v) in &scope.by_qualifier {
                out.by_qualifier.insert(k.clone(), v);
            }
            for &v in &scope.visible {
                if !out.visible.contains(&v) {
                    out.visible.push(v);
                }
            }
        }
        out
    }
}

fn check_column_on_entry(entry: &PurposeEntry, col: &str) -> Result<(), ScopeError> {
    if let Some(disallowed) = entry.table.disallowed.iter().find(|d| d.column == col) {
        return Err(purpose_refusal(entry, disallowed));
    }
    Ok(())
}

fn purpose_refusal(entry: &PurposeEntry, disallowed: &DisallowedColumn) -> ScopeError {
    ScopeError::Purpose {
        table: entry.table.table.clone(),
        field: Some(disallowed.field.clone()),
        category: Some(disallowed.category.clone()),
        activity: entry.activity.clone(),
    }
}

/// Whether `select` is one of pgorm's internal gate or `via` subqueries.
fn is_internal_gate_select(select: &SelectStmt) -> bool {
    select.from_clause.iter().any(|item| {
        matches!(
            item.node.as_ref(),
            Some(NodeEnum::RangeVar(rv))
                if rv
                    .alias
                    .as_ref()
                    .is_some_and(|a| a.aliasname == GATE_ALIAS || a.aliasname == VIA_ALIAS)
        )
    })
}

/// Whether `expr` is one of pgorm's generated gate predicates (so subject
/// columns read only by the gate itself are not rejected as caller reads).
fn is_internal_gate_expr(expr: &NodeEnum) -> bool {
    match expr {
        NodeEnum::BoolExpr(b)
            if BoolExprType::try_from(b.boolop) == Ok(BoolExprType::OrExpr)
                && b.args.len() == 2 =>
        {
            matches!(b.args[0].node.as_ref(), Some(NodeEnum::NullTest(_)))
                && contains_gate_alias(&b.args[1])
        }
        NodeEnum::BoolExpr(b)
            if BoolExprType::try_from(b.boolop) == Ok(BoolExprType::NotExpr)
                && b.args.len() == 1 =>
        {
            matches!(
                b.args[0].node.as_ref(),
                Some(NodeEnum::SubLink(sl))
                    if sl.subselect.as_ref().is_some_and(|sub| {
                        matches!(sub.node.as_ref(), Some(NodeEnum::SelectStmt(s)) if is_internal_gate_select(s))
                    })
            )
        }
        NodeEnum::SubLink(sl) => sl.subselect.as_ref().is_some_and(|sub| {
            matches!(sub.node.as_ref(), Some(NodeEnum::SelectStmt(s)) if is_internal_gate_select(s))
        }),
        _ => false,
    }
}

fn visit_node(node: &Node, f: impl FnMut(NodeRef<'_>)) {
    let wrapped = ParseResult {
        version: 0,
        stmts: vec![RawStmt {
            stmt: Some(Box::new(node.clone())),
            stmt_location: 0,
            stmt_len: 0,
        }],
    };
    pgsql_syntax::visit(&wrapped, f);
}

fn contains_gate_alias(node: &Node) -> bool {
    let mut found = false;
    visit_node(node, |child| {
        if let NodeRef::RangeVar(rv) = child
            && rv
                .alias
                .as_ref()
                .is_some_and(|a| a.aliasname == GATE_ALIAS || a.aliasname == VIA_ALIAS)
        {
            found = true;
        }
    });
    found
}
