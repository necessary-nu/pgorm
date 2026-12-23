//! The build-time collection of an application's concrete registrations.
//! Its module owns it once installed; a program cannot add a generic
//! instantiation, only use the ones compiled in.

use std::{
    any::TypeId,
    collections::{BTreeMap, HashMap, HashSet},
    marker::PhantomData,
    sync::Arc,
};

use pgorm::{
    ActiveModelBehavior, DecodeRow, Entity, GraphItem, GraphRow, IntoActiveModel, Scope,
    SelectGraph, pgorm_query::ValueType, pipeline::SourceList,
};
use pgorm::{NoContext, ScopedIn};

use super::{
    EntityAdapter, EntityBackend, EntityInfo,
    disjoint::DisjointCore,
    graph::{GraphBackend, GraphFactory, GraphInfo, GraphSlots, ScopedGraphFactory},
    one_of::OneOfCore,
    reach::{Instance, Reach, Typed},
    registration_name,
    sources::{SourceTypes, SourcesBackend, SourcesFactory, SourcesInfo},
};
use crate::{
    Dialect, Failure,
    scope::{RegisteredScope, ScopeList, Scoping},
};

/// The concrete Rust entities, graph shapes, source tuples, disjoint enums
/// and one-of enums one native module carries, which a program reaches by
/// name.
#[derive(Debug)]
pub struct Registry {
    dialect: Dialect,
    entities: BTreeMap<String, Arc<dyn EntityBackend>>,
    /// The first registration of each Rust entity type, which a graph or a
    /// source tuple over the type reads its metadata from.
    types: HashMap<TypeId, String>,
    /// Every registered type with the table its instance names, so one table
    /// is not registered twice under one type.
    tables: HashSet<(TypeId, Option<String>, String)>,
    graphs: BTreeMap<String, Arc<dyn GraphBackend>>,
    sources: BTreeMap<String, Arc<dyn SourcesBackend>>,
    pub(super) disjoints: BTreeMap<String, Arc<DisjointCore>>,
    pub(super) one_ofs: BTreeMap<String, Arc<OneOfCore>>,
    scopes: ScopeList,
}

impl Registry {
    /// An empty registry of the binding `dialect` names, whose descriptions
    /// and refusals it spells.
    pub fn new(dialect: Dialect) -> Self {
        Self {
            dialect,
            entities: BTreeMap::new(),
            types: HashMap::new(),
            tables: HashSet::new(),
            graphs: BTreeMap::new(),
            sources: BTreeMap::new(),
            disjoints: BTreeMap::new(),
            one_ofs: BTreeMap::new(),
            scopes: ScopeList::default(),
        }
    }

    /// The binding whose spelling the registry's refusals and descriptions
    /// take.
    pub fn dialect(&self) -> Dialect {
        self.dialect
    }

    /// Register the Rust scope `S`, so a program's value of its kind becomes
    /// one and a registered entity scoped by it can be registered: a scope
    /// of its name already registered is refused, since a program's context
    /// names its scopes by name.
    // [spec:pgorm:req:bindings.scopes-registered]
    pub fn scope<S>(&mut self) -> Result<(), Failure>
    where
        S: Scope + ValueType + Send + Sync,
    {
        self.scopes.add(RegisteredScope::of::<S>())
    }

    /// Register a Rust scope `S` whose binding values convert as `V` and map
    /// into `S` through `make`: for hand-written `ScopeOn` scopes that are not
    /// themselves a column `ValueType`.
    // [spec:pgorm:req:bindings.scopes-registered]
    pub fn scope_with<S, V, F>(&mut self, make: F) -> Result<(), Failure>
    where
        S: Scope + Send + Sync,
        V: ValueType,
        F: Fn(V) -> Result<S, String> + Send + Sync + 'static,
    {
        self.scopes.add(RegisteredScope::with::<S, V, F>(make))
    }

