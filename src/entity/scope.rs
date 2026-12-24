//! Scopes: conditions an application holds a table's statements to, such as
//! `company_id = $me.company`, which no statement on the table may be built
//! without.

mod conditions;
pub use conditions::{ScopeConditions, ScopeFill};

use crate::personal::NoActivity;
use crate::personal::gate::{EntityGate, PurposeCheck, gate_condition_of, scope_parameter};
use crate::pipeline::{Binder, Expr as PipelineExpr};
use crate::{Column, Entity, EntityName, Value};
use pgorm_query::{
    AliasName, Condition, ConditionalStatement, ConflictAction, FromItem, InsertStatement,
    IntoFromItem, Name, NamedTable, OnConflict, TableName, TableSample,
};
use std::any::{Any, TypeId};
use std::fmt;
use std::marker::PhantomData;

/// An application type a scoped entity's statements are held to, such as a
/// `CompanyId` or a `UserId`: `#[derive(Scope)]` implements it, and the type
/// is also the value type of the columns it scopes.
///
/// A scope value is a context of its own, holding itself:
/// `company::Entity::find_for(&CompanyId(7))` reads company 7's row, the
/// company entity being scoped by `CompanyId` alone.
// [spec:pgorm:def:scope.declare+1]
pub trait Scope: Clone + 'static {
    /// This scope's value as a [`Value`], where the type converts into one
    /// (every column scope does), or `None` for a hand-written scope carrying
    /// no single column value.
    #[doc(hidden)]
    fn as_value(&self) -> Option<Value> {
        None
    }
}

/// How a [`ScopeContext`] holds one scope: one value, which a statement under
/// it is held to, or every value, an [`Every`], which holds it to none.
// [spec:pgorm:def:scope.context]
pub enum Held<'a, S: ?Sized> {
    /// One value: a statement's rows are those of this value.
    One(&'a S),
    /// Every value, lifted on purpose: the scope puts no condition on a
    /// statement, and an insert takes its column from the row.
    Every,
}

impl<S: ?Sized> Clone for Held<'_, S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: ?Sized> Copy for Held<'_, S> {}

impl<S: ?Sized> fmt::Debug for Held<'_, S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::One(_) => f.write_str("One(..)"),
            Self::Every => f.write_str("Every"),
        }
    }
}

/// What a statement on a scoped entity is built under: the scopes it holds,
/// each one value or every value.
///
/// One scope value is a context, and so is an [`Every`], holding its scope's
/// every value. `#[derive(ScopeContext)]` makes a struct of them one, each
/// field a scope or an `Every` of one, and implements [`Provides`] for each
/// scope it holds, which is what the compiler checks a statement's context
/// against. [`NoContext`] holds nothing, and is the context of every form that
/// takes none.
// [spec:pgorm:def:scope.context]
pub trait ScopeContext {
    /// The processing activity this context holds at the type level, or
    /// [`NoActivity`] when it holds none.
    // [spec:pgorm:req:personal.gated]
    // [spec:pgorm:req:personal.purpose]
    type Activity: ?Sized + 'static;

    /// How this context holds the scope whose [`TypeId`] is `scope`, or
    /// `None` when it does not hold it.
    fn held(&self, scope: TypeId) -> Option<Held<'_, dyn Any>>;

    /// The processing activity this context holds, which a statement under
    /// it runs for: an [`Activity`](trait@crate::personal::Activity) holds
    /// itself, and a context holding none answers `None`.
    // [spec:pgorm:def:personal.activity]
    fn activity(&self) -> Option<crate::personal::ActivityDef> {
        None
    }

    /// The scope values this context holds, as `(parameter_name, Option<Value>)`
    /// where `None` stands for [`Every`]: what a statement's gate reads a
    /// subject's choices under.
    // [spec:pgorm:req:personal.gated]
    fn scope_values(&self) -> Vec<(String, Option<Value>)> {
        vec![]
    }

    /// How a dynamic binding context holds the named scope `name`, as a raw
    /// [`Value`] or [`Held::Every`]. Rust typed contexts return `None` and
    /// answer through [`held`](Self::held).
    #[doc(hidden)]
    fn held_named(&self, _name: &str) -> Option<Held<'_, Value>> {
        None
    }

    /// The scopes a context of this type holds, each once, in the order its
    /// fields hold them: what an inventory under the context reads, since it
    /// has no value of the context to ask. A scope value and an [`Every`]
    /// hold their scope, [`NoContext`] none, and `#[derive(ScopeContext)]`
    /// lists its fields'; a context written by hand lists none unless it
    /// says so, and an inventory refuses a table it would scope.
    // [spec:pgorm:def:personal.inventory]
    fn held_scopes() -> Vec<ScopeId>
    where
        Self: Sized,
    {
        Vec::new()
    }
}

