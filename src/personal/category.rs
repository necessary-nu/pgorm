//! A category of personal or classified data as data.

use pgorm_query::Value;

use super::check::{self, CategoryFacts, EraseFacts, NameOf, note};
use super::{ActivityDef, HoldDef, Level, RegimeFacts};

/// A period a category's fields are kept for.
// [spec:pgorm:def:personal.category]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Period {
    /// `days(n)`.
    Days(u32),
    /// `months(n)`.
    Months(u32),
    /// `years(n)`.
    Years(u32),
}

impl Period {
    pub(super) fn amount(self) -> u32 {
        match self {
            Self::Days(n) | Self::Months(n) | Self::Years(n) => n,
        }
    }
}

/// How long a category's fields are kept.
// [spec:pgorm:def:personal.category]
// [spec:pgorm:def:personal.classified]
// [spec:pgorm:req:personal.retention-clock]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Retain {
    /// A personal category's `until_erasure`: until the subject is erased
    /// or the program deletes the row.
    UntilErasure,
    /// A classified category's `until_deleted`: until the program deletes
    /// the row.
    UntilDeleted,
    /// `retain(for = <period>, from = <column>)`: for `period`, counted on
    /// each row from its clock, the model's `retain_from` field where it has
    /// one, else the column `from` names.
    For {
        /// How long.
        period: Period,
        /// The column most tables count the period from, which a model's
        /// `retain_from` field overrides.
        from: Option<String>,
    },
}

impl Retain {
    /// Whether the category is kept for a period, which a clock counts.
    pub fn is_timed(&self) -> bool {
        matches!(self, Self::For { .. })
    }
}

/// What erasing one of a category's fields does.
// [spec:pgorm:def:personal.category]
#[derive(Clone, Debug, PartialEq)]
pub enum Erase {
    /// `null`: writes `NULL`, so its column is nullable.
    Null,
    /// `replace(<literal>)`: writes the value, which converts into its
    /// column's type; no unique column takes it, since every erased row
    /// would hold the one value.
    Replace(Value),
    /// `pseudonymise`: writes the value's keyed pseudonym.
    Pseudonymise,
    /// `delete_row`: deletes the row, whose reason to exist was the field.
    DeleteRow,
}

impl Erase {
    /// The strategy as a category's `erase` key and the catalog name it.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Null => "null",
            Self::Replace(_) => "replace",
            Self::Pseudonymise => "pseudonymise",
            Self::DeleteRow => "delete_row",
        }
    }

    fn facts(&self) -> EraseFacts {
        match self {
            Self::Null => EraseFacts::Null,
            Self::Replace(_) => EraseFacts::Replace,
            Self::Pseudonymise => EraseFacts::Pseudonymise,
            Self::DeleteRow => EraseFacts::DeleteRow,
        }
    }
}

/// Where a personal category's data comes from.
// [spec:pgorm:def:personal.category]
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum Source {
    /// What the subject gave or their use of the service recorded.
    #[default]
    Subject,
    /// What the program inferred from other data.
    Derived,
    /// What a third party, named, gave.
    ThirdParty(String),
}

/// A category of personal or classified data as data.
// [spec:pgorm:def:personal.category]
// [spec:pgorm:def:personal.classified]
// [spec:pgorm:def:personal.as-data]
#[derive(Clone, Debug, PartialEq)]
pub struct CategoryDef {
    name: String,
    label: String,
    personal: bool,
    activities: Vec<ActivityDef>,
    retain: Retain,
    erase: Erase,
    hold: Option<HoldDef>,
    level: Option<Level>,
    source: Source,
    anon: Option<String>,
    facts: RegimeFacts,
}

impl CategoryDef {
    /// The personal category `name`, processed by `activities`, kept as
    /// `retain` says and erased as `erase` says, labelled by its name and
    /// coming from its subjects.
    pub fn personal(
        name: impl Into<String>,
        activities: impl IntoIterator<Item = ActivityDef>,
        retain: Retain,
        erase: Erase,
    ) -> Self {
        Self::of(name, true, activities.into_iter().collect(), retain, erase)
    }

    /// The classified category `name`, relating to no subject, kept as
    /// `retain` says and erased as `erase` says, labelled by its name.
    pub fn classified(name: impl Into<String>, retain: Retain, erase: Erase) -> Self {
        Self::of(name, false, Vec::new(), retain, erase)
    }

