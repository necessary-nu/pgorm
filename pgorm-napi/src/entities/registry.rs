//! The build-time collection of an application's concrete registrations,
//! pgorm-bindings' own, refusing as Rust's `RegistrationError`. Its module
//! owns it once installed; JavaScript cannot add a generic instantiation,
//! only use the ones compiled in.

use pgorm::{
    ActiveModelBehavior, DecodeRow, Disjoint, Entity, GraphItem, GraphRow, IntoActiveModel,
    NoContext, OneOf, Scope, ScopedIn, SelectGraph, pgorm_query::ValueType, pipeline::SourceList,
};
use pgorm_bindings::{
    Failure,
    entity::{GraphSlots, SourceTypes},
    scope::Scoping,
};

use crate::connect::DIALECT;

/// Why a registration was refused: a duplicate name or Rust type, a name
/// out of bounds, a graph whose sources are not registered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistrationError(pub String);

impl std::fmt::Display for RegistrationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RegistrationError {}

impl From<Failure> for RegistrationError {
    fn from(failure: Failure) -> Self {
        Self(failure.message().to_owned())
    }
}

/// The concrete Rust entities, graph shapes, source tuples, disjoint enums
/// and one-of enums one native module carries, which JavaScript reaches by
/// name through `entity()`, `graph()`, `pipeline.sources()`,
/// `disjointEntity()` and `oneOfEntity()`.
#[derive(Debug)]
pub struct Registry(pub(crate) pgorm_bindings::entity::Registry);

impl Default for Registry {
    fn default() -> Self {
        Self(pgorm_bindings::entity::Registry::new(DIALECT))
    }
}

impl Registry {
    /// Register an entity's real `Entity`, model, columns and
    /// ActiveModel under `name`, its statements naming `E::default()`'s
    /// table. A name or a Rust type registered twice is refused, and nothing
    /// is added.
    // [spec:pgorm:req:bindings.entities+6]
    // [spec:pgorm:req:napi.application+2]
    pub fn entity<E>(&mut self, name: &str) -> Result<&mut Self, RegistrationError>
    where
        E: Entity + ScopedIn<NoContext> + Send + Sync + 'static,
        E::Model: IntoActiveModel<E::ActiveModel> + Sync + 'static,
        E::ActiveModel: Send + Sync + 'static,
    {
        self.0.entity::<E>(name)?;
        Ok(self)
    }

    /// Register the Rust scope `S`, so a JavaScript value of its kind
    /// becomes one in a context; a scoped entity's scopes are registered
    /// before it, and a scope of a name registered already is refused.
    // [spec:pgorm:req:bindings.scopes-registered]
    pub fn scope<S>(&mut self) -> Result<&mut Self, RegistrationError>
    where
        S: Scope + ValueType + Send + Sync,
    {
        self.0.scope::<S>()?;
        Ok(self)
    }

    /// Register a Rust scope `S` whose JavaScript values convert as `V` and
    /// map into `S` through `make`: for hand-written `ScopeOn` scopes that are
    /// not themselves a column `ValueType`.
    // [spec:pgorm:req:bindings.scopes-registered]
    pub fn scope_with<S, V, F>(&mut self, make: F) -> Result<&mut Self, RegistrationError>
    where
        S: Scope + Send + Sync,
        V: ValueType,
        F: Fn(V) -> Result<S, String> + Send + Sync + 'static,
    {
        self.0.scope_with::<S, V, F>(make)?;
        Ok(self)
    }

    /// Register the scoped entity `E` under `name`: every statement
    /// JavaScript builds on it starts from a `For` form given a context
    /// holding its scopes, and one built without is refused, so it stays
    /// held to them. Its scopes are registered first; an unscoped entity is
    /// registered by `entity`.
    // [spec:pgorm:req:bindings.entities+6]
    // [spec:pgorm:req:bindings.scopes-registered]
    pub fn scoped<E>(&mut self, name: &str) -> Result<&mut Self, RegistrationError>
    where
        E: Entity + ScopedIn<Scoping> + Send + Sync + 'static,
        E::Model: IntoActiveModel<E::ActiveModel> + Sync + 'static,
        E::ActiveModel: ActiveModelBehavior + Send + Sync + 'static,
    {
        self.0.scoped::<E>(name)?;
        Ok(self)
    }

    /// Register a gated entity `E` (unscoped or scoped) under `name`: every
    /// statement JavaScript builds on it starts from a `For` form given a
    /// context holding a processing activity (and each declared scope, if
    /// any). Any scope `E` declares is registered first.
    // [spec:pgorm:req:bindings.personal-gates]
    pub fn gated<E>(&mut self, name: &str) -> Result<&mut Self, RegistrationError>
    where
        E: Entity + ScopedIn<Scoping> + Send + Sync + 'static,
        E::Model: IntoActiveModel<E::ActiveModel> + Sync + 'static,
        E::ActiveModel: ActiveModelBehavior + Send + Sync + 'static,
    {
        self.0.gated::<E>(name)?;
        Ok(self)
    }