/// Object-safe dynamic view over any [`ScopeContext`], used internally by
/// statement builders, gates, and inventory calls.
#[doc(hidden)]
pub trait DynScopeContext {
    fn dyn_held(&self, scope: TypeId) -> Option<Held<'_, dyn Any>>;
    fn dyn_held_named(&self, name: &str) -> Option<Held<'_, Value>>;
    fn dyn_activity(&self) -> Option<crate::personal::ActivityDef>;
    fn dyn_scope_values(&self) -> Vec<(String, Option<Value>)>;
}

impl<T: ScopeContext + ?Sized> DynScopeContext for T {
    fn dyn_held(&self, scope: TypeId) -> Option<Held<'_, dyn Any>> {
        ScopeContext::held(self, scope)
    }

    fn dyn_held_named(&self, name: &str) -> Option<Held<'_, Value>> {
        ScopeContext::held_named(self, name)
    }

    fn dyn_activity(&self) -> Option<crate::personal::ActivityDef> {
        ScopeContext::activity(self)
    }

    fn dyn_scope_values(&self) -> Vec<(String, Option<Value>)> {
        ScopeContext::scope_values(self)
    }
}

pub(crate) use super::scope_table::ScopeValue;
pub use super::scope_table::{ScopeId, TableScope};

/// A [`ScopeContext`] that holds the scope `S`: what the bounds of a scoped
/// entity's statements ask of their context. `#[derive(ScopeContext)]`
/// implements it for each scope a struct holds.
// [spec:pgorm:def:scope.context]
pub trait Provides<S: Scope>: ScopeContext {}

// [spec:pgorm:def:scope.context]
impl<S: Scope> ScopeContext for S {
    type Activity = NoActivity;

    fn held(&self, scope: TypeId) -> Option<Held<'_, dyn Any>> {
        (scope == TypeId::of::<S>()).then_some(Held::One(self as &dyn Any))
    }

    fn scope_values(&self) -> Vec<(String, Option<Value>)> {
        match self.as_value() {
            Some(val) => vec![(scope_parameter(scope_name::<S>()), Some(val))],
            None => Vec::new(),
        }
    }

    fn held_scopes() -> Vec<ScopeId> {
        vec![ScopeId::of::<S>()]
    }
}

// [spec:pgorm:def:scope.context]
impl<S: Scope> Provides<S> for S {}

/// Every value of the scope `S`, lifted on purpose: a context holding it
/// satisfies `S` and puts no condition on a statement for it, and an insert
/// under it fills nothing, so the row sets `S`'s column itself.
///
/// It is how an administrator over every user of one company is written:
///
/// ```
/// use pgorm::entity::prelude::*;
/// use pgorm::tests_cfg::scoped::{note, CompanyId, UserId};
///
/// #[derive(Clone, Copy, Debug, ScopeContext)]
/// pub struct CompanyAdmin {
///     pub company: CompanyId,
///     pub users: Every<UserId>,
/// }
///
/// let admin = CompanyAdmin { company: CompanyId(7), users: Every::new() };
/// assert_eq!(
///     note::Entity::find_for(&admin).build().0,
///     [
///         r#"SELECT "note"."id", "note"."company_id", "note"."author_id", "note"."body""#,
///         r#"FROM "note" WHERE "note"."company_id" = $1"#,
///     ]
///     .join(" ")
/// );
/// ```
// [spec:pgorm:def:scope.every]
pub struct Every<S>(PhantomData<fn() -> S>);

impl<S> Every<S> {
    /// Every value of `S`.
    pub const fn new() -> Self {
        Self(PhantomData)
    }
}

impl<S> Default for Every<S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<S> Clone for Every<S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S> Copy for Every<S> {}

impl<S> fmt::Debug for Every<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Every<{}>", scope_name::<S>())
    }
}

// [spec:pgorm:def:scope.every]
impl<S: Scope> ScopeContext for Every<S> {
    type Activity = NoActivity;

