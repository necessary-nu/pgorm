//! Personal and classified data shared across pgorm's language bindings:
//! declarations and immediate validation (`declare`), first-party and
//! host-language regimes (`regimes`), the inventory and all its database
//! calls (`inventory`), statement gates and purpose limitation (`gate`),
//! and record/error masking helpers.
// [spec:pgorm:req:bindings.personal-data]
// [spec:pgorm:req:bindings.personal-regimes]
// [spec:pgorm:req:bindings.personal-inventory]
// [spec:pgorm:req:bindings.personal-gates]
// [spec:pgorm:req:bindings.personal-masking]

mod declare;
mod gate;
mod inventory;
mod inventory_builder;
mod inventory_views;
mod regimes;
mod regimes_other;

use pgorm::TableShape;
use pgorm::personal::PseudonymKey;
use serde_json::{Map, Value as Json};

use crate::{Dialect, Failure, entity::EntityInfo};

pub use declare::{
    ActivitySpec, ClassifiedCategorySpec, ColumnLink, ColumnPersonalOptions, HoldSpec,
    PersonalCategorySpec, RecipientSpec, SubjectSpec, apply_column_personal, apply_table_personal,
    build_activity, build_classification, build_classified_category, build_hold,
    build_personal_category, build_recipient, build_subject, period, pick_erase,
    pick_function_security, pick_gate, pick_recipient_kind, pick_retain, pick_source,
    pick_when_restricted, retain_for,
};
pub use gate::{ModelGate, check_statement_sql, gate_no_activity, ungated_join};
pub use inventory::{BindingInventory, build_disclosure};
pub use inventory_builder::BindingInventoryBuilder;
pub use inventory_views::{BindingChoiceView, BindingKeyed};
pub use pgorm::personal::{
    ActivityDef, CategoryDef, ChoiceKind, ChoiceRecord, ChoiceReport, ClassificationDef, Customer,
    DEFAULT_LAYER, Declaration, Disclosed, Disclosure, DisclosureRecord, DisposalReport,
    DisposedRecords, DisposedTable, Erase, ErasedField, ErasedTable, ErasureReport, Evidence,
    ExportedField, ExportedRow, ExportedTable, FunctionSecurity, Gap, Gate, HeldField, HoldDef,
    InventoryReport, KeptRecords, LayerSource, Level, LevelDef, Link, OutsideTable, Period,
    PeriodEnd, Person, PersonalError, ProcessorActivity, ProcessorReport, PseudonymisedField,
    RecipientDef, RecipientKind, Recipients, RegimeFacts, ReportActivity, ReportCategory,
    ReportClassification, ReportColumn, ReportEvidence, ReportGate, ReportHold, ReportLevel,
    ReportRetention, ReportScope, ReportScopeColumn, ReportSubject, ReportTable, Retain,
    ScopeChoiceRecord, ScopeDisclosureRecord, ScopeExport, ScopeExportTable, SharedField, Source,
    SubjectDef, SubjectExport, SubjectValue, SweepReport, SweptCategory, SweptRecords, SweptTable,
    WhenRestricted,
};
pub use pgorm::pgorm_query::Mask;
pub use pgorm::redacted::{ScrubbedSql, scrub_error_values as scrub_query_error};
pub use pgorm_gdpr::portable as gdpr_portable;
pub use regimes::{
    BindingRegime, BuiltInRegime, GdprActivityInput, GdprCategoryInput, GdprGroundInput,
    GdprHoldInput, GdprRecipientInput, HostRegime, RenderedReport, app_policy_facts,
    ccpa_disclosures, gdpr_activity_facts, gdpr_category_facts, gdpr_hold_facts,
    gdpr_processor_records, gdpr_recipient_facts, gdpr_records, host_regime_facts,
};
pub use regimes_other::{
    AppActivityInput, AppCategoryInput, AppHoldInput, AppRecipientInput, CcpaActivityInput,
    CcpaCategoryInput, CcpaHoldInput, CcpaRecipientInput, app_activity_facts, app_category_facts,
    app_hold_facts, app_recipient_facts, ccpa_activity_facts, ccpa_category_facts, ccpa_hold_facts,
    ccpa_recipient_facts,
};

