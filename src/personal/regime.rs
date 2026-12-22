//! Regimes: a law's vocabulary laid over the declarations.
//!
//! A regime is a crate of its own, depending on pgorm, that adds its facts
//! to recipients, activities, personal categories and holds through derives
//! of its own, each implementing [`Under`] for the declaration; refuses what
//! its facts cannot mean, as its derives compile and, for a declaration
//! built as the program runs, as an inventory is built; and writes reports
//! from an inventory, a subject's export and an erasure report. pgorm's
//! core knows no law: it carries each regime's facts as the JSON object
//! [`Under::facts`] gives, holds an inventory's declarations to the regimes
//! it names, and gives each regime the whole inventory to check.
//!
//! An inventory names its regimes as a type, `Inventory::<(Gdpr, Ccpa)>`,
//! and `entity::<E>()` compiles only where every recipient, activity,
//! personal category and hold `E`'s personal fields reach declares each
//! one's facts: the bounds walk a list of `E`'s categories, each category's
//! activities and hold, and each activity's recipients, and the compiler
//! names each declaration lacking a regime's facts in the words [`Under`]'s
//! `on_unimplemented` gives it.

use std::fmt;
use std::sync::Arc;

use super::{
    Activity, ActivityDef, CategoryDef, ColumnData, DataCategory, ErasureReport, Hold, HoldDef,
    Inventory, PersonalData, Recipient, RecipientDef, RegimeFacts, SubjectExport,
};
use crate::{ScopeContext, TableShape};

/// A regime: a law's vocabulary, its bases, kinds, grounds and exceptions,
/// laid over the declarations, in a crate of its own that depends on pgorm.
///
/// Its derives add its facts to recipients, activities, personal categories
/// and holds in an attribute namespace of its own, `#[derive(Activity,
/// gdpr::Activity)] #[gdpr(basis = Contract)]`, each implementing
/// [`Under<Self>`](Under) for the declaration, and refuse at compile time
/// what the facts cannot mean, a refusal reading another declaration or the
/// core's keys on the same one a constant the compiler evaluates (as
/// `pgorm::personal::check`'s are). [`refusals`](Self::refusals) reads the
/// facts back from their JSON, refusing what the derive refuses in its
/// words, so a declaration built as the program runs is refused as a
/// derived one is; [`check`](Self::check) refuses what only the whole
/// inventory shows. Its reports are [`RegimeReport`]s. A subject and a
/// classified category carry no regime's facts. A regime writes no SQL:
/// what it gives reaches the database only as its facts' JSON.
///
/// A regime with no derive of its own writes its facts by hand:
///
/// ```
/// use pgorm::ScopeContext;
/// use pgorm::personal::{
///     Declaration, FunctionSecurity, Hold, HoldDef, Inventory, Period, PersonalError, Regime,
///     Regimes, Under,
/// };
///
/// /// Asks each declaration whether its records are kept on paper.
/// struct Archive;
///
/// impl Regime for Archive {
///     const NAME: &'static str = "archive";
///
///     fn refusals(declaration: Declaration<'_>, facts: &str) -> Vec<String> {
///         match facts {
///             r#"{"paper":true}"# | r#"{"paper":false}"# => Vec::new(),
///             _ => vec![format!(
///                 "the {} `{}` does not say whether it is kept on paper",
///                 declaration.kind(),
///                 declaration.name(),
///             )],
///         }
///     }
///
///     fn check<R: Regimes, Cx: ScopeContext>(_: &Inventory<R, Cx>) -> Vec<String> {
///         Vec::new()
///     }
/// }
///
/// #[derive(Hold)]
/// struct ConsentRecords;
///
/// impl Under<Archive> for ConsentRecords {
///     fn facts() -> String {
///         r#"{"paper":false}"#.to_owned()
///     }
/// }
///
/// let inventory = Inventory::<(Archive,)>::new()
///     .functions(FunctionSecurity::Invoker)
///     .evidence(Period::Years(3), ConsentRecords)
///     .build()?;
/// assert_eq!(inventory.regimes(), ["archive"]);
/// assert_eq!(
///     inventory.holds()[0].facts().get("archive"),
///     Some(r#"{"paper":false}"#),
/// );
///
/// let refused = Inventory::<(Archive,)>::new()
///     .functions(FunctionSecurity::Invoker)
///     .evidence(Period::Years(3), HoldDef::new("tax_records"))
///     .build()
///     .expect_err("a hold without the archive's facts");
/// assert!(matches!(
///     refused,
///     pgorm::Error::Personal(PersonalError::Declaration(refusals))
///         if refusals == ["the hold `tax_records` declares no facts of the regime `archive`"]
/// ));
/// # Ok::<(), pgorm::Error>(())
/// ```
// [spec:pgorm:def:personal.regime]
// [spec:pgorm:req:personal.regime-checks]
pub trait Regime: 'static {
    /// The regime's name, lowercase letters, digits and `_`, which names it
    /// in the catalog, the reports and its facts: the key a declaration's
    /// [`RegimeFacts`] holds its facts under.
    const NAME: &'static str;

    /// What the regime refuses of `declaration`, whose facts under the
    /// regime are `facts`, the JSON object [`Under::facts`] writes: a
    /// refusal in the words the regime's derive refuses the declaration in,
    /// for facts it cannot read and for what they cannot mean, other
    /// declarations' facts it reads included, a category's activities'
    /// among them. Nothing for facts it reads and accepts.
    // [spec:pgorm:def:personal.regime-facts]
    fn refusals(declaration: Declaration<'_>, facts: &str) -> Vec<String>;

    /// What the regime refuses of the whole inventory, which no one
    /// declaration shows: given at [`build`](super::InventoryBuilder::build)
    /// once every declaration's facts are read and nothing else is refused,
    /// its refusals named by the regime in the inventory's refusal.
    fn check<R: Regimes, Cx: ScopeContext>(inventory: &Inventory<R, Cx>) -> Vec<String>;
}

