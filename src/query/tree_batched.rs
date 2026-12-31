//! Batched breadth-first execution engine for [`SelectTree`](super::SelectTree),
//! pipelining independent sibling edges at each depth level over a single
//! [`Connection`].

use std::{any::Any, collections::HashMap, fmt, marker::PhantomData};

use pgorm_query::{FromItem, IntoName, JoinType, Key, TableName, Value, ValueTuple};

use super::{
    join::{Joined, join_condition, join_side},
    loader::{
        check_target_ref, extract_key, join_source, key_casts, prepare_condition, root_graph,
        single_target, source_alias, unmatched_key_err,
    },
    loader_lateral::{build_lateral_statement, deduplicate_non_null_keys, validate_per_parent},
    loader_linked::{build_linked_graph, primary_key_spec},
    tree::{BranchKind, Include, TreeBranch, validate_sibling_names},
};
use crate::{
    Connection, DecodeRow, DynScopeContext, Entity, Error, GraphRow, LinkedAlias, QueryFilter,
    QueryResult, ReadHandle, RelationDef, Req, Select, Selector, TryIntoModel, error::query_err,
};

#[derive(Debug)]
pub(super) enum BranchValue {
    One(Option<Box<dyn Any + Send + Sync>>),
    Many(Box<dyn Any + Send + Sync>),
}

/// One loaded entity node inside a [`SelectTree`](super::SelectTree) result,
/// holding the decoded `model` and its named child branches without Cartesian
/// row multiplication.
// [spec:pgorm:def:n-plus-one.tree]
pub struct TreeNode<M> {
    /// Decoded model for this node.
    pub model: M,
    branches: HashMap<String, BranchValue>,
}

impl<M: fmt::Debug> fmt::Debug for TreeNode<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut names: Vec<&str> = self.branches.keys().map(String::as_str).collect();
        names.sort_unstable();
        f.debug_struct("TreeNode")
            .field("model", &self.model)
            .field("branches", &names)
            .finish()
    }
}

impl<M> TreeNode<M> {
    pub(super) fn new(model: M) -> Self {
        Self {
            model,
            branches: HashMap::new(),
        }
    }

    /// Names of all child branches attached to this node.
    pub fn branch_names(&self) -> impl Iterator<Item = &str> {
        self.branches.keys().map(String::as_str)
    }

    /// Borrow the loaded child node of a to-one (`has_one` / `belongs_to`) branch.
    pub fn one<R: Entity>(&self, name: &str) -> Result<Option<&TreeNode<R::Model>>, Error>
    where
        R::Model: 'static,
    {
        match self.branches.get(name) {
            Some(BranchValue::One(None)) => Ok(None),
            Some(BranchValue::One(Some(boxed))) => boxed
                .downcast_ref::<TreeNode<R::Model>>()
                .map(Some)
                .ok_or_else(|| {
                    query_err(format!(
                        "tree branch `{name}` does not hold requested entity type"
                    ))
                }),
            Some(BranchValue::Many(_)) => Err(query_err(format!(
                "tree branch `{name}` is a to-many branch; read it with `many`"
            ))),
            None => Err(query_err(format!("tree branch `{name}` was not included"))),
        }
    }

    /// Borrow the loaded child nodes of a to-many (`has_many` / `many_via` / `linked`) branch.
    pub fn many<R: Entity>(&self, name: &str) -> Result<&[TreeNode<R::Model>], Error>
    where
        R::Model: 'static,
    {
        match self.branches.get(name) {
            Some(BranchValue::Many(boxed)) => boxed
                .downcast_ref::<Vec<TreeNode<R::Model>>>()
                .map(Vec::as_slice)
                .ok_or_else(|| {
                    query_err(format!(
                        "tree branch `{name}` does not hold requested entity type"
                    ))
                }),
            Some(BranchValue::One(_)) => Err(query_err(format!(
                "tree branch `{name}` is a to-one branch; read it with `one`"
            ))),
            None => Err(query_err(format!("tree branch `{name}` was not included"))),
        }
    }

