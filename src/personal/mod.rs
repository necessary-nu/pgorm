//! Personal and classified data, declared once as types.
//!
//! A program declares, in a privacy module of its own: its **subjects**,
//! whose data it is, each a [`ValueType`](crate::ValueType) newtype of the
//! identifier its values are ([`Subject`](trait@Subject)); its **recipients**, to whom the
//! data goes ([`Recipient`](trait@Recipient)); its **processing activities**, why it
//! processes the data, shared with whom, and whether a subject's choice
//! gates it ([`Activity`](trait@Activity)); the **holds** that keep data past a subject's
//! erasure ([`Hold`](trait@Hold)); the **classification scheme** its categories are
//! levelled by ([`Classification`](trait@Classification)); and its **categories**, personal
//! ([`PersonalData`](trait@PersonalData)) or classified data relating to no subject
//! ([`ClassifiedData`](macro@ClassifiedData)), each naming the activity
//! serving it, how long it is kept and what erasing it means.
//!
//! A field holding personal or classified data names its category and
//! nothing else, `#[pgorm(personal = CvAnswer)]` or
//! `#[pgorm(classified = ApiToken)]`, and a column holding a subject's
//! identifier says whose its row is by its type: nothing is written on it.
//! A personal field's subjects are its row's one subject column, or what
//! its `of` names: a subject column, `via(E)` an entity the model is related
//! to, `any(..)` or `all(..)` of several. What the declarations cannot mean
//! does not compile, each refusal in pgorm's words naming the model, the
//! field and the category.
//!
//! ```
//! mod privacy {
//!     use pgorm::personal::*;
//!     use pgorm::ValueType;
//!
//!     #[derive(Clone, Copy, Debug, PartialEq, ValueType, Subject)]
//!     #[pgorm(subject(name = "educator", label = "Educators"))]
//!     pub struct EducatorId(pub i64);
//!
//!     #[derive(Recipient)]
//!     #[pgorm(kind = Processor, countries = ["AU"])]
//!     pub struct Hosting;
//!
//!     #[derive(Activity)]
//!     #[pgorm(
//!         purposes = ["matching educators with schools"],
//!         recipients = (Hosting,),
//!         gate = none,
//!         automated_decisions = [],
//!     )]
//!     pub struct Placement;
//!
//!     #[derive(PersonalData)]
//!     #[pgorm(label = "CV answer", activity = Placement, retain = until_erasure, erase = delete_row)]
//!     pub struct CvAnswer;
//! }
//!
//! mod cv_answer {
//!     use pgorm::entity::prelude::*;
//!
//!     #[derive(Clone, PartialEq, Entity)]
//!     #[pgorm(table_name = "cv_answer")]
//!     pub struct Model {
//!         #[pgorm(primary_key)]
//!         pub id: i32,
//!         pub educator_id: super::privacy::EducatorId,
//!         #[pgorm(personal = super::privacy::CvAnswer, personal_label = "CV answer: qualifications")]
//!         pub qualifications: String,
//!     }
//!
//!     #[derive(Copy, Clone, Debug, Relation)]
//!     pub enum Relation {}
//! }
//!
//! use pgorm::{Column, personal::Link};
//!
//! # fn main() {
//! let def = cv_answer::Column::Qualifications.def();
//! let (category, link) = def.get_personal().expect("a personal column");
//! assert_eq!(category.name(), "cv_answer");
//! assert_eq!(link, &Link::Column("educator_id".to_owned()));
//! assert_eq!(
//!     cv_answer::Column::EducatorId.def().get_subject().map(|s| s.name()),
//!     Some("educator"),
//! );
//! # }
//! ```
//!
//! Every declaration is also data a program can build as it runs
//! ([`SubjectDef`], [`RecipientDef`], [`ActivityDef`], [`HoldDef`],
//! [`ClassificationDef`], [`CategoryDef`]), each derive's trait giving its
//! own, and a column's part is its [`ColumnDef`](crate::ColumnDef)'s, so an
//! entity and a [`TableShape`](crate::TableShape) built as the program runs
//! reach an inventory by one path, and
//! [`TableShape::check_personal`](crate::TableShape::check_personal) refuses
//! a shape for what the compile-time checks refuse an entity for, in the
//! same words.
//!
//! No law shapes the declarations. A law's vocabulary is a **regime**, a
//! crate of its own implementing `Regime`, whose derives add its facts to
//! recipients, activities, personal categories and holds through `Under`,
//! and an inventory names the regimes it applies as a type,
//! `Inventory::<(Gdpr, Ccpa)>`, refusing a declaration lacking one's facts
//! (with the `with-json` feature).
//!
//! An `Inventory` lists a program's entities, generates the database layer
//! its declarations compile into, frozen as a migration, and calls it:
//! `export` and `erase` gather and erase one person's data, `opt_out` and
//! `opt_in` record their choices for gated activities, each under a check
//! that the database's layer is the inventory's, and `verify` reads the
//! database's catalogs for what the inventory cannot see. The user guide's
//! [Personal data](crate::guide::personal_data) chapter teaches it.
//!
//! pgorm supplies an inventory of the personal and classified data a
//! program's entities and models hold, and the mechanics to act on it.
//! Whether the inventory is right, and whether the application meets a law
//! or a standard, are the application's: nothing here makes an application
//! compliant with the GDPR, the UK GDPR, the CCPA, the Australian Privacy
//! Principles, the Cyber Resilience Act or the NIS2 Directive, or with SOC 2,
//! ISO/IEC 27001 or ISO/IEC 27701.

