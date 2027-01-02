//! A scoped entity's scopes as a pipeline filter.

use std::fmt;
use std::marker::PhantomData;

use pgorm_query::{AliasName, Name, SqlName, Value};

use super::adapter;
use super::binder::Binder;
use super::builder::{JoinSide, Pipeline, Source, table_source};
use super::expr::{Expr, ExprOps, entity_column};
use crate::entity::{default_alias, held_by};
use crate::personal::gate::gate_piped;
use crate::{
    Column, DynScopeContext, Entity, Held, Scope, ScopeContext, ScopeError, ScopeOn, ScopedIn,
};

/// The table `entity` names as a source, held to no scope.
// [spec:pgorm:sem:pipeline.qualify+5]
pub(super) fn entity_source<E: Entity>(entity: &E) -> Source {
    let mut source = table_source(match entity.schema_name() {
        Some(schema) => adapter::ident_in(vec![schema.to_owned()], entity.table_name().to_owned()),
        None => adapter::ident(entity.table_name()),
    });
    source.alias = default_alias(entity).map(|alias| SqlName::to_string(&*alias));
    source
}

impl Pipeline {
    /// [`from`](Pipeline::from) a scoped entity under the context `cx`: the
    /// table `entity` names, filtered by each scope `cx` holds the value of,
    /// as `find_for` reads it. A scope written by hand, a [`ScopeOn`](crate::ScopeOn),
    /// is a pgorm-query condition the pipeline cannot read, so a context
    /// holding a value of one is refused with
    /// [`ScopeError::Unpiped`] by [`into_sql`](Pipeline::into_sql). Another
    /// scoped entity joins the pipeline as a pipeline of its own:
    /// `.join(side, Pipeline::from_for(&cx, other), on)`.
    ///
    /// ```
    /// use pgorm::pipeline::Pipeline;
    /// use pgorm::tests_cfg::scoped::{note, CompanyId, Member, UserId};
    ///
    /// let member = Member { company: CompanyId(7), user: UserId(3) };
    /// let (sql, values) = Pipeline::from_for(&member, note::Entity).into_sql()?;
    /// assert_eq!(
    ///     sql,
    ///     "SELECT * FROM note WHERE company_id = $1 AND author_id = $2"
    /// );
    /// assert_eq!(values.0.len(), 2);
    /// # Ok::<_, pgorm::pipeline::PipelineError>(())
    /// ```
    // [spec:pgorm:req:pipeline.surface+5]
    // [spec:pgorm:sem:scope.read]
    // [spec:pgorm:req:personal.gated]
    // [spec:pgorm:req:personal.purpose]
    pub fn from_for<Cx, E>(cx: &Cx, entity: E) -> Self
    where
        Cx: ScopeContext,
        E: ScopedIn<Cx>,
    {
        let mut pipeline = Self::from(entity_source(&entity));
        pipeline.purpose.record_entity::<E>(cx, None);
        let qualifier = SqlName::to_string(&*Name::new(E::default()));
        if let Some(scopes) = E::scopes() {
            match pipeline.bound(|binder| {
                scopes
                    .piped(cx, qualifier.clone(), binder)
                    .map(|filter| filter.map(|expr| expr.node))
            }) {
                Ok(Some(node)) => {
                    pipeline = pipeline.stage(adapter::call("filter", vec![node]));
                }
                Ok(None) => {}
                Err(refusal) => {
                    pipeline.refused.get_or_insert(refusal);
                    return pipeline;
                }
            }
        }
        match pipeline.bound(|binder| {
            gate_piped::<E>(cx, &qualifier, binder).map(|filter| filter.map(|expr| expr.node))
        }) {
            Ok(Some(node)) => pipeline.stage(adapter::call("filter", vec![node])),
            Ok(None) => pipeline,
            Err(refusal) => {
                pipeline.refused.get_or_insert(refusal);
                pipeline
            }
        }
    }
}

impl<L> Pipeline<L> {
    /// Join a scoped entity `entity` directly under `cx` without wrapping the
    /// right-hand side in a sub-pipeline CTE, ANDing `entity`'s active scope
    /// and personal-data visibility gate predicates into the join `ON`
    /// condition.
    // [spec:pgorm:req:pipeline-ext.join-for]
    pub fn join_for<Cx, E>(
        mut self,
        cx: &Cx,
        side: JoinSide,
        entity: E,
        on: impl Into<Expr<'static>>,
    ) -> Self
    where
        Cx: ScopeContext,
        E: ScopedIn<Cx>,
    {
        let on = on.into();
        self.absorb_subqueries(on.subqueries);
        self.join_scoped_expr(cx, side, entity, None, on.node)
    }

