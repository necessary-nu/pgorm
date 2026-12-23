//! The build-time collection of an application's concrete registrations,
//! pgorm-bindings' own, refusing as a `ConstructionError`, and the module
//! functions Python finds them by. A module owns the installed registry;
//! Python cannot add a generic instantiation, only use the ones compiled in.

use pgorm::{
    ActiveModelBehavior, DecodeRow, Disjoint, Entity, GraphItem, GraphRow, IntoActiveModel,
    NoContext, OneOf, Scope, ScopedIn, SelectGraph, pgorm_query::ValueType, pipeline::SourceList,
};
use pgorm_bindings::{
    entity::{GraphSlots, SourceTypes},
    scope::Scoping,
};
use pyo3::prelude::*;

use super::PyEntity;
use crate::{UnsupportedCapabilityError, config::DIALECT, errors::Raise};

/// The concrete Rust entities, graph shapes, source tuples, disjoint enums
/// and one-of enums one native module carries, which Python reaches by
/// name.
#[derive(Debug)]
pub struct Registry(pub(crate) pgorm_bindings::entity::Registry);

impl Default for Registry {
    fn default() -> Self {
        Self(pgorm_bindings::entity::Registry::new(DIALECT))
    }
}

impl Registry {
    /// Register the real entity, model, columns and ActiveModel implementation.
    /// Duplicate names or duplicate Rust entity types are rejected atomically.
    /// Its statements name `E::default()`'s table. A scoped entity is
    /// registered by `scoped`.
    // [spec:pgorm:req:bindings.entities+6]
    pub fn entity<E>(&mut self, name: &str) -> PyResult<&mut Self>
    where
        E: Entity + ScopedIn<NoContext> + Send + Sync + 'static,
        E::Model: IntoActiveModel<E::ActiveModel> + Sync + 'static,
        E::ActiveModel: Send + Sync + 'static,
    {
        self.0.entity::<E>(name).py()?;
        Ok(self)
    }

    /// Register the Rust scope `S`, so a Python value of its kind becomes
    /// one in a context: a scoped entity's scopes are registered before it.
    /// A scope of its name registered already is a `ConstructionError`.
    // [spec:pgorm:req:bindings.scopes-registered]
    pub fn scope<S>(&mut self) -> PyResult<&mut Self>
    where
        S: Scope + ValueType + Send + Sync,
    {
        self.0.scope::<S>().py()?;
        Ok(self)
    }

    /// Register a Rust scope `S` whose Python values convert as `V` and map
    /// into `S` through `make`: for hand-written `ScopeOn` scopes that are not
    /// themselves a column `ValueType`.
    // [spec:pgorm:req:bindings.scopes-registered]
    pub fn scope_with<S, V, F>(&mut self, make: F) -> PyResult<&mut Self>
    where
        S: Scope + Send + Sync,
        V: ValueType,
        F: Fn(V) -> Result<S, String> + Send + Sync + 'static,
    {
        self.0.scope_with::<S, V, F>(make).py()?;
        Ok(self)
    }

    /// Register the scoped entity `E`: every statement Python builds on it
    /// starts from a `_for` form given a context holding its scopes, and one
    /// built without is refused, so it stays held to them. Each of its
    /// scopes is registered first; an unscoped entity is registered by
    /// `entity`.
    // [spec:pgorm:req:bindings.entities+6]
    // [spec:pgorm:req:bindings.scopes-registered]
    pub fn scoped<E>(&mut self, name: &str) -> PyResult<&mut Self>
    where
        E: Entity + ScopedIn<Scoping> + Send + Sync + 'static,
        E::Model: IntoActiveModel<E::ActiveModel> + Sync + 'static,
        E::ActiveModel: ActiveModelBehavior + Send + Sync + 'static,
    {
        self.0.scoped::<E>(name).py()?;
        Ok(self)
    }