// [spec:pgorm:def:personal.boundary]

mod activity;
mod category;
#[doc(hidden)]
pub mod check;
mod classification;
mod column;
mod comment;
mod countries;
mod facts;
pub(crate) mod gate;
mod hold;
#[cfg(feature = "with-json")]
mod inventory;
mod link;
mod probe;
mod purpose;
mod recipient;
#[cfg(feature = "with-json")]
mod regime;
mod shape;
mod shape_gate;
mod subject;

use std::sync::Arc;

use pgorm_query::ValueType;

use crate::{ScopeContext, Value};

pub use activity::*;
pub use category::*;
pub use classification::*;
pub(crate) use comment::column_comment;
pub use facts::*;
#[doc(hidden)]
pub use gate::{ViaTarget, scope_parameter};
pub use hold::*;
#[cfg(feature = "with-json")]
pub use inventory::*;
pub use link::*;
pub use probe::SubjectColumn;
#[doc(hidden)]
pub use probe::{ClassificationFacts, Clock, ErasureInto, Probe, Probe2, Text, Unprobed};
#[doc(hidden)]
pub use purpose::PurposeCheck;
pub use recipient::*;
#[cfg(feature = "with-json")]
pub use regime::*;
#[doc(hidden)]
pub use shape_gate::ShapeGate;
pub use subject::*;

/// The derives of this module's traits, each sharing its trait's name, and
/// `ClassifiedData`, which implements [`DataCategory`] alone.
#[cfg(feature = "macros")]
pub use pgorm_macros::{
    Activity, Classification, ClassifiedData, Hold, PersonalData, Recipient, Subject,
};

/// A kind of data subject: the type of the identifier its values are, each
/// value identifying one person, or one household where a regime counts a
/// household's data personal. `#[derive(Subject)]` on a
/// [`ValueType`](crate::ValueType) newtype implements it, and a model's
/// field of the type, or an `Option` of it, is a subject column.
// [spec:pgorm:def:personal.subject]
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a subject",
    note = "a subject is a `ValueType` newtype of its identifier deriving `Subject`"
)]
pub trait Subject: ValueType + Into<Value> + Clone + 'static {
    /// The subject's name: lowercase letters, digits and `_`, at most 52
    /// bytes.
    const NAME: &'static str;

    /// The declaration as data, as a program building it as it runs would
    /// write it.
    fn def() -> SubjectDef;

    /// The subject as data, shared: what a subject column's
    /// [`ColumnDef`](crate::ColumnDef) holds.
    #[doc(hidden)]
    fn shared() -> Arc<SubjectDef> {
        Arc::new(Self::def())
    }
}

