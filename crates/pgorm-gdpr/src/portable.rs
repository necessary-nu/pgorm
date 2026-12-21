//! Art. 20(1) right to data portability ([`portable`]).

use std::collections::BTreeSet;

use pgorm::personal::{ActivityDef, CategoryDef, Regime, Source, SubjectExport};

use crate::check::is_portable_basis;
use crate::facts::OwnedActivityFacts;
use crate::{Gdpr, UkGdpr};

/// Whether `activity` rests on `Consent` or `Contract` under every GDPR regime
/// (`gdpr`, `uk_gdpr`) whose facts it carries (requiring at least one such
/// regime to be present).
fn activity_is_portable(activity: &ActivityDef) -> bool {
    let mut saw_gdpr = false;
    for regime in [Gdpr::NAME, UkGdpr::NAME] {
        let Some(json) = activity.facts().get(regime) else {
            continue;
        };
        saw_gdpr = true;
        let Ok(facts) = serde_json::from_str::<OwnedActivityFacts>(json) else {
            return false;
        };
        let Some(basis) = facts.basis.as_deref() else {
            return false;
        };
        if !is_portable_basis(basis) {
            return false;
        }
    }
    saw_gdpr
}

/// Whether `category`'s fields are portable under Art. 20(1): its source is the
/// subject and every activity serving it rests on `Consent` or `Contract`.
fn category_is_portable(category: &CategoryDef) -> bool {
    category.is_personal()
        && category.source() == &Source::Subject
        && !category.activities().is_empty()
        && category.activities().iter().all(activity_is_portable)
}

/// The fields of `export` the subject may take elsewhere under Art. 20(1):
/// those whose category's source is the subject and each of whose serving
/// activities rests on `Consent` or `Contract` (Art. 6(1)(a) and (b)),
/// returned as a [`SubjectExport`] of those fields alone.
///
/// Tables and rows with no remaining portable fields are omitted, along with
/// declarations no remaining field references and the controller's compliance
/// records (`choices` and `disclosures`).
// [spec:pgorm:req:gdpr.portable]
pub fn portable(export: &SubjectExport) -> SubjectExport {
    let portable_categories: BTreeSet<&str> = export
        .categories
        .iter()
        .filter(|category| category_is_portable(category))
        .map(CategoryDef::name)
        .collect();

    let mut filtered = export.clone();

    let mut kept_categories: BTreeSet<String> = BTreeSet::new();
    for table in &mut filtered.tables {
        for row in &mut table.rows {
            row.fields
                .retain(|field| portable_categories.contains(field.category.as_str()));
            for field in &row.fields {
                kept_categories.insert(field.category.clone());
            }
        }
        table.rows.retain(|row| !row.fields.is_empty());
    }
    filtered.tables.retain(|table| !table.rows.is_empty());

    filtered
        .categories
        .retain(|category| kept_categories.contains(category.name()));

    let kept_activities: BTreeSet<String> = filtered
        .categories
        .iter()
        .flat_map(|category| category.activities().iter())
        .map(|activity| activity.name().to_owned())
        .collect();
    filtered
        .activities
        .retain(|activity| kept_activities.contains(activity.name()));

    let kept_recipients: BTreeSet<String> = filtered
        .activities
        .iter()
        .flat_map(|activity| activity.recipients().iter())
        .map(|recipient| recipient.name().to_owned())
        .collect();
    filtered
        .recipients
        .retain(|recipient| kept_recipients.contains(recipient.name()));

    let kept_holds: BTreeSet<String> = filtered
        .categories
        .iter()
        .filter_map(|category| category.hold().map(|hold| hold.name().to_owned()))
        .collect();
    filtered
        .holds
        .retain(|hold| kept_holds.contains(hold.name()));

    filtered.choices.clear();
    filtered.disclosures.clear();

    filtered
}
