//! Declarative nested and multi-branch eager loading ([`SelectTree`], [`Include`],
//! [`Branch`], [`TreeNode`]) with batched breadth-first execution pipelined over a
//! single [`Connection`].

use std::{collections::HashSet, fmt, marker::PhantomData, sync::Arc};

use pgorm_query::{IntoCondition, Order};

pub use super::tree_batched::TreeNode;
use super::tree_batched::{BranchSpec, PlannedEdge, execute_batched_tree};
use crate::{
    Connection, DynScopeContext, Entity, Error, IntoSimpleExpr, Linked, NoContext, QueryFilter,
    QueryOrder, QuerySelect, Related, RelationDef, RelationType, ScopeContext, ScopedIn, Select,
    TryIntoModel, error::query_err, personal::PurposeAllowed,
};

pub(super) fn erase_select<E: Entity, Act: ?Sized, L>(select: Select<E, Act, L>) -> Select<E> {
    Select {
        query: select.query,
        entity: PhantomData,
        refused: select.refused,
        purpose: select.purpose,
        per_parent: select.per_parent,
    }
}

/// Execution strategy for [`SelectTree`].
// [spec:pgorm:def:n-plus-one.tree]
// [spec:pgorm:sem:n-plus-one.tree.batched]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TreeStrategy {
    /// Batched breadth-first execution: at most `1 + E` queries total,
    /// dispatching independent sibling edges at each depth level together
    /// over the single connection via wire pipelining.
    #[default]
    Batched,
    /// Opt-in single-query PostgreSQL execution compiling the entire tree
    /// into correlated `LEFT JOIN LATERAL` + `jsonb_agg`/`to_jsonb` clauses.
    LateralJson,
}

pub(super) enum BranchKind {
    DirectOne(RelationDef),
    DirectMany(RelationDef),
    Via {
        rel_def: RelationDef,
        via_rel: Box<RelationDef>,
    },
    Linked {
        hops: Vec<RelationDef>,
        scope_cx: Option<Arc<dyn DynScopeContext + Send + Sync>>,
    },
}

impl BranchKind {
    pub(super) fn is_one(&self) -> bool {
        matches!(self, Self::DirectOne(_))
    }
}

/// Typed eager-load branch builder from parent entity `P` to child entity `R`.
///
/// Supports independent per-branch filters, ordering, `limit_per_parent`,
/// `offset_per_parent`, and recursive nested [`include`](Branch::include)
/// branches to arbitrary finite depth. Converts into [`Include<P>`] so
/// heterogeneous sibling branches can attach to the same parent node.
// [spec:pgorm:def:n-plus-one.tree]
pub struct Branch<P: Entity, R: Entity> {
    pub(super) name: String,
    pub(super) kind: BranchKind,
    pub(super) select: Select<R>,
    pub(super) children: Vec<Include<R>>,
    pub(super) error: Option<String>,
    pub(super) _parent: PhantomData<fn() -> P>,
}

impl<P: Entity, R: Entity> fmt::Debug for Branch<P, R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Branch")
            .field("name", &self.name)
            .field("is_one", &self.kind.is_one())
            .field("children", &self.children.len())
            .finish_non_exhaustive()
    }
}

impl<P: Entity, R: Entity> Branch<P, R> {
    fn new(
        name: impl Into<String>,
        kind: BranchKind,
        select: Select<R>,
        error: Option<String>,
    ) -> Self {
        Self {
            name: name.into(),
            kind,
            select,
            children: Vec::new(),
            error,
            _parent: PhantomData,
        }
    }

    /// Add a `WHERE` filter predicate to this branch's target query.
    pub fn filter(mut self, filter: impl IntoCondition) -> Self {
        self.select = QueryFilter::filter(self.select, filter);
        self
    }

    /// Sort rows within this branch before applying per-parent slicing.
    pub fn order_by(mut self, col: impl IntoSimpleExpr, ord: Order) -> Self {
        self.select = QueryOrder::order_by(self.select, col, ord);
        self
    }

    /// Order rows within this branch ascending by `col`.
    pub fn order_by_asc(mut self, col: impl IntoSimpleExpr) -> Self {
        self.select = QueryOrder::order_by_asc(self.select, col);
        self
    }

    /// Order rows within this branch descending by `col`.
    pub fn order_by_desc(mut self, col: impl IntoSimpleExpr) -> Self {
        self.select = QueryOrder::order_by_desc(self.select, col);
        self
    }