/// A declaration's facts under the regime `R`: implemented by the regime's
/// derive on a recipient, an activity, a personal category or a hold, so
/// that an inventory applying `R` takes it.
// [spec:pgorm:def:personal.regime]
// [spec:pgorm:def:personal.regime-facts]
// [spec:pgorm:req:personal.regime-checks]
#[diagnostic::on_unimplemented(
    message = "`{Self}` declares no facts of the regime `{R}`",
    label = "an inventory applying `{R}` takes only declarations declaring its facts",
    note = "a declaration declares a regime's facts through the regime's derive beside its own, \
            as `#[derive(Activity, gdpr::Activity)]` does"
)]
pub trait Under<R: Regime> {
    /// The facts, one JSON object, its keys the regime's in the regime's
    /// own order, written the same on every machine.
    fn facts() -> String;
}

/// A declaration a regime gives facts on, as data.
// [spec:pgorm:def:personal.regime-facts]
#[derive(Clone, Copy, Debug)]
pub enum Declaration<'a> {
    /// A recipient.
    Recipient(&'a RecipientDef),
    /// An activity, its core keys, its gate and automated decisions among
    /// them, beside its facts for the regime to read.
    Activity(&'a ActivityDef),
    /// A personal category: a classified one carries no regime's facts.
    Category(&'a CategoryDef),
    /// A hold.
    Hold(&'a HoldDef),
}

impl<'a> Declaration<'a> {
    /// The name the regime's refusals name the declaration by.
    pub fn name(self) -> &'a str {
        match self {
            Self::Recipient(recipient) => recipient.name(),
            Self::Activity(activity) => activity.name(),
            Self::Category(category) => category.name(),
            Self::Hold(hold) => hold.name(),
        }
    }

    /// What it is, as a refusal names it: `recipient`, `activity`,
    /// `category` or `hold`.
    pub fn kind(self) -> &'static str {
        match self {
            Self::Recipient(_) => "recipient",
            Self::Activity(_) => "activity",
            Self::Category(_) => "category",
            Self::Hold(_) => "hold",
        }
    }

    /// Its facts under each regime that gives them.
    pub fn facts(self) -> &'a RegimeFacts {
        match self {
            Self::Recipient(recipient) => recipient.facts(),
            Self::Activity(activity) => activity.facts(),
            Self::Category(category) => category.facts(),
            Self::Hold(hold) => hold.facts(),
        }
    }
}

/// The regimes an inventory applies, as a type: `()` applies none, and a
/// tuple of up to eight [`Regime`]s, `(Gdpr, Ccpa)`, applies each.
// [spec:pgorm:req:personal.regime-checks]
// [spec:pgorm:sem:personal.regimes-several]
pub trait Regimes: sealed::Regimes + 'static {}