    /// Take ownership of the loaded child node of a to-one branch.
    pub fn take_one<R: Entity>(&mut self, name: &str) -> Result<Option<TreeNode<R::Model>>, Error>
    where
        R::Model: 'static,
    {
        match self.branches.remove(name) {
            Some(BranchValue::One(None)) => Ok(None),
            Some(BranchValue::One(Some(boxed))) => boxed
                .downcast::<TreeNode<R::Model>>()
                .map(|node| Some(*node))
                .map_err(|_| {
                    query_err(format!(
                        "tree branch `{name}` does not hold requested entity type"
                    ))
                }),
            Some(other @ BranchValue::Many(_)) => {
                self.branches.insert(name.to_owned(), other);
                Err(query_err(format!(
                    "tree branch `{name}` is a to-many branch; read it with `take_many`"
                )))
            }
            None => Err(query_err(format!("tree branch `{name}` was not included"))),
        }
    }

    /// Take ownership of the loaded child nodes of a to-many branch.
    pub fn take_many<R: Entity>(&mut self, name: &str) -> Result<Vec<TreeNode<R::Model>>, Error>
    where
        R::Model: 'static,
    {
        match self.branches.remove(name) {
            Some(BranchValue::Many(boxed)) => boxed
                .downcast::<Vec<TreeNode<R::Model>>>()
                .map(|nodes| *nodes)
                .map_err(|_| {
                    query_err(format!(
                        "tree branch `{name}` does not hold requested entity type"
                    ))
                }),
            Some(other @ BranchValue::One(_)) => {
                self.branches.insert(name.to_owned(), other);
                Err(query_err(format!(
                    "tree branch `{name}` is a to-one branch; read it with `take_one`"
                )))
            }
            None => Err(query_err(format!("tree branch `{name}` was not included"))),
        }
    }

    pub(super) fn insert_branch(&mut self, name: String, value: BranchValue) {
        self.branches.insert(name, value);
    }
}

pub(super) struct RawResultRow;

impl DecodeRow for RawResultRow {
    type Item = QueryResult;

    fn from_raw_query_result(res: QueryResult) -> Result<Self::Item, Error> {
        Ok(res)
    }
}

pub(super) struct BranchSpec<P: Entity, R: Entity> {
    pub(super) name: String,
    pub(super) kind: BranchKind,
    pub(super) select: Select<R>,
    pub(super) children: Vec<Include<R>>,
    pub(super) error: Option<String>,
    pub(super) _parent: PhantomData<fn() -> P>,
}

pub(super) struct PlannedEdge {
    selector: Option<Selector<RawResultRow>>,
    finish: Box<dyn FnOnce(Vec<QueryResult>) -> Result<LoadedEdge, Error> + Send>,
}

struct LoadedEdge {
    name: String,
    is_one: bool,
    bucket_lens: Vec<usize>,
    children: Box<dyn LoadedChildren>,
}

trait LoadedChildren: Send {
    fn plan_next_level(&mut self, is_turso: bool) -> Result<Vec<PlannedEdge>, Error>;

    fn attach_and_split(
        self: Box<Self>,
        child_branches: Vec<(String, Vec<BranchValue>)>,
        bucket_lens: &[usize],
        is_one: bool,
    ) -> Result<Vec<BranchValue>, Error>;
}

struct TypedLoadedChildren<R: Entity> {
    models: Vec<R::Model>,
    children: Vec<Include<R>>,
}