    /// Limit child rows returned **per parent** for this to-many branch.
    pub fn limit_per_parent(mut self, limit: u64) -> Self {
        self.select = self.select.limit_per_parent(limit);
        self
    }

    /// Skip the first `offset` ordered child rows **per parent** for this branch.
    pub fn offset_per_parent(mut self, offset: u64) -> Self {
        self.select = self.select.offset_per_parent(offset);
        self
    }

    /// Attach a nested child branch rooted at `R` beneath this branch.
    // [spec:pgorm:def:n-plus-one.tree]
    pub fn include(mut self, child: impl Into<Include<R>>) -> Self {
        self.children.push(child.into());
        self
    }
}

pub(super) trait TreeBranch<P: Entity>: Send + Sync {
    fn name(&self) -> &str;
    fn validate(&self) -> Result<(), Error>;
    fn plan_level(
        self: Box<Self>,
        parents: &[P::Model],
        is_turso: bool,
    ) -> Result<PlannedEdge, Error>;
    #[cfg(feature = "with-json")]
    fn compile_lateral(
        self: Box<Self>,
        parent_alias: &pgorm_query::Name,
        counter: &mut usize,
    ) -> Result<super::tree_lateral::CompiledLateralBranch, Error>;
}

/// Type-erased eager-load branch attached to parent entity `P`.
///
/// The type parameter `P` prevents attaching a branch whose source entity does
/// not match the parent node at compile time.
// [spec:pgorm:def:n-plus-one.tree]
pub struct Include<P: Entity> {
    pub(super) inner: Box<dyn TreeBranch<P>>,
}

impl<P: Entity> fmt::Debug for Include<P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Include")
            .field("name", &self.inner.name())
            .finish()
    }
}

impl<P: Entity> Include<P> {
    /// Declare a direct `has_many` branch from `P` to `R` using `R::find()`.
    // [spec:pgorm:def:n-plus-one.tree]
    pub fn has_many<R>(name: impl Into<String>) -> Branch<P, R>
    where
        P: Related<R>,
        R: Entity + ScopedIn<NoContext>,
    {
        Self::has_many_with(name, R::find())
    }

    /// Declare a direct `has_many` branch from `P` to `R` with an explicit
    /// target selector (carrying scopes, filters, ordering, or per-parent slice).
    // [spec:pgorm:def:n-plus-one.tree]
    pub fn has_many_with<R, Act: ?Sized>(
        name: impl Into<String>,
        select: Select<R, Act>,
    ) -> Branch<P, R>
    where
        P: Related<R>,
        R: Entity + PurposeAllowed<Act>,
    {
        let rel_def = <P as Related<R>>::to();
        let error = if <P as Related<R>>::via().is_some() {
            Some("Relation is ManyToMany; use Include::many_via".to_owned())
        } else if rel_def.rel_type == RelationType::HasOne {
            Some("Relation is HasOne; use Include::has_one or Include::belongs_to".to_owned())
        } else {
            None
        };
        Branch::new(
            name,
            BranchKind::DirectMany(rel_def),
            erase_select(select),
            error,
        )
    }

    /// Declare a direct `has_one` branch from `P` to `R` using `R::find()`.
    // [spec:pgorm:def:n-plus-one.tree]
    pub fn has_one<R>(name: impl Into<String>) -> Branch<P, R>
    where
        P: Related<R>,
        R: Entity + ScopedIn<NoContext>,
    {
        Self::has_one_with(name, R::find())
    }

    /// Declare a direct `has_one` branch from `P` to `R` with an explicit
    /// target selector.
    // [spec:pgorm:def:n-plus-one.tree]
    pub fn has_one_with<R, Act: ?Sized>(
        name: impl Into<String>,
        select: Select<R, Act>,
    ) -> Branch<P, R>
    where
        P: Related<R>,
        R: Entity + PurposeAllowed<Act>,
    {
        let rel_def = <P as Related<R>>::to();
        let error = if <P as Related<R>>::via().is_some()
            || rel_def.rel_type == RelationType::HasMany
        {
            Some("Relation is not to-one; use Include::has_many or Include::many_via".to_owned())
        } else {
            None
        };
        Branch::new(
            name,
            BranchKind::DirectOne(rel_def),
            erase_select(select),
            error,
        )
    }

    /// Declare a direct `belongs_to` branch from `P` to `R` using `R::find()`.
    // [spec:pgorm:def:n-plus-one.tree]
    pub fn belongs_to<R>(name: impl Into<String>) -> Branch<P, R>
    where
        P: Related<R>,
        R: Entity + ScopedIn<NoContext>,
    {
        Self::has_one_with(name, R::find())
    }