/// Build a [`PseudonymKey`] from raw key bytes, refusing keys shorter than 32
/// bytes as [`Failure::Construction`] in Rust's exact words.
// [spec:pgorm:req:bindings.personal-inventory]
pub fn pseudonym_key(bytes: impl Into<Vec<u8>>) -> Result<PseudonymKey, Failure> {
    PseudonymKey::new(bytes).map_err(|err| Failure::Construction(err.to_string()))
}

/// Refusal raised when a binding's JSON serializer is given a [`PseudonymKey`]:
/// pseudonymisation keys are never serialized (`[spec:pgorm:req:bindings.personal-inventory]`).
// [spec:pgorm:req:bindings.personal-inventory]
pub fn refuse_pseudonym_key_json() -> Failure {
    Failure::Construction("a PseudonymKey cannot be serialized to JSON".to_owned())
}

/// Masked columns `(column_name, mask)` declared on `shape` (personal,
/// classified, or redacted) for record text formatting and PostgreSQL error
/// scrubbing.
// [spec:pgorm:req:bindings.personal-masking]
pub fn masked_columns_of_shape(shape: &TableShape) -> Vec<(String, Mask)> {
    shape
        .columns()
        .iter()
        .filter_map(|col| col.def().mask().map(|mask| (col.name().to_string(), mask)))
        .collect()
}

/// Format a record's text representation (`repr` in Python, `inspect` in
/// JavaScript), replacing personal, classified, and redacted fields with
/// `<personal>`, `<classified>`, and `<redacted>` while leaving all other
/// fields plain.
// [spec:pgorm:req:bindings.personal-masking]
pub fn format_record_text(
    type_name: &str,
    fields: &[(&str, Option<Mask>, &str)],
    dialect: Dialect,
) -> String {
    let rendered: Vec<String> = fields
        .iter()
        .map(|(name, mask, plain)| {
            let value = match mask {
                Some(mask) => mask.label(),
                None => plain,
            };
            match dialect {
                Dialect::Python => format!("{name}={value}"),
                Dialect::JavaScript => format!("{name}: {value}"),
            }
        })
        .collect();
    match dialect {
        Dialect::Python => format!("{type_name}({})", rendered.join(", ")),
        Dialect::JavaScript => format!("{type_name} {{ {} }}", rendered.join(", ")),
    }
}

/// Format a registered entity's record text, masking each personal,
/// classified, or redacted column from `info`.
// [spec:pgorm:req:bindings.personal-masking]
pub fn format_entity_record_text(
    info: &EntityInfo,
    plain_values: &[(&str, &str)],
    dialect: Dialect,
) -> String {
    let fields: Vec<(&str, Option<Mask>, &str)> = plain_values
        .iter()
        .map(|(name, plain)| {
            let mask = info
                .columns
                .iter()
                .find(|col| col.name == *name || col.json_key == *name)
                .and_then(|col| col.mask);
            (*name, mask, *plain)
        })
        .collect();
    format_record_text(&info.name, &fields, dialect)
}

/// Convert structural JSON object keys to `dialect`'s spelling (`snake_case`
/// for Python, `camelCase` for JavaScript), leaving opaque map values under
/// `preserve_map_keys` (such as `"facts"`, `"overseas"`, or `"value"`) untouched
/// so regime names, country codes, and exported user JSON keep their exact keys.
pub fn dialect_json(value: Json, dialect: Dialect, preserve_map_keys: &[&str]) -> Json {
    if dialect == Dialect::Python {
        return value;
    }
    rekey_js(value, preserve_map_keys)
}

fn rekey_js(value: Json, preserve_map_keys: &[&str]) -> Json {
    match value {
        Json::Array(items) => Json::Array(
            items
                .into_iter()
                .map(|item| rekey_js(item, preserve_map_keys))
                .collect(),
        ),
        Json::Object(map) => {
            let mut out = Map::with_capacity(map.len());
            for (key, val) in map {
                let next_val = if preserve_map_keys.contains(&key.as_str()) {
                    val
                } else {
                    rekey_js(val, preserve_map_keys)
                };
                out.insert(Dialect::JavaScript.option(&key), next_val);
            }
            Json::Object(out)
        }
        other => other,
    }
}