    /// Register the scoped entity `E` under `name`, its `Default` names
    /// read: every statement of the registration starts from a `_for` form
    /// under the context the program gives it, and one given none is
    /// refused, so the entity stays held to its scopes (and activity if
    /// gated). Each scope it declares is registered first; an unscoped,
    /// ungated entity is registered by [`entity`](Self::entity) and an
    /// unscoped gated entity by [`gated`](Self::gated). A name, or a type and
    /// table already registered, is refused, and nothing is added.
    // [spec:pgorm:req:bindings.entities+6]
    // [spec:pgorm:req:bindings.scopes-registered]
    // [spec:pgorm:req:bindings.personal-gates]
    // [spec:pgorm:req:scope.compile+1]
    pub fn scoped<E>(&mut self, name: &str) -> Result<(), Failure>
    where
        E: Entity + ScopedIn<Scoping> + Send + Sync + 'static,
        E::Model: IntoActiveModel<E::ActiveModel> + Sync + 'static,
        E::ActiveModel: ActiveModelBehavior + Send + Sync + 'static,
    {
        if E::scopes().is_none() {
            return Err(Failure::Construction(format!(
                "{name:?} declares no scope: register it with entity"
            )));
        }
        self.check_scopes_registered::<E>(name)?;
        self.add::<E, Typed>(name, Typed)
    }

    /// Register a gated entity `E` (unscoped or scoped) under `name`, its
    /// `Default` names read: every statement of the registration starts from
    /// a `_for` form under a context holding an activity (and each declared
    /// scope, if any). Any scope `E` declares must be registered first.
    // [spec:pgorm:req:bindings.personal-gates]
    pub fn gated<E>(&mut self, name: &str) -> Result<(), Failure>
    where
        E: Entity + ScopedIn<Scoping> + Send + Sync + 'static,
        E::Model: IntoActiveModel<E::ActiveModel> + Sync + 'static,
        E::ActiveModel: ActiveModelBehavior + Send + Sync + 'static,
    {
        let is_gated =
            pgorm::personal::ShapeGate::of_entity::<E>().is_some_and(|gate| gate.is_gated());
        if !is_gated {
            return Err(Failure::Construction(format!(
                "{name:?} is not gated: register it with entity or scoped"
            )));
        }
        if E::scopes().is_some() {
            self.check_scopes_registered::<E>(name)?;
        }
        self.add::<E, Typed>(name, Typed)
    }

    /// Attach the Rust regime facts of `R` (e.g. `(Gdpr,)`, `(Gdpr, Ccpa)`)
    /// derived on an already-registered entity `E`, so `E`'s `TableShape`
    /// carries those regime facts into a binding's personal-data inventory.
    // [spec:pgorm:req:bindings.personal-data]
    // [spec:pgorm:req:bindings.personal-regimes]
    pub fn under<E, R>(&mut self) -> Result<(), Failure>
    where
        E: Entity + 'static,
        R: pgorm::personal::Regimes,
        <E as pgorm::personal::EntityPersonal>::Categories: pgorm::personal::CategoriesUnder<R>,
    {
        let backend = self.backend::<E>("attaching regime facts")?;
        backend
            .info()
            .add_regime_filler(pgorm::personal::fill_regime_facts::<E, R>);
        Ok(())
    }

    fn check_scopes_registered<E: Entity>(&self, name: &str) -> Result<(), Failure> {
        let known = self.scopes.get();
        let shape = pgorm::TableShape::of_entity(E::default());
        for declared in shape.scopes() {
            let id = declared.scope();
            if known.iter().any(|scope| scope.type_id() == id.type_id()) {
                continue;
            }
            if let Some(other) = known.iter().find(|scope| scope.name == id.name()) {
                return Err(Failure::Construction(format!(
                    "register the scope `{}` before {name:?}, which it scopes: `{}` is registered as a different Rust type ({})",
                    id.name(),
                    other.name,
                    other.column.rust_type.unwrap_or(other.name),
                )));
            }
            return Err(Failure::Construction(format!(
                "register the scope `{}` before {name:?}, which it scopes",
                id.name(),
            )));
        }
        Ok(())
    }

