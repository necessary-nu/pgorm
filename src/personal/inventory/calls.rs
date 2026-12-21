//! The calls an inventory makes of its layer for one person: export,
//! erasure, choices, restrictions, disclosures and recipients, plus scope
//! export, disposal and retention sweep, each under the digest check and each
//! with a `_for` form taking a context first, the pseudonymisation key an
//! erasure, sweep or scope disposal is lent, and the choice view lending a
//! statement and who made it.

mod choice_view;

use std::fmt;

use pgorm_driver::error::SqlState;
use pgorm_driver::types::ToSql;
use pgorm_query::{Mask, Value};

use super::super::{Gate, LayerSource, PersonalError, Subject};
use super::choices::ChoiceReport;
pub use super::choices::IdentifiesActivity;
use super::disclosure::Disclosure;
use super::erasure::ErasureReport;
use super::exported::SubjectExport;
use super::layer::{Call, CallArg};
use super::records::{DisclosureRecord, Recipients};
use super::scope::{DisposalReport, ScopeExport};
use super::sweep::SweepReport;
use super::{Inventory, PERSONAL, Regimes};
use crate::database::{LayerSql, ScrubbedSql};
use crate::{
    Connection, ConnectionMut, CoveredBy, DynScopeContext, Error, HoldsNoScope, NoContext, Reads,
    RunsOn, ScopeContext, ValueHolder, Writes,
};

/// One person, by their subject and the identifier their values are: what
/// an inventory's calls are given. A value of a [`Subject`](trait@Subject)
/// is one, `EducatorId(7)`, and so is a [`SubjectValue`], for a subject
/// declared as data.
// [spec:pgorm:req:personal.export]
pub trait Identifies {
    /// The subject's name, which picks the layer's `<verb>_<subject>`
    /// function.
    fn subject(&self) -> &str;

    /// The identifier, as the layer's functions take it.
    fn identifier(&self) -> Value;
}

impl<S: Subject> Identifies for S {
    fn subject(&self) -> &str {
        S::NAME
    }

    fn identifier(&self) -> Value {
        self.clone().into()
    }
}

/// One person of a subject declared as data, a
/// [`SubjectDef`](super::super::SubjectDef): the subject's name and their
/// identifier, of the subject's key type.
// [spec:pgorm:req:personal.export]
#[derive(Clone, Debug, PartialEq)]
pub struct SubjectValue {
    subject: String,
    identifier: Value,
}

impl SubjectValue {
    /// The person `identifier` names of the subject `subject`, the value of
    /// the subject's key type.
    pub fn new(subject: impl Into<String>, identifier: impl Into<Value>) -> Self {
        Self {
            subject: subject.into(),
            identifier: identifier.into(),
        }
    }
}

impl Identifies for SubjectValue {
    fn subject(&self) -> &str {
        &self.subject
    }

    fn identifier(&self) -> Value {
        self.identifier.clone()
    }
}

/// The key a pseudonym is computed under: at least 32 bytes, the
/// program's to keep, rotate and guard, and nothing pgorm stores or
/// prints. Its `Debug` prints `<redacted>`, and it has no `Display`,
/// `Deref` or `Serialize`; [`Inventory::key`] lends it to the calls that
/// pseudonymise, which bind it as a `bytea` parameter and keep nothing of
/// it past the call.
///
/// ```
/// use pgorm::personal::{PersonalError, PseudonymKey};
///
/// let key = PseudonymKey::new([7; 32])?;
/// assert_eq!(format!("{key:?}"), "<redacted>");
/// assert_eq!(
///     PseudonymKey::new(*b"short").map(drop),
///     Err(PersonalError::KeyTooShort { length: 5 }),
/// );
/// # Ok::<(), PersonalError>(())
/// ```
// [spec:pgorm:req:personal.key]
#[derive(Clone)]
pub struct PseudonymKey(Box<[u8]>);

impl PseudonymKey {
    /// The key `bytes`, refused with [`PersonalError::KeyTooShort`] where
    /// they are fewer than 32.
    pub fn new(bytes: impl Into<Vec<u8>>) -> Result<Self, PersonalError> {
        let bytes = bytes.into();
        match bytes.len() {
            length if length < 32 => Err(PersonalError::KeyTooShort { length }),
            _ => Ok(Self(bytes.into_boxed_slice())),
        }
    }
}

impl fmt::Debug for PseudonymKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

// [spec:pgorm:req:personal.mask-values]
impl From<&PseudonymKey> for Value {
    fn from(key: &PseudonymKey) -> Value {
        Value::redacted(Value::Bytes(Some(Box::new(key.0.to_vec()))))
    }
}

// [spec:pgorm:req:personal.mask-values]
impl From<PseudonymKey> for Value {
    fn from(key: PseudonymKey) -> Value {
        Value::redacted(Value::Bytes(Some(Box::new(key.0.into_vec()))))
    }
}

/// An inventory lent a [`PseudonymKey`], whose erasure, retention sweep and
/// scope disposal bind it to the layer's function: [`Inventory::key`] lends
/// one.
// [spec:pgorm:req:personal.key]
pub struct Keyed<'a, R, Cx> {
    inventory: &'a Inventory<R, Cx>,
    key: &'a PseudonymKey,
}

