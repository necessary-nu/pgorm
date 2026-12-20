//! A processing activity and its gate as data.

use super::check::{self, NameOf, note};
use super::{RecipientDef, RegimeFacts};

/// Which subjects' data an activity processes, by their choices for it.
///
/// A subject's choice for an activity is the latest one they made for it
/// since they were last erased; with none they have made no choice. A
/// withdrawal of consent is an opt-out of an [`OptIn`](Self::OptIn)
/// activity, and an opt-in of an [`OptOut`](Self::OptOut) activity takes an
/// earlier opt-out back.
// [spec:pgorm:def:personal.gate]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Gate {
    /// `opt_out`: every subject's data but theirs whose choice is an
    /// opt-out.
    OptOut,
    /// `opt_in`: only theirs whose choice is an opt-in, consent among such
    /// choices.
    OptIn,
    /// `none`: every subject's data, whatever they chose.
    None,
}

/// A subject's choice for a gated activity.
// [spec:pgorm:def:personal.gate]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Choice {
    /// The subject opted in, or consented.
    OptIn,
    /// The subject opted out, or withdrew their consent.
    OptOut,
}

impl Gate {
    /// The gate as an activity's `gate` key and the catalog name it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OptOut => "opt_out",
            Self::OptIn => "opt_in",
            Self::None => "none",
        }
    }

    /// Whether an activity behind this gate processes the data of a subject
    /// whose choice for it is `choice`, `None` where they have made none.
    // [spec:pgorm:def:personal.gate]
    pub fn processes(self, choice: Option<Choice>) -> bool {
        match self {
            Self::None => true,
            Self::OptOut => choice != Some(Choice::OptOut),
            Self::OptIn => choice == Some(Choice::OptIn),
        }
    }

    /// Whether a subject's choice gates the activity at all.
    pub fn is_gated(self) -> bool {
        self != Self::None
    }
}

/// What an activity does with a restricted subject's data.
// [spec:pgorm:def:personal.activity]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WhenRestricted {
    /// It stops processing it, the default.
    #[default]
    Stop,
    /// `when_restricted = continue`: it keeps processing it.
    Continue,
}

/// A processing activity as data: one entry of a record of processing.
// [spec:pgorm:def:personal.activity]
// [spec:pgorm:def:personal.as-data]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActivityDef {
    name: String,
    label: String,
    purposes: Vec<String>,
    recipients: Vec<RecipientDef>,
    gate: Gate,
    automated_decisions: Vec<String>,
    when_restricted: WhenRestricted,
    processor: bool,
    facts: RegimeFacts,
}

impl ActivityDef {
    /// The activity `name`, processing data for `purposes`, behind `gate`,
    /// making or substantially informing the `automated_decisions` kinds of
    /// decision, disclosing to no recipient, stopping for a restricted
    /// subject and performed as controller, labelled by its name.
    pub fn new(
        name: impl Into<String>,
        purposes: impl IntoIterator<Item = impl Into<String>>,
        gate: Gate,
        automated_decisions: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        let name = name.into();
        Self {
            label: name.clone(),
            name,
            purposes: purposes.into_iter().map(Into::into).collect(),
            recipients: Vec::new(),
            gate,
            automated_decisions: automated_decisions.into_iter().map(Into::into).collect(),
            when_restricted: WhenRestricted::Stop,
            processor: false,
            facts: RegimeFacts::new(),
        }
    }

    /// The activity, labelled `label`.
    #[must_use]
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    /// The activity, disclosing the data to `recipient` too.
    #[must_use]
    pub fn with_recipient(mut self, recipient: RecipientDef) -> Self {
        self.recipients.push(recipient);
        self
    }

    /// The activity, doing `when_restricted` with a restricted subject's
    /// data.
    #[must_use]
    pub fn with_when_restricted(mut self, when_restricted: WhenRestricted) -> Self {
        self.when_restricted = when_restricted;
        self
    }

    /// The activity, performed as a processor on behalf of the customer the
    /// data's scope names.
    #[must_use]
    pub fn as_processor(mut self) -> Self {
        self.processor = true;
        self
    }

    /// The activity, carrying `facts` under the regimes that give them.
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

    /// The purposes it processes data for.
    pub fn purposes(&self) -> &[String] {
        &self.purposes
    }

    /// The recipients it discloses the data to.
    pub fn recipients(&self) -> &[RecipientDef] {
        &self.recipients
    }

    /// Which subjects' data it processes, by their choices.
    pub fn gate(&self) -> Gate {
        self.gate
    }

    /// The kinds of decision it makes or substantially informs that could
    /// significantly affect a person.
    pub fn automated_decisions(&self) -> &[String] {
        &self.automated_decisions
    }

    /// What it does with a restricted subject's data.
    pub fn when_restricted(&self) -> WhenRestricted {
        self.when_restricted
    }

    /// Whether it is performed as a processor, on behalf of the customer
    /// the data's scope names.
    pub fn is_processor(&self) -> bool {
        self.processor
    }

    /// Its facts under each regime that gives them.
    pub fn facts(&self) -> &RegimeFacts {
        &self.facts
    }

    pub(crate) fn refusals(&self, refusals: &mut Vec<String>) {
        note(refusals, check::name(NameOf::Activity, &self.name));
        note(refusals, check::purposes(&self.name, self.purposes.len()));
        for recipient in &self.recipients {
            recipient.refusals(refusals);
        }
    }
}

#[cfg(feature = "with-json")]
impl ActivityDef {
    pub(crate) fn visit_facts(
        &mut self,
        visit: &mut dyn FnMut(super::regime::Kind, &str, &mut RegimeFacts),
    ) {
        visit(super::regime::Kind::Activity, &self.name, &mut self.facts);
        for recipient in &mut self.recipients {
            recipient.visit_facts(visit);
        }
    }
}