    /// Declare a direct `belongs_to` branch from `P` to `R` with an explicit
    /// target selector.
    // [spec:pgorm:def:n-plus-one.tree]
    pub fn belongs_to_with<R, Act: ?Sized>(
        name: impl Into<String>,
        select: Select<R, Act>,
    ) -> Branch<P, R>
    where
        P: Related<R>,
        R: Entity + PurposeAllowed<Act>,
    {
        Self::has_one_with(name, select)
    }

    /// Declare a branch from `P` to `R` over an explicit [`RelationDef`] (for
    /// entities with multiple relations or custom `on_condition` predicates).
    // [spec:pgorm:def:n-plus-one.tree]
    pub fn relation<R, Act: ?Sized>(
        name: impl Into<String>,
        rel_def: RelationDef,
        select: Select<R, Act>,
    ) -> Branch<P, R>
    where
        R: Entity + PurposeAllowed<Act>,
    {
        let kind = match rel_def.rel_type {
            RelationType::HasOne => BranchKind::DirectOne(rel_def),
            RelationType::HasMany => BranchKind::DirectMany(rel_def),
        };
        Branch::new(name, kind, erase_select(select), None)
    }

    /// Declare a many-to-many junction (`Related::via`) branch from `P` to `R`.
    // [spec:pgorm:def:n-plus-one.tree]
    pub fn many_via<R>(name: impl Into<String>) -> Branch<P, R>
    where
        P: Related<R>,
        R: Entity + ScopedIn<NoContext>,
    {
        Self::many_via_with(name, R::find())
    }

    /// Declare a many-to-many junction branch from `P` to `R` with an explicit
    /// target selector.
    // [spec:pgorm:def:n-plus-one.tree]
    pub fn many_via_with<R, Act: ?Sized>(
        name: impl Into<String>,
        select: Select<R, Act>,
    ) -> Branch<P, R>
    where
        P: Related<R>,
        R: Entity + PurposeAllowed<Act>,
    {
        let rel_def = <P as Related<R>>::to();
        match <P as Related<R>>::via() {
            Some(via_rel) => {
                let error = (rel_def.rel_type != RelationType::HasOne)
                    .then(|| "Relation target in many_via must be HasOne".to_owned());
                Branch::new(
                    name,
                    BranchKind::Via {
                        rel_def,
                        via_rel: Box::new(via_rel),
                    },
                    erase_select(select),
                    error,
                )
            }
            None => Branch::new(
                name,
                BranchKind::DirectMany(rel_def),
                erase_select(select),
                Some("Relation is not ManyToMany (no via() junction)".to_owned()),
            ),
        }
    }

    /// Declare a multi-hop [`Linked`] branch from `P` to `L::ToEntity`.
    // [spec:pgorm:def:n-plus-one.tree]
    pub fn linked<L>(name: impl Into<String>, link: L) -> Branch<P, L::ToEntity>
    where
        L: Linked<FromEntity = P>,
        L::ToEntity: ScopedIn<NoContext>,
    {
        Self::linked_with(name, link, L::ToEntity::find())
    }

    /// Declare a multi-hop [`Linked`] branch with an explicit target selector.
    // [spec:pgorm:def:n-plus-one.tree]
    pub fn linked_with<L, Act: ?Sized>(
        name: impl Into<String>,
        link: L,
        select: Select<L::ToEntity, Act>,
    ) -> Branch<P, L::ToEntity>
    where
        L: Linked<FromEntity = P>,
        L::ToEntity: PurposeAllowed<Act>,
    {
        let hops = link.link();
        let error = hops
            .is_empty()
            .then(|| "Linked chain must contain at least one relation".to_owned());
        Branch::new(
            name,
            BranchKind::Linked {
                hops,
                scope_cx: None,
            },
            erase_select(select),
            error,
        )
    }

    /// Declare a scoped multi-hop [`Linked`] branch under scope context `cx`.
    // [spec:pgorm:def:n-plus-one.tree]
    pub fn linked_for<Cx, L>(name: impl Into<String>, cx: &Cx, link: L) -> Branch<P, L::ToEntity>
    where
        Cx: ScopeContext + Clone + Send + Sync + 'static,
        L: Linked<FromEntity = P>,
        L::ToEntity: ScopedIn<Cx> + PurposeAllowed<Cx::Activity>,
    {
        let select = Select::<L::ToEntity, Cx::Activity>::scoped(&L::ToEntity::default(), cx);
        Self::linked_with_for(name, cx, link, select)
    }