impl<R, Cx> fmt::Debug for Keyed<'_, R, Cx> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Keyed")
            .field("inventory", self.inventory)
            .field("key", self.key)
            .finish()
    }
}

/// An inventory lent the statement or notice version a choice was made
/// under and who made it: [`Inventory::choice`] lends one, and its
/// `opt_out`, `opt_in`, `opt_out_for` and `opt_in_for` calls record them
/// beside the entry. Its `Debug` masks `by` as `<personal>`.
// [spec:pgorm:req:personal.choices]
pub struct ChoiceView<'a, R, Cx> {
    inventory: &'a Inventory<R, Cx>,
    statement: Option<&'a str>,
    by: Option<&'a str>,
}

impl<R, Cx> fmt::Debug for ChoiceView<'_, R, Cx> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChoiceView")
            .field("inventory", self.inventory)
            .field("statement", &self.statement)
            .field("by", &self.by.map(|_| PERSONAL))
            .finish()
    }
}

/// The SQLSTATEs a call's statement fails with where the layer, or the
/// function the declarations call, is missing: the schema, the `layer`
/// table, the function.
const MISSING: [SqlState; 3] = [
    SqlState::INVALID_SCHEMA_NAME,
    SqlState::UNDEFINED_TABLE,
    SqlState::UNDEFINED_FUNCTION,
];

impl<R: Regimes, Cx: ScopeContext> Inventory<R, Cx> {
    /// Everything the inventory holds of the person `subject` identifies:
    /// a [`SubjectExport`] of the declarations their fields name, each row
    /// holding a field of theirs, their choices and the disclosures recorded
    /// of them. It runs on any [`Connection`], one that may only read
    /// included, as one statement calling the layer's `export_<subject>`
    /// only where the catalog's digest is the inventory's.
    ///
    /// A layer at another digest, or none, is [`PersonalError::Drift`],
    /// nothing read, and nothing runs the export past it; a subject the
    /// inventory does not hold is [`PersonalError::UnknownSubject`]; and a
    /// native Turso connection refuses it with the driver's
    /// unsupported-operation error, the layer being PostgreSQL's.
    ///
    /// It takes no context, so it exists only for an inventory under
    /// [`NoContext`]: one over scoped tables calls
    /// [`export_for`](Self::export_for), and a call of this form does not
    /// compile.
    // [spec:pgorm:req:personal.export]
    // [spec:pgorm:req:personal.calls-for]
    pub async fn export<C, S>(&self, conn: &C, subject: &S) -> Result<SubjectExport, Error>
    where
        C: Connection,
        S: Identifies + ?Sized,
        Cx: HoldsNoScope,
    {
        let call = self.subject_call("export", subject, &NoContext, None)?;
        let json = self.run::<C, Reads>(conn, call).await?;
        self.exported(json)
    }

    /// [`export`](Self::export) under the context `cx`, which holds each
    /// scope of the inventory's context: the export reads only the rows of
    /// the scope values `cx` holds, and the tables scoped by none of them
    /// are outside its reach; a scope `cx` holds as [`Every`](crate::Every)
    /// reaches every value of it.
    // [spec:pgorm:req:personal.export]
    // [spec:pgorm:req:personal.calls-for]
    pub async fn export_for<C, X, S>(
        &self,
        conn: &C,
        cx: &X,
        subject: &S,
    ) -> Result<SubjectExport, Error>
    where
        C: Connection,
        X: ScopeContext,
        S: Identifies + ?Sized,
        Cx: CoveredBy<X>,
    {
        let call = self.subject_call("export", subject, cx, None)?;
        let json = self.run::<C, Reads>(conn, call).await?;
        self.exported(json)
    }

    /// Erase every personal field of the person `subject` identifies as its
    /// category says, and return the [`ErasureReport`] of what it did, on a
    /// connection that may write: one statement calling the layer's
    /// `erase_<subject>` under the digest check [`export`](Self::export)
    /// makes, inside the transaction of the statement, so on a
    /// [`DatabaseTransaction`](crate::DatabaseTransaction) it commits or
    /// rolls back with the program's own work.
    ///
    /// A subject one of whose categories pseudonymises is erased through
    /// [`key`](Self::key), and refused here with
    /// [`PersonalError::KeyRequired`] before anything is sent.
    // [spec:pgorm:req:personal.erase]
    // [spec:pgorm:req:personal.calls-for]
    pub async fn erase<C, S>(&self, conn: &C, subject: &S) -> Result<ErasureReport, Error>
    where
        C: ConnectionMut,
        S: Identifies + ?Sized,
        Cx: HoldsNoScope,
    {
        self.refuse_unkeyed(subject)?;
        let call = self.subject_call("erase", subject, &NoContext, None)?;
        let json = self.run::<C, Writes>(conn, call).await?;
        self.erased(json)
    }

