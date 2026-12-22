//! An inventory: the tables a program lists, and the declarations their
//! columns reach, refused at [`build`](InventoryBuilder::build) where the
//! layer generated from them could not be written or its erasure could not
//! run safely.

mod calls;
mod choices;
mod disclosure;
mod erasure;
mod exported;
mod gap;
mod layer;
mod processor;
mod records;
mod refusals;
mod report;
mod scope;
mod serialize;
mod sweep;
mod tables;

use std::fmt;
use std::marker::PhantomData;
use std::sync::OnceLock;

use super::regime::{DynamicRegime, Reached};
use super::{
    ActivityDef, CategoriesUnder, CategoryDef, ClassificationDef, DEFAULT_LAYER, EntityPersonal,
    HoldDef, IntoHoldDef, Period, PersonalError, RecipientDef, Regimes, SubjectDef,
};
use crate::entity::scope_name;
use crate::{Error, NoContext, ScopeContext, ScopeId, ScopedIn, TableShape};

pub use calls::{ChoiceView, Identifies, IdentifiesActivity, Keyed, PseudonymKey, SubjectValue};
pub use choices::ChoiceReport;
pub use disclosure::{CategoryItem, CategoryList, Disclosure};
pub use erasure::{
    ErasedField, ErasedTable, ErasureReport, HeldField, KeptRecords, OutsideTable, PeriodEnd,
    PseudonymisedField, SharedField,
};
pub use exported::{ExportedField, ExportedRow, ExportedTable, Person, SubjectExport};
pub use gap::Gap;
pub use layer::{PERSONAL_DATA_ANON_LINE, PERSONAL_DATA_AUDIT_LINE, PERSONAL_DATA_LINE};
pub use processor::{Customer, CustomerSection, ProcessorActivity, ProcessorReport};
pub use records::{ChoiceKind, ChoiceRecord, Disclosed, DisclosureRecord, Recipients};
pub use report::{
    InventoryReport, ReportActivity, ReportCategory, ReportClassification, ReportColumn,
    ReportEvidence, ReportGate, ReportHold, ReportLevel, ReportRetention, ReportScope,
    ReportScopeColumn, ReportSubject, ReportTable,
};
pub use scope::{
    DisposalReport, DisposedRecords, DisposedTable, ScopeChoiceRecord, ScopeDisclosureRecord,
    ScopeExport, ScopeExportTable,
};
pub use sweep::{SweepReport, SweptCategory, SweptRecords, SweptTable};

/// What an export's `Debug`, and every other text pgorm writes of a subject,
/// prints in place of a personal value.
const PERSONAL: &str = "<personal>";

/// The security the layer's functions run under, which decides who the
/// database lets a function reach.
// [spec:pgorm:def:personal.inventory]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FunctionSecurity {
    /// `SECURITY DEFINER`: a role granted `EXECUTE` on a function exports,
    /// erases or records without privileges on the tables.
    Definer,
    /// `SECURITY INVOKER`: a function runs with its caller's privileges and
    /// under the caller's row-level security.
    Invoker,
}

/// How long the choices and the disclosure records are kept, and the hold
/// they are kept past a subject's erasure for.
// [spec:pgorm:def:personal.inventory]
// [spec:pgorm:req:personal.evidence]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Evidence {
    retain: Period,
    hold: HoldDef,
}

impl Evidence {
    /// How long the records are kept.
    pub fn retain(&self) -> Period {
        self.retain
    }

    /// The hold they are kept past a subject's erasure for.
    pub fn hold(&self) -> &HoldDef {
        &self.hold
    }
}