    /// [`join_for`](Self::join_for) with runtime values bound inside `on`.
    // [spec:pgorm:req:pipeline-ext.join-for]
    pub fn join_for_with<Cx, E, F>(self, cx: &Cx, side: JoinSide, entity: E, on: F) -> Self
    where
        Cx: ScopeContext,
        E: ScopedIn<Cx>,
        F: for<'brand> FnOnce(&mut Binder<'brand>) -> Expr<'brand>,
    {
        self.join_scoped_impl(cx, side, entity, None, on)
    }

    /// [`join_for`](Self::join_for) reading `entity` under `alias`, qualifying
    /// its active scope and personal-data gate predicates by `alias`.
    // [spec:pgorm:req:pipeline-ext.join-for]
    pub fn join_as_for<Cx, E>(
        mut self,
        cx: &Cx,
        side: JoinSide,
        entity: E,
        alias: impl Into<AliasName>,
        on: impl Into<Expr<'static>>,
    ) -> Self
    where
        Cx: ScopeContext,
        E: ScopedIn<Cx>,
    {
        let on = on.into();
        self.absorb_subqueries(on.subqueries);
        self.join_scoped_expr(cx, side, entity, Some(alias.into()), on.node)
    }

    /// [`join_as_for`](Self::join_as_for) with runtime values bound inside `on`.
    // [spec:pgorm:req:pipeline-ext.join-for]
    pub fn join_as_for_with<Cx, E, F>(
        self,
        cx: &Cx,
        side: JoinSide,
        entity: E,
        alias: impl Into<AliasName>,
        on: F,
    ) -> Self
    where
        Cx: ScopeContext,
        E: ScopedIn<Cx>,
        F: for<'brand> FnOnce(&mut Binder<'brand>) -> Expr<'brand>,
    {
        self.join_scoped_impl(cx, side, entity, Some(alias.into()), on)
    }

    // [spec:pgorm:req:pipeline-ext.join-for]
    fn join_scoped_impl<Cx, E, F>(
        mut self,
        cx: &Cx,
        side: JoinSide,
        entity: E,
        alias: Option<AliasName>,
        on: F,
    ) -> Self
    where
        Cx: ScopeContext,
        E: ScopedIn<Cx>,
        F: for<'brand> FnOnce(&mut Binder<'brand>) -> Expr<'brand>,
    {
        let mut source = entity_source(&entity);
        let qualifier = match &alias {
            Some(alias) => {
                let name = alias.as_str().to_owned();
                source.alias = Some(name.clone());
                name
            }
            None => SqlName::to_string(&*Name::new(E::default())),
        };
        self.purpose
            .record_entity::<E>(cx, alias.map(|a| a.as_str().to_owned()));

        let mut refused = None;
        let (on_node, subqueries) = self.bound(|binder| {
            let mut cond = on(binder);
            if let Some(scopes) = E::scopes() {
                match scopes.piped(cx, qualifier.clone(), binder) {
                    Ok(Some(scope_expr)) => cond = cond.and(scope_expr),
                    Ok(None) => {}
                    Err(err) => {
                        refused = Some(err);
                        return (cond.node, cond.subqueries);
                    }
                }
            }
            match gate_piped::<E>(cx, &qualifier, binder) {
                Ok(Some(gate_expr)) => cond = cond.and(gate_expr),
                Ok(None) => {}
                Err(err) => {
                    refused = Some(err);
                }
            }
            (cond.node, cond.subqueries)
        });
        self.absorb_subqueries(subqueries);
        if let Some(refusal) = refused {
            self.refused.get_or_insert(refusal);
            return self;
        }
        self.join_node(side, source, on_node)
    }

    /// Pre-lowered `join_scoped_impl` variant for [`super::LoopStep`] whose
    /// join condition has already been built against the step's own binder.
    pub(super) fn join_scoped_expr<Cx, E>(
        self,
        cx: &Cx,
        side: JoinSide,
        entity: E,
        alias: Option<AliasName>,
        on_node: super::adapter::PlExpr,
    ) -> Self
    where
        Cx: ScopeContext,
        E: ScopedIn<Cx>,
    {
        self.join_scoped_impl(cx, side, entity, alias, move |_| {
            super::expr::branded(on_node)
        })
    }
}

/// The filter a context's scopes put on a pipeline over `E`, gathered one
/// scope at a time: what the `Entity` derive's pipeline filter writes.
#[doc(hidden)]
pub struct ScopeFilters<'a, 'brand, E> {
    cx: &'a dyn DynScopeContext,
    qualifier: String,
    binder: &'a mut Binder<'brand>,
    filter: Option<Expr<'brand>>,
    entity: PhantomData<fn() -> E>,
}

impl<E> fmt::Debug for ScopeFilters<'_, '_, E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScopeFilters")
            .field("qualifier", &self.qualifier)
            .finish_non_exhaustive()
    }
}

// [spec:pgorm:sem:scope.read]
impl<'a, 'brand, E: Entity> ScopeFilters<'a, 'brand, E> {
    /// No filter yet, over `E` read under `qualifier`.
    pub fn new(
        cx: &'a dyn DynScopeContext,
        qualifier: String,
        binder: &'a mut Binder<'brand>,
    ) -> Self {
        Self {
            cx,
            qualifier,
            binder,
            filter: None,
            entity: PhantomData,
        }
    }

    /// `column == $n`, `$n` bound to the value of `S` the context holds, the
    /// column compared as the entity types it.
    pub fn column<S, C>(mut self, scope: &'static str, column: C) -> Result<Self, ScopeError>
    where
        S: Scope + Into<Value>,
        C: Column,
    {
        if let Held::One(value) = held_by::<S, E>(self.cx, scope)? {
            let bound = self.binder.bind(value.clone().into());
            let compared = entity_column(self.qualifier.clone(), &column).eq(bound);
            self.filter = Some(match self.filter.take() {
                Some(filter) => filter.and(compared),
                None => compared,
            });
        }
        Ok(self)
    }

    /// A scope [`ScopeOn`] writes, whose condition is pgorm-query's and has
    /// no pipeline form: refused where the context holds a value of it.
    pub fn written<S: ScopeOn<E>>(self, scope: &'static str) -> Result<Self, ScopeError> {
        match held_by::<S, E>(self.cx, scope)? {
            Held::One(_) => Err(ScopeError::Unpiped {
                table: E::default().table_name().to_owned(),
                scope,
            }),
            Held::Every => Ok(self),
        }
    }

    /// The filter gathered, `None` where every scope is lifted.
    pub fn finish(self) -> Option<Expr<'brand>> {
        self.filter
    }
}
