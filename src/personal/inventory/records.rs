//! What the layer's records hold of a subject, as an export and an erasure
//! report read them: each entry of the subject's choices, each disclosure
//! recorded of them, and the recipients their data reached.

use std::fmt;

use serde::{Deserialize, Serialize};

use super::super::RecipientDef;

/// What a choices entry records.
// [spec:pgorm:req:personal.export]
// [spec:pgorm:req:personal.choices]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChoiceKind {
    /// The subject opted in to the entry's activity, or consented.
    OptIn,
    /// The subject opted out of it, or withdrew their consent.
    OptOut,
    /// The subject's processing was restricted.
    Restrict,
    /// A restriction was lifted.
    Unrestrict,
    /// The subject was erased: every gate reads them as having made no
    /// choice since.
    Erased,
}

/// One entry of a subject's choices, as the layer keeps it, append-only: a
/// consent and its withdrawal are each kept as given.
// [spec:pgorm:req:personal.export]
// [spec:pgorm:req:personal.choices]
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ChoiceRecord {
    /// Its place in the subject's history, increasing with every entry.
    pub seq: i64,
    /// When it was recorded, the database's time.
    pub at: jiff::Timestamp,
    /// The activity it is a choice for, `None` for a restriction's and an
    /// erasure's.
    pub activity: Option<String>,
    /// The choice, restriction or erasure it records.
    pub kind: ChoiceKind,
    /// The statement or notice version it was made under, as the program
    /// stated it.
    pub statement: Option<String>,
    /// Who made it, as the program stated it.
    pub by: Option<String>,
    /// The call's scope values, by their parameters' names, `null` for a
    /// scope the call held every value of.
    pub scopes: serde_json::Map<String, serde_json::Value>,
}

impl fmt::Debug for ChoiceRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChoiceRecord")
            .field("seq", &self.seq)
            .field("at", &self.at)
            .field("activity", &self.activity)
            .field("kind", &self.kind)
            .field("statement", &self.statement)
            .field("by", &self.by.as_ref().map(|_| super::PERSONAL))
            .field("scopes", &self.scopes)
            .finish()
    }
}

/// One disclosure recorded of a subject: which categories of their data
/// went to which recipient, when, for which activity, from where and on
/// what authority, and never a value.
// [spec:pgorm:req:personal.export]
// [spec:pgorm:req:personal.disclose]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct DisclosureRecord {
    /// Its place among the subject's disclosures, increasing with every
    /// entry.
    pub seq: i64,
    /// When it was recorded, the database's time.
    pub at: jiff::Timestamp,
    /// The recipient the data went to, by name.
    pub recipient: String,
    /// The activity it served, by name.
    pub activity: String,
    /// The categories disclosed, by name: the record holds no value.
    pub categories: Vec<String>,
    /// Where it was made from, as the program stated it.
    pub source: Option<String>,
    /// On what authority, as the program stated it.
    pub authority: Option<String>,
    /// The call's scope values, by their parameters' names.
    pub scopes: serde_json::Map<String, serde_json::Value>,
}

/// The recipients a subject's data reached: whom a correction, an erasure,
/// a restriction or a withdrawal is passed on to. Telling them is the
/// program's.
// [spec:pgorm:req:personal.erase]
// [spec:pgorm:req:personal.recipients]
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Recipients {
    /// Those the declarations give every subject's data to: the recipients
    /// of each activity serving a category reached, each with its kind and
    /// countries.
    pub declared: Vec<RecipientDef>,
    /// Those a disclosure of the subject recorded, each with the times and
    /// categories its disclosures name.
    pub disclosed: Vec<Disclosed>,
}

/// A recipient disclosures of a subject name, and what they disclosed.
// [spec:pgorm:req:personal.erase]
// [spec:pgorm:req:personal.recipients]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Disclosed {
    /// The recipient, by name.
    pub recipient: String,
    /// When each disclosure to it was recorded, in order.
    pub times: Vec<jiff::Timestamp>,
    /// The categories they disclosed, by name, each once.
    pub categories: Vec<String>,
}

impl Recipients {
    /// `declared`, and the recipients of those of `disclosures` naming a
    /// category of `categories`, each once, in the order first disclosed to.
    // [spec:pgorm:req:personal.recipients]
    pub(super) fn reached(
        declared: Vec<RecipientDef>,
        disclosures: &[DisclosureRecord],
        categories: &[String],
    ) -> Self {
        Self::grouped(declared, disclosures, |disclosure| {
            disclosure
                .categories
                .iter()
                .any(|category| categories.contains(category))
        })
    }

    /// `declared`, and every recipient named by `disclosures`, each once, in
    /// the order first disclosed to.
    // [spec:pgorm:req:personal.recipients]
    pub(super) fn all(declared: Vec<RecipientDef>, disclosures: &[DisclosureRecord]) -> Self {
        Self::grouped(declared, disclosures, |_| true)
    }

    fn grouped(
        declared: Vec<RecipientDef>,
        disclosures: &[DisclosureRecord],
        include: impl Fn(&DisclosureRecord) -> bool,
    ) -> Self {
        let mut disclosed: Vec<Disclosed> = Vec::new();
        for disclosure in disclosures {
            if !include(disclosure) {
                continue;
            }
            let at = match disclosed
                .iter()
                .position(|seen| seen.recipient == disclosure.recipient)
            {
                Some(at) => at,
                None => {
                    disclosed.push(Disclosed {
                        recipient: disclosure.recipient.clone(),
                        times: Vec::new(),
                        categories: Vec::new(),
                    });
                    disclosed.len() - 1
                }
            };
            let entry = &mut disclosed[at];
            entry.times.push(disclosure.at);
            for category in &disclosure.categories {
                if !entry.categories.contains(category) {
                    entry.categories.push(category.clone());
                }
            }
        }
        Self {
            declared,
            disclosed,
        }
    }
}