/// A regime's reading of a declaration's facts, its
/// [`refusals`](Regime::refusals).
pub(crate) type Reader = fn(Declaration<'_>, &str) -> Vec<String>;

/// Boxed declaration-level fact validator for a dynamic regime.
#[doc(hidden)]
pub type DynamicRefusalsFn = Box<dyn Fn(Declaration<'_>, &str) -> Vec<String> + Send + Sync>;

/// Boxed inventory-level validator for a dynamic regime.
#[doc(hidden)]
pub type DynamicCheckFn =
    Box<dyn Fn(&Inventory<(), crate::NoContext>) -> Vec<String> + Send + Sync>;

/// A regime applied dynamically at run time (for language bindings applying
/// built-in or host-language regimes in any runtime combination).
#[doc(hidden)]
pub struct DynamicRegime {
    /// The regime's name.
    pub name: String,
    /// Declaration-level fact validator returning refusals.
    pub refusals: DynamicRefusalsFn,
    /// Inventory-level validator returning refusals.
    pub check: DynamicCheckFn,
}

impl fmt::Debug for DynamicRegime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DynamicRegime")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// Fill `shape`'s declarations with the facts of `R` derived on `E`'s
/// personal categories, activities, recipients and holds, merging into any
/// facts `shape` already carries.
#[doc(hidden)]
pub fn fill_regime_facts<E, R>(shape: &mut TableShape)
where
    E: crate::Entity,
    R: Regimes,
    <E as super::EntityPersonal>::Categories: CategoriesUnder<R>,
{
    let reached = Reached::of::<R, <E as super::EntityPersonal>::Categories>();
    shape.visit_facts(&mut |kind, name, facts| {
        if let Some(found) = reached.found(kind, name) {
            for (regime, json) in found.iter() {
                *facts = facts.clone().with(regime, json);
            }
        }
    });
}

mod sealed {
    use super::{Inventory, Reader, ScopeContext};

    pub trait Regimes {
        /// Visit each regime's name and its reading of a declaration's
        /// facts, in the order the type names them.
        fn each(visit: &mut dyn FnMut(&'static str, Reader));

        /// What each regime refuses of `inventory`, each refusal named by
        /// its regime.
        fn check<Cx: ScopeContext>(inventory: &Inventory<Self, Cx>) -> Vec<String>
        where
            Self: Sized + super::Regimes;
    }
}

pub(crate) fn named_by(regime: &str, refusal: &str) -> String {
    format!("under the regime `{regime}`: {refusal}")
}

impl sealed::Regimes for () {
    fn each(_: &mut dyn FnMut(&'static str, Reader)) {}

    fn check<Cx: ScopeContext>(_: &Inventory<Self, Cx>) -> Vec<String> {
        Vec::new()
    }
}

impl Regimes for () {}

/// A declaration declaring the facts of every regime of `R`, as the bounds
/// of an inventory's typed paths ask of each declaration they reach.
// [spec:pgorm:req:personal.regime-checks]
// [spec:pgorm:sem:personal.regimes-several]
pub trait UnderAll<R: Regimes> {
    /// Its facts under each regime of `R`, and no other regime's.
    fn facts() -> RegimeFacts;
}

impl<D: ?Sized> UnderAll<()> for D {
    fn facts() -> RegimeFacts {
        RegimeFacts::new()
    }
}

macro_rules! regimes {
    ($($regime:ident),+) => {
        impl<$($regime: Regime),+> sealed::Regimes for ($($regime,)+) {
            fn each(visit: &mut dyn FnMut(&'static str, Reader)) {
                $(visit($regime::NAME, $regime::refusals);)+
            }

            fn check<Cx: ScopeContext>(inventory: &Inventory<Self, Cx>) -> Vec<String> {
                let mut refusals = Vec::new();
                $(
                    for refusal in $regime::check(inventory) {
                        refusals.push(named_by($regime::NAME, &refusal));
                    }
                )+
                refusals
            }
        }

        impl<$($regime: Regime),+> Regimes for ($($regime,)+) {}

        impl<D: ?Sized $(+ Under<$regime>)+, $($regime: Regime),+> UnderAll<($($regime,)+)> for D {
            fn facts() -> RegimeFacts {
                RegimeFacts::new()$(.with($regime::NAME, <D as Under<$regime>>::facts()))+
            }
        }
    };
}

regimes!(R1);
regimes!(R1, R2);
regimes!(R1, R2, R3);
regimes!(R1, R2, R3, R4);
regimes!(R1, R2, R3, R4, R5);
regimes!(R1, R2, R3, R4, R5, R6);
regimes!(R1, R2, R3, R4, R5, R6, R7);
regimes!(R1, R2, R3, R4, R5, R6, R7, R8);

/// What the regimes `R` walk of an entity as it joins an inventory: each
/// declaration its personal fields reach, by kind, with its facts under
/// each regime of `R`.
#[doc(hidden)]
#[derive(Debug, Default)]
pub struct Reached {
    recipients: Vec<(&'static str, RegimeFacts)>,
    activities: Vec<(&'static str, RegimeFacts)>,
    categories: Vec<(&'static str, RegimeFacts)>,
    holds: Vec<(&'static str, RegimeFacts)>,
}

/// What a declaration is, for the facts an entity's walk gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Recipient,
    Activity,
    Category,
    Hold,
}

impl Reached {
    /// What the categories `C` reach, each declaration once.
    pub(crate) fn of<R: Regimes, C: CategoriesUnder<R>>() -> Self {
        let mut reached = Self::default();
        C::reach(&mut reached);
        reached
    }

    fn found(&self, kind: Kind, name: &str) -> Option<&RegimeFacts> {
        let list = match kind {
            Kind::Recipient => &self.recipients,
            Kind::Activity => &self.activities,
            Kind::Category => &self.categories,
            Kind::Hold => &self.holds,
        };
        list.iter()
            .find(|(reached, _)| *reached == name)
            .map(|(_, facts)| facts)
    }

    /// `shape`'s declarations, each given the facts its type declares.
    // [spec:pgorm:def:personal.regime-facts]
    pub(crate) fn fill(&self, shape: &mut TableShape) {
        shape.visit_facts(&mut |kind, name, facts| {
            if let Some(found) = self.found(kind, name) {
                *facts = found.clone();
            }
        });
    }
}

fn reach(list: &mut Vec<(&'static str, RegimeFacts)>, name: &'static str, facts: RegimeFacts) {
    if !list.iter().any(|(seen, _)| *seen == name) {
        list.push((name, facts));
    }
}

/// A list of personal categories, `(First, (Second, ()))`, each declaring
/// the facts of every regime of `R`, as every activity, hold and recipient
/// it reaches does: what an entity's categories are bound by to join an
/// inventory applying `R`.
// [spec:pgorm:req:personal.regime-checks]
pub trait CategoriesUnder<R: Regimes> {
    #[doc(hidden)]
    fn reach(reached: &mut Reached);
}

impl<R: Regimes> CategoriesUnder<R> for () {
    fn reach(_: &mut Reached) {}
}

impl<R: Regimes, C, T> CategoriesUnder<R> for (C, T)
where
    C: PersonalData + UnderAll<R>,
    C::Activities: ActivitiesUnder<R>,
    C::Hold: HoldUnder<R>,
    T: CategoriesUnder<R>,
{
    fn reach(reached: &mut Reached) {
        reach(
            &mut reached.categories,
            <C as DataCategory>::NAME,
            <C as UnderAll<R>>::facts(),
        );
        <C::Activities as ActivitiesUnder<R>>::reach(reached);
        <C::Hold as HoldUnder<R>>::reach(reached);
        T::reach(reached);
    }
}

/// A list of activities, `(First, (Second, ()))`, each declaring the facts
/// of every regime of `R`, as each of its recipients does.
// [spec:pgorm:req:personal.regime-checks]
pub trait ActivitiesUnder<R: Regimes> {
    #[doc(hidden)]
    fn reach(reached: &mut Reached);
}

impl<R: Regimes> ActivitiesUnder<R> for () {
    fn reach(_: &mut Reached) {}
}

impl<R: Regimes, A, T> ActivitiesUnder<R> for (A, T)
where
    A: Activity + UnderAll<R>,
    A::Recipients: RecipientsUnder<R>,
    T: ActivitiesUnder<R>,
{
    fn reach(reached: &mut Reached) {
        reach(
            &mut reached.activities,
            <A as Activity>::NAME,
            <A as UnderAll<R>>::facts(),
        );
        <A::Recipients as RecipientsUnder<R>>::reach(reached);
        T::reach(reached);
    }
}

/// A list of recipients, `(First, (Second, ()))`, each declaring the facts
/// of every regime of `R`.
// [spec:pgorm:req:personal.regime-checks]
pub trait RecipientsUnder<R: Regimes> {
    #[doc(hidden)]
    fn reach(reached: &mut Reached);
}

impl<R: Regimes> RecipientsUnder<R> for () {
    fn reach(_: &mut Reached) {}
}

impl<R: Regimes, P, T> RecipientsUnder<R> for (P, T)
where
    P: Recipient + UnderAll<R>,
    T: RecipientsUnder<R>,
{
    fn reach(reached: &mut Reached) {
        reach(
            &mut reached.recipients,
            <P as Recipient>::NAME,
            <P as UnderAll<R>>::facts(),
        );
        T::reach(reached);
    }
}

/// A category's hold, declaring the facts of every regime of `R`, or `()`
/// for a category with none.
// [spec:pgorm:req:personal.regime-checks]
pub trait HoldUnder<R: Regimes> {
    #[doc(hidden)]
    fn reach(reached: &mut Reached);
}

impl<R: Regimes> HoldUnder<R> for () {
    fn reach(_: &mut Reached) {}
}

impl<R: Regimes, H: Hold + UnderAll<R>> HoldUnder<R> for H {
    fn reach(reached: &mut Reached) {
        reach(
            &mut reached.holds,
            <H as Hold>::NAME,
            <H as UnderAll<R>>::facts(),
        );
    }
}

/// A hold an inventory applying `R` keeps its evidence for: a [`HoldDef`],
/// carrying the facts it was built with, or a derived [`Hold`] declaring the
/// facts of every regime of `R`, its declaration carrying them.
// [spec:pgorm:req:personal.regime-checks]
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a hold declaring the facts of every regime of `{R}`",
    note = "the evidence's hold is a `HoldDef`, or a type deriving `Hold` and each regime's own \
            hold derive"
)]
pub trait IntoHoldDef<R: Regimes> {
    /// The hold as data, carrying its facts under each regime of `R`.
    fn into_hold_def(self) -> HoldDef;
}

impl<R: Regimes> IntoHoldDef<R> for HoldDef {
    fn into_hold_def(self) -> HoldDef {
        self
    }
}

impl<R: Regimes, H: Hold + UnderAll<R>> IntoHoldDef<R> for H {
    fn into_hold_def(self) -> HoldDef {
        H::def().with_facts(<H as UnderAll<R>>::facts())
    }
}

/// A report a regime writes: a value computed from what it reports on and
/// the facts of its [`Regime`](Self::Regime) that carries, and from what the
/// program supplies that no declaration holds, and from nothing else. It
/// holds what the declarations say and what the program supplied, never
/// what the organisation alone knows; it serializes as data and displays as
/// a Markdown document.
///
/// [`ReportOfInventory`] computes one from an inventory: a record of
/// processing, a processor's record, a notice's or a policy's facts;
/// [`ReportOfExport`] from a subject's export, such as the fields a subject
/// may take elsewhere; and [`ReportOfErasure`] from an erasure report.
// [spec:pgorm:def:personal.regime-reports]
pub trait RegimeReport: serde::Serialize + fmt::Display {
    /// The regime whose facts the report reads.
    type Regime: Regime;
}

/// A regime's report computed from an inventory and the facts of the
/// regime it carries.
// [spec:pgorm:def:personal.regime-reports]
pub trait ReportOfInventory: RegimeReport + Sized {
    /// What the program supplies that no declaration holds, a customer's
    /// name among it: `()` for a report needing nothing.
    type Supplied: ?Sized;

    /// The report of `inventory`, from the facts of its regime that the
    /// inventory's declarations carry and from `supplied`. An inventory not
    /// applying the regime carries none of its facts.
    fn of_inventory<R: Regimes, Cx: ScopeContext>(
        inventory: &Inventory<R, Cx>,
        supplied: &Self::Supplied,
    ) -> Self;
}

/// A regime's report computed from a subject's export, the facts of the
/// regime its declarations carry, and what the program supplies: the
/// fields a subject may take elsewhere, or the facts a response to their
/// request names.
// [spec:pgorm:def:personal.regime-reports]
pub trait ReportOfExport: RegimeReport + Sized {
    /// What the program supplies that no declaration holds: `()` for a
    /// report needing nothing.
    type Supplied: ?Sized;

    /// The report of `export`, from the facts of its regime that the
    /// export's declarations carry and from `supplied`.
    fn of_export(export: &SubjectExport, supplied: &Self::Supplied) -> Self;
}

/// A regime's report computed from an erasure report, the facts of the
/// regime its categories and recipients carry, and what the program
/// supplies: what an erasure's answer to its subject names.
// [spec:pgorm:def:personal.regime-reports]
pub trait ReportOfErasure: RegimeReport + Sized {
    /// What the program supplies that no declaration holds: `()` for a
    /// report needing nothing.
    type Supplied: ?Sized;

    /// The report of `erasure`, from the facts of its regime that the
    /// report's categories and recipients carry and from `supplied`.
    fn of_erasure(erasure: &ErasureReport, supplied: &Self::Supplied) -> Self;
}

impl TableShape {
    /// Visit each declaration a personal column's category reaches, with
    /// its facts: the category, its activities and their recipients, and
    /// its hold. A classified category carries no regime's facts and is not
    /// visited.
    pub(crate) fn visit_facts(&mut self, visit: &mut dyn FnMut(Kind, &str, &mut RegimeFacts)) {
        for column in &mut self.columns {
            if let Some(ColumnData::Personal { category, .. }) = &mut column.def.data {
                Arc::make_mut(category).visit_facts(visit);
            }
        }
    }
}