    fn of(
        name: impl Into<String>,
        personal: bool,
        activities: Vec<ActivityDef>,
        retain: Retain,
        erase: Erase,
    ) -> Self {
        let name = name.into();
        Self {
            label: name.clone(),
            name,
            personal,
            activities,
            retain,
            erase,
            hold: None,
            level: None,
            source: Source::Subject,
            anon: None,
            facts: RegimeFacts::new(),
        }
    }

    /// The category, labelled `label`.
    #[must_use]
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    /// The category, its fields kept past a subject's erasure for `hold`
    /// until their period ends.
    #[must_use]
    pub fn with_hold(mut self, hold: HoldDef) -> Self {
        self.hold = Some(hold);
        self
    }

    /// The category, classified at `level`.
    #[must_use]
    pub fn with_level(mut self, level: Level) -> Self {
        self.level = Some(level);
        self
    }

    /// The category, its data coming from `source`.
    #[must_use]
    pub fn with_source(mut self, source: Source) -> Self {
        self.source = source;
        self
    }

    /// The category, masked by PostgreSQL Anonymizer's rule `rule`.
    #[must_use]
    pub fn with_anon(mut self, rule: impl Into<String>) -> Self {
        self.anon = Some(rule.into());
        self
    }

    /// The category, carrying `facts` under the regimes that give them.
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

    /// Whether it is personal data, relating to a subject, rather than
    /// classified data relating to none.
    pub fn is_personal(&self) -> bool {
        self.personal
    }

    /// The activities processing it: none for a classified category.
    pub fn activities(&self) -> &[ActivityDef] {
        &self.activities
    }

    /// How long its fields are kept.
    pub fn retain(&self) -> &Retain {
        &self.retain
    }

    /// What erasing one of its fields does.
    pub fn erase(&self) -> &Erase {
        &self.erase
    }

    /// The hold its fields are kept past a subject's erasure for.
    pub fn hold(&self) -> Option<&HoldDef> {
        self.hold.as_ref()
    }

    /// The level it is classified at, `None` where it names none.
    pub fn level(&self) -> Option<&Level> {
        self.level.as_ref()
    }

    /// Where its data comes from.
    pub fn source(&self) -> &Source {
        &self.source
    }

    /// Its PostgreSQL Anonymizer masking rule.
    pub fn anon(&self) -> Option<&str> {
        self.anon.as_deref()
    }

    /// Its facts under each regime that gives them.
    pub fn facts(&self) -> &RegimeFacts {
        &self.facts
    }

    /// What the checks of a field read of the category.
    pub(crate) fn check_facts(&self) -> CategoryFacts<'_> {
        let from = match &self.retain {
            Retain::For { from, .. } => from.as_deref(),
            _ => None,
        };
        CategoryFacts {
            name: &self.name,
            personal: self.personal,
            erase: self.erase.facts(),
            timed: self.retain.is_timed(),
            from,
        }
    }

    pub(crate) fn refusals(&self, refusals: &mut Vec<String>) {
        note(refusals, check::name(NameOf::Category, &self.name));
        if let Retain::For { period, .. } = &self.retain {
            note(refusals, check::period(&self.name, period.amount()));
        }
        if self.personal {
            note(
                refusals,
                check::activities(&self.name, self.activities.len()),
            );
            note(
                refusals,
                check::hold(&self.name, self.hold.is_some(), self.retain.is_timed()),
            );
        } else {
            note(
                refusals,
                check::classified(
                    &self.name,
                    self.hold.is_some(),
                    self.source != Source::Subject,
                    !self.facts.is_empty(),
                ),
            );
        }
        if let Some(level) = &self.level {
            level.scheme().refusals(refusals);
        }
        if let Some(hold) = &self.hold {
            hold.refusals(refusals);
        }
        for activity in &self.activities {
            activity.refusals(refusals);
        }
    }
}

#[cfg(feature = "with-json")]
impl CategoryDef {
    /// Visit the category, each activity processing it and their
    /// recipients, and its hold, with their facts: a classified category
    /// carries no regime's facts and visits nothing.
    pub(crate) fn visit_facts(
        &mut self,
        visit: &mut dyn FnMut(super::regime::Kind, &str, &mut RegimeFacts),
    ) {
        if !self.personal {
            return;
        }
        visit(super::regime::Kind::Category, &self.name, &mut self.facts);
        for activity in &mut self.activities {
            activity.visit_facts(visit);
        }
        if let Some(hold) = &mut self.hold {
            hold.visit_facts(visit);
        }
    }
}
