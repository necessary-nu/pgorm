//! A hold as data.

use super::RegimeFacts;
use super::check::{self, NameOf, note};

/// A hold as data: a reason a category's fields are kept past a subject's
/// erasure until their period ends.
// [spec:pgorm:def:personal.hold]
// [spec:pgorm:def:personal.as-data]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HoldDef {
    name: String,
    label: String,
    facts: RegimeFacts,
}

impl HoldDef {
    /// The hold `name`, labelled by its name.
    pub fn new(name: impl Into<String>) -> Self {
        let name = name.into();
        Self {
            label: name.clone(),
            name,
            facts: RegimeFacts::new(),
        }
    }

    /// The hold, labelled `label`, which the reports and the erasure report
    /// name it by.
    #[must_use]
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    /// The hold, carrying `facts` under the regimes that give them.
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

    /// Its facts under each regime that gives them.
    pub fn facts(&self) -> &RegimeFacts {
        &self.facts
    }

    pub(crate) fn refusals(&self, refusals: &mut Vec<String>) {
        note(refusals, check::name(NameOf::Hold, &self.name));
    }
}

#[cfg(feature = "with-json")]
impl HoldDef {
    pub(crate) fn visit_facts(
        &mut self,
        visit: &mut dyn FnMut(super::regime::Kind, &str, &mut RegimeFacts),
    ) {
        visit(super::regime::Kind::Hold, &self.name, &mut self.facts);
    }
}