    /// Declare a scoped multi-hop [`Linked`] branch with an explicit target
    /// selector under scope context `cx`.
    // [spec:pgorm:def:n-plus-one.tree]
    pub fn linked_with_for<Cx, L>(
        name: impl Into<String>,
        cx: &Cx,
        link: L,
        select: Select<L::ToEntity, Cx::Activity>,
    ) -> Branch<P, L::ToEntity>
    where
        Cx: ScopeContext + Clone + Send + Sync + 'static,
        L: Linked<FromEntity = P>,
        L::ToEntity: ScopedIn<Cx> + PurposeAllowed<Cx::Activity>,
    {
        let hops = link.link();
        let error = hops
            .is_empty()
            .then(|| "Linked chain must contain at least one relation".to_owned());
        Branch::new(
            name,
            BranchKind::Linked {
                hops,
                scope_cx: Some(Arc::new(cx.clone())),
            },
            erase_select(select),
            error,
        )
    }
}

impl<P, R> From<Branch<P, R>> for Include<P>
where
    P: Entity + 'static,
    P::Model: Send + Sync + 'static,
    R: Entity + 'static,
    R::Model: Send + Sync + 'static,
    R::ActiveModel: TryIntoModel<R::Model>,
{
    fn from(branch: Branch<P, R>) -> Self {
        Self {
            inner: Box::new(BranchSpec {
                name: branch.name,
                kind: branch.kind,
                select: branch.select,
                children: branch.children,
                error: branch.error,
                _parent: PhantomData,
            }),
        }
    }
}

pub(super) fn validate_sibling_names<P: Entity>(branches: &[Include<P>]) -> Result<(), Error> {
    let mut seen = HashSet::with_capacity(branches.len());
    for branch in branches {
        let name = branch.inner.name();
        if name.is_empty() {
            return Err(query_err("tree branch name must not be empty"));
        }
        if !seen.insert(name) {
            return Err(query_err(format!(
                "duplicate tree branch name `{name}` on the same node"
            )));
        }
        branch.inner.validate()?;
    }
    Ok(())
}

/// Declarative nested and multi-branch eager-loading query rooted at a
/// `Select<Root>` statement.
///
/// Unlike [`SelectGraph`], `SelectTree` permits root `.limit()` / `.offset()`
/// alongside multiple sibling `has_many` branches and arbitrary finite-depth
/// nested branches without Cartesian row multiplication.
// [spec:pgorm:def:n-plus-one.tree]
// [spec:pgorm:sem:n-plus-one.tree.batched]
pub struct SelectTree<Root: Entity> {
    pub(super) root: Select<Root>,
    pub(super) branches: Vec<Include<Root>>,
    pub(super) strategy: TreeStrategy,
}

impl<Root: Entity> fmt::Debug for SelectTree<Root> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SelectTree")
            .field("strategy", &self.strategy)
            .field("branches", &self.branches.len())
            .finish_non_exhaustive()
    }
}

impl<E, Act: ?Sized, L> Select<E, Act, L>
where
    E: Entity + PurposeAllowed<Act>,
{
    /// Lift this [`Select`] into a declarative [`SelectTree`] eager loader
    /// while preserving all root filters, ordering, `LIMIT`, `OFFSET`, scopes
    /// and personal-data purpose checks.
    // [spec:pgorm:def:n-plus-one.tree]
    pub fn tree(self) -> SelectTree<E> {
        SelectTree::new(self)
    }
}

impl<Root: Entity> SelectTree<Root> {
    /// Create a [`SelectTree`] rooted at `select` using [`TreeStrategy::Batched`].
    // [spec:pgorm:def:n-plus-one.tree]
    pub fn new<Act: ?Sized, L>(select: Select<Root, Act, L>) -> Self
    where
        Root: PurposeAllowed<Act>,
    {
        Self {
            root: erase_select(select),
            branches: Vec::new(),
            strategy: TreeStrategy::Batched,
        }
    }

    /// Choose the execution strategy ([`TreeStrategy::Batched`] by default, or
    /// [`TreeStrategy::LateralJson`]).
    // [spec:pgorm:def:n-plus-one.tree]
    pub fn strategy(mut self, strategy: TreeStrategy) -> Self {
        self.strategy = strategy;
        self
    }

    /// Attach a child eager-load branch rooted at `Root`.
    // [spec:pgorm:def:n-plus-one.tree]
    pub fn include(mut self, branch: impl Into<Include<Root>>) -> Self {
        self.branches.push(branch.into());
        self
    }