    fn held(&self, scope: TypeId) -> Option<Held<'_, dyn Any>> {
        (scope == TypeId::of::<S>()).then_some(Held::Every)
    }

    fn scope_values(&self) -> Vec<(String, Option<Value>)> {
        vec![(scope_parameter(scope_name::<S>()), None)]
    }

    fn held_scopes() -> Vec<ScopeId> {
        vec![ScopeId::of::<S>()]
    }
}

// [spec:pgorm:def:scope.every]
impl<S: Scope> Provides<S> for Every<S> {}

/// The context that holds no scope: the one the forms taking no context build
/// under. An unscoped entity's statements run under it; a scoped entity's
/// cannot, so its plain forms are compile errors naming the entity and its
/// scopes.
// [spec:pgorm:def:scope.context]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NoContext;

impl ScopeContext for NoContext {
    type Activity = NoActivity;

    fn held(&self, _scope: TypeId) -> Option<Held<'_, dyn Any>> {
        None
    }
}

/// A context each of whose scopes the context `C` holds, one value or every
/// value of each: what an inventory's `_for` calls ask of the context they
/// are given against the inventory's own, so an export or an erasure under
/// a customer's context reaches that customer's rows and no call reaches a
/// scope its context does not hold. [`NoContext`] is covered by every
/// context, a scope and an [`Every`] of it by every context holding the
/// scope, and `#[derive(ScopeContext)]` implements it for its struct.
// [spec:pgorm:req:personal.calls-for]
#[diagnostic::on_unimplemented(
    message = "`{C}` does not hold every scope of `{Self}`, the inventory's context",
    label = "a call under an inventory whose context is `{Self}` takes a context holding each of its scopes",
    note = "give the `_for` call a context holding each scope of `{Self}`, one value or every value of each"
)]
pub trait CoveredBy<C: ?Sized> {}

// [spec:pgorm:req:personal.calls-for]
impl<C: ?Sized> CoveredBy<C> for NoContext {}

// [spec:pgorm:req:personal.calls-for]
#[diagnostic::do_not_recommend]
impl<S: Scope, C: ?Sized + Provides<S>> CoveredBy<C> for S {}

// [spec:pgorm:req:personal.calls-for]
#[diagnostic::do_not_recommend]
impl<S: Scope, C: ?Sized + Provides<S>> CoveredBy<C> for Every<S> {}

/// A context holding no scope, [`NoContext`]: an inventory's calls taking
/// no context exist only under it, so on an inventory over scoped tables a
/// call taking none does not compile. `#[derive(ScopeContext)]` implements
/// it for a struct of scopes under a bound no type meets, whose message
/// names the struct's scopes; `T` is that bound's subject, and is `()`
/// wherever the trait is asked for.
// [spec:pgorm:req:personal.calls-for]
#[diagnostic::on_unimplemented(
    message = "the inventory's context `{Self}` holds a scope, so each of its calls is given a context holding it",
    label = "this call takes no context",
    note = "call the `_for` form, given a context first: `inventory.export_for(&db, &cx, &subject)`, `inventory.erase_for(&db, &cx, &subject)`"
)]
pub trait HoldsNoScope<T: ?Sized = ()> {}

// [spec:pgorm:req:personal.calls-for]
impl<T: ?Sized> HoldsNoScope<T> for NoContext {}

/// Marker for [`ScopedIn`] on an ordinary statement, checking both scopes
/// and personal-data gates.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StatementContext;

/// Marker for [`ScopedIn`] when adding an entity to an
/// [`Inventory`](crate::personal::Inventory), checking scopes alone since
/// inventory operations are not statements under an activity.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InventoryContext;

/// An entity whose statements may be built under the context `Cx`: every
/// entity under every context holding the scopes it declares (and an activity
/// when the entity is gated), and an unscoped, ungated one under any. The
/// `Entity` derive implements it, through traits of the entity's own whose
/// messages name the entity and its scopes or gate when a context does not
/// satisfy them.
///
/// The plain statement forms bound their entity by `ScopedIn<NoContext>`, so
/// they are a scoped or gated entity's compile errors, and each `_for` form
/// by `ScopedIn<Cx>` for the context it is given.
// [spec:pgorm:req:scope.compile+1]
// [spec:pgorm:req:personal.gated]
pub trait ScopedIn<Cx: ScopeContext + ?Sized, Mode = StatementContext>: Entity {}