    /// Register the gated personal-data entity `E`: every statement Python
    /// builds on it starts from a `_for` form carrying its activity (and any
    /// scopes). Register any scopes first.
    // [spec:pgorm:req:bindings.personal-gates]
    // [spec:pgorm:req:python.personal-data]
    pub fn gated<E>(&mut self, name: &str) -> PyResult<&mut Self>
    where
        E: Entity + ScopedIn<Scoping> + Send + Sync + 'static,
        E::Model: IntoActiveModel<E::ActiveModel> + Sync + 'static,
        E::ActiveModel: ActiveModelBehavior + Send + Sync + 'static,
    {
        self.0.gated::<E>(name).py()?;
        Ok(self)
    }

    /// Attach the Rust regime facts of `R` (e.g. `(Gdpr,)`) derived on an
    /// already-registered entity `E`, so `E`'s `TableShape` carries those
    /// regime facts into Python's `pgorm.personal.Inventory`.
    // [spec:pgorm:req:bindings.personal-data]
    // [spec:pgorm:req:bindings.personal-regimes]
    // [spec:pgorm:req:python.personal-data]
    pub fn under<E, R>(&mut self) -> PyResult<&mut Self>
    where
        E: Entity + 'static,
        R: pgorm::personal::Regimes,
        <E as pgorm::personal::EntityPersonal>::Categories: pgorm::personal::CategoriesUnder<R>,
    {
        self.0.under::<E, R>().py()?;
        Ok(self)
    }

    /// Register `entity`, an instance of an entity whose names are computed
    /// at run time, under `name`: every statement of the registration names
    /// the instance's table, as Rust's `_in` constructors do. A type may be
    /// registered once for each table its instances name; a name, or a type
    /// and table already registered, is rejected atomically.
    // [spec:pgorm:req:bindings.entities+6]
    pub fn entity_in<E>(&mut self, name: &str, entity: E) -> PyResult<&mut Self>
    where
        E: Entity + ScopedIn<NoContext> + Send + Sync + 'static,
        E::Model: IntoActiveModel<E::ActiveModel> + Sync + 'static,
        E::ActiveModel: Send + Sync + 'static,
    {
        self.0.entity_in(name, entity).py()?;
        Ok(self)
    }

    /// Register a concrete SelectGraph shape and its application join factory.
    /// The factory receives one validated alias for each declared joined slot,
    /// in tuple order, and must use those aliases in the corresponding joins.
    /// Register every source entity first. Python can vary aliases and builder
    /// operations but cannot change this Rust tuple's entity or slot types.
    /// For a graph whose root or any slot is scoped, register it with
    /// `graph_for`.
    // [spec:pgorm:req:bindings.entity-graphs+5]
    pub fn graph<E, S, Build>(&mut self, name: &str, build: Build) -> PyResult<&mut Self>
    where
        E: Entity + ScopedIn<NoContext> + Send + Sync + 'static,
        S: GraphSlots<E>,
        GraphRow<E, S>: DecodeRow + Send + Sync + 'static,
        GraphItem<E, S>: Send + 'static,
        Build: Fn(&[String]) -> SelectGraph<E, S> + Send + Sync + 'static,
    {
        self.0.graph(name, build).py()?;
        Ok(self)
    }

    /// Register a scoped SelectGraph shape whose factory builds under a
    /// [`Scoping`] context: `build(cx, aliases)` starts from `E::graph_for(cx)`
    /// and joins each slot under its alias. Register every source entity and
    /// its scopes first.
    // [spec:pgorm:req:bindings.entity-graphs+5]
    // [spec:pgorm:req:bindings.scopes-registered]
    pub fn graph_for<E, S, Build>(&mut self, name: &str, build: Build) -> PyResult<&mut Self>
    where
        E: Entity + ScopedIn<Scoping> + Send + Sync + 'static,
        S: GraphSlots<E>,
        GraphRow<E, S>: DecodeRow + Send + Sync + 'static,
        GraphItem<E, S>: Send + 'static,
        Build: Fn(&Scoping, &[String]) -> SelectGraph<E, S, pgorm::query::Unsliced, Scoping>
            + Send
            + Sync
            + 'static,
    {
        self.0.graph_for(name, build).py()?;
        Ok(self)
    }