    /// Attach the Rust regime facts of `R` derived on an already-registered
    /// entity `E`, so `E`'s `TableShape` carries them into a JavaScript
    /// personal-data inventory.
    // [spec:pgorm:req:bindings.personal-data]
    // [spec:pgorm:req:bindings.personal-regimes]
    pub fn under<E, R>(&mut self) -> Result<&mut Self, RegistrationError>
    where
        E: Entity + 'static,
        R: pgorm::personal::Regimes,
        <E as pgorm::personal::EntityPersonal>::Categories: pgorm::personal::CategoriesUnder<R>,
    {
        self.0.under::<E, R>()?;
        Ok(self)
    }

    /// Register `entity`, an instance of an entity whose names are computed
    /// at run time, under `name`: every statement of the registration names
    /// the instance's table, as Rust's `_in` constructors do. A type may be
    /// registered once for each table its instances name; a name, or a type
    /// and table already registered, is refused, and nothing is added.
    // [spec:pgorm:req:bindings.entities+6]
    pub fn entity_in<E>(&mut self, name: &str, entity: E) -> Result<&mut Self, RegistrationError>
    where
        E: Entity + ScopedIn<NoContext> + Send + Sync + 'static,
        E::Model: IntoActiveModel<E::ActiveModel> + Sync + 'static,
        E::ActiveModel: Send + Sync + 'static,
    {
        self.0.entity_in(name, entity)?;
        Ok(self)
    }

    /// Register a `SelectGraph` shape and the factory that builds it. The
    /// factory receives one alias per joined slot, in tuple order, and must
    /// join each slot under its alias; every source entity is registered
    /// first. For a graph whose root or any slot is scoped, register it with
    /// `graph_for`.
    // [spec:pgorm:req:bindings.entity-graphs+5]
    pub fn graph<E, S, Build>(
        &mut self,
        name: &str,
        build: Build,
    ) -> Result<&mut Self, RegistrationError>
    where
        E: Entity + ScopedIn<NoContext> + Send + Sync + 'static,
        S: GraphSlots<E>,
        GraphRow<E, S>: DecodeRow + Send + Sync + 'static,
        GraphItem<E, S>: Send + 'static,
        Build: Fn(&[String]) -> SelectGraph<E, S> + Send + Sync + 'static,
    {
        self.0.graph(name, build)?;
        Ok(self)
    }

    /// Register a scoped `SelectGraph` shape whose factory builds under a
    /// [`Scoping`] context: `build(cx, aliases)` starts from `E::graph_for(cx)`
    /// and joins each slot under its alias. Register every source entity and
    /// its scopes first.
    // [spec:pgorm:req:bindings.entity-graphs+5]
    // [spec:pgorm:req:bindings.scopes-registered]
    pub fn graph_for<E, S, Build>(
        &mut self,
        name: &str,
        build: Build,
    ) -> Result<&mut Self, RegistrationError>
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
        self.0.graph_for(name, build)?;
        Ok(self)
    }

    /// Register a tuple of one to six entity types a pipeline's
    /// `select_sources` decodes rows as, each entity registered first.
    // [spec:pgorm:req:bindings.pipeline-sources+3]
    pub fn sources<T: SourceTypes>(&mut self, name: &str) -> Result<&mut Self, RegistrationError>
    where
        <T::Selection as SourceList>::Row: Send,
    {
        self.0.sources::<T>(name)?;
        Ok(self)
    }

    /// Register the `#[derive(Disjoint)]` enum `D` under `name`, its base and
    /// each kind's entity registered before it. A name or an enum registered
    /// twice, an entity not registered, and a declaration `check_disjoint`
    /// refuses are each refused, and nothing is added. An unkinded enum
    /// registers the same way and is read-only: its shape refuses every
    /// write and its schema.
    // [spec:pgorm:req:bindings.disjoint+2]
    // [spec:pgorm:req:bindings.disjoint-unkinded]
    pub fn disjoint<D: Disjoint + 'static>(
        &mut self,
        name: &str,
    ) -> Result<&mut Self, RegistrationError> {
        self.0.disjoint::<D>(name)?;
        Ok(self)
    }

    /// Register the `#[derive(OneOf)]` enum `O` under `name`, its entity and
    /// each target's registered before it. A name or an enum registered
    /// twice, and an entity not registered, are each refused, and nothing is
    /// added.
    // [spec:pgorm:req:bindings.one-of+1]
    pub fn one_of<O: OneOf>(&mut self, name: &str) -> Result<&mut Self, RegistrationError> {
        self.0.one_of::<O>(name)?;
        Ok(self)
    }
}
