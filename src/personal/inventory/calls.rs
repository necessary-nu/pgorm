//! The calls an inventory makes of its layer for one person: export,
//! erasure, disclosures and recipients, each under the digest check and
//! each with a `_for` form taking a context first, and the pseudonymisation
//! key an erasure is lent.

use std::fmt;

use pgorm_driver::error::SqlState;
use pgorm_driver::types::ToSql;
use pgorm_query::Value;

use super::super::{LayerSource, PersonalError, Subject};
use super::disclosure::Disclosure;
use super::erasure::ErasureReport;
use super::exported::SubjectExport;
use super::layer::{Call, CallArg};
use super::records::{DisclosureRecord, Recipients};
use super::{Inventory, Regimes};
use crate::database::LayerSql;
use crate::{
    Connection, ConnectionMut, CoveredBy, Error, HoldsNoScope, NoContext, Reads, RunsOn,
    ScopeContext, ValueHolder, Writes,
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

/// An inventory lent a [`PseudonymKey`], whose erasure binds it to the
/// layer's function: [`Inventory::key`] lends one. The retention sweep and
/// a scope's disposal take the key through it too, as the changes that
/// bring them add them.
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

    /// The inventory lent `key`, whose erasure binds it to the layer's
    /// function as a `bytea` parameter, and keeps nothing of it past the
    /// call.
    // [spec:pgorm:req:personal.key]
    pub fn key<'a>(&'a self, key: &'a PseudonymKey) -> Keyed<'a, R, Cx> {
        Keyed {
            inventory: self,
            key,
        }
    }

    /// The call of the subject's function `<verb>_<subject>`, refused where
    /// the inventory holds no such subject.
    fn subject_call<'k, S: Identifies + ?Sized>(
        &self,
        verb: &str,
        subject: &S,
        cx: &dyn ScopeContext,
        key: Option<&'k [u8]>,
    ) -> Result<Call<'k>, Error> {
        self.subject_call_args(verb, subject, Vec::new(), cx, key)
    }

    /// [`subject_call`](Self::subject_call) with `before` bound between
    /// `id` and the context's scopes.
    fn subject_call_args<'k, S: Identifies + ?Sized>(
        &self,
        verb: &str,
        subject: &S,
        before: Vec<CallArg>,
        cx: &dyn ScopeContext,
        key: Option<&'k [u8]>,
    ) -> Result<Call<'k>, Error> {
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
                subject: subject.subject().to_owned(),
                categories,
            }
            .into()),
        }
    }

    /// Run `call` on `conn` as text of the kind `K`, and return what the
    /// function returned, or the drift its digest check found: a layer
    /// missing, or at another digest, read and changed nothing.
    // [spec:pgorm:req:personal.export]
    async fn run<C, K>(&self, conn: &C, call: Call<'_>) -> Result<serde_json::Value, Error>
    where
        C: Connection,
        K: RunsOn<C>,
    {
        let current = self.digest();
        let digest = ValueHolder(Value::String(Some(Box::new(current.clone()))));
        let id = ValueHolder(call.id);
        let scopes: Vec<ValueHolder> = call.scopes.into_iter().map(ValueHolder).collect();
        let mut params: Vec<&(dyn ToSql + Sync)> = vec![&digest, &id];
        for arg in &call.before {
            match arg {
                CallArg::Text(value) => params.push(value),
                CallArg::TextArray(values) => params.push(values),
            }
        }
        params.extend(scopes.iter().map(|scope| scope as &(dyn ToSql + Sync)));
        if let Some(every) = &call.every {
            params.push(every);
        }
        if let Some(key) = &call.key {
            params.push(key);
        }
        let drift = |frozen: Option<String>| -> Error {
            PersonalError::Drift {
                from: LayerSource::Database,
                frozen,
                current: current.clone(),
            }
            .into()
        };
        let row = match conn
            .query_one(&LayerSql::<K>::new(&call.sql), &params)
            .await
        {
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
        let call = inventory.subject_call("erase", subject, &NoContext, Some(&self.key.0))?;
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
        let call = inventory.subject_call("erase", subject, cx, Some(&self.key.0))?;
        let json = inventory.run::<C, Writes>(conn, call).await?;
        inventory.erased(json)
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