/// A recipient, or a category of recipients, the data is disclosed to.
/// `#[derive(Recipient)]` on a unit struct implements it.
// [spec:pgorm:def:personal.recipient]
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a recipient",
    note = "a recipient is a unit struct deriving `Recipient`, naming its `kind` and `countries`"
)]
pub trait Recipient: 'static {
    /// The name the catalog, the reports and a refusal name it by.
    const NAME: &'static str;

    /// The ISO 3166-1 alpha-2 codes of the countries it receives or holds
    /// the data in, as written: what a regime's derive reads in a constant
    /// check of its own facts on the recipient.
    const COUNTRIES: &'static [&'static str];

    /// The declaration as data, as a program building it as it runs would
    /// write it.
    fn def() -> RecipientDef;
}

/// Marker for a [`ScopeContext`] holding no processing activity.
// [spec:pgorm:req:personal.gated]
// [spec:pgorm:req:personal.purpose]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NoActivity;

/// Implemented by every type that stands for a processing activity in a
/// [`ScopeContext`], and not by [`NoActivity`]: what a gated entity's
/// `ScopedIn` bound asks of its context's activity.
// [spec:pgorm:req:personal.gated]
#[doc(hidden)]
pub trait HasActivity {}

impl<A: Activity> HasActivity for A {}

/// Marker activity for a dynamic binding context (`pgorm-bindings`'s
/// `Scoping`): satisfies `HasActivity` and `Serves` at the type level while
/// enforcing gates and purpose limitation at run time from the context's
/// actual [`ActivityDef`].
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DynamicActivity;

impl HasActivity for DynamicActivity {}

impl<C: ?Sized> Serves<DynamicActivity> for C {}

/// Type-level flag for whether a gate or set of categories is gated.
// [spec:pgorm:req:personal.gated]
#[doc(hidden)]
pub trait GateFlag {
    /// Logical OR with `Other`: `Gated` if either is `Gated`.
    type Or<Other: GateFlag>: GateFlag;
}

/// Type-level flag: no gate (`gate = none` everywhere and no `#[pgorm(gated)]`).
// [spec:pgorm:req:personal.gated]
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ungated;

/// Type-level flag: gated (at least one `opt_out` / `opt_in` activity or `#[pgorm(gated)]`).
// [spec:pgorm:req:personal.gated]
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gated;

impl GateFlag for Ungated {
    type Or<Other: GateFlag> = Other;
}

impl GateFlag for Gated {
    type Or<Other: GateFlag> = Gated;
}

/// Type-level representation of an activity's `gate` key.
// [spec:pgorm:req:personal.gated]
#[doc(hidden)]
pub trait ActivityGate {
    /// Whether this gate gates statements (`Gated` for `opt_out`/`opt_in`, `Ungated` for `none`).
    type IsGated: GateFlag;
}

/// Type-level marker for `gate = none`.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GateNone;

/// Type-level marker for `gate = opt_out`.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GateOptOut;

/// Type-level marker for `gate = opt_in`.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GateOptIn;

impl ActivityGate for GateNone {
    type IsGated = Ungated;
}

impl ActivityGate for GateOptOut {
    type IsGated = Gated;
}

impl ActivityGate for GateOptIn {
    type IsGated = Gated;
}

/// Whether a list of activities `(First, (Second, ()))` includes any gated
/// activity (`opt_out` or `opt_in`).
// [spec:pgorm:req:personal.gated]
#[doc(hidden)]
pub trait ActivitiesGated {
    type IsGated: GateFlag;
}