    /// Register a concrete tuple of one to six entity types for select_sources.
    /// Register each entity first; Python cannot invent Rust source types.
    // [spec:pgorm:req:bindings.pipeline-sources+3]
    pub fn sources<T: SourceTypes>(&mut self, name: &str) -> PyResult<&mut Self>
    where
        <T::Selection as SourceList>::Row: Send,
    {
        self.0.sources::<T>(name).py()?;
        Ok(self)
    }

    /// Register the `#[derive(Disjoint)]` enum `D` under `name`, its base and
    /// each kind's entity registered before it. A name or an enum registered
    /// twice, an entity not registered, and a declaration `check_disjoint`
    /// refuses are each a `ConstructionError` raised as it is registered. An
    /// unkinded enum registers the same way and is read-only: its shape
    /// refuses every write and its schema.
    // [spec:pgorm:req:bindings.disjoint+2]
    // [spec:pgorm:req:bindings.disjoint-unkinded]
    pub fn disjoint<D: Disjoint + 'static>(&mut self, name: &str) -> PyResult<&mut Self> {
        self.0.disjoint::<D>(name).py()?;
        Ok(self)
    }

    /// Register the `#[derive(OneOf)]` enum `O` under `name`, its entity and
    /// each target's registered before it. A name or an enum registered
    /// twice, and an entity not registered, are each a `ConstructionError`
    /// raised as it is registered.
    // [spec:pgorm:req:bindings.one-of+1]
    pub fn one_of<O: OneOf>(&mut self, name: &str) -> PyResult<&mut Self> {
        self.0.one_of::<O>(name).py()?;
        Ok(self)
    }

    pub(crate) fn describe(&self) -> Vec<serde_json::Value> {
        self.0
            .entities()
            .values()
            .map(|entity| entity.info().describe(DIALECT))
            .collect()
    }
}

#[derive(Debug)]
#[pyclass(name = "_Registry", module = "pgorm._native", frozen)]
pub(crate) struct NativeRegistry(pub(crate) Registry);

/// The registry `module` installed.
pub(crate) fn installed<'py>(
    module: &Bound<'py, PyModule>,
) -> PyResult<PyRef<'py, NativeRegistry>> {
    module
        .getattr("_registry")?
        .extract::<PyRef<'_, NativeRegistry>>()
        .map_err(Into::into)
}

/// The names the module registers of one kind, entities, graph shapes or
/// source tuples, in order.
fn names(
    module: &Bound<'_, PyModule>,
    kind: impl Fn(&pgorm_bindings::entity::Registry) -> Vec<String>,
) -> PyResult<Vec<String>> {
    Ok(kind(&installed(module)?.0.0))
}

/// `entities()`: the names of the entities this module registers.
// [spec:pgorm:req:bindings.entities+6]
#[pyfunction(pass_module)]
pub(crate) fn entities(module: &Bound<'_, PyModule>) -> PyResult<Vec<String>> {
    names(module, |registry| {
        registry.entities().keys().cloned().collect()
    })
}

/// `graphs()`: the names of the graph shapes this module registers.
// [spec:pgorm:req:bindings.entities+6]
#[pyfunction(pass_module)]
pub(crate) fn graphs(module: &Bound<'_, PyModule>) -> PyResult<Vec<String>> {
    names(module, |registry| {
        registry.graphs().keys().cloned().collect()
    })
}

/// `pipeline.source_tuples()`: the names of the source tuples this module
/// registers.
// [spec:pgorm:req:bindings.entities+6]
#[pyfunction(pass_module)]
pub(crate) fn pipeline_source_tuples(module: &Bound<'_, PyModule>) -> PyResult<Vec<String>> {
    names(module, |registry| {
        registry.source_tuples().keys().cloned().collect()
    })
}

#[pyfunction(pass_module)]
pub(crate) fn entity(module: &Bound<'_, PyModule>, name: &str) -> PyResult<PyEntity> {
    installed(module)?
        .0
        .0
        .entities()
        .get(name)
        .cloned()
        .map(|backend| PyEntity { backend })
        .ok_or_else(|| {
            UnsupportedCapabilityError::new_err("entity is not registered in this native build")
        })
}