    /// [`erase`](Self::erase) under the context `cx`, which holds each scope
    /// of the inventory's context: the erasure changes only the rows of the
    /// scope values `cx` holds and reports the tables scoped by none of them
    /// as kept outside it.
    // [spec:pgorm:req:personal.erase]
    // [spec:pgorm:req:personal.calls-for]
    pub async fn erase_for<C, X, S>(
        &self,
        conn: &C,
        cx: &X,
        subject: &S,
    ) -> Result<ErasureReport, Error>
    where
        C: ConnectionMut,
        X: ScopeContext,
        S: Identifies + ?Sized,
        Cx: CoveredBy<X>,
    {
        self.refuse_unkeyed(subject)?;
        let call = self.subject_call("erase", subject, cx, None)?;
        let json = self.run::<C, Writes>(conn, call).await?;
        self.erased(json)
    }

    /// Record that the subject's data of the categories `disclosure` names
    /// went to its recipient under its activity, optionally from where and
    /// on what authority, and return the [`DisclosureRecord`] appended to
    /// `<layer>.disclosed_<subject>`.
    ///
    /// Runs on a [`ConnectionMut`] under the digest check
    /// [`export`](Self::export) makes. Refused before anything is sent with
    /// [`PersonalError::Undeclared`] when the activity, recipient or a
    /// category is not declared for it in the inventory, and with
    /// [`PersonalError::UnknownSubject`] when the inventory holds no such
    /// subject.
    ///
    /// It takes no context, so it exists only for an inventory under
    /// [`NoContext`]: one over scoped tables calls
    /// [`disclose_for`](Self::disclose_for).
    // [spec:pgorm:req:personal.disclose]
    // [spec:pgorm:req:personal.calls-for]
    pub async fn disclose<C, S>(
        &self,
        conn: &C,
        subject: &S,
        disclosure: &Disclosure,
    ) -> Result<DisclosureRecord, Error>
    where
        C: ConnectionMut,
        S: Identifies + ?Sized,
        Cx: HoldsNoScope,
    {
        self.validate_disclosure(disclosure)?;
        let call = self.subject_call_args(
            "disclose",
            subject,
            disclosure_args(disclosure),
            &NoContext,
            None,
        )?;
        let json = self.run::<C, Writes>(conn, call).await?;
        self.disclosed(json)
    }

    /// [`disclose`](Self::disclose) under the context `cx`, which holds
    /// each scope of the inventory's context: the recorded entry holds the
    /// context's scope values, `NULL` for each scope `cx` holds under
    /// [`Every`](crate::Every).
    // [spec:pgorm:req:personal.disclose]
    // [spec:pgorm:req:personal.calls-for]
    pub async fn disclose_for<C, X, S>(
        &self,
        conn: &C,
        cx: &X,
        subject: &S,
        disclosure: &Disclosure,
    ) -> Result<DisclosureRecord, Error>
    where
        C: ConnectionMut,
        X: ScopeContext,
        S: Identifies + ?Sized,
        Cx: CoveredBy<X>,
    {
        self.validate_disclosure(disclosure)?;
        let call =
            self.subject_call_args("disclose", subject, disclosure_args(disclosure), cx, None)?;
        let json = self.run::<C, Writes>(conn, call).await?;
        self.disclosed(json)
    }

    /// The recipients the person `subject` identifies's data reached: those
    /// declared on every activity serving a category the subject holds a
    /// field of, each with its kind and countries, and those recorded by a
    /// disclosure of the subject, each with its times and categories.
    ///
    /// Runs on any [`Connection`], one that may only read included, under
    /// the digest check [`export`](Self::export) makes.
    ///
    /// It takes no context, so it exists only for an inventory under
    /// [`NoContext`]: one over scoped tables calls
    /// [`recipients_for`](Self::recipients_for).
    // [spec:pgorm:req:personal.recipients]
    // [spec:pgorm:req:personal.calls-for]
    pub async fn recipients<C, S>(&self, conn: &C, subject: &S) -> Result<Recipients, Error>
    where
        C: Connection,
        S: Identifies + ?Sized,
        Cx: HoldsNoScope,
    {
        let call = self.subject_call("recipients", subject, &NoContext, None)?;
        let json = self.run::<C, Reads>(conn, call).await?;
        self.read_recipients(json)
    }

    /// [`recipients`](Self::recipients) under the context `cx`, which holds
    /// each scope of the inventory's context: declared recipients cover the
    /// tables within `cx`'s reach, and disclosed recipients the disclosures
    /// recorded under `cx`'s scope values.
    // [spec:pgorm:req:personal.recipients]
    // [spec:pgorm:req:personal.calls-for]
    pub async fn recipients_for<C, X, S>(
        &self,
        conn: &C,
        cx: &X,
        subject: &S,
    ) -> Result<Recipients, Error>
    where
        C: Connection,
        X: ScopeContext,
        S: Identifies + ?Sized,
        Cx: CoveredBy<X>,
    {
        let call = self.subject_call("recipients", subject, cx, None)?;
        let json = self.run::<C, Reads>(conn, call).await?;
        self.read_recipients(json)
    }