    /// Register the unscoped, ungated entity `E` under `name`: every
    /// statement of the registration names `E::default()`'s table.
    // [spec:pgorm:req:bindings.entities+6]
    // [spec:pgorm:req:scope.compile+1]
    pub fn entity<E>(&mut self, name: &str) -> Result<(), Failure>
    where
        E: Entity + ScopedIn<NoContext> + Send + Sync + 'static,
        E::Model: IntoActiveModel<E::ActiveModel> + Sync + 'static,
        E::ActiveModel: Send + Sync + 'static,
    {
        self.entity_in(name, E::default())
    }

    /// Register `entity`, an instance of an entity whose names may be
    /// computed at run time, under `name`: every statement of the
    /// registration names the instance's table, as Rust's `_in` constructors
    /// do, which take no context, so the entity is unscoped. A type may be
    /// registered once for each table its instances name; a name, or a type
    /// and table already registered, is refused, and nothing is added.
    // [spec:pgorm:req:bindings.entities+6]
    // [spec:pgorm:req:scope.compile+1]
    pub fn entity_in<E>(&mut self, name: &str, entity: E) -> Result<(), Failure>
    where
        E: Entity + ScopedIn<NoContext> + Send + Sync + 'static,
        E::Model: IntoActiveModel<E::ActiveModel> + Sync + 'static,
        E::ActiveModel: Send + Sync + 'static,
    {
        self.add(name, Instance(entity))
    }

    /// Register the entity `reach` reaches under `name`.
    fn add<E, R>(&mut self, name: &str, reach: R) -> Result<(), Failure>
    where
        E: Entity + Send + Sync + 'static,
        E::Model: IntoActiveModel<E::ActiveModel> + Sync + 'static,
        E::ActiveModel: Send + Sync + 'static,
        R: Reach<E>,
    {
        let entity = reach.entity();
        let table = (
            TypeId::of::<E>(),
            entity.schema_name().map(str::to_owned),
            entity.table_name().to_owned(),
        );
        if self.entities.contains_key(name) || self.tables.contains(&table) {
            return Err(Failure::Construction(format!(
                "{name:?} or its Rust entity is already registered"
            )));
        }
        let reach: Arc<dyn Reach<E>> = Arc::new(reach);
        let info = Arc::new(EntityInfo::reached(
            name,
            reach.clone(),
            self.scopes.clone(),
        )?);
        self.entities.insert(
            name.to_owned(),
            Arc::new(EntityAdapter::<E> { info, reach }),
        );
        self.types
            .entry(TypeId::of::<E>())
            .or_insert_with(|| name.to_owned());
        self.tables.insert(table);
        Ok(())
    }

    /// Register a `SelectGraph` shape and the factory that builds it. The
    /// factory receives one alias per joined slot, in tuple order, and must
    /// join each slot under its alias; every source entity is registered
    /// first. For a graph whose root or any slot is scoped, register it with
    /// [`graph_for`](Self::graph_for).
    // [spec:pgorm:req:bindings.entity-graphs+5]
    pub fn graph<E, S, Build>(&mut self, name: &str, build: Build) -> Result<(), Failure>
    where
        E: Entity + ScopedIn<NoContext> + Send + Sync + 'static,
        S: GraphSlots<E>,
        GraphRow<E, S>: DecodeRow + Send + Sync + 'static,
        GraphItem<E, S>: Send + 'static,
        Build: Fn(&[String]) -> SelectGraph<E, S> + Send + Sync + 'static,
    {
        registration_name(name)?;
        if self.graphs.contains_key(name) {
            return Err(Failure::Construction(format!(
                "the graph {name:?} is already registered"
            )));
        }
        let bindings = S::bindings(self)?;
        let entities: Vec<&EntityInfo> = bindings
            .sources
            .iter()
            .map(|source| source.entity.as_ref())
            .collect();
        let scoped = crate::scope::combined_scope_names(&entities);
        if !scoped.is_empty() {
            return Err(Failure::Construction(format!(
                "{name:?} includes a scoped entity ({}): register it with graph_for",
                scoped.join(", ")
            )));
        }
        let info = Arc::new(GraphInfo {
            name: name.to_owned(),
            shape: std::any::type_name::<SelectGraph<E, S>>(),
            bindings,
            dialect: self.dialect,
        });
        self.graphs.insert(
            name.to_owned(),
            Arc::new(GraphFactory::<E, S, Build> {
                info,
                build,
                marker: PhantomData,
            }),
        );
        Ok(())
    }