/// The tables a program lists, as it lists its migrations, and every
/// subject, recipient, activity, hold, scheme and category their columns
/// reach, under the regimes `R` and the context `Cx`, whose scopes its
/// functions are held to.
///
/// [`Inventory::new`] starts one, given its tables and its choices of
/// function security and evidence retention, and
/// [`build`](InventoryBuilder::build) refuses, before anything is generated
/// or sent, what the layer could not be generated from or what its erasure
/// could not run safely over. A program keeps it where its type is named, so
/// the regimes and the context are said once:
///
/// ```
/// use pgorm::personal::{FunctionSecurity, HoldDef, Inventory, Period};
///
/// fn inventory() -> pgorm::Result<Inventory> {
///     Inventory::new()
///         .functions(FunctionSecurity::Invoker)
///         .evidence(Period::Years(3), HoldDef::new("consent_records"))
///         .build()
/// }
///
/// let inventory = inventory()?;
/// assert!(inventory.completeness().is_empty());
/// # Ok::<(), pgorm::Error>(())
/// ```
///
/// A scoped entity joins only an inventory whose context holds its scopes,
/// refused in the entity's own words:
///
/// ```compile_fail,E0277
/// use pgorm::personal::Inventory;
/// use pgorm::tests_cfg::scoped::note;
///
/// let _ = Inventory::<()>::new().entity::<note::Entity>();
/// ```
// [spec:pgorm:def:personal.inventory]
pub struct Inventory<R = (), Cx = NoContext> {
    tables: Vec<TableShape>,
    subjects: Vec<SubjectDef>,
    recipients: Vec<RecipientDef>,
    activities: Vec<ActivityDef>,
    holds: Vec<HoldDef>,
    categories: Vec<CategoryDef>,
    scheme: Option<ClassificationDef>,
    security: FunctionSecurity,
    evidence: Evidence,
    pgcrypto_schema: String,
    restrictable: bool,
    access_record: Option<String>,
    context: Vec<ScopeId>,
    dynamic_context: Option<Vec<String>>,
    regimes: Vec<&'static str>,
    dynamic_regimes: Vec<String>,
    /// The layer's digest, which every call of the layer compares with the
    /// catalog's: the layer's whole text is written to compute it, so it is
    /// computed once.
    digest: OnceLock<String>,
    marker: PhantomData<fn() -> (R, Cx)>,
}

impl<R, Cx> fmt::Debug for Inventory<R, Cx> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Inventory")
            .field("tables", &self.tables)
            .field("subjects", &self.subjects)
            .field("recipients", &self.recipients)
            .field("activities", &self.activities)
            .field("holds", &self.holds)
            .field("categories", &self.categories)
            .field("scheme", &self.scheme)
            .field("security", &self.security)
            .field("evidence", &self.evidence)
            .field("pgcrypto_schema", &self.pgcrypto_schema)
            .field("restrictable", &self.restrictable)
            .field("access_record", &self.access_record)
            .field("context", &self.context)
            .field("dynamic_context", &self.dynamic_context)
            .field("regimes", &self.regimes)
            .field("dynamic_regimes", &self.dynamic_regimes)
            .finish()
    }
}

// [spec:pgorm:def:personal.inventory]
impl<R: Regimes, Cx: ScopeContext> Inventory<R, Cx> {
    /// An empty inventory under the regimes `R` and the context `Cx`, to be
    /// given its tables and choices and then built.
    #[allow(clippy::new_ret_no_self)]
    pub fn new() -> InventoryBuilder<R, Cx> {
        InventoryBuilder {
            tables: Vec::new(),
            security: None,
            evidence: None,
            pgcrypto_schema: "public".to_owned(),
            restrictable: false,
            access_record: None,
            dynamic_context: None,
            dynamic_regimes: Vec::new(),
            marker: PhantomData,
        }
    }
}

impl<R, Cx> Inventory<R, Cx> {
    /// The tables, in the order they were added.
    pub fn tables(&self) -> &[TableShape] {
        &self.tables
    }

    /// The subjects the tables' subject columns identify, by name.
    pub fn subjects(&self) -> &[SubjectDef] {
        &self.subjects
    }

    /// The recipients the categories' activities declare they disclose to,
    /// by name.
    pub fn declared_recipients(&self) -> &[RecipientDef] {
        &self.recipients
    }

    /// The activities processing the categories, by name.
    pub fn activities(&self) -> &[ActivityDef] {
        &self.activities
    }

    /// The categories' holds and the evidence's, by name.
    pub fn holds(&self) -> &[HoldDef] {
        &self.holds
    }

    /// The categories, personal and classified, the tables' columns hold,
    /// by name.
    pub fn categories(&self) -> &[CategoryDef] {
        &self.categories
    }

    /// The scheme the categories are levelled by, where any names a level.
    pub fn scheme(&self) -> Option<&ClassificationDef> {
        self.scheme.as_ref()
    }

    /// The subject `subject`'s home table: the table whose primary key is
    /// one subject column of it, where it has one.
    pub fn home_table(&self, subject: &str) -> Option<&TableShape> {
        self.tables
            .iter()
            .find(|table| tables::home(table).is_some_and(|home| home.name() == subject))
    }