    /// Add a `WHERE` filter predicate to the root query.
    pub fn filter(mut self, filter: impl IntoCondition) -> Self {
        self.root = QueryFilter::filter(self.root, filter);
        self
    }

    /// Sort root rows before applying any root `LIMIT`/`OFFSET`.
    pub fn order_by(mut self, col: impl IntoSimpleExpr, ord: Order) -> Self {
        self.root = QueryOrder::order_by(self.root, col, ord);
        self
    }

    /// Order root rows ascending by `col`.
    pub fn order_by_asc(mut self, col: impl IntoSimpleExpr) -> Self {
        self.root = QueryOrder::order_by_asc(self.root, col);
        self
    }

    /// Order root rows descending by `col`.
    pub fn order_by_desc(mut self, col: impl IntoSimpleExpr) -> Self {
        self.root = QueryOrder::order_by_desc(self.root, col);
        self
    }

    /// Limit the number of root rows loaded.
    pub fn limit(mut self, limit: impl Into<Option<u64>>) -> Self {
        self.root = QuerySelect::limit(self.root, limit);
        self
    }

    /// Offset the starting root row loaded.
    pub fn offset(mut self, offset: impl Into<Option<u64>>) -> Self {
        self.root = QuerySelect::offset(self.root, offset);
        self
    }

    /// Validate the tree structure before sending any SQL.
    pub(super) fn validate(&self) -> Result<(), Error> {
        if let Some(refused) = &self.root.refused {
            return Err(Error::Scope(refused.clone()));
        }
        validate_sibling_names(&self.branches)
    }

    /// Execute the tree query over `&impl Connection` and return all root nodes
    /// with their declared child branches populated.
    // [spec:pgorm:sem:n-plus-one.tree.batched]
    pub async fn all<C: Connection>(self, db: &C) -> Result<Vec<TreeNode<Root::Model>>, Error>
    where
        Root::Model: Send + Sync + 'static,
    {
        self.validate()?;
        match self.strategy {
            TreeStrategy::Batched => execute_batched_tree(self.root, self.branches, db).await,
            TreeStrategy::LateralJson => {
                super::tree_lateral::execute_lateral_json_tree(self.root, self.branches, db).await
            }
        }
    }

    /// Execute the tree query limited to one root row, returning `None` if no
    /// root row matches.
    pub async fn one_opt<C: Connection>(
        mut self,
        db: &C,
    ) -> Result<Option<TreeNode<Root::Model>>, Error>
    where
        Root::Model: Send + Sync + 'static,
    {
        self.root = QuerySelect::limit(self.root, 1);
        Ok(self.all(db).await?.into_iter().next())
    }

    /// Execute the tree query requiring at least one matching root row.
    pub async fn one<C: Connection>(self, db: &C) -> Result<TreeNode<Root::Model>, Error>
    where
        Root::Model: Send + Sync + 'static,
    {
        self.one_opt(db).await?.ok_or(Error::RecordNotFound)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests_cfg::{cake, fruit};

    #[test]
    fn duplicate_branch_name_is_refused() {
        let tree = cake::Entity::find()
            .tree()
            .include(Include::<cake::Entity>::has_many::<fruit::Entity>("fruits"))
            .include(Include::<cake::Entity>::has_many::<fruit::Entity>("fruits"));
        let err = tree.validate().expect_err("duplicate branch name refused");
        assert!(
            err.to_string().contains("duplicate tree branch name"),
            "{err}"
        );
    }

    #[test]
    fn per_parent_limit_on_to_one_branch_refused() {
        let tree = fruit::Entity::find().tree().include(
            Include::<fruit::Entity>::belongs_to::<cake::Entity>("cake").limit_per_parent(1),
        );
        let err = tree
            .validate()
            .expect_err("per-parent limit on to-one branch refused");
        assert!(
            err.to_string().contains("only supported on to-many"),
            "{err}"
        );
    }

    #[test]
    fn per_parent_and_batch_limit_on_branch_refused() {
        let tree = cake::Entity::find()
            .tree()
            .include(Include::<cake::Entity>::has_many_with::<fruit::Entity, _>(
                "fruits",
                fruit::Entity::find().limit(3).limit_per_parent(2),
            ));
        let err = tree
            .validate()
            .expect_err("conflicting batch and per-parent limit refused");
        assert!(err.to_string().contains("cannot combine"), "{err}");
    }
}