    /// Register a scoped `SelectGraph` shape and the factory that builds it
    /// under a [`Scoping`] context: `build(cx, aliases)` starts from
    /// `E::graph_for(cx)` and joins each slot under its alias. Every source
    /// entity (and its scopes) is registered first.
    // [spec:pgorm:req:bindings.entity-graphs+5]
    // [spec:pgorm:req:bindings.scopes-registered]
    pub fn graph_for<E, S, Build>(&mut self, name: &str, build: Build) -> Result<(), Failure>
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
        registration_name(name)?;
        if self.graphs.contains_key(name) {
            return Err(Failure::Construction(format!(
                "the graph {name:?} is already registered"
            )));
        }
        let info = Arc::new(GraphInfo {
            name: name.to_owned(),
            shape: std::any::type_name::<SelectGraph<E, S, pgorm::query::Unsliced, Scoping>>(),
            bindings: S::bindings(self)?,
            dialect: self.dialect,
        });
        self.graphs.insert(
            name.to_owned(),
            Arc::new(ScopedGraphFactory::<E, S, Build> {
                info,
                build,
                marker: PhantomData,
            }),
        );
        Ok(())
    }

    /// Register a tuple of one to six entity types a pipeline's
    /// `select_sources` decodes rows as, each entity registered first.
    // [spec:pgorm:req:bindings.pipeline-sources+3]
    pub fn sources<T: SourceTypes>(&mut self, name: &str) -> Result<(), Failure>
    where
        <T::Selection as SourceList>::Row: Send,
    {
        registration_name(name)?;
        if self.sources.contains_key(name) {
            return Err(Failure::Construction(format!(
                "the source tuple {name:?} is already registered"
            )));
        }
        let info = Arc::new(SourcesInfo {
            name: name.to_owned(),
            shape: std::any::type_name::<T>(),
            bindings: T::bindings(self)?,
            dialect: self.dialect,
        });
        self.sources.insert(
            name.to_owned(),
            Arc::new(SourcesFactory::<T> {
                info,
                marker: PhantomData,
            }),
        );
        Ok(())
    }

    /// Every registered scope known to this registry.
    pub fn scope_list(&self) -> ScopeList {
        self.scopes.clone()
    }

    /// Every registered entity, by the name it is registered under.
    pub fn entities(&self) -> &BTreeMap<String, Arc<dyn EntityBackend>> {
        &self.entities
    }

    /// Every registered graph shape, by name.
    pub fn graphs(&self) -> &BTreeMap<String, Arc<dyn GraphBackend>> {
        &self.graphs
    }

    /// Every registered source tuple, by name.
    pub fn source_tuples(&self) -> &BTreeMap<String, Arc<dyn SourcesBackend>> {
        &self.sources
    }

    /// Every registered disjoint enum, by name.
    pub fn disjoints(&self) -> &BTreeMap<String, Arc<DisjointCore>> {
        &self.disjoints
    }

    /// Every registered one-of reference, by name.
    pub fn one_ofs(&self) -> &BTreeMap<String, Arc<OneOfCore>> {
        &self.one_ofs
    }

    /// The registered entity whose Rust type is `entity`, its first
    /// registration.
    pub fn backend_of(&self, entity: TypeId) -> Option<Arc<dyn EntityBackend>> {
        self.types
            .get(&entity)
            .and_then(|name| self.entities.get(name))
            .cloned()
    }

    /// The registered entity `E`, refused as one a registration over it
    /// (`over`, "a graph or source tuple of it") needs first.
    pub(super) fn backend<E: Entity + 'static>(
        &self,
        over: &str,
    ) -> Result<Arc<dyn EntityBackend>, Failure> {
        self.backend_of(TypeId::of::<E>()).ok_or_else(|| {
            Failure::Construction(format!(
                "register the entity {} before {over}",
                std::any::type_name::<E>()
            ))
        })
    }

    /// The registration of `E`, which a graph's or a source tuple's sources
    /// name.
    pub fn registered<E: Entity + 'static>(&self) -> Result<Arc<EntityInfo>, Failure> {
        self.backend::<E>("a graph or source tuple of it")
            .map(|entity| entity.info().clone())
    }
}