    /// The inventory lent `key`, whose erasure, retention sweep and scope
    /// disposal bind it to the layer's function as a `bytea` parameter, and
    /// keep nothing of it past the call.
    // [spec:pgorm:req:personal.key]
    pub fn key<'a>(&'a self, key: &'a PseudonymKey) -> Keyed<'a, R, Cx> {
        Keyed {
            inventory: self,
            key,
        }
    }

    /// Erase, by each timed category's strategy (personal and classified
    /// alike, held categories' included), every field whose clock plus its
    /// period has passed, and delete expired choices and disclosure records
    /// (`personal.evidence`), at most `batch` rows of each table and
    /// category (and each records table) per call, in erasure order.
    ///
    /// Runs on a [`ConnectionMut`] under the digest check
    /// [`export`](Self::export) makes. Unlike the subject calls, plain
    /// `sweep` works on a scoped inventory as on any other, running under
    /// [`Every`](crate::Every) of each of the inventory's scopes so no
    /// customer's expired rows are left behind.
    ///
    /// Call in a loop while `report.more` is `true`. Refused before
    /// anything is sent with [`PersonalError::InvalidBatch`] when `batch`
    /// is `0` or exceeds `i32::MAX`, and with
    /// [`PersonalError::KeyRequired`] when any timed category pseudonymises
    /// (call `inventory.key(&key).sweep(..)` instead).
    // [spec:pgorm:sem:personal.sweep]
    // [spec:pgorm:req:personal.evidence]
    pub async fn sweep<C>(&self, conn: &C, batch: u32) -> Result<SweepReport, Error>
    where
        C: ConnectionMut,
    {
        self.refuse_unkeyed_sweep()?;
        let call = self.sweep_call(batch, None, None)?;
        let json = self.run::<C, Writes>(conn, call).await?;
        self.swept(json)
    }

    /// [`sweep`](Self::sweep) within the context `cx`'s reach, which holds
    /// each scope of the inventory's context: sweeps only rows and records
    /// holding `cx`'s scope values (or every value of scopes held under
    /// [`Every`](crate::Every)), leaving tables outside `cx`'s reach
    /// untouched.
    // [spec:pgorm:sem:personal.sweep]
    // [spec:pgorm:req:personal.calls-for]
    // [spec:pgorm:req:personal.evidence]
    pub async fn sweep_for<C, X>(&self, conn: &C, cx: &X, batch: u32) -> Result<SweepReport, Error>
    where
        C: ConnectionMut,
        X: ScopeContext,
        Cx: CoveredBy<X>,
    {
        self.refuse_unkeyed_sweep()?;
        let call = self.sweep_call(batch, Some(cx), None)?;
        let json = self.run::<C, Writes>(conn, call).await?;
        self.swept(json)
    }

    /// Every row (all columns as JSON) of every scoped table of the
    /// inventory within `cx`'s reach, in erasure order, and every choice
    /// and disclosure record under `cx`'s scope values, for returning a
    /// customer's data or transferring it to another processor.
    ///
    /// Runs on any [`Connection`], one that may only read included, under
    /// the digest check [`export`](Self::export) makes. Refused before
    /// anything is sent with [`PersonalError::Unscoped`] on an inventory
    /// with no scopes, and with [`PersonalError::EveryScope`] when `cx`
    /// holds any scope of the inventory under [`Every`](crate::Every).
    // [spec:pgorm:req:personal.offboarding]
    pub async fn export_scope<C, X>(&self, conn: &C, cx: &X) -> Result<ScopeExport, Error>
    where
        C: Connection,
        X: ScopeContext,
        Cx: CoveredBy<X>,
    {
        let call = self.scope_call("export_scope", cx, None)?;
        let json = self.run::<C, Reads>(conn, call).await?;
        self.scope_exported(json)
    }

    /// Delete every row of every scoped table of the inventory within `cx`'s
    /// reach, each table before every table it references, and every choice
    /// and disclosure record under `cx`'s scope values, keeping only rows
    /// holding an active held field (whose other personal and classified
    /// fields are erased by their categories), and return the
    /// [`DisposalReport`] of what it did.
    ///
    /// Runs on a [`ConnectionMut`] under the digest check
    /// [`export`](Self::export) makes, inside the transaction of its
    /// statement. Refused before anything is sent with
    /// [`PersonalError::Unscoped`] on an inventory with no scopes, with
    /// [`PersonalError::EveryScope`] when `cx` holds any scope of the
    /// inventory under [`Every`](crate::Every), and with
    /// [`PersonalError::KeyRequired`] when a scoped table holding a held
    /// category also holds a pseudonymised category (call
    /// `inventory.key(&key).dispose_scope(..)` instead).
    // [spec:pgorm:req:personal.offboarding]
    pub async fn dispose_scope<C, X>(&self, conn: &C, cx: &X) -> Result<DisposalReport, Error>
    where
        C: ConnectionMut,
        X: ScopeContext,
        Cx: CoveredBy<X>,
    {
        let call = self.scope_call("dispose_scope", cx, None)?;
        self.refuse_unkeyed_disposal()?;
        let json = self.run::<C, Writes>(conn, call).await?;
        self.scope_disposed(json)
    }

