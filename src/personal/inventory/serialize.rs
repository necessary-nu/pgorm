//! The declarations as an export and an erasure report serialize them: by
//! the catalog's keys, a declaration naming another by its name, and each
//! regime's facts as the JSON object the regime gave.

use serde::ser::{Serialize, SerializeMap, SerializeStruct, Serializer};

use super::super::{
    ActivityDef, CategoryDef, Gate, HoldDef, Period, RecipientDef, RegimeFacts, Retain, Source,
    WhenRestricted,
};
use super::FunctionSecurity;

// [spec:pgorm:req:personal.export]
impl Serialize for RegimeFacts {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let facts: Vec<(&str, &str)> = self.iter().collect();
        let mut map = serializer.serialize_map(Some(facts.len()))?;
        for (regime, facts) in facts {
            match serde_json::from_str::<serde_json::Value>(facts) {
                Ok(object) => map.serialize_entry(regime, &object)?,
                Err(_) => map.serialize_entry(regime, facts)?,
            }
        }
        map.end()
    }
}

// [spec:pgorm:req:personal.export]
impl Serialize for RecipientDef {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut recipient = serializer.serialize_struct("RecipientDef", 5)?;
        recipient.serialize_field("name", self.name())?;
        recipient.serialize_field("label", self.label())?;
        recipient.serialize_field("kind", self.kind().as_str())?;
        recipient.serialize_field("countries", self.countries())?;
        recipient.serialize_field("facts", self.facts())?;
        recipient.end()
    }
}

// [spec:pgorm:req:personal.export]
impl Serialize for ActivityDef {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let recipients: Vec<&str> = self.recipients().iter().map(RecipientDef::name).collect();
        let when_restricted = match self.when_restricted() {
            WhenRestricted::Stop => "stop",
            WhenRestricted::Continue => "continue",
        };
        let mut activity = serializer.serialize_struct("ActivityDef", 9)?;
        activity.serialize_field("name", self.name())?;
        activity.serialize_field("label", self.label())?;
        activity.serialize_field("purposes", self.purposes())?;
        activity.serialize_field("recipients", &recipients)?;
        activity.serialize_field("gate", self.gate().as_str())?;
        activity.serialize_field("automated_decisions", self.automated_decisions())?;
        activity.serialize_field("when_restricted", when_restricted)?;
        activity.serialize_field("processor", &self.is_processor())?;
        activity.serialize_field("facts", self.facts())?;
        activity.end()
    }
}

// [spec:pgorm:req:personal.export]
impl Serialize for HoldDef {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut hold = serializer.serialize_struct("HoldDef", 3)?;
        hold.serialize_field("name", self.name())?;
        hold.serialize_field("label", self.label())?;
        hold.serialize_field("facts", self.facts())?;
        hold.end()
    }
}

// [spec:pgorm:req:personal.export]
impl Serialize for CategoryDef {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let activities: Vec<&str> = self.activities().iter().map(ActivityDef::name).collect();
        let (retain_for, retain_from) = match self.retain() {
            Retain::For { period, from } => (Some(spelled(*period)), from.as_deref()),
            Retain::UntilErasure | Retain::UntilDeleted => (None, None),
        };
        let replacement = match self.erase() {
            super::super::Erase::Replace(value) => Some(value.to_string()),
            _ => None,
        };
        let source = match self.source() {
            Source::Subject => "subject".to_owned(),
            Source::Derived => "derived".to_owned(),
            Source::ThirdParty(name) => format!("third_party: {name}"),
        };
        let mut category = serializer.serialize_struct("CategoryDef", 13)?;
        category.serialize_field("name", self.name())?;
        category.serialize_field("label", self.label())?;
        category.serialize_field("personal", &self.is_personal())?;
        category.serialize_field("activities", &activities)?;
        category.serialize_field("level", &self.level().map(|level| level.name()))?;
        category.serialize_field("retain_for", &retain_for)?;
        category.serialize_field("retain_from", &retain_from)?;
        category.serialize_field("erasure", self.erase().as_str())?;
        category.serialize_field("replacement", &replacement)?;
        category.serialize_field("hold", &self.hold().map(HoldDef::name))?;
        category.serialize_field("source", &source)?;
        category.serialize_field("anon", &self.anon())?;
        category.serialize_field("facts", self.facts())?;
        category.end()
    }
}

/// `period` as the catalog's `interval` spells it, `6 years`.
pub(super) fn spelled(period: Period) -> String {
    match period {
        Period::Days(n) => format!("{n} days"),
        Period::Months(n) => format!("{n} months"),
        Period::Years(n) => format!("{n} years"),
    }
}

// [spec:pgorm:req:personal.report]
impl Serialize for Gate {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

// [spec:pgorm:req:personal.report]
impl Serialize for WhenRestricted {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let name = match self {
            Self::Stop => "stop",
            Self::Continue => "continue",
        };
        serializer.serialize_str(name)
    }
}

// [spec:pgorm:req:personal.report]
impl Serialize for FunctionSecurity {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let name = match self {
            Self::Definer => "definer",
            Self::Invoker => "invoker",
        };
        serializer.serialize_str(name)
    }
}

// [spec:pgorm:req:personal.report]
impl Serialize for Period {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&spelled(*self))
    }
}