impl ActivitiesGated for () {
    type IsGated = Ungated;
}

impl<A: Activity, Rest: ActivitiesGated> ActivitiesGated for (A, Rest) {
    type IsGated = <<A::GateType as ActivityGate>::IsGated as GateFlag>::Or<Rest::IsGated>;
}

/// Whether a list of personal categories `(First, (Second, ()))` reaches any
/// gated activity (`opt_out` or `opt_in`).
// [spec:pgorm:req:personal.gated]
#[doc(hidden)]
pub trait CategoriesGated {
    type IsGated: GateFlag;
}

impl CategoriesGated for () {
    type IsGated = Ungated;
}

impl<C: PersonalData, Rest: CategoriesGated> CategoriesGated for (C, Rest)
where
    C::Activities: ActivitiesGated,
{
    type IsGated = <<C::Activities as ActivitiesGated>::IsGated as GateFlag>::Or<Rest::IsGated>;
}

/// Implemented for each personal category `Self` and each activity `A` that
/// serves it (by `#[derive(PersonalData)]`), and for [`NoActivity`] on every
/// category (a statement under no activity is outside purposes).
// [spec:pgorm:req:personal.purpose]
#[doc(hidden)]
pub trait Serves<A: ?Sized> {}

// [spec:pgorm:req:personal.purpose]
impl<C: ?Sized> Serves<NoActivity> for C {}

/// Every personal field of `Self` (an entity's whole `Model` / `ActiveModel`)
/// belongs to a category serving `Act`, or `Act` is [`NoActivity`].
// [spec:pgorm:req:personal.purpose]
pub trait PurposeAllowed<Act: ?Sized> {}

/// The column at discriminant `COLUMN` of `Self` is either not personal or
/// belongs to a category serving `Act`, or `Act` is [`NoActivity`].
// [spec:pgorm:req:personal.purpose]
#[doc(hidden)]
pub trait ColumnPurpose<const COLUMN: usize, Act: ?Sized> {}

/// Every column a [`PartialModel`](crate::PartialModel) selects is either not
/// personal or belongs to a category serving `Act`, or `Act` is [`NoActivity`].
// [spec:pgorm:req:personal.purpose]
pub trait PartialModelPurpose<Act: ?Sized> {}

/// A processing activity: one entry of a record of processing.
/// `#[derive(Activity)]` on a unit struct implements it, and implements
/// [`ScopeContext`] for it, a context holding the activity and no scope.
// [spec:pgorm:def:personal.activity]
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a processing activity",
    note = "an activity is a unit struct deriving `Activity`, naming its `purposes`, `gate` and \
            `automated_decisions`"
)]
pub trait Activity: ScopeContext + 'static {
    /// The name the catalog, the reports and a refusal name it by.
    const NAME: &'static str;

    /// Which subjects' data it processes, by their choices.
    const GATE: Gate;

    /// The kinds of decision it makes or substantially informs that could
    /// significantly affect a person, as written.
    const AUTOMATED_DECISIONS: &'static [&'static str];

    /// What it does with a restricted subject's data.
    const WHEN_RESTRICTED: WhenRestricted;

    /// Type-level gate marker (`GateNone`, `GateOptOut` or `GateOptIn`), read
    /// by an entity's `ScopedIn` bound (`personal.gated`).
    #[doc(hidden)]
    type GateType: ActivityGate;

    /// The recipients it discloses the data to, as a list of their types,
    /// `(First, (Second, ()))`, which an inventory's regimes walk
    /// (`personal.regime-checks`).
    type Recipients;

    /// The declaration as data, as a program building it as it runs would
    /// write it.
    fn def() -> ActivityDef;
}

/// A reason a category's fields are kept past a subject's erasure until
/// their period ends. `#[derive(Hold)]` on a unit struct implements it.
// [spec:pgorm:def:personal.hold]
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a hold",
    note = "a hold is a unit struct deriving `Hold`"
)]
pub trait Hold: 'static {
    /// The name the catalog, the reports and a refusal name it by.
    const NAME: &'static str;

    /// The declaration as data, as a program building it as it runs would
    /// write it.
    fn def() -> HoldDef;
}