    /// The schema the generated layer lives in: its subjects' one layer, or
    /// [`DEFAULT_LAYER`] for an inventory of no subject.
    pub fn layer(&self) -> &str {
        self.subjects
            .first()
            .map_or(DEFAULT_LAYER, SubjectDef::layer)
    }

    /// The security the layer's functions run under.
    pub fn function_security(&self) -> FunctionSecurity {
        self.security
    }

    /// How long the choices and disclosure records are kept, and their hold.
    pub fn evidence(&self) -> &Evidence {
        &self.evidence
    }

    /// The schema pgcrypto's functions are called in.
    pub fn pgcrypto_schema(&self) -> &str {
        &self.pgcrypto_schema
    }

    /// Whether a subject's processing can be restricted.
    pub fn is_restrictable(&self) -> bool {
        self.restrictable
    }

    /// The role the access record grants to, where the inventory names one.
    pub fn access_record(&self) -> Option<&str> {
        self.access_record.as_deref()
    }

    /// The scopes the context `Cx` holds, which the layer's functions are
    /// held to.
    pub fn context_scopes(&self) -> &[ScopeId] {
        &self.context
    }

    /// The names of the regimes `R` applies, in the order `R` names them:
    /// the regimes whose facts its declarations carry, and no other's.
    // [spec:pgorm:sem:personal.regimes-several]
    pub fn regimes(&self) -> &[&'static str] {
        &self.regimes
    }

    /// Every regime name applied to this inventory (both statically typed and
    /// dynamically attached by language bindings), in declaration order.
    #[doc(hidden)]
    pub fn applied_regimes(&self) -> Vec<&str> {
        self.regimes
            .iter()
            .copied()
            .chain(self.dynamic_regimes.iter().map(String::as_str))
            .collect()
    }

    /// Whether the inventory holds any scope (statically typed or dynamic).
    pub(super) fn has_scopes(&self) -> bool {
        !self.context.is_empty()
            || self
                .dynamic_context
                .as_ref()
                .is_some_and(|scopes| !scopes.is_empty())
    }
}

/// An inventory being listed: its tables and its choices, until
/// [`build`](Self::build) checks them. [`Inventory::new`] starts one.
// [spec:pgorm:def:personal.inventory]
pub struct InventoryBuilder<R = (), Cx = NoContext> {
    tables: Vec<TableShape>,
    security: Option<FunctionSecurity>,
    evidence: Option<Evidence>,
    pgcrypto_schema: String,
    restrictable: bool,
    access_record: Option<String>,
    dynamic_context: Option<(String, Vec<String>)>,
    dynamic_regimes: Vec<DynamicRegime>,
    marker: PhantomData<fn() -> (R, Cx)>,
}

impl<R, Cx> fmt::Debug for InventoryBuilder<R, Cx> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InventoryBuilder")
            .field("tables", &self.tables)
            .field("security", &self.security)
            .field("evidence", &self.evidence)
            .field("pgcrypto_schema", &self.pgcrypto_schema)
            .field("restrictable", &self.restrictable)
            .field("access_record", &self.access_record)
            .field("dynamic_context", &self.dynamic_context)
            .field("dynamic_regimes", &self.dynamic_regimes)
            .finish()
    }
}

// [spec:pgorm:def:personal.inventory]
impl<R: Regimes, Cx: ScopeContext> InventoryBuilder<R, Cx> {
    /// The inventory, holding `E`'s table, which joins only an inventory
    /// whose context holds its scopes and whose every recipient, activity,
    /// personal category and hold its personal fields reach declares the
    /// facts of each regime of `R`, its table's declarations carrying them.
    // [spec:pgorm:req:personal.regime-checks]
    // [spec:pgorm:def:personal.regime-facts]
    #[must_use]
    pub fn entity<E: ScopedIn<Cx, crate::InventoryContext>>(mut self) -> Self
    where
        <E as EntityPersonal>::Categories: CategoriesUnder<R>,
    {
        let mut shape = TableShape::of::<E>();
        Reached::of::<R, <E as EntityPersonal>::Categories>().fill(&mut shape);
        self.tables.push(shape);
        self
    }

