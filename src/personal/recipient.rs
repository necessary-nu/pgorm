//! A recipient as data.

use super::RegimeFacts;
use super::check::{self, NameOf, note};

/// Who a recipient is to the program.
// [spec:pgorm:def:personal.recipient]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RecipientKind {
    /// A party processing the data on the program's behalf, its hosting
    /// among them where another party provides it.
    Processor,
    /// A party deciding its own purposes for the data.
    Controller,
    /// Any other party.
    ThirdParty,
}

impl RecipientKind {
    /// The kind as the catalog and the reports name it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Processor => "processor",
            Self::Controller => "controller",
            Self::ThirdParty => "third_party",
        }
    }
}

/// A recipient as data: whom the data is disclosed to, what they are to the
/// program, and the countries they receive or hold it in.
// [spec:pgorm:def:personal.recipient]
// [spec:pgorm:def:personal.as-data]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecipientDef {
    name: String,
    label: String,
    kind: RecipientKind,
    countries: Vec<String>,
    facts: RegimeFacts,
}

impl RecipientDef {
    /// The recipient `name` of the kind `kind`, receiving or holding the
    /// data in `countries`, each an ISO 3166-1 alpha-2 code, labelled by its
    /// name.
    pub fn new(
        name: impl Into<String>,
        kind: RecipientKind,
        countries: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        let name = name.into();
        Self {
            label: name.clone(),
            name,
            kind,
            countries: countries.into_iter().map(Into::into).collect(),
            facts: RegimeFacts::new(),
        }
    }

    /// The recipient, labelled `label`.
    #[must_use]
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    /// The recipient, carrying `facts` under the regimes that give them.
    #[must_use]
    pub fn with_facts(mut self, facts: RegimeFacts) -> Self {
        self.facts = facts;
        self
    }

    /// The name the catalog, the reports and a refusal name it by.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The label the reports and an export print it by.
    pub fn label(&self) -> &str {
        &self.label
    }

    /// What the recipient is to the program.
    pub fn kind(&self) -> RecipientKind {
        self.kind
    }

    /// The countries it receives or holds the data in.
    pub fn countries(&self) -> &[String] {
        &self.countries
    }

    /// Its facts under each regime that gives them.
    pub fn facts(&self) -> &RegimeFacts {
        &self.facts
    }

    pub(crate) fn refusals(&self, refusals: &mut Vec<String>) {
        note(refusals, check::name(NameOf::Recipient, &self.name));
        note(refusals, check::countries(&self.name, self.countries.len()));
        for code in &self.countries {
            note(refusals, check::country(&self.name, code));
        }
    }
}

#[cfg(feature = "with-json")]
impl RecipientDef {
    pub(crate) fn visit_facts(
        &mut self,
        visit: &mut dyn FnMut(super::regime::Kind, &str, &mut RegimeFacts),
    ) {
        visit(super::regime::Kind::Recipient, &self.name, &mut self.facts);
    }
}