    /// Record that the person `subject` identifies opted out of `activity`
    /// (or withdrew consent for an `opt_in` activity), appending an
    /// `opt_out` entry to `<layer>.choices_<subject>` under the digest
    /// check and returning a [`ChoiceReport`] of the recorded entry and the
    /// recipients their data reached under that activity.
    ///
    /// An activity whose gate is `none` is refused with
    /// [`PersonalError::Ungated`] before anything is sent, an undeclared
    /// activity with [`PersonalError::UnknownActivity`], and an unknown
    /// subject with [`PersonalError::UnknownSubject`].
    // [spec:pgorm:req:personal.choices]
    // [spec:pgorm:req:personal.calls-for]
    pub async fn opt_out<C, S, A>(
        &self,
        conn: &C,
        subject: &S,
        activity: A,
    ) -> Result<ChoiceReport, Error>
    where
        C: ConnectionMut,
        S: Identifies + ?Sized,
        A: IdentifiesActivity,
        Cx: HoldsNoScope,
    {
        self.record_choice(
            conn,
            &NoContext,
            subject,
            activity.activity(),
            "opt_out",
            None,
            None,
        )
        .await
    }

    /// Record that the person `subject` identifies opted in to `activity`
    /// (or consented, or took back an earlier opt-out), appending an
    /// `opt_in` entry to `<layer>.choices_<subject>` under the digest check
    /// and returning a [`ChoiceReport`] of the recorded entry and the
    /// recipients their data reached under that activity.
    ///
    /// An activity whose gate is `none` is refused with
    /// [`PersonalError::Ungated`] before anything is sent, an undeclared
    /// activity with [`PersonalError::UnknownActivity`], and an unknown
    /// subject with [`PersonalError::UnknownSubject`].
    // [spec:pgorm:req:personal.choices]
    // [spec:pgorm:req:personal.calls-for]
    pub async fn opt_in<C, S, A>(
        &self,
        conn: &C,
        subject: &S,
        activity: A,
    ) -> Result<ChoiceReport, Error>
    where
        C: ConnectionMut,
        S: Identifies + ?Sized,
        A: IdentifiesActivity,
        Cx: HoldsNoScope,
    {
        self.record_choice(
            conn,
            &NoContext,
            subject,
            activity.activity(),
            "opt_in",
            None,
            None,
        )
        .await
    }

    /// [`opt_out`](Self::opt_out) under the context `cx`, which holds each
    /// scope of the inventory's context: the entry records the context's
    /// scope values (`NULL` for a scope held as [`Every`](crate::Every))
    /// and the report names disclosures within those scope values.
    // [spec:pgorm:req:personal.choices]
    // [spec:pgorm:req:personal.calls-for]
    pub async fn opt_out_for<C, X, S, A>(
        &self,
        conn: &C,
        cx: &X,
        subject: &S,
        activity: A,
    ) -> Result<ChoiceReport, Error>
    where
        C: ConnectionMut,
        X: ScopeContext,
        S: Identifies + ?Sized,
        A: IdentifiesActivity,
        Cx: CoveredBy<X>,
    {
        self.record_choice(
            conn,
            cx,
            subject,
            activity.activity(),
            "opt_out",
            None,
            None,
        )
        .await
    }

    /// [`opt_in`](Self::opt_in) under the context `cx`, which holds each
    /// scope of the inventory's context: the entry records the context's
    /// scope values (`NULL` for a scope held as [`Every`](crate::Every))
    /// and the report names disclosures within those scope values.
    // [spec:pgorm:req:personal.choices]
    // [spec:pgorm:req:personal.calls-for]
    pub async fn opt_in_for<C, X, S, A>(
        &self,
        conn: &C,
        cx: &X,
        subject: &S,
        activity: A,
    ) -> Result<ChoiceReport, Error>
    where
        C: ConnectionMut,
        X: ScopeContext,
        S: Identifies + ?Sized,
        A: IdentifiesActivity,
        Cx: CoveredBy<X>,
    {
        self.record_choice(conn, cx, subject, activity.activity(), "opt_in", None, None)
            .await
    }

    /// Record that the person `subject` identifies requested a restriction on
    /// processing of their data, appending a `restrict` entry to
    /// `<layer>.choices_<subject>` under the digest check and returning a
    /// [`ChoiceReport`] of the recorded entry and the recipients their data
    /// reached across every activity.
    ///
    /// Without [`InventoryBuilder::restrictable`](super::InventoryBuilder::restrictable),
    /// refused with [`PersonalError::NotRestrictable`] before anything is sent.
    // [spec:pgorm:req:personal.restriction]
    // [spec:pgorm:req:personal.calls-for]
    pub async fn restrict<C, S>(&self, conn: &C, subject: &S) -> Result<ChoiceReport, Error>
    where
        C: ConnectionMut,
        S: Identifies + ?Sized,
        Cx: HoldsNoScope,
    {
        self.record_restriction(conn, &NoContext, subject, "restrict", None, None)
            .await
    }