/// The program's classification scheme, each variant of the enum one of its
/// levels, ranked in the order they are written, lowest first.
/// `#[derive(Classification)]` on a fieldless enum implements it.
// [spec:pgorm:def:personal.classification]
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a classification scheme",
    note = "a classification scheme is a fieldless enum deriving `Classification`"
)]
pub trait Classification: 'static {
    /// The scheme's name, by which an inventory tells categories levelled
    /// by two schemes apart.
    const NAME: &'static str;

    /// The variants, as written, lowest first.
    #[doc(hidden)]
    const VARIANTS: &'static [&'static str];

    /// The level's rank, `0` the lowest.
    fn rank(&self) -> usize;

    /// The declaration as data, as a program building it as it runs would
    /// write it.
    fn def() -> ClassificationDef;

    /// The level as data, `None` only where `rank` passes the scheme's
    /// levels.
    fn level(&self) -> Option<Level> {
        Self::def().level_at(self.rank())
    }
}

/// A category of personal or classified data, shared by every field naming
/// it. `#[derive(PersonalData)]` and `#[derive(ClassifiedData)]` on a unit
/// struct implement it.
// [spec:pgorm:def:personal.category]
// [spec:pgorm:def:personal.classified]
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a category of personal or classified data",
    note = "a category is a unit struct deriving `PersonalData` or `ClassifiedData`"
)]
pub trait DataCategory: 'static {
    /// The name the catalog, the reports and a refusal name it by.
    const NAME: &'static str;

    /// What a model's checks read of the category.
    #[doc(hidden)]
    const FACTS: check::CategoryFacts<'static>;

    /// The declaration as data, as a program building it as it runs would
    /// write it.
    fn def() -> CategoryDef;

    /// The category as data, shared: what a personal or classified column's
    /// [`ColumnDef`](crate::ColumnDef) holds.
    #[doc(hidden)]
    fn shared() -> Arc<CategoryDef> {
        Arc::new(Self::def())
    }
}

/// A category of personal data, each of its fields relating to a subject.
/// `#[derive(PersonalData)]` on a unit struct implements it.
// [spec:pgorm:def:personal.category]
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a category of personal data",
    note = "a personal category is a unit struct deriving `PersonalData`"
)]
pub trait PersonalData: DataCategory {
    /// The activities processing it, as a list of their types, `(First,
    /// (Second, ()))`, which an inventory's regimes walk
    /// (`personal.regime-checks`).
    type Activities;

    /// The hold its fields are kept past a subject's erasure for, or `()`.
    type Hold;
}

/// What an entity's container declares of personal data:
/// `#[pgorm(no_personal_data)]` and `#[pgorm(gated)]`. The `Entity` derive
/// implements it for every entity.
// [spec:pgorm:req:personal.no-personal-data]
// [spec:pgorm:def:personal.gate]
// [spec:pgorm:req:personal.regime-checks]
pub trait EntityPersonal {
    /// The table links a subject and holds nothing personal beyond the link:
    /// the program reviewed it.
    const NO_PERSONAL_DATA: bool = false;

    /// The table is gated though none of its categories' activities is.
    const GATED: bool = false;

    /// The personal categories its fields name, each once, as a list of
    /// their types, `(First, (Second, ()))`, which an inventory's regimes
    /// walk (`personal.regime-checks`).
    type Categories;

    /// Metadata for each `via(E)` target entity referenced by this entity's
    /// personal fields, used by statement gates at run time.
    #[doc(hidden)]
    fn via_targets() -> Vec<ViaTarget> {
        vec![]
    }
}

