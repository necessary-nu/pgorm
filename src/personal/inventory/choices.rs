//! A subject's choice report, as [`Inventory::opt_out`] and
//! [`Inventory::opt_in`] read it from the layer's `opt_out_<subject>` and
//! `opt_in_<subject>` functions: the recorded append-only entry and the
//! recipients the subject's data reached under that activity.

use serde::{Deserialize, Serialize};

use super::super::{Activity, ActivityDef, RecipientDef};
use super::Inventory;
use super::exported::{Named, Person, declared};
use super::records::{ChoiceRecord, DisclosureRecord, Recipients};
use crate::Error;

/// One processing activity, by its name: what [`Inventory::opt_out`] and
/// [`Inventory::opt_in`] take. A unit struct deriving
/// [`Activity`](trait@Activity) is one (`Newsletter`), and so is an
/// [`ActivityDef`] or an activity's name as `&str` or `String`, for an
/// activity declared as data.
// [spec:pgorm:req:personal.choices]
pub trait IdentifiesActivity {
    /// The activity's name, as the catalog holds it.
    fn activity(&self) -> &str;
}

impl<A: Activity> IdentifiesActivity for A {
    fn activity(&self) -> &str {
        A::NAME
    }
}

impl IdentifiesActivity for &str {
    fn activity(&self) -> &str {
        self
    }
}

impl IdentifiesActivity for String {
    fn activity(&self) -> &str {
        self
    }
}

impl IdentifiesActivity for &String {
    fn activity(&self) -> &str {
        self
    }
}

impl IdentifiesActivity for ActivityDef {
    fn activity(&self) -> &str {
        self.name()
    }
}

impl IdentifiesActivity for &ActivityDef {
    fn activity(&self) -> &str {
        self.name()
    }
}

/// What recording one person's choice did: the person, the digest of the
/// layer that recorded it, the append-only entry recorded with its sequence
/// and time, and the recipients the person's data reached under that
/// activity, to whom a withdrawal is passed on.
///
/// `Debug` masks the person's identifier and `entry.by` as `<personal>`,
/// while serializing (`serde::Serialize`) writes them.
// [spec:pgorm:req:personal.choices]
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct ChoiceReport {
    /// Whom the choice is for: their subject and the identifier the call
    /// was given.
    pub subject: Person,
    /// The digest of the layer that recorded the choice, the inventory's.
    pub digest: String,
    /// The entry appended to the subject's choices, with its sequence,
    /// time, activity, kind, statement, who made it and scope values.
    pub entry: ChoiceRecord,
    /// The recipients the person's data reached under the choice's
    /// activity (both declared on the activity and recorded by disclosures
    /// under it within the call's scope values).
    pub recipients: Recipients,
}

/// The choice report as the layer's function writes it.
#[derive(Deserialize)]
struct Written {
    subject: Person,
    digest: String,
    entry: ChoiceRecord,
    recipients: Vec<Named>,
    disclosures: Vec<DisclosureRecord>,
}

impl<R, Cx> Inventory<R, Cx> {
    /// The report the layer wrote as `json`, its declared recipients the
    /// inventory's and its disclosures grouped by recipient.
    // [spec:pgorm:req:personal.choices]
    pub(super) fn chosen(&self, json: serde_json::Value) -> Result<ChoiceReport, Error> {
        let written: Written = serde_json::from_value(json).map_err(|error| {
            Error::Json(format!("the layer's choice report cannot be read: {error}"))
        })?;
        let declared_recipients = declared(
            &written.recipients,
            &self.recipients,
            RecipientDef::name,
            "recipient",
        )?;
        Ok(ChoiceReport {
            subject: written.subject,
            digest: written.digest,
            entry: written.entry,
            recipients: Recipients::all(declared_recipients, &written.disclosures),
        })
    }
}