/// What [`UpdateMany::from`](crate::UpdateMany::from) and
/// [`DeleteMany::using`](crate::DeleteMany::using) add to a statement with no
/// context: an entity bounded by [`ScopedIn<NoContext>`](ScopedIn), so an
/// unscoped one, and pgorm-query's own items, a [`FromItem`], [`NamedTable`],
/// [`TableName`], [`Name`], [`TableSample`] or [`AliasName`], which name no
/// entity to pgorm and are added as they are.
///
/// A scoped entity is added by [`from_for`](crate::UpdateMany::from_for) or
/// [`using_for`](crate::DeleteMany::using_for), given a context holding its
/// scopes, so naming one in `from` or `using` is its compile error:
///
/// ```compile_fail,E0277
/// use pgorm::{entity::*, query::*, tests_cfg::scoped::{company, note, Member, CompanyId, UserId}};
///
/// let member = Member { company: CompanyId(7), user: UserId(3) };
/// let _ = Update::many_for(&member, company::Entity).from(note::Entity);
/// ```
// [spec:pgorm:sem:scope.from-using]
pub trait UnscopedFromItem: IntoFromItem {}

// [spec:pgorm:sem:scope.from-using]
impl<E: ScopedIn<NoContext>> UnscopedFromItem for E {}

impl UnscopedFromItem for FromItem {}

impl UnscopedFromItem for NamedTable {}

impl UnscopedFromItem for TableName {}

impl UnscopedFromItem for Name {}

impl UnscopedFromItem for TableSample {}

impl UnscopedFromItem for AliasName {}

/// What an entity declares about scopes apart from any context: the scopes,
/// and how a context's values become the condition on its rows and the
/// columns of a row it inserts. The `Entity` derive implements it for every
/// entity, an unscoped one with the defaults.
// [spec:pgorm:def:scope.declare+1]
pub trait EntityScopes {
    /// The scopes, or `None` for an unscoped entity.
    fn scopes() -> Option<Scopes> {
        None
    }

    /// Fill `row`'s scope columns from `cx`, or refuse a row that names a
    /// value `cx` does not hold, for an insert under `cx`.
    fn fill_scopes(
        cx: &dyn DynScopeContext,
        row: &mut <Self as Entity>::ActiveModel,
    ) -> Result<(), ScopeError>
    where
        Self: Entity,
    {
        let _ = (cx, row);
        Ok(())
    }
}

/// The scopes an entity declares, as data a statement carries: their names,
/// for a refusal, and how a context's values become the condition on a row of
/// the entity read under a given name. A [`RelationDef`](crate::RelationDef)
/// carries its sides' scopes, so a join into a scoped table is scoped by the
/// context of the form that adds it, or refused.
// [spec:pgorm:def:scope.declare+1]
#[derive(Clone, Copy)]
pub struct Scopes {
    names: &'static [&'static str],
    condition: ScopeCondition,
    piped: PipedScope,
    /// How the table is scoped by each scope, a column scope's column named
    /// and a scope written by hand marked so: what a
    /// [`TableShape`](crate::TableShape) of the entity carries.
    // [spec:pgorm:def:personal.inventory]
    pub(crate) declared: fn() -> Vec<TableScope>,
    /// The entity's personal-data gate and purpose metadata, populated on
    /// relation sides (`Scopes::relation_side::<E>()`).
    pub(crate) gate: Option<fn() -> Option<EntityGate>>,
}

/// How a context's values become the condition on a row read under a name.
type ScopeCondition = fn(&dyn DynScopeContext, Name) -> Result<Option<Condition>, ScopeError>;

/// How a context's values become a pipeline's filter on rows read under a
/// name, each value bound through the pipeline's binder.
type PipedScope = for<'brand> fn(
    &dyn DynScopeContext,
    String,
    &mut Binder<'brand>,
) -> Result<Option<PipelineExpr<'brand>>, ScopeError>;

impl fmt::Debug for Scopes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Scopes")
            .field("names", &self.names)
            .finish_non_exhaustive()
    }
}