impl<R> LoadedChildren for TypedLoadedChildren<R>
where
    R: Entity + 'static,
    R::Model: Send + Sync + 'static,
{
    fn plan_next_level(&mut self, is_turso: bool) -> Result<Vec<PlannedEdge>, Error> {
        let children = std::mem::take(&mut self.children);
        if self.models.is_empty() || children.is_empty() {
            return Ok(Vec::new());
        }
        children
            .into_iter()
            .map(|branch| branch.inner.plan_level(&self.models, is_turso))
            .collect()
    }

    fn attach_and_split(
        self: Box<Self>,
        child_branches: Vec<(String, Vec<BranchValue>)>,
        bucket_lens: &[usize],
        is_one: bool,
    ) -> Result<Vec<BranchValue>, Error> {
        let mut nodes: Vec<TreeNode<R::Model>> =
            self.models.into_iter().map(TreeNode::new).collect();
        for (branch_name, values) in child_branches {
            if values.len() != nodes.len() {
                return Err(query_err(format!(
                    "tree branch `{branch_name}` length mismatch ({} vs {})",
                    values.len(),
                    nodes.len()
                )));
            }
            for (node, val) in nodes.iter_mut().zip(values) {
                node.insert_branch(branch_name.clone(), val);
            }
        }

        let mut iter = nodes.into_iter();
        let mut out = Vec::with_capacity(bucket_lens.len());
        for &len in bucket_lens {
            if is_one {
                let item = if len == 0 {
                    None
                } else {
                    iter.next()
                        .map(|n| Box::new(n) as Box<dyn Any + Send + Sync>)
                };
                out.push(BranchValue::One(item));
            } else {
                let bucket: Vec<TreeNode<R::Model>> = iter.by_ref().take(len).collect();
                out.push(BranchValue::Many(
                    Box::new(bucket) as Box<dyn Any + Send + Sync>
                ));
            }
        }
        Ok(out)
    }
}

fn empty_loaded_edge<R>(
    name: String,
    is_one: bool,
    parent_count: usize,
    children: Vec<Include<R>>,
) -> PlannedEdge
where
    R: Entity + 'static,
    R::Model: Send + Sync + 'static,
{
    PlannedEdge {
        selector: None,
        finish: Box::new(move |_| {
            Ok(LoadedEdge {
                name,
                is_one,
                bucket_lens: vec![0; parent_count],
                children: Box::new(TypedLoadedChildren::<R> {
                    models: Vec::new(),
                    children,
                }),
            })
        }),
    }
}

fn plan_linked_lateral_stmt<P: Entity, R: Entity>(
    mut select: Select<R>,
    hops: Vec<RelationDef>,
    cx: Option<&dyn DynScopeContext>,
    pk_key: &Key,
    unique_keys: &[ValueTuple],
) -> Result<Selector<RawResultRow>, Error> {
    let len = hops.len();
    let last_idx = len - 1;
    let mut rev_iter = hops.into_iter().rev();
    for i in 0..last_idx {
        let mut rel = rev_iter
            .next()
            .ok_or_else(|| query_err("Linked chain hop missing"))?;
        if i > 0 {
            rel.to_tbl = rel.to_tbl.alias(LinkedAlias::hop(i - 1));
        }
        rel.from_tbl = rel.from_tbl.alias(LinkedAlias::hop(i).into_name());
        select = join_side(select, cx, JoinType::InnerJoin, rel, Joined::From);
    }
    let mut last_rel = rev_iter
        .next()
        .ok_or_else(|| query_err("Linked chain last hop missing"))?;
    if last_idx > 0 {
        last_rel.to_tbl = last_rel.to_tbl.alias(LinkedAlias::hop(last_idx - 1));
    }
    let stmt = build_lateral_statement::<P, R>(
        select.query,
        last_rel,
        pk_key,
        unique_keys,
        select.per_parent.limit,
        select.per_parent.offset,
    )?;
    Ok(Selector {
        query: stmt,
        selector: RawResultRow,
        refused: select.refused,
        masked_columns: crate::redacted::masked_columns::<R>(),
        purpose: select.purpose,
        lock: PhantomData,
    })
}