    /// Record that the restriction on processing of the person `subject`'s
    /// data has been lifted, appending an `unrestrict` entry to
    /// `<layer>.choices_<subject>` under the digest check and returning a
    /// [`ChoiceReport`] of the recorded entry and the recipients their data
    /// reached across every activity.
    ///
    /// Without [`InventoryBuilder::restrictable`](super::InventoryBuilder::restrictable),
    /// refused with [`PersonalError::NotRestrictable`] before anything is sent.
    // [spec:pgorm:req:personal.restriction]
    // [spec:pgorm:req:personal.calls-for]
    pub async fn unrestrict<C, S>(&self, conn: &C, subject: &S) -> Result<ChoiceReport, Error>
    where
        C: ConnectionMut,
        S: Identifies + ?Sized,
        Cx: HoldsNoScope,
    {
        self.record_restriction(conn, &NoContext, subject, "unrestrict", None, None)
            .await
    }

    /// [`restrict`](Self::restrict) under the context `cx`, which holds each
    /// scope of the inventory's context.
    // [spec:pgorm:req:personal.restriction]
    // [spec:pgorm:req:personal.calls-for]
    pub async fn restrict_for<C, X, S>(
        &self,
        conn: &C,
        cx: &X,
        subject: &S,
    ) -> Result<ChoiceReport, Error>
    where
        C: ConnectionMut,
        X: ScopeContext,
        S: Identifies + ?Sized,
        Cx: CoveredBy<X>,
    {
        self.record_restriction(conn, cx, subject, "restrict", None, None)
            .await
    }

    /// [`unrestrict`](Self::unrestrict) under the context `cx`, which holds
    /// each scope of the inventory's context.
    // [spec:pgorm:req:personal.restriction]
    // [spec:pgorm:req:personal.calls-for]
    pub async fn unrestrict_for<C, X, S>(
        &self,
        conn: &C,
        cx: &X,
        subject: &S,
    ) -> Result<ChoiceReport, Error>
    where
        C: ConnectionMut,
        X: ScopeContext,
        S: Identifies + ?Sized,
        Cx: CoveredBy<X>,
    {
        self.record_restriction(conn, cx, subject, "unrestrict", None, None)
            .await
    }