impl Scopes {
    /// The scopes `names` lists, whose condition `condition` writes, whose
    /// pipeline filter `piped` writes and whose columns `declared` gives:
    /// what the `Entity` derive writes, a program declaring its scopes there.
    #[doc(hidden)]
    pub const fn new(
        names: &'static [&'static str],
        condition: ScopeCondition,
        piped: PipedScope,
        declared: fn() -> Vec<TableScope>,
    ) -> Self {
        Self {
            names,
            condition,
            piped,
            declared,
            gate: None,
        }
    }

    /// The scopes and personal-data gate metadata for one side of a
    /// [`RelationDef`](crate::RelationDef): returns `None` only when `E`
    /// declares neither scopes nor personal data nor `#[pgorm(gated)]`.
    // [spec:pgorm:sem:scope.join]
    // [spec:pgorm:req:personal.gated]
    pub(crate) fn relation_side<E: Entity>() -> Option<Self> {
        fn no_condition(_: &dyn DynScopeContext, _: Name) -> Result<Option<Condition>, ScopeError> {
            Ok(None)
        }
        fn no_piped<'brand>(
            _: &dyn DynScopeContext,
            _: String,
            _: &mut Binder<'brand>,
        ) -> Result<Option<PipelineExpr<'brand>>, ScopeError> {
            Ok(None)
        }
        let has_gate = <E as crate::personal::EntityPersonal>::GATED
            || <E::Column as crate::Iterable>::iter().any(|col| col.def().get_personal().is_some());
        match (E::scopes(), has_gate) {
            (Some(mut scopes), true) => {
                scopes.gate = Some(EntityGate::of::<E>);
                Some(scopes)
            }
            (Some(scopes), false) => Some(scopes),
            (None, true) => Some(Self {
                names: &[],
                condition: no_condition,
                piped: no_piped,
                declared: Vec::new,
                gate: Some(EntityGate::of::<E>),
            }),
            (None, false) => None,
        }
    }

    /// Evaluate both the scopes and the personal-data gate on a joined side
    /// under `cx` (or `None` for a plain join taking no context), recording
    /// any disallowed personal columns into `purpose`.
    // [spec:pgorm:sem:scope.join]
    // [spec:pgorm:req:personal.gated]
    // [spec:pgorm:req:personal.purpose]
    pub(crate) fn join_condition(
        &self,
        cx: Option<&dyn DynScopeContext>,
        table_name: &str,
        qualifier: Name,
        purpose: &mut PurposeCheck,
    ) -> Result<Option<Condition>, ScopeError> {
        let gate = self.gate.and_then(|f| f());
        let Some(cx) = cx else {
            if !self.names.is_empty() {
                return Err(ScopeError::Unscoped {
                    table: table_name.to_owned(),
                    scopes: self.listed(),
                });
            }
            if let Some(gate) = gate
                && gate.is_gated()
            {
                return Err(ScopeError::NoActivity {
                    table: gate.table().to_owned(),
                });
            }
            return Ok(None);
        };
        let mut combined: Option<Condition> = None;
        if !self.names.is_empty()
            && let Some(scope_cond) = self.condition(cx, Name::clone(&qualifier))?
        {
            combined = Some(scope_cond);
        }
        if let Some(gate) = gate {
            let alias = {
                let q = qualifier.to_string();
                (q != gate.table()).then_some(q)
            };
            purpose.record_gate(&gate, cx, alias);
            if let Some(gate_cond) = gate_condition_of(&gate, cx, qualifier)? {
                combined = Some(match combined {
                    Some(prev) => Condition::all().add(prev).add(gate_cond),
                    None => gate_cond,
                });
            }
        }
        Ok(combined)
    }

    /// The scopes' names, as their types are written.
    pub fn names(&self) -> &'static [&'static str] {
        self.names
    }

    /// Whether the entity on this relation side is gated by personal-data
    /// choices.
    #[doc(hidden)]
    pub fn is_gated(&self) -> bool {
        self.gate.and_then(|f| f()).is_some_and(|g| g.is_gated())
    }

    /// The condition `cx`'s scopes put on a row read under `table`, `None`
    /// where every scope is lifted, or the refusal of a context that does
    /// not hold one of them.
    // [spec:pgorm:sem:scope.read]
    pub(crate) fn condition(
        &self,
        cx: &dyn DynScopeContext,
        table: Name,
    ) -> Result<Option<Condition>, ScopeError> {
        (self.condition)(cx, table)
    }

    /// The filter `cx`'s scopes put on a pipeline's rows read under
    /// `qualifier`, each value bound through `binder`.
    // [spec:pgorm:sem:scope.read]
    pub(crate) fn piped<'brand>(
        &self,
        cx: &dyn DynScopeContext,
        qualifier: String,
        binder: &mut Binder<'brand>,
    ) -> Result<Option<PipelineExpr<'brand>>, ScopeError> {
        (self.piped)(cx, qualifier, binder)
    }

    /// The scopes' names as a refusal lists them: `` `A` `` or
    /// `` `A` and `B` ``.
    pub(crate) fn listed(&self) -> String {
        let names: Vec<String> = self.names.iter().map(|name| format!("`{name}`")).collect();
        match names.split_last() {
            Some((last, [])) => last.clone(),
            Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
            None => String::new(),
        }
    }
}