/// Why declarations of personal or classified data were refused, or a call
/// of the layer they generate was refused before anything was read or
/// changed.
#[derive(thiserror::Error, Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum PersonalError {
    /// Declarations that cannot mean anything, each refusal in the words the
    /// compile-time check of a derived declaration gives it.
    // [spec:pgorm:def:personal.as-data]
    #[error("{}", .0.join("; "))]
    Declaration(Vec<String>),
    /// The layer frozen in a migration file, or holding the database's
    /// catalog, is not the layer the declarations write: `from` says where
    /// the frozen layer was read, `frozen` the digest it holds, `None` where
    /// there is none, and `current` the digest the declarations write. A
    /// call of the layer refused for it read and changed nothing.
    // [spec:pgorm:req:personal.drift]
    // [spec:pgorm:req:personal.export]
    #[error("{}", drift(.from, .frozen.as_deref(), .current))]
    Drift {
        /// Where the frozen layer was read.
        from: LayerSource,
        /// The digest it holds.
        frozen: Option<String>,
        /// The digest the declarations write.
        current: String,
    },
    /// The migrations the drift test reads could not be read.
    // [spec:pgorm:req:personal.drift]
    #[error("the migrations in `{dir}` could not be read: {error}")]
    Unreadable {
        /// The directory read.
        dir: String,
        /// What reading it refused.
        error: String,
    },
    /// A call for a subject the inventory holds no field of, which its
    /// layer has no function for. Nothing was sent.
    // [spec:pgorm:req:personal.export]
    #[error(
        "the inventory holds no subject `{subject}`: its subjects are those its tables' subject \
         columns identify"
    )]
    UnknownSubject {
        /// The name the call gave.
        subject: String,
    },
    /// A call that pseudonymises — erasing a subject, sweeping expired data
    /// or disposing of a scope — given no key. Nothing was sent.
    // [spec:pgorm:req:personal.erase]
    // [spec:pgorm:req:personal.offboarding]
    // [spec:pgorm:sem:personal.sweep]
    #[error("{}", key_required(.call, .subject.as_deref(), .categories))]
    KeyRequired {
        /// The call refused, `erase`, `sweep` or `dispose_scope`.
        call: &'static str,
        /// The name of the subject whose erasure was refused, `None` for a
        /// call not naming one subject.
        subject: Option<String>,
        /// The categories pseudonymising, by name.
        categories: Vec<String>,
    },
    /// A pseudonymisation key shorter than 32 bytes.
    // [spec:pgorm:req:personal.key]
    #[error("a pseudonymisation key holds at least 32 bytes, and this one holds {length}")]
    KeyTooShort {
        /// How many bytes it holds, fewer than 32.
        length: usize,
    },
    /// A call for an activity the inventory does not declare. Nothing was
    /// sent.
    // [spec:pgorm:req:personal.choices]
    #[error(
        "the inventory holds no activity `{activity}`: its activities are those serving its \
         tables' personal categories"
    )]
    UnknownActivity {
        /// The name the call gave.
        activity: String,
    },
    /// A choice for an activity whose gate is `none`, which no subject's
    /// choice gates. Nothing was sent.
    // [spec:pgorm:req:personal.choices]
    #[error("the activity `{activity}` has gate `none`, so no subject's choice gates it")]
    Ungated {
        /// The activity's name.
        activity: String,
    },
    /// A disclosure naming an activity, recipient or category not declared
    /// for it, or naming no category. Nothing was sent.
    // [spec:pgorm:req:personal.disclose]
    #[error("{0}")]
    Undeclared(String),
    /// A scope's export or disposal called on an inventory whose context
    /// holds no scope. Nothing was sent.
    // [spec:pgorm:req:personal.offboarding]
    #[error(
        "the inventory holds no scope, so `{call}` has no customer scope to act on: declare the \
         inventory under a scoped context"
    )]
    Unscoped {
        /// The call refused, `export_scope` or `dispose_scope`.
        call: &'static str,
    },
    /// A scope's export or disposal called with a context holding a scope
    /// of the inventory under [`Every`](crate::Every), which reaches every
    /// customer rather than one. Nothing was sent.
    // [spec:pgorm:req:personal.offboarding]
    #[error(
        "`{call}` acts on one customer's scope, and the context holds `{scope}` under `Every`: \
         give it one value of `{scope}` instead"
    )]
    EveryScope {
        /// The call refused, `export_scope` or `dispose_scope`.
        call: &'static str,
        /// The scope held under `Every`.
        scope: &'static str,
    },
    /// An access-record file or drift check asked of an inventory naming no
    /// access record's role.
    // [spec:pgorm:req:personal.access-record]
    #[error(
        "the inventory names no access record's role: call `access_record(role)` when building \
         the inventory"
    )]
    NoAccessRecord,
    /// A sweep batch size outside the positive 32-bit integer range
    /// `1..=2147483647`. Nothing was sent.
    // [spec:pgorm:sem:personal.sweep]
    #[error("a sweep batch size must be between 1 and 2147483647, and this one is {batch}")]
    InvalidBatch {
        /// The batch size given.
        batch: u32,
    },
    /// Restriction (`restrict` or `unrestrict`) called on an inventory not
    /// declared [`restrictable`](InventoryBuilder::restrictable). Nothing was
    /// sent.
    // [spec:pgorm:req:personal.restriction]
    #[error(
        "the inventory is not `restrictable()`, so `{call}` is not declared: build the \
         inventory with `.restrictable()` and gate every personal table"
    )]
    NotRestrictable {
        /// The call refused, `restrict` or `unrestrict`.
        call: &'static str,
    },
}