fn graph_to_raw_selector<R: Entity, P: Entity>(
    graph: crate::SelectGraph<R, (Req<P>,)>,
) -> Selector<RawResultRow> {
    let typed = graph.into_selector();
    Selector {
        query: typed.query,
        selector: RawResultRow,
        refused: typed.refused,
        masked_columns: typed.masked_columns,
        purpose: typed.purpose,
        lock: PhantomData,
    }
}

impl<P, R> TreeBranch<P> for BranchSpec<P, R>
where
    P: Entity + 'static,
    P::Model: Send + Sync + 'static,
    R: Entity + 'static,
    R::Model: Send + Sync + 'static,
    R::ActiveModel: TryIntoModel<R::Model>,
{
    fn name(&self) -> &str {
        &self.name
    }

    fn validate(&self) -> Result<(), Error> {
        if let Some(err) = &self.error {
            return Err(query_err(err.clone()));
        }
        if let Some(refused) = &self.select.refused {
            return Err(Error::Scope(refused.clone()));
        }
        validate_per_parent(&self.select)?;
        if self.kind.is_one() && self.select.per_parent.is_active() {
            return Err(query_err(
                "limit_per_parent()/offset_per_parent() is only supported on to-many branches",
            ));
        }
        match &self.kind {
            BranchKind::DirectOne(rel) | BranchKind::DirectMany(rel) => check_target_ref(rel)?,
            BranchKind::Via { rel_def, .. } => check_target_ref(rel_def)?,
            BranchKind::Linked { hops, .. } => {
                if hops.is_empty() {
                    return Err(query_err("Linked chain must contain at least one relation"));
                }
            }
        }
        validate_sibling_names(&self.children)
    }

    fn plan_level(
        self: Box<Self>,
        parents: &[P::Model],
        is_turso: bool,
    ) -> Result<PlannedEdge, Error> {
        let BranchSpec {
            name,
            kind,
            select,
            children,
            ..
        } = *self;
        let is_one = kind.is_one();
        if parents.is_empty() || select.per_parent.limit == Some(0) {
            return Ok(empty_loaded_edge(name, is_one, parents.len(), children));
        }

        let from_col = match &kind {
            BranchKind::DirectOne(rel) | BranchKind::DirectMany(rel) => rel.columns.from_key(),
            BranchKind::Via { via_rel, .. } => via_rel.columns.from_key(),
            BranchKind::Linked { .. } => primary_key_spec::<P>(),
        };

        let keys: Vec<ValueTuple> = parents
            .iter()
            .map(|p| extract_key(&from_col, p))
            .collect::<Result<_, Error>>()?;
        let unique_keys = deduplicate_non_null_keys(&keys);
        if unique_keys.is_empty() {
            return Ok(empty_loaded_edge(name, is_one, parents.len(), children));
        }

        let selector = if select.per_parent.is_active() {
            #[cfg(feature = "turso")]
            if is_turso {
                return Err(pgorm_driver::Error::turso_unsupported(
                    "per-parent LIMIT/OFFSET (JOIN LATERAL)",
                )
                .into());
            }
            let _ = is_turso;
            match kind {
                BranchKind::DirectMany(rel) => {
                    let stmt = build_lateral_statement::<P, R>(
                        select.query,
                        rel,
                        &from_col,
                        &unique_keys,
                        select.per_parent.limit,
                        select.per_parent.offset,
                    )?;
                    Selector {
                        query: stmt,
                        selector: RawResultRow,
                        refused: select.refused,
                        masked_columns: crate::redacted::masked_columns::<R>(),
                        purpose: select.purpose,
                        lock: PhantomData,
                    }
                }
                BranchKind::Via { rel_def, via_rel } => {
                    let mut lateral_select = select;
                    let junction_rel = rel_def.rev();
                    let junction_tbl = junction_rel.to_tbl.clone();
                    lateral_select.query.join(
                        JoinType::InnerJoin,
                        junction_tbl,
                        join_condition(junction_rel),
                    );
                    let stmt = build_lateral_statement::<P, R>(
                        lateral_select.query,
                        via_rel,
                        &from_col,
                        &unique_keys,
                        lateral_select.per_parent.limit,
                        lateral_select.per_parent.offset,
                    )?;
                    Selector {
                        query: stmt,
                        selector: RawResultRow,
                        refused: lateral_select.refused,
                        masked_columns: crate::redacted::masked_columns::<R>(),
                        purpose: lateral_select.purpose,
                        lock: PhantomData,
                    }
                }
                BranchKind::Linked { hops, scope_cx } => plan_linked_lateral_stmt::<P, R>(
                    select,
                    hops,
                    scope_cx.as_deref().map(|cx| cx as &dyn DynScopeContext),
                    &from_col,
                    &unique_keys,
                )?,
                BranchKind::DirectOne(_) => {
                    return Err(query_err(
                        "limit_per_parent()/offset_per_parent() is only supported on to-many branches",
                    ));
                }
            }
        } else {
            let (graph, alias_name) = match kind {
                BranchKind::DirectOne(rel) | BranchKind::DirectMany(rel) => (
                    join_source::<R, P>(root_graph::<R>(select), rel),
                    source_alias(),
                ),
                BranchKind::Via { rel_def, via_rel } => (
                    join_source::<R, P>(root_graph::<R>(select).keyed_hop(rel_def.rev()), via_rel),
                    source_alias(),
                ),
                BranchKind::Linked { hops, scope_cx } => build_linked_graph::<P, R>(
                    select,
                    hops,
                    scope_cx.as_deref().map(|cx| cx as &dyn DynScopeContext),
                )?,
            };
            let src_tbl = FromItem::from(TableName::Table(alias_name));
            let condition = prepare_condition(
                &src_tbl,
                &from_col,
                &key_casts::<P>(&from_col),
                &unique_keys,
            )?;
            graph_to_raw_selector(QueryFilter::filter(graph, condition))
        };

        Ok(PlannedEdge {
            selector: Some(selector),
            finish: Box::new(move |rows| {
                let mut buckets: HashMap<ValueTuple, Vec<R::Model>> = unique_keys
                    .iter()
                    .map(|k| (k.clone(), Vec::new()))
                    .collect();

                for row in rows {
                    let (target, source) = GraphRow::<R, (Req<P>,)>::from_raw_query_result(row)?;
                    let key = extract_key(&from_col, &source)?;
                    let bucket = buckets
                        .get_mut(&key)
                        .ok_or_else(|| unmatched_key_err(&key, &unique_keys, &from_col))?;
                    bucket.push(target);
                }

                let mut flat_models = Vec::new();
                let mut bucket_lens = Vec::with_capacity(keys.len());
                for key in &keys {
                    let bucket = if key.iter().any(Value::is_null) {
                        Vec::new()
                    } else {
                        buckets.get(key).cloned().unwrap_or_default()
                    };
                    if is_one {
                        match single_target::<R>(bucket, key, &from_col)? {
                            Some(model) => {
                                flat_models.push(model);
                                bucket_lens.push(1);
                            }
                            None => bucket_lens.push(0),
                        }
                    } else {
                        bucket_lens.push(bucket.len());
                        flat_models.extend(bucket);
                    }
                }

                Ok(LoadedEdge {
                    name,
                    is_one,
                    bucket_lens,
                    children: Box::new(TypedLoadedChildren::<R> {
                        models: flat_models,
                        children,
                    }),
                })
            }),
        })
    }

    #[cfg(feature = "with-json")]
    fn compile_lateral(
        self: Box<Self>,
        parent_alias: &pgorm_query::Name,
        counter: &mut usize,
    ) -> Result<super::tree_lateral::CompiledLateralBranch, Error> {
        let BranchSpec {
            name,
            kind,
            select,
            children,
            ..
        } = *self;
        super::tree_lateral::compile_branch_lateral::<P, R>(
            name,
            kind,
            select,
            children,
            parent_alias,
            counter,
        )
    }
}