    /// The inventory lent `statement` (the notice or statement version a
    /// choice was made under) and `by` (who made it), whose `opt_out`,
    /// `opt_in`, `restrict`, `unrestrict` and their `_for` forms record them
    /// beside the entry. Each argument takes either `&str` or `Option<&str>`.
    // [spec:pgorm:req:personal.choices]
    // [spec:pgorm:req:personal.restriction]
    pub fn choice<'a>(
        &'a self,
        statement: impl Into<Option<&'a str>>,
        by: impl Into<Option<&'a str>>,
    ) -> ChoiceView<'a, R, Cx> {
        ChoiceView {
            inventory: self,
            statement: statement.into(),
            by: by.into(),
        }
    }

    /// Record a restriction (`restrict` or `unrestrict`) for `subject` under
    /// `cx`, optionally carrying `statement` and `by`.
    // [spec:pgorm:req:personal.restriction]
    async fn record_restriction<C, S>(
        &self,
        conn: &C,
        cx: &dyn DynScopeContext,
        subject: &S,
        verb: &'static str,
        statement: Option<&str>,
        by: Option<&str>,
    ) -> Result<ChoiceReport, Error>
    where
        C: ConnectionMut,
        S: Identifies + ?Sized,
    {
        if !self.restrictable {
            return Err(PersonalError::NotRestrictable { call: verb }.into());
        }
        let subject_name = subject.subject();
        if !self.subjects.iter().any(|held| held.name() == subject_name) {
            return Err(PersonalError::UnknownSubject {
                subject: subject_name.to_owned(),
            }
            .into());
        }
        let trailing = vec![
            Value::String(statement.map(|text| Box::new(text.to_owned()))),
            match by {
                Some(who) => Value::masked(Mask::Personal, who.to_owned()),
                None => Value::String(None),
            },
        ];
        let call = self.call_with(
            &format!("{verb}_{subject_name}"),
            subject.identifier(),
            Vec::new(),
            cx,
            trailing,
            None,
        )?;
        let json = self.run::<C, Writes>(conn, call).await?;
        self.chosen(json)
    }

    /// Record a choice (`opt_out` or `opt_in`) for `subject` and `activity`
    /// under `cx`, optionally carrying `statement` and `by`.
    #[allow(clippy::too_many_arguments)]
    async fn record_choice<C, S>(
        &self,
        conn: &C,
        cx: &dyn DynScopeContext,
        subject: &S,
        activity: &str,
        verb: &str,
        statement: Option<&str>,
        by: Option<&str>,
    ) -> Result<ChoiceReport, Error>
    where
        C: ConnectionMut,
        S: Identifies + ?Sized,
    {
        let subject_name = subject.subject();
        if !self.subjects.iter().any(|held| held.name() == subject_name) {
            return Err(PersonalError::UnknownSubject {
                subject: subject_name.to_owned(),
            }
            .into());
        }
        self.refuse_ungated(activity)?;
        let leading = vec![CallArg::Text(Some(activity.to_owned()))];
        let trailing = vec![
            Value::String(statement.map(|text| Box::new(text.to_owned()))),
            match by {
                Some(who) => Value::masked(Mask::Personal, who.to_owned()),
                None => Value::String(None),
            },
        ];
        let call = self.call_with(
            &format!("{verb}_{subject_name}"),
            subject.identifier(),
            leading,
            cx,
            trailing,
            None,
        )?;
        let json = self.run::<C, Writes>(conn, call).await?;
        self.chosen(json)
    }

    /// Refuse an activity the inventory does not declare or whose gate is
    /// `none`, before anything is sent.
    fn refuse_ungated(&self, activity: &str) -> Result<(), Error> {
        let Some(declared) = self.activities.iter().find(|held| held.name() == activity) else {
            return Err(PersonalError::UnknownActivity {
                activity: activity.to_owned(),
            }
            .into());
        };
        match declared.gate() {
            Gate::None => Err(PersonalError::Ungated {
                activity: activity.to_owned(),
            }
            .into()),
            Gate::OptOut | Gate::OptIn => Ok(()),
        }
    }

    /// The call of the subject's function `<verb>_<subject>`, refused where
    /// the inventory holds no such subject.
    fn subject_call<S: Identifies + ?Sized>(
        &self,
        verb: &str,
        subject: &S,
        cx: &dyn DynScopeContext,
        key: Option<&PseudonymKey>,
    ) -> Result<Call, Error> {
        self.subject_call_args(verb, subject, Vec::new(), cx, key)
    }

    /// [`subject_call`](Self::subject_call) with `before` bound between
    /// `id` and the context's scopes.
    fn subject_call_args<S: Identifies + ?Sized>(
        &self,
        verb: &str,
        subject: &S,
        before: Vec<CallArg>,
        cx: &dyn DynScopeContext,
        key: Option<&PseudonymKey>,
    ) -> Result<Call, Error> {
        let name = subject.subject();
        if !self.subjects.iter().any(|held| held.name() == name) {
            return Err(PersonalError::UnknownSubject {
                subject: name.to_owned(),
            }
            .into());
        }
        self.call(
            &format!("{verb}_{name}"),
            subject.identifier(),
            before,
            cx,
            key,
        )
    }

    /// Refuse an erasure given no key of a subject one of whose categories
    /// pseudonymises.
    fn refuse_unkeyed<S: Identifies + ?Sized>(&self, subject: &S) -> Result<(), Error> {
        let categories = self.pseudonymised(subject.subject());
        match categories.is_empty() {
            true => Ok(()),
            false => Err(PersonalError::KeyRequired {
                call: "erase",
                subject: Some(subject.subject().to_owned()),
                categories,
            }
            .into()),
        }
    }

    /// Run `call` on `conn` as text of the kind `K`, and return what the
    /// function returned, or the drift its digest check found: a layer
    /// missing, or at another digest, read and changed nothing.
    // [spec:pgorm:req:personal.export]
    // [spec:pgorm:req:personal.mask-values]
    // [spec:pgorm:req:personal.mask-errors]
    async fn run<C, K>(&self, conn: &C, call: Call) -> Result<serde_json::Value, Error>
    where
        C: Connection,
        K: RunsOn<C>,
    {
        let current = self.digest();
        let mut holders = vec![ValueHolder(Value::String(Some(Box::new(current.clone()))))];
        let id_idx = call.id.map(|id| {
            let idx = holders.len();
            holders.push(ValueHolder(id));
            idx
        });
        let scope_start = holders.len();
        holders.extend(call.scopes.into_iter().map(ValueHolder));
        let scope_end = holders.len();
        let trailing_start = holders.len();
        holders.extend(call.trailing.into_iter().map(ValueHolder));
        let trailing_end = holders.len();
        let key_idx = call.key.map(|key| {
            let idx = holders.len();
            holders.push(ValueHolder(key));
            idx
        });

        let mut params: Vec<&(dyn ToSql + Sync)> = vec![&holders[0]];
        if let Some(idx) = id_idx {
            params.push(&holders[idx]);
        }
        for arg in &call.leading {
            match arg {
                CallArg::Int(value) => params.push(value),
                CallArg::Text(value) => params.push(value),
                CallArg::TextArray(values) => params.push(values),
            }
        }
        params.extend(
            holders[scope_start..scope_end]
                .iter()
                .map(|scope| scope as &(dyn ToSql + Sync)),
        );
        if let Some(every) = &call.every {
            params.push(every);
        }
        params.extend(
            holders[trailing_start..trailing_end]
                .iter()
                .map(|value| value as &(dyn ToSql + Sync)),
        );
        if let Some(idx) = key_idx {
            params.push(&holders[idx]);
        }
        let drift = |frozen: Option<String>| -> Error {
            PersonalError::Drift {
                from: LayerSource::Database,
                frozen,
                current: current.clone(),
            }
            .into()
        };
        let masked_cols: Vec<(String, Mask)> = self
            .tables
            .iter()
            .flat_map(|table| {
                table
                    .columns
                    .iter()
                    .filter_map(|col| col.def.mask().map(|mask| (col.name.to_string(), mask)))
            })
            .collect();
        let layer_sql = LayerSql::<K>::new(&call.sql);
        let scrubbed = ScrubbedSql::new(&layer_sql, &holders, &masked_cols);
        let row = match conn.query_one(&scrubbed, &params).await {
            Ok(row) => row,
            Err(Error::Postgres(error))
                if error
                    .as_db_error()
                    .is_some_and(|db| db.where_().is_none() && MISSING.contains(db.code())) =>
            {
                return Err(drift(None));
            }
            Err(error) => return Err(error),
        };
        let frozen: Option<String> = row.try_get(0)?;
        let returned: Option<serde_json::Value> = row.try_get(1)?;
        match (frozen, returned) {
            (Some(frozen), Some(returned)) if frozen == current => Ok(returned),
            (frozen, _) => Err(drift(frozen)),
        }
    }
}

