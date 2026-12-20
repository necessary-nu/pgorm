//! A declaration's facts under the regimes that give them.

use std::collections::BTreeMap;

/// A declaration's facts under the regimes that give them: each regime's
/// name to its facts, one JSON object written as the regime writes it, its
/// keys in the regime's own order. Empty until a regime fills it.
// [spec:pgorm:def:personal.as-data]
// [spec:pgorm:def:personal.regime-facts]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RegimeFacts(BTreeMap<String, String>);

impl RegimeFacts {
    /// No regime's facts.
    pub fn new() -> Self {
        Self::default()
    }

    /// These facts, with `facts`, a JSON object, as the regime `regime`'s.
    #[must_use]
    pub fn with(mut self, regime: impl Into<String>, facts: impl Into<String>) -> Self {
        self.0.insert(regime.into(), facts.into());
        self
    }

    /// The facts the regime `regime` gives, as its JSON object.
    pub fn get(&self, regime: &str) -> Option<&str> {
        self.0.get(regime).map(String::as_str)
    }

    /// Each regime's name and its facts, in the order of the names.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0
            .iter()
            .map(|(regime, facts)| (regime.as_str(), facts.as_str()))
    }

    /// Whether no regime gives facts.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Keep the facts of the regimes `regimes` and drop every other's.
    // [spec:pgorm:sem:personal.regimes-several]
    #[cfg(feature = "with-json")]
    pub(crate) fn retain(&mut self, regimes: &[&str]) {
        self.0
            .retain(|regime, _| regimes.contains(&regime.as_str()));
    }
}
