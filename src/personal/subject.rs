//! A kind of data subject as data.

use pgorm_query::ColumnType;

use super::check::{self, NameOf, note};

/// The schema a subject's generated layer lives in unless its declaration
/// names another.
pub const DEFAULT_LAYER: &str = "pgorm_personal";

/// A kind of data subject as data: its name, label, the schema its layer
/// lives in, and the type of the identifier its values are.
// [spec:pgorm:def:personal.subject]
// [spec:pgorm:def:personal.as-data]
#[derive(Clone, Debug, PartialEq)]
pub struct SubjectDef {
    name: String,
    label: String,
    layer: String,
    key_type: ColumnType,
}

impl SubjectDef {
    /// The subject `name`, identified by values of `key_type`, labelled by
    /// its name and living in [`DEFAULT_LAYER`].
    pub fn new(name: impl Into<String>, key_type: ColumnType) -> Self {
        let name = name.into();
        Self {
            label: name.clone(),
            name,
            layer: DEFAULT_LAYER.to_owned(),
            key_type,
        }
    }

    /// The subject, labelled `label`: the category of data subjects a record
    /// or a policy names.
    #[must_use]
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    /// The subject, its layer living in the schema `layer`.
    #[must_use]
    pub fn with_layer(mut self, layer: impl Into<String>) -> Self {
        self.layer = layer.into();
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

    /// The schema its layer lives in.
    pub fn layer(&self) -> &str {
        &self.layer
    }

    /// The type of the identifier its values are.
    pub fn key_type(&self) -> &ColumnType {
        &self.key_type
    }

    pub(crate) fn refusals(&self, refusals: &mut Vec<String>) {
        note(refusals, check::name(NameOf::Subject, &self.name));
        note(refusals, check::layer(&self.name, &self.layer));
    }
}