    /// The inventory, holding the table `shape` describes, refused at
    /// [`build`](Self::build) where the context does not hold its scopes and
    /// for what the derives refuse an entity for.
    #[must_use]
    pub fn shape(mut self, shape: TableShape) -> Self {
        self.tables.push(shape);
        self
    }

    /// The inventory, its functions running under `security`. There is no
    /// default, since it decides who the database lets a function reach, so
    /// an inventory naming none is refused.
    #[must_use]
    pub fn functions(mut self, security: FunctionSecurity) -> Self {
        self.security = Some(security);
        self
    }

    /// The inventory, keeping its choices and disclosure records for
    /// `retain` and past a subject's erasure for `hold`, a [`HoldDef`] or a
    /// derived [`Hold`](super::Hold) declaring the facts of each regime of
    /// `R`. There is no default, since the records are personal data
    /// themselves, so an inventory naming none is refused.
    // [spec:pgorm:req:personal.evidence]
    #[must_use]
    pub fn evidence(mut self, retain: Period, hold: impl IntoHoldDef<R>) -> Self {
        self.evidence = Some(Evidence {
            retain,
            hold: hold.into_hold_def(),
        });
        self
    }

    /// The inventory, calling pgcrypto's functions in the schema `schema`,
    /// `public` unless it says so.
    #[must_use]
    pub fn pgcrypto_schema(mut self, schema: impl Into<String>) -> Self {
        self.pgcrypto_schema = schema.into();
        self
    }

    /// The inventory, a subject's processing of which can be restricted. A
    /// restriction reaches a statement only through its table's gate, so
    /// [`build`](Self::build) refuses a table holding a personal field that
    /// is not gated.
    #[must_use]
    pub fn restrictable(mut self) -> Self {
        self.restrictable = true;
        self
    }

    /// The inventory, its access record granting to the role `role`.
    #[must_use]
    pub fn access_record(mut self, role: impl Into<String>) -> Self {
        self.access_record = Some(role.into());
        self
    }

    /// Attach a runtime-named scope context (for language bindings building
    /// `Inventory<(), NoContext>` over declared models and registered entities).
    #[doc(hidden)]
    #[must_use]
    pub fn with_dynamic_context(mut self, label: impl Into<String>, scopes: Vec<String>) -> Self {
        self.dynamic_context = Some((label.into(), scopes));
        self
    }

    /// Attach a dynamically applied regime (for language bindings applying
    /// built-in or host-language regimes at run time).
    #[doc(hidden)]
    #[must_use]
    pub fn with_dynamic_regime(mut self, regime: DynamicRegime) -> Self {
        self.dynamic_regimes.push(regime);
        self
    }