/// Where the frozen layer a [`PersonalError::Drift`] names was read.
// [spec:pgorm:req:personal.drift]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayerSource {
    /// The last migration file freezing a layer, by name, `None` where no
    /// file freezes one: the drift test's.
    File(Option<String>),
    /// The database's catalog, which a call of the layer and
    /// [`Inventory::verify`] read.
    Database,
}

/// What [`PersonalError::KeyRequired`] says.
fn key_required(call: &str, subject: Option<&str>, categories: &[String]) -> String {
    let names = listed_names(categories);
    match (subject, call) {
        (Some(subject), _) => format!(
            "erasing the subject `{subject}` pseudonymises {names}, so it is given the key: \
             `inventory.key(&key).{call}(..)`"
        ),
        (None, "sweep") => format!(
            "sweeping expired data pseudonymises {names}, so it is given the key: \
             `inventory.key(&key).{call}(..)`"
        ),
        (None, _) => format!(
            "disposing of a scope pseudonymises {names}, so it is given the key: \
             `inventory.key(&key).{call}(..)`"
        ),
    }
}

/// `names`, each quoted: `` `a` ``, `` `a` and `b` ``.
fn listed_names(names: &[String]) -> String {
    let quoted: Vec<String> = names.iter().map(|name| format!("`{name}`")).collect();
    match quoted.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    }
}

/// What [`PersonalError::Drift`] says.
fn drift(from: &LayerSource, frozen: Option<&str>, current: &str) -> String {
    let answer = "freeze a new file with `Inventory::migration_file`, never edit the last";
    match (from, frozen) {
        (LayerSource::File(Some(file)), Some(frozen)) => format!(
            "`{file}` freezes the personal-data layer at the digest {frozen}, and the declarations \
             write {current}: {answer}"
        ),
        (LayerSource::Database, Some(frozen)) => format!(
            "the database's personal-data layer is at the digest {frozen}, and the declarations \
             write {current}: migrate it to the file freezing them, and nothing is read or \
             changed until then"
        ),
        (LayerSource::Database, None) => format!(
            "the database holds no personal-data layer, and the declarations write {current}: \
             migrate it to the file freezing them, and nothing is read or changed until then"
        ),
        _ => format!(
            "no file freezes the personal-data layer, and the declarations write {current}: \
             {answer}"
        ),
    }
}