#[cfg(test)]
mod tests {
    use pgorm::Entity;

    use super::*;

    mod widget {
        use pgorm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, Eq, Entity)]
        #[pgorm(table_name = "widgets", schema_name = "app")]
        pub struct Model {
            #[pgorm(primary_key, auto_increment = false)]
            pub id: i32,
            pub label: Option<String>,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {}
    }

    mod first {
        use pgorm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, Eq, Entity)]
        #[pgorm(table_name = "g1")]
        pub struct Model {
            #[pgorm(primary_key, auto_increment = false)]
            pub id: i32,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {}
    }

    mod gadget {
        use pgorm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, Eq, Entity)]
        #[pgorm(table_name = "gadgets")]
        pub struct Model {
            #[pgorm(primary_key, auto_increment = false)]
            pub id: i64,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {}
    }

    mod scoped {
        use pgorm::entity::prelude::*;

        #[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Scope)]
        pub struct CompanyId(pub i64);

        pub mod company {
            use super::CompanyId;
            use pgorm::entity::prelude::*;

            #[derive(Clone, Debug, PartialEq, Eq, Entity)]
            #[pgorm(table_name = "company")]
            pub struct Model {
                #[pgorm(primary_key, auto_increment = false, scope)]
                pub id: CompanyId,
                pub name: String,
            }

            #[derive(Copy, Clone, Debug, Relation)]
            pub enum Relation {}
        }

        pub mod site {
            use pgorm::entity::prelude::*;

            #[derive(Clone, Debug, PartialEq, Eq, Entity)]
            #[pgorm(table_name = "site")]
            pub struct Model {
                #[pgorm(primary_key, auto_increment = false)]
                pub id: i64,
                pub company_id: i64,
            }

            #[derive(Copy, Clone, Debug, Relation)]
            pub enum Relation {
                #[pgorm(
                    belongs_to = super::company::Entity,
                    from = Column::CompanyId,
                    to = super::company::Column::Id
                )]
                Company,
            }
        }

        pub mod note {
            use super::CompanyId;
            use pgorm::entity::prelude::*;

            #[derive(Clone, Debug, PartialEq, Eq, Entity)]
            #[pgorm(table_name = "note")]
            pub struct Model {
                #[pgorm(primary_key, auto_increment = false)]
                pub id: i64,
                #[pgorm(scope)]
                pub company_id: CompanyId,
                pub body: String,
            }

            #[derive(Copy, Clone, Debug, Relation)]
            pub enum Relation {}
        }

        pub mod other {
            use pgorm::entity::prelude::*;

            #[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Scope)]
            pub struct CompanyId(pub i64);

            pub mod item {
                use super::CompanyId;
                use pgorm::entity::prelude::*;

                #[derive(Clone, Debug, PartialEq, Eq, Entity)]
                #[pgorm(table_name = "other_item")]
                pub struct Model {
                    #[pgorm(primary_key, auto_increment = false)]
                    pub id: i64,
                    #[pgorm(scope)]
                    pub company_id: CompanyId,
                }

                #[derive(Copy, Clone, Debug, Relation)]
                pub enum Relation {}
            }
        }
    }

    #[test]
    fn scopes_match_by_type_and_refuse_updates() -> Result<(), String> {
        use crate::scope::{Context, Holding};
        use pgorm::pgorm_query::{OnConflict, Value};

        struct Outcome {
            setup_err: Option<String>,
            dup: String,
            mismatch: String,
            gated: String,
            scoping_ok: bool,
            active_err: String,
            ok_active: bool,
            bulk_err: String,
            ok_bulk: bool,
            pk_active: bool,
            pk_bulk_err: String,
            upsert_err: String,
        }

        fn produce() -> Outcome {
            let run = || -> Result<Outcome, Failure> {
                let mut registry = Registry::new(Dialect::Python);
                registry.scope::<scoped::CompanyId>()?;
                let dup = registry
                    .scope::<scoped::other::CompanyId>()
                    .err()
                    .map(|e| e.message().to_owned())
                    .unwrap_or_default();
                let mismatch = registry
                    .scoped::<scoped::other::item::Entity>("app.OtherItem")
                    .err()
                    .map(|e| e.message().to_owned())
                    .unwrap_or_default();
                let gated = registry
                    .gated::<scoped::note::Entity>("app.NotGated")
                    .err()
                    .map(|e| e.message().to_owned())
                    .unwrap_or_default();
                registry.scoped::<scoped::company::Entity>("app.Company")?;
                registry.scoped::<scoped::note::Entity>("app.Note")?;

                let note = registry.entities()["app.Note"].clone();
                let cx = Context::new(
                    "CompanyId",
                    vec![("CompanyId".to_owned(), Holding::One(Value::from(1i64)))],
                )?;
                let scoping_ok = note.info().scoping(Some(&cx), Dialect::Python).is_ok();
                let bad_active = note
                    .active()
                    .set("id", Value::from(1i64))?
                    .set("company_id", Value::from(2i64))?;
                let active_err = note
                    .info()
                    .check_update_active(&bad_active)
                    .err()
                    .map(|e| e.message().to_owned())
                    .unwrap_or_default();
                let ok_active = note
                    .info()
                    .check_update_active(
                        &note
                            .active()
                            .set("id", Value::from(1i64))?
                            .set("body", Value::from("edited"))?,
                    )
                    .is_ok();
                let bulk_err = note
                    .info()
                    .check_update_column("company_id")
                    .err()
                    .map(|e| e.message().to_owned())
                    .unwrap_or_default();
                let ok_bulk = note.info().check_update_column("body").is_ok();
                let company = registry.entities()["app.Company"].clone();
                let pk_active = company
                    .info()
                    .check_update_active(
                        &company
                            .active()
                            .set("id", Value::from(7i64))?
                            .set("name", Value::from("Acme"))?,
                    )
                    .is_ok();
                let pk_bulk_err = company
                    .info()
                    .check_update_column("id")
                    .err()
                    .map(|e| e.message().to_owned())
                    .unwrap_or_default();
                let conflict: OnConflict = OnConflict::column(pgorm::alias("id"))
                    .update_column(pgorm::alias("company_id"))
                    .into();
                let upsert_err = note
                    .info()
                    .check_upsert(&conflict)
                    .err()
                    .map(|e| e.message().to_owned())
                    .unwrap_or_default();
                Ok(Outcome {
                    setup_err: None,
                    dup,
                    mismatch,
                    gated,
                    scoping_ok,
                    active_err,
                    ok_active,
                    bulk_err,
                    ok_bulk,
                    pk_active,
                    pk_bulk_err,
                    upsert_err,
                })
            };
            run().unwrap_or_else(|e| Outcome {
                setup_err: Some(e.message().to_owned()),
                dup: String::new(),
                mismatch: String::new(),
                gated: String::new(),
                scoping_ok: false,
                active_err: String::new(),
                ok_active: false,
                bulk_err: String::new(),
                ok_bulk: false,
                pk_active: false,
                pk_bulk_err: String::new(),
                upsert_err: String::new(),
            })
        }

        fn verify(
            Outcome {
                setup_err,
                dup,
                mismatch,
                gated,
                scoping_ok,
                active_err,
                ok_active,
                bulk_err,
                ok_bulk,
                pk_active,
                pk_bulk_err,
                upsert_err,
            }: Outcome,
        ) -> Result<(), String> {
            if let Some(err) = setup_err {
                return Err(format!("setup failed: {err}"));
            }
            let immutable_note =
                "`note`.`company_id` is written when its row is inserted and never changed";
            let immutable_co =
                "`company`.`id` is written when its row is inserted and never changed";
            if !dup.contains("CompanyId") {
                return Err(format!("dup mismatch: {dup}"));
            }
            if !mismatch.contains("different Rust type") {
                return Err(format!("type mismatch not reported: {mismatch}"));
            }
            if !gated.contains("not gated") {
                return Err(format!("gated refusal missing: {gated}"));
            }
            if !scoping_ok || !ok_active || !ok_bulk || !pk_active {
                return Err("valid scope operations failed".to_owned());
            }
            if !active_err.contains(immutable_note) {
                return Err(format!("active_err: {active_err}"));
            }
            if !bulk_err.contains(immutable_note) {
                return Err(format!("bulk_err: {bulk_err}"));
            }
            if !pk_bulk_err.contains(immutable_co) {
                return Err(format!("pk_bulk_err: {pk_bulk_err}"));
            }
            if !upsert_err.contains(immutable_note) {
                return Err(format!("upsert_err: {upsert_err}"));
            }
            Ok(())
        }

        verify(produce())
    }

    // [spec:pgorm:req:bindings.scopes-registered/test]    a scoped entity registers after its scopes; its statements under no context, or one missing a scope, are refused, and under one hold its scopes, its joins' included
    #[test]
    fn scoped_registrations_hold_their_context() -> Result<(), Failure> {
        use crate::scope::{Context, Holding};
        use pgorm::pgorm_query::{JoinType, Value};

        let mut registry = Registry::new(Dialect::Python);
        assert!(
            registry
                .scoped::<scoped::company::Entity>("app.Company")
                .is_err()
        );
        registry.scope::<scoped::CompanyId>()?;
        assert!(registry.scope::<scoped::CompanyId>().is_err());
        assert!(registry.scoped::<scoped::site::Entity>("app.Site").is_err());
        registry.scoped::<scoped::company::Entity>("app.Company")?;
        registry.entity::<scoped::site::Entity>("app.Site")?;
        let company = registry.entities()["app.Company"].clone();
        assert_eq!(company.info().scoped, ["CompanyId"]);
        assert!(company.info().scoping(None, Dialect::Python).is_err());
        let elsewhere = Context::new(
            "UserId",
            vec![("UserId".to_owned(), Holding::One(Value::from(1i64)))],
        )?;
        assert!(
            company
                .info()
                .scoping(Some(&elsewhere), Dialect::Python)
                .is_err()
        );
        let acme = Context::new(
            "CompanyId",
            vec![("CompanyId".to_owned(), Holding::One(Value::from(7i64)))],
        )?;
        let scoping = company.info().scoping(Some(&acme), Dialect::Python)?;
        let read = company.select(&scoping).statement().to_string();
        assert!(read.ends_with(r#"WHERE "company"."id" = 7"#), "{read}");
        let site = registry.entities()["app.Site"].clone();
        let def = site.relation("Company")?;
        assert!(
            site.info()
                .join_scoping(&def, None, Dialect::Python)
                .is_err()
        );
        let joined = site
            .info()
            .join_scoping(&def, Some(&acme), Dialect::Python)?;
        let read = site
            .select(&Scoping::default())
            .change(super::super::Change::Join(
                JoinType::InnerJoin,
                site.clone(),
                "Company".to_owned(),
                joined,
            ))
            .statement()
            .to_string();
        assert!(read.contains(r#"AND "company"."id" = 7"#), "{read}");
        Ok(())
    }

    // [spec:pgorm:req:bindings.entities+6/test]    a name or a Rust entity registered
    // twice, a name out of bounds and a graph of an unregistered entity are each
    // refused, and nothing is added
    #[test]
    fn registrations_refuse_duplicates_and_unregistered_sources() -> Result<(), Failure> {
        let mut registry = Registry::new(Dialect::JavaScript);
        registry.entity_in("app.Widget", widget::Entity)?;
        assert!(registry.entity_in("app.Widget", gadget::Entity).is_err());
        assert!(registry.entity_in("again.Widget", widget::Entity).is_err());
        assert!(registry.entity_in("", gadget::Entity).is_err());
        assert!(
            registry
                .entity_in(&"x".repeat(256), gadget::Entity)
                .is_err()
        );
        assert_eq!(registry.entities().len(), 1);
        assert!(
            registry
                .graph::<gadget::Entity, (), _>("app.Gadgets", |_| gadget::Entity::graph())
                .is_err()
        );
        registry.entity_in("app.Gadget", gadget::Entity)?;
        registry.graph::<gadget::Entity, (), _>("app.Gadgets", |_| gadget::Entity::graph())?;
        assert!(
            registry
                .graph::<gadget::Entity, (), _>("app.Gadgets", |_| gadget::Entity::graph())
                .is_err()
        );
        let described = registry.entities()["app.Widget"]
            .info()
            .describe(Dialect::JavaScript);
        assert_eq!(described["schema"], "app");
        assert_eq!(described["primaryKey"], serde_json::json!(["id"]));
        assert_eq!(described["columns"][1]["nullable"], true);
        assert_eq!(described["columns"][1]["kind"], "text");
        let described = registry.entities()["app.Widget"]
            .info()
            .describe(Dialect::Python);
        assert_eq!(described["primary_key"], serde_json::json!(["id"]));
        Ok(())
    }

    // [spec:pgorm:req:bindings.entity-graphs+5/test]    a graph's slots are joined under
    // `g1`, `g2`, .. by default, a name the root's table takes skipped; an alias count
    // other than the slots', an alias repeated, or one naming the root's table is refused
    #[test]
    fn graph_aliases_default_and_are_checked() -> Result<(), Failure> {
        let source = |info: EntityInfo| super::super::graph::Source {
            entity: Arc::new(info),
            optional: false,
        };
        let three = GraphInfo {
            name: "app.Graph".to_owned(),
            shape: "",
            bindings: super::super::graph::GraphBindings {
                sources: vec![
                    source(EntityInfo::of("app.First", first::Entity)?),
                    source(EntityInfo::of("app.Widget", widget::Entity)?),
                    source(EntityInfo::of("app.Gadget", gadget::Entity)?),
                ],
            },
            dialect: Dialect::Python,
        };
        assert_eq!(
            three.aliases(None).ok(),
            Some(vec!["g2".to_owned(), "g3".to_owned()])
        );
        assert!(three.aliases(Some(vec!["a".to_owned()])).is_err());
        assert!(
            three
                .aliases(Some(vec!["a".to_owned(), "a".to_owned()]))
                .is_err()
        );
        assert!(
            three
                .aliases(Some(vec!["g1".to_owned(), "b".to_owned()]))
                .is_err()
        );
        assert!(
            three
                .aliases(Some(vec![String::new(), "b".to_owned()]))
                .is_err()
        );
        assert_eq!(
            three
                .aliases(Some(vec!["a".to_owned(), "b".to_owned()]))
                .ok(),
            Some(vec!["a".to_owned(), "b".to_owned()])
        );
        Ok(())
    }
}