/// A scope written by hand: the condition a scope value puts on an entity's
/// rows, where that is not one column equal to the value, and how an insert
/// under it fills a row. An entity declares it, `#[pgorm(scope(UserId))]`,
/// and the program implements this for the scope's type.
///
/// A message, declared `#[pgorm(table_name = "message", scope(UserId))]`, is
/// its sender's and its recipient's to read, which `UserId`'s
/// `ScopeOn<message::Entity>` writes as the condition
/// `sender_id = u OR recipient_id = u`, its `insert` filling `sender_id`:
///
/// ```
/// use pgorm::{entity::*, query::*, tests_cfg::scoped::{message, UserId}};
///
/// assert_eq!(
///     message::Entity::find_for(&UserId(3)).as_query().to_string(),
///     [
///         r#"SELECT "message"."id", "message"."sender_id", "message"."recipient_id", "message"."body""#,
///         r#"FROM "message" WHERE "message"."sender_id" = 3 OR "message"."recipient_id" = 3"#,
///     ]
///     .join(" ")
/// );
/// ```
///
/// The condition is given the name the row is read under, which is the
/// table's own or the alias a join reads it under, and qualifies its columns
/// by it. Under an [`Every`] of the scope neither is called.
///
/// A column the condition reads is not made immutable, as a column scope's
/// is: a row whose update must not move it out of the scope keys that column
/// `#[pgorm(immutable)]` ([`ColumnDef::immutable`](crate::ColumnDef::immutable)).
// [spec:pgorm:def:scope.written+1]
pub trait ScopeOn<E: Entity>: Scope {
    /// The condition this value puts on a row of `E` read under `table`.
    fn condition(&self, table: Name) -> Condition;

    /// Fill or check `row`, a row of `E` an insert under this value writes,
    /// refusing one it may not write.
    fn insert(&self, row: &mut E::ActiveModel) -> Result<(), ScopeError>;
}

/// Why a statement on a scoped entity was refused before anything was sent.
// [spec:pgorm:req:scope.refusals+1]
#[derive(thiserror::Error, Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ScopeError {
    /// The statement's context does not hold a scope the table is scoped by:
    /// a table `join_for` or a graph's hop joins under a context that does
    /// not cover it, a target of a one-of load whose context, or lack of
    /// one, does not hold its scopes, or a context whose `ScopeContext` does
    /// not hold what its `Provides` say.
    #[error("`{table}` is scoped by `{scope}`, which the statement's context does not hold")]
    NotHeld {
        /// The scoped table.
        table: String,
        /// The scope the context does not hold.
        scope: &'static str,
    },
    /// A row an insert writes sets a scope column to a value other than the
    /// one the context holds.
    #[error("the row sets `{table}`.`{column}` to a value outside the context's `{scope}`")]
    Conflict {
        /// The scoped table.
        table: String,
        /// The column the row sets.
        column: String,
        /// The scope the column holds.
        scope: &'static str,
    },
    /// A row an insert writes leaves a scope column unset under a context
    /// holding every value of its scope, which leaves the row to set it.
    #[error(
        "the context holds every `{scope}`, so the row sets `{table}`.`{column}` itself, and it is not set"
    )]
    Unset {
        /// The scoped table.
        table: String,
        /// The column the row leaves unset.
        column: String,
        /// The scope the column holds.
        scope: &'static str,
    },
    /// A join into a scoped table added by a form taking no context, which
    /// cannot scope it.
    #[error(
        "`{table}` is scoped by {scopes}; join it with a form taking the statement's context, such as `join_for`"
    )]
    Unscoped {
        /// The scoped table.
        table: String,
        /// Its scopes, as a refusal lists them.
        scopes: String,
    },
    /// A pipeline over a table whose scope is written by hand, a
    /// [`ScopeOn`], under a context holding a value of it: the scope's
    /// condition is pgorm-query's, which a pipeline cannot read.
    #[error(
        "`{table}`'s `{scope}` scope is written as a pgorm-query condition, which a pipeline cannot read; read `{table}` with `find_for`"
    )]
    Unpiped {
        /// The scoped table.
        table: String,
        /// The scope written by hand.
        scope: &'static str,
    },
    /// A hand-written scope's refusal of a row, in its own words.
    #[error("{0}")]
    Refused(String),
    /// A join into a gated table added by a form taking no context, or a
    /// context holding no activity, which cannot hold the table to its
    /// subjects' choices.
    // [spec:pgorm:req:personal.gated]
    #[error(
        "`{table}` holds data whose processing a subject's choice gates; join it with a form \
         taking a context that holds an activity, such as `join_for`"
    )]
    NoActivity {
        /// The gated table the join reached without an activity.
        table: String,
    },
    /// A statement under an activity reads or writes a personal field whose
    /// category does not serve the activity, or reads a gated table under
    /// an activity serving none of its categories. Nothing was sent.
    // [spec:pgorm:req:personal.gated]
    // [spec:pgorm:req:personal.purpose]
    #[error("{}", purpose_message(.table, .field.as_deref(), .category.as_deref(), .activity))]
    Purpose {
        /// The table holding the field, or the gated table.
        table: String,
        /// The personal field read or written, `None` when the activity
        /// serves none of the gated table's categories.
        field: Option<String>,
        /// The field's category, `None` when `field` is `None`.
        category: Option<String>,
        /// The activity the statement ran under.
        activity: String,
    },
}

