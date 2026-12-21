//! A column's part of personal data: the subject its values identify, its
//! category and link, and whether it is its row's clock.

use std::sync::Arc;

use pgorm_query::Mask;

use super::{CategoryDef, ColumnData, Link, SubjectDef, default_label};
use crate::ColumnDef;

impl ColumnDef {
    /// Mark the column a subject column of `subject`: each of its values
    /// identifies one of the subject's persons, so its row is linked to the
    /// person its value identifies. A model's field whose type is a
    /// [`Subject`](trait@crate::personal::Subject) is one with nothing written on
    /// it.
    // [spec:pgorm:def:personal.as-data]
    // [spec:pgorm:def:personal.subject]
    pub fn subject(mut self, subject: impl Into<Arc<SubjectDef>>) -> Self {
        self.subject = Some(subject.into());
        self
    }

    /// Mark the column personal data of `category`, its subjects found by
    /// `link`, replacing a category it had.
    // [spec:pgorm:def:personal.as-data]
    // [spec:pgorm:def:personal.field]
    // [spec:pgorm:def:personal.not-secret]
    // [spec:pgorm:req:personal.mask-values]
    // [spec:pgorm:req:personal.mask-errors]
    pub fn personal(mut self, category: impl Into<Arc<CategoryDef>>, link: Link) -> Self {
        let (label, field) = self.named();
        self.data = Some(ColumnData::Personal {
            category: category.into(),
            link,
            label,
            field,
        });
        self.mask = Some(match self.mask {
            Some(Mask::Redacted) => Mask::Redacted,
            _ => Mask::Personal,
        });
        self
    }

    /// Mark the column classified data of `category`, replacing a category it
    /// had.
    // [spec:pgorm:def:personal.as-data]
    // [spec:pgorm:def:personal.field]
    // [spec:pgorm:def:personal.not-secret]
    // [spec:pgorm:req:personal.mask-values]
    // [spec:pgorm:req:personal.mask-errors]
    pub fn classified(mut self, category: impl Into<Arc<CategoryDef>>) -> Self {
        let (label, field) = self.named();
        self.data = Some(ColumnData::Classified {
            category: category.into(),
            label,
            field,
        });
        self.mask = Some(match self.mask {
            Some(Mask::Redacted) => Mask::Redacted,
            _ => Mask::Classified,
        });
        self
    }

    /// The label and field name the column's category had, taken from it.
    fn named(&mut self) -> (Option<String>, Option<String>) {
        match self.data.take() {
            Some(data) => (
                data.label().map(str::to_owned),
                data.field().map(str::to_owned),
            ),
            None => (None, None),
        }
    }

    /// Name the column `label` in exports and the reports, a personal or
    /// classified one's, given after [`personal`](Self::personal) or
    /// [`classified`](Self::classified); a column of neither has no label.
    // [spec:pgorm:def:personal.field]
    pub fn personal_label(mut self, label: impl Into<String>) -> Self {
        match &mut self.data {
            Some(
                ColumnData::Personal { label: slot, .. }
                | ColumnData::Classified { label: slot, .. },
            ) => {
                *slot = Some(label.into());
            }
            None => {}
        }
        self
    }

    /// Name the field a personal or classified column is read into, given
    /// after [`personal`](Self::personal) or
    /// [`classified`](Self::classified): an export names each field by its
    /// field and its column, and a derived entity's column is named by its
    /// model's field; a column of neither has no field name.
    // [spec:pgorm:req:personal.export]
    pub fn personal_field(mut self, name: impl Into<String>) -> Self {
        match &mut self.data {
            Some(
                ColumnData::Personal { field: slot, .. }
                | ColumnData::Classified { field: slot, .. },
            ) => {
                *slot = Some(name.into());
            }
            None => {}
        }
        self
    }

    /// Mark the column its row's clock, which every timed category's period
    /// on the row is counted from: `#[pgorm(retain_from)]`.
    // [spec:pgorm:def:personal.as-data]
    // [spec:pgorm:req:personal.retention-clock]
    pub fn retain_from(mut self) -> Self {
        self.retain_from = true;
        self
    }

    /// The subject a subject column's values identify.
    pub fn get_subject(&self) -> Option<&SubjectDef> {
        self.subject.as_deref()
    }

    /// A personal column's category and its link, `None` for a classified
    /// column as for a column of neither.
    pub fn get_personal(&self) -> Option<(&CategoryDef, &Link)> {
        match &self.data {
            Some(ColumnData::Personal { category, link, .. }) => Some((category, link)),
            _ => None,
        }
    }

    /// A classified column's category, `None` for a personal column.
    pub fn get_classified(&self) -> Option<&CategoryDef> {
        match &self.data {
            Some(ColumnData::Classified { category, .. }) => Some(category),
            _ => None,
        }
    }

    /// A personal or classified column's category, whichever it is.
    pub fn get_category(&self) -> Option<&CategoryDef> {
        self.data.as_ref().map(ColumnData::category)
    }

    /// The label [`personal_label`](Self::personal_label) gave the column,
    /// which a derived entity's column always has and a shape's may lack.
    pub fn get_personal_label(&self) -> Option<&str> {
        self.data.as_ref().and_then(ColumnData::label)
    }

    /// The field name [`personal_field`](Self::personal_field) gave the
    /// column, which a derived entity's column always has and a shape's may
    /// lack.
    pub fn get_personal_field(&self) -> Option<&str> {
        self.data.as_ref().and_then(ColumnData::field)
    }

    /// Whether the column is its row's clock.
    pub fn is_retain_from(&self) -> bool {
        self.retain_from
    }

    /// The column, a subject column where `probe` names the subject its
    /// field's type is: what the `Entity` derive writes for every field.
    #[doc(hidden)]
    pub fn subject_probe(mut self, probe: Option<fn() -> Arc<SubjectDef>>) -> Self {
        if let Some(subject) = probe {
            self.subject = Some(subject());
        }
        self
    }

    /// The column, personal in the category `probe` names, linked by `link`
    /// and labelled `label` or else by its category's label and `field`:
    /// what the `Entity` derive writes for `#[pgorm(personal = ..)]`, a key
    /// naming no category refused as the crate compiles.
    #[doc(hidden)]
    pub fn personal_probe(
        self,
        probe: Option<fn() -> Arc<CategoryDef>>,
        link: Link,
        label: Option<&str>,
        field: &str,
    ) -> Self {
        match probe {
            Some(category) => {
                let category = category();
                let label = label.map_or_else(|| default_label(&category, field), str::to_owned);
                self.personal(category, link)
                    .personal_label(label)
                    .personal_field(field)
            }
            None => self,
        }
    }

    /// The column, classified in the category `probe` names, labelled as
    /// [`personal_probe`](Self::personal_probe) labels.
    #[doc(hidden)]
    pub fn classified_probe(
        self,
        probe: Option<fn() -> Arc<CategoryDef>>,
        label: Option<&str>,
        field: &str,
    ) -> Self {
        match probe {
            Some(category) => {
                let category = category();
                let label = label.map_or_else(|| default_label(&category, field), str::to_owned);
                self.classified(category)
                    .personal_label(label)
                    .personal_field(field)
            }
            None => self,
        }
    }
}
