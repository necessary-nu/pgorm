//! A classification scheme and its levels as data.

use std::sync::Arc;

use super::check::{self, NameOf, note};

/// One level of a classification scheme.
// [spec:pgorm:def:personal.classification]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LevelDef {
    name: String,
    label: String,
}

impl LevelDef {
    /// The name the catalog, the reports and a refusal name it by.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The label the reports and an export print it by.
    pub fn label(&self) -> &str {
        &self.label
    }
}

/// A classification scheme as data: its name and its levels, lowest first.
/// pgorm gives no level a meaning; the rank orders the reports.
// [spec:pgorm:def:personal.classification]
// [spec:pgorm:def:personal.as-data]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClassificationDef {
    name: String,
    levels: Vec<LevelDef>,
}

impl ClassificationDef {
    /// The scheme `name`, of no levels yet.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            levels: Vec::new(),
        }
    }

    /// The scheme, with the level `name`, labelled `label`, above every
    /// level it has.
    #[must_use]
    pub fn with_level(mut self, name: impl Into<String>, label: impl Into<String>) -> Self {
        self.levels.push(LevelDef {
            name: name.into(),
            label: label.into(),
        });
        self
    }

    /// The scheme's name, by which an inventory tells categories levelled
    /// by two schemes apart.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Its levels, lowest first.
    pub fn levels(&self) -> &[LevelDef] {
        &self.levels
    }

    /// Its level named `name`, which a category is classified at.
    pub fn level(&self, name: &str) -> Option<Level> {
        let rank = self.levels.iter().position(|level| level.name == name)?;
        Some(Level {
            scheme: Arc::new(self.clone()),
            rank,
        })
    }

    /// Its level of rank `rank`, `0` the lowest, or `None` past its
    /// highest.
    pub fn level_at(&self, rank: usize) -> Option<Level> {
        (rank < self.levels.len()).then(|| Level {
            scheme: Arc::new(self.clone()),
            rank,
        })
    }

    pub(crate) fn refusals(&self, refusals: &mut Vec<String>) {
        note(refusals, check::name(NameOf::Scheme, &self.name));
        for level in &self.levels {
            note(refusals, check::name(NameOf::Level, &level.name));
        }
    }
}

/// A level of a classification scheme a category is classified at.
// [spec:pgorm:def:personal.classification]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Level {
    scheme: Arc<ClassificationDef>,
    rank: usize,
}

impl Level {
    /// The scheme the level is of, which every level of an inventory's
    /// categories shares.
    pub fn scheme(&self) -> &ClassificationDef {
        &self.scheme
    }

    /// Its rank in the scheme, `0` the lowest.
    pub fn rank(&self) -> usize {
        self.rank
    }

    fn level(&self) -> &LevelDef {
        &self.scheme.levels[self.rank]
    }

    /// The name the catalog, the reports and a refusal name it by.
    pub fn name(&self) -> &str {
        self.level().name()
    }

    /// The label the reports and an export print it by.
    pub fn label(&self) -> &str {
        self.level().label()
    }
}