fn purpose_message(
    table: &str,
    field: Option<&str>,
    category: Option<&str>,
    activity: &str,
) -> String {
    match (field, category) {
        (Some(field), Some(category)) => {
            format!(
                "`{table}.{field}`, personal in `{category}`, does not serve the activity `{activity}`"
            )
        }
        _ => format!("the activity `{activity}` serves none of `{table}`'s personal categories"),
    }
}

/// `S`'s name as written: the last segment of its path.
pub(crate) fn scope_name<S>() -> &'static str {
    let name = std::any::type_name::<S>();
    let bare = name.split('<').next().unwrap_or(name);
    bare.rsplit("::").next().unwrap_or(bare)
}

/// How `cx` holds `S`, refused for `E`'s table where it does not.
pub(crate) fn held_by<'a, S: Scope, E: EntityName>(
    cx: &'a dyn DynScopeContext,
    scope: &'static str,
) -> Result<Held<'a, S>, ScopeError> {
    match cx.dyn_held(TypeId::of::<S>()) {
        Some(Held::One(value)) => match value.downcast_ref::<S>() {
            Some(value) => Ok(Held::One(value)),
            None => Err(not_held::<E>(scope)),
        },
        Some(Held::Every) => Ok(Held::Every),
        None => Err(not_held::<E>(scope)),
    }
}

fn not_held<E: EntityName>(scope: &'static str) -> ScopeError {
    ScopeError::NotHeld {
        table: E::default().table_name().to_owned(),
        scope,
    }
}

/// The condition `cx`'s scopes and personal-data gates put on a row of `E`
/// written under `qualifier`, or the refusal of a context that does not hold
/// one of them.
// [spec:pgorm:sem:scope.write]
// [spec:pgorm:sem:scope.from-using]
// [spec:pgorm:req:personal.gated]
pub(crate) fn scope_condition_as<E: Entity>(
    cx: &dyn DynScopeContext,
    qualifier: Name,
) -> Result<Option<Condition>, ScopeError> {
    let scope_cond = match E::scopes() {
        Some(scopes) => scopes.condition(cx, Name::clone(&qualifier))?,
        None => None,
    };
    let gate_cond = crate::personal::gate::gate_condition::<E>(cx, qualifier)?;
    Ok(match (scope_cond, gate_cond) {
        (Some(s), Some(g)) => Some(Condition::all().add(s).add(g)),
        (Some(s), None) => Some(s),
        (None, Some(g)) => Some(g),
        (None, None) => None,
    })
}

/// The condition `cx`'s scopes and personal-data gates put on a row of `E`
/// written under `E`'s own name, or the refusal of a context that does not
/// hold one of them.
// [spec:pgorm:sem:scope.write]
// [spec:pgorm:req:personal.gated]
pub(crate) fn scope_condition<E: Entity>(
    cx: &dyn DynScopeContext,
) -> Result<Option<Condition>, ScopeError> {
    scope_condition_as::<E>(cx, Name::new(E::default()))
}