    /// The inventory, or [`Error::Personal`] holding a
    /// [`PersonalError::Declaration`] naming every refusal, before anything
    /// is generated or sent: no function security or evidence retention
    /// named; a table added twice; two subjects, recipients, activities,
    /// holds, schemes or categories of one name declared differently;
    /// subjects of two layers; categories levelled by two schemes; a
    /// subject with two home tables; a context holding two scopes of one
    /// name or of one layer parameter, or one scope more than once; a table
    /// scoped by a scope written by hand, or by one the context does not
    /// hold; a `via` reaching its
    /// target by more than one relation, or reaching a table the inventory
    /// lacks or one not linking exactly one subject; a pseudonymised column
    /// shorter than a pseudonym; a held category beside a category of the
    /// same subject deleting the row; a cycle among the belongs-to relations
    /// of the tables erasure, the sweep or a disposal deletes from; a
    /// relation into such a table whose `on_delete` is `Restrict`,
    /// `NoAction` or unset, unless erasure deletes its rows first; under
    /// [`restrictable`](Self::restrictable), a personal table not gated;
    /// each shape's [`check_personal`](TableShape::check_personal)
    /// refusals; two regimes of one name, or one named as no regime is; a
    /// recipient, activity, personal category or hold lacking the facts of
    /// a regime of `R`; what each regime refuses of a declaration's facts
    /// and, once nothing else is refused, of the whole inventory, named by
    /// the regime. The declarations keep the facts of the regimes of `R`
    /// and no other's.
    // [spec:pgorm:req:personal.regime-checks]
    // [spec:pgorm:sem:personal.regimes-several]
    // [spec:pgorm:req:personal.evidence]
    pub fn build(mut self) -> Result<Inventory<R, Cx>, Error> {
        let mut readers = Vec::new();
        R::each(&mut |name, reader| readers.push((name, reader)));
        let regimes: Vec<&'static str> = readers.iter().map(|(name, _)| *name).collect();
        let dynamic_regime_names: Vec<String> = self
            .dynamic_regimes
            .iter()
            .map(|r| r.name.clone())
            .collect();
        let all_regimes: Vec<&str> = regimes
            .iter()
            .copied()
            .chain(dynamic_regime_names.iter().map(String::as_str))
            .collect();
        for shape in &mut self.tables {
            shape.visit_facts(&mut |_, _, facts| facts.retain(&all_regimes));
        }
        if let Some(evidence) = &mut self.evidence {
            evidence
                .hold
                .visit_facts(&mut |_, _, facts| facts.retain(&all_regimes));
        }
        let context = Cx::held_scopes();
        let context_label = self
            .dynamic_context
            .as_ref()
            .map_or_else(|| scope_name::<Cx>(), |(label, _)| label.as_str());
        let dynamic_scopes = self
            .dynamic_context
            .as_ref()
            .map(|(_, scopes)| scopes.as_slice());
        let mut found = refusals::Found::new(&self.tables, &context, dynamic_scopes, context_label);
        found.regime_names(&all_regimes);
        if self.security.is_none() {
            found.refuse(
                "the inventory names no function security: `functions(FunctionSecurity::Definer)` \
                 or `functions(FunctionSecurity::Invoker)` decides who the database lets its \
                 functions reach"
                    .to_owned(),
            );
        }
        match &self.evidence {
            None => found.refuse(
                "the inventory names no evidence retention: `evidence(period, hold)` names how \
                 long its choices and disclosure records are kept and the hold they are kept \
                 past an erasure for"
                    .to_owned(),
            ),
            Some(evidence) => found.evidence(evidence),
        }
        if let Some(role) = &self.access_record
            && (role.is_empty() || role.len() > super::check::NAME_MAX || role.contains('\0'))
        {
            found.refuse(format!(
                "the access record's role `{role}` names no role: a PostgreSQL role name is 1 to \
                 {} bytes, PostgreSQL's identifier limit",
                super::check::NAME_MAX
            ));
        }
        found.check(self.restrictable);
        found.regime_facts(&readers);
        found.dynamic_regime_facts(&self.dynamic_regimes);
        let (declared, refused) = found.finish();
        let (Some(security), Some(evidence), true) =
            (self.security, self.evidence, refused.is_empty())
        else {
            return Err(PersonalError::Declaration(refused).into());
        };
        let dynamic_context = self.dynamic_context.map(|(_, scopes)| scopes);
        let inventory = Inventory {
            tables: self.tables,
            subjects: declared.subjects,
            recipients: declared.recipients,
            activities: declared.activities,
            holds: declared.holds,
            categories: declared.categories,
            scheme: declared.schemes.into_iter().next(),
            security,
            evidence,
            pgcrypto_schema: self.pgcrypto_schema,
            restrictable: self.restrictable,
            access_record: self.access_record,
            context,
            dynamic_context,
            regimes,
            dynamic_regimes: dynamic_regime_names,
            digest: OnceLock::new(),
            marker: PhantomData,
        };
        let refused = R::check(&inventory);
        match refused.is_empty() {
            true => Ok(inventory),
            false => Err(PersonalError::Declaration(refused).into()),
        }
    }
}

impl InventoryBuilder<(), NoContext> {
    /// Build an inventory carrying dynamic regimes, running each dynamic
    /// regime's whole-inventory `check` after all declarations pass.
    #[doc(hidden)]
    pub fn build_dynamic(mut self) -> Result<Inventory<(), NoContext>, Error> {
        let checks: Vec<(String, super::regime::DynamicCheckFn)> = self
            .dynamic_regimes
            .iter_mut()
            .map(|r| {
                let placeholder: super::regime::DynamicCheckFn = Box::new(|_| Vec::new());
                let check = std::mem::replace(&mut r.check, placeholder);
                (r.name.clone(), check)
            })
            .collect();
        let inventory = self.build()?;
        let mut refused = Vec::new();
        for (name, check) in checks {
            for refusal in check(&inventory) {
                refused.push(super::regime::named_by(&name, &refusal));
            }
        }
        match refused.is_empty() {
            true => Ok(inventory),
            false => Err(PersonalError::Declaration(refused).into()),
        }
    }
}