impl<R: Regimes, Cx: ScopeContext> Keyed<'_, R, Cx> {
    /// [`Inventory::erase`] given the key, which a subject one of whose
    /// categories pseudonymises is erased with: each such field's value
    /// becomes its keyed pseudonym, computed in the database.
    // [spec:pgorm:req:personal.key]
    // [spec:pgorm:req:personal.erase]
    pub async fn erase<C, S>(&self, conn: &C, subject: &S) -> Result<ErasureReport, Error>
    where
        C: ConnectionMut,
        S: Identifies + ?Sized,
        Cx: HoldsNoScope,
    {
        let inventory = self.inventory;
        let call = inventory.subject_call("erase", subject, &NoContext, Some(self.key))?;
        let json = inventory.run::<C, Writes>(conn, call).await?;
        inventory.erased(json)
    }

    /// [`erase`](Self::erase) under the context `cx`, as
    /// [`Inventory::erase_for`] erases.
    // [spec:pgorm:req:personal.key]
    // [spec:pgorm:req:personal.calls-for]
    pub async fn erase_for<C, X, S>(
        &self,
        conn: &C,
        cx: &X,
        subject: &S,
    ) -> Result<ErasureReport, Error>
    where
        C: ConnectionMut,
        X: ScopeContext,
        S: Identifies + ?Sized,
        Cx: CoveredBy<X>,
    {
        let inventory = self.inventory;
        let call = inventory.subject_call("erase", subject, cx, Some(self.key))?;
        let json = inventory.run::<C, Writes>(conn, call).await?;
        inventory.erased(json)
    }

    /// [`Inventory::dispose_scope`] given the key, which a disposal keeping
    /// held rows alongside pseudonymised fields needs: each such field's
    /// value becomes its keyed pseudonym, computed in the database.
    // [spec:pgorm:req:personal.key]
    // [spec:pgorm:req:personal.offboarding]
    pub async fn dispose_scope<C, X>(&self, conn: &C, cx: &X) -> Result<DisposalReport, Error>
    where
        C: ConnectionMut,
        X: ScopeContext,
        Cx: CoveredBy<X>,
    {
        let inventory = self.inventory;
        let call = inventory.scope_call("dispose_scope", cx, Some(self.key))?;
        let json = inventory.run::<C, Writes>(conn, call).await?;
        inventory.scope_disposed(json)
    }

    /// [`Inventory::sweep`] given the key, which a sweep over a timed
    /// category that pseudonymises needs: each expired value becomes its
    /// keyed pseudonym, computed in the database. Works on a scoped
    /// inventory as on any other, running under [`Every`](crate::Every) of
    /// each of the inventory's scopes.
    // [spec:pgorm:req:personal.key]
    // [spec:pgorm:sem:personal.sweep]
    pub async fn sweep<C>(&self, conn: &C, batch: u32) -> Result<SweepReport, Error>
    where
        C: ConnectionMut,
    {
        let inventory = self.inventory;
        let call = inventory.sweep_call(batch, None, Some(self.key))?;
        let json = inventory.run::<C, Writes>(conn, call).await?;
        inventory.swept(json)
    }

    /// [`sweep`](Self::sweep) under the context `cx`, as
    /// [`Inventory::sweep_for`] sweeps.
    // [spec:pgorm:req:personal.key]
    // [spec:pgorm:sem:personal.sweep]
    // [spec:pgorm:req:personal.calls-for]
    pub async fn sweep_for<C, X>(&self, conn: &C, cx: &X, batch: u32) -> Result<SweepReport, Error>
    where
        C: ConnectionMut,
        X: ScopeContext,
        Cx: CoveredBy<X>,
    {
        let inventory = self.inventory;
        let call = inventory.sweep_call(batch, Some(cx), Some(self.key))?;
        let json = inventory.run::<C, Writes>(conn, call).await?;
        inventory.swept(json)
    }
}

/// The five arguments `disclose_<subject>` takes between `id` and its
/// scopes: `recipient`, `activity`, `categories`, `source`, `authority`.
fn disclosure_args(disclosure: &Disclosure) -> Vec<CallArg> {
    vec![
        CallArg::Text(Some(disclosure.recipient().to_owned())),
        CallArg::Text(Some(disclosure.activity().to_owned())),
        CallArg::TextArray(disclosure.categories().to_vec()),
        CallArg::Text(disclosure.source().map(str::to_owned)),
        CallArg::Text(disclosure.authority().map(str::to_owned)),
    ]
}