/// AND `cx`'s scopes and gates on a row of `E` written under `qualifier` into
/// `statement`'s `WHERE`, record `E`'s disallowed personal columns into
/// `purpose`, or hold the refusal in `refused` where none is held yet.
// [spec:pgorm:sem:scope.write]
// [spec:pgorm:sem:scope.from-using]
// [spec:pgorm:req:personal.gated]
// [spec:pgorm:req:personal.purpose]
pub(crate) fn hold_statement_as<E: Entity>(
    cx: &dyn DynScopeContext,
    qualifier: Name,
    statement: &mut impl ConditionalStatement,
    refused: &mut Option<ScopeError>,
    purpose: &mut PurposeCheck,
) {
    let alias = {
        let q = qualifier.to_string();
        (q != E::default().table_name()).then_some(q)
    };
    purpose.record_entity::<E>(cx, alias);
    match scope_condition_as::<E>(cx, qualifier) {
        Ok(Some(condition)) => {
            statement.cond_where(condition);
        }
        Ok(None) => {}
        Err(refusal) => {
            refused.get_or_insert(refusal);
        }
    }
}

/// AND `cx`'s scopes and gates on a row of `E` written under `E`'s own name
/// into `statement`'s `WHERE`, record `E`'s disallowed personal columns into
/// `purpose`, or hold the refusal in `refused` where none is held yet.
// [spec:pgorm:sem:scope.write]
// [spec:pgorm:sem:scope.from-using]
// [spec:pgorm:req:personal.gated]
// [spec:pgorm:req:personal.purpose]
pub(crate) fn hold_statement<E: Entity>(
    cx: &dyn DynScopeContext,
    statement: &mut impl ConditionalStatement,
    refused: &mut Option<ScopeError>,
    purpose: &mut PurposeCheck,
) {
    hold_statement_as::<E>(cx, Name::new(E::default()), statement, refused, purpose);
}

/// AND `scope` into the `WHERE` of any `DO UPDATE` action on `oc`, leaving
/// `DO NOTHING` untouched.
pub(crate) fn apply_scope_to_on_conflict(oc: &mut OnConflict, scope: Condition) {
    if let OnConflict::Targeted {
        action: ConflictAction::Update { filter, .. } | ConflictAction::Select { filter, .. },
        ..
    } = oc
    {
        *filter = Some(match filter.take() {
            Some(existing) => Condition::all().add(existing).add(scope),
            None => scope,
        });
    }
}

/// Record `cx`'s scope and gate condition for any `ON CONFLICT .. DO UPDATE`
/// attached to `query`, applying it immediately if an `on_conflict` clause is
/// already present.
pub(crate) fn record_insert_scope<E: Entity>(
    cx: &dyn DynScopeContext,
    scope_filter: &mut Option<Condition>,
    query: &mut InsertStatement,
    refused: &mut Option<ScopeError>,
) {
    match scope_condition::<E>(cx) {
        Ok(Some(cond)) => {
            let added = match scope_filter.as_ref() {
                Some(existing) if existing == &cond => None,
                Some(existing) => {
                    *scope_filter = Some(Condition::all().add(existing.clone()).add(cond.clone()));
                    Some(cond)
                }
                None => {
                    *scope_filter = Some(cond.clone());
                    Some(cond)
                }
            };
            if let Some(cond) = added
                && let Some(mut oc) = query.get_on_conflict().cloned()
            {
                apply_scope_to_on_conflict(&mut oc, cond);
                query.on_conflict(oc);
            }
        }
        Ok(None) => {}
        Err(err) => {
            refused.get_or_insert(err);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Debug, PartialEq)]
    struct Tenant(i64);
    impl Scope for Tenant {}

    #[test]
    fn a_scope_value_holds_itself_alone() {
        let tenant = Tenant(7);
        assert!(matches!(
            tenant.held(TypeId::of::<Tenant>()),
            Some(Held::One(_))
        ));
        assert!(tenant.held(TypeId::of::<i64>()).is_none());
        assert!(matches!(
            Every::<Tenant>::new().held(TypeId::of::<Tenant>()),
            Some(Held::Every)
        ));
        assert!(NoContext.held(TypeId::of::<Tenant>()).is_none());
        assert_eq!(format!("{:?}", Every::<Tenant>::new()), "Every<Tenant>");
    }
}