/// Execute `root` and its declared `branches` breadth-first, pipelining every
/// depth level's sibling queries over `&db` in a single `ReadBatch`.
// [spec:pgorm:sem:n-plus-one.tree.batched]
pub(super) async fn execute_batched_tree<Root, C>(
    root: Select<Root>,
    branches: Vec<Include<Root>>,
    db: &C,
) -> Result<Vec<TreeNode<Root::Model>>, Error>
where
    Root: Entity,
    Root::Model: Send + Sync + 'static,
    C: Connection,
{
    let root_models = root.all(db).await?;
    if root_models.is_empty() || branches.is_empty() {
        return Ok(root_models.into_iter().map(TreeNode::new).collect());
    }

    #[cfg(feature = "turso")]
    let is_turso = db.is_turso();
    #[cfg(not(feature = "turso"))]
    let is_turso = false;

    let initial_edges: Vec<PlannedEdge> = branches
        .into_iter()
        .map(|branch| branch.inner.plan_level(&root_models, is_turso))
        .collect::<Result<_, Error>>()?;

    let mut levels: Vec<(Vec<LoadedEdge>, Vec<usize>)> = Vec::new();
    let mut current_planned = initial_edges;

    while !current_planned.is_empty() {
        let mut loaded = execute_planned_level(current_planned, db).await?;
        let mut next_planned = Vec::new();
        let mut child_edge_counts = Vec::with_capacity(loaded.len());

        for edge in &mut loaded {
            let edges = edge.children.plan_next_level(is_turso)?;
            child_edge_counts.push(edges.len());
            next_planned.extend(edges);
        }

        levels.push((loaded, child_edge_counts));
        current_planned = next_planned;
    }

    let mut below_results: Vec<(String, Vec<BranchValue>)> = Vec::new();
    while let Some((edges, child_edge_counts)) = levels.pop() {
        let mut below_iter = below_results.into_iter();
        let mut this_level_results = Vec::with_capacity(edges.len());

        for (edge, child_count) in edges.into_iter().zip(child_edge_counts) {
            let child_branches: Vec<(String, Vec<BranchValue>)> =
                below_iter.by_ref().take(child_count).collect();
            let values =
                edge.children
                    .attach_and_split(child_branches, &edge.bucket_lens, edge.is_one)?;
            this_level_results.push((edge.name, values));
        }
        below_results = this_level_results;
    }

    let mut root_nodes: Vec<TreeNode<Root::Model>> =
        root_models.into_iter().map(TreeNode::new).collect();
    for (branch_name, values) in below_results {
        if values.len() != root_nodes.len() {
            return Err(query_err(format!(
                "tree root branch `{branch_name}` length mismatch ({} vs {})",
                values.len(),
                root_nodes.len()
            )));
        }
        for (node, val) in root_nodes.iter_mut().zip(values) {
            node.insert_branch(branch_name.clone(), val);
        }
    }
    Ok(root_nodes)
}

async fn execute_planned_level<C: Connection>(
    planned: Vec<PlannedEdge>,
    db: &C,
) -> Result<Vec<LoadedEdge>, Error> {
    let mut finishers = Vec::with_capacity(planned.len());
    let mut selectors = Vec::with_capacity(planned.len());
    for edge in planned {
        selectors.push(edge.selector);
        finishers.push(edge.finish);
    }

    let (mut results, handles): (_, Vec<Option<ReadHandle<Vec<QueryResult>>>>) = db
        .pipeline_reads(move |batch| {
            selectors
                .into_iter()
                .map(|sel| {
                    sel.map(|selector| {
                        batch.push_read(move |ro| async move { selector.all(&ro).await })
                    })
                })
                .collect()
        })
        .await?;

    let mut loaded = Vec::with_capacity(finishers.len());
    for (handle, finish) in handles.into_iter().zip(finishers) {
        let rows = match handle {
            Some(h) => results.take(h)?,
            None => Vec::new(),
        };
        loaded.push(finish(rows)?);
    }
    Ok(loaded)
}
