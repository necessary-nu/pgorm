//! Art. 30(1) controller records of processing activities ([`Records`]).

use std::fmt;

use pgorm::ScopeContext;
use pgorm::personal::{
    Erase, Inventory, Period, Regime, RegimeReport, Regimes, ReportOfInventory, ReportRetention,
};
use serde::Serialize;

use crate::facts::{
    OwnedActivityFacts, OwnedCategoryFacts, OwnedGround, OwnedHoldFacts, OwnedRecipientFacts,
};
use crate::{Gdpr, UkGdpr};

/// The database's share of the controller's record of processing activities
/// (Art. 30(1)), generated from the declarations under each GDPR regime the
/// inventory applies (`gdpr`, `uk_gdpr`, or both).
///
/// Controller activities serving a field of the inventory are included;
/// activities performed as processor are excluded (see
/// [`ProcessorRecords`](crate::ProcessorRecords)). The controller's name and
/// contact details (Art. 30(1)(a)) and its security measures (Art. 30(1)(g))
/// are the organisation's to add, and `Records` holds neither.
// [spec:pgorm:req:gdpr.records]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Records {
    /// One record per applied GDPR regime (`"gdpr"`, `"uk_gdpr"`, or both), in
    /// the order the inventory names them.
    pub regimes: Vec<RegimeRecords>,
}

/// One regime's Art. 30(1) record within [`Records`].
// [spec:pgorm:req:gdpr.records]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct RegimeRecords {
    /// Regime name: `"gdpr"` or `"uk_gdpr"`.
    pub regime: String,
    /// Controller activities serving a field of the inventory, in name order.
    pub activities: Vec<ActivityRecord>,
}

/// One processing activity in a controller's Art. 30(1) record.
// [spec:pgorm:req:gdpr.records]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ActivityRecord {
    /// Machine identifier declared on the activity.
    pub name: String,
    /// Human-readable label shown in reports.
    pub label: String,
    /// Purposes of the processing (Art. 30(1)(b)).
    pub purposes: Vec<String>,
    /// Lawful basis under Art. 6(1).
    pub basis: String,
    /// Art. 9(2) condition for special categories, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub special: Option<String>,
    /// Art. 10 authority for criminal convictions/offences data, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub criminal: Option<OwnedGround>,
    /// Automated decisions declared on the activity, if any.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub automated_decisions: Vec<String>,
    /// Art. 22(2) ground for automated decisions, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub automated: Option<OwnedGround>,
    /// Whether the activity processes data for direct marketing (Art. 21(2)).
    pub direct_marketing: bool,
    /// Categories of data subjects whose fields this activity processes
    /// (Art. 30(1)(c)).
    pub subjects: Vec<SubjectEntry>,
    /// Categories of personal data processed by this activity (Art. 30(1)(c)
    /// and (f)).
    pub categories: Vec<CategoryRecord>,
    /// Recipients to whom the data is disclosed, with their Chapter V
    /// transfers (Art. 30(1)(d) and (e)).
    pub recipients: Vec<RecipientRecord>,
}

/// One category of data subjects in an [`ActivityRecord`].
// [spec:pgorm:req:gdpr.records]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct SubjectEntry {
    /// Machine identifier declared on the subject.
    pub name: String,
    /// Human-readable label of the subject category.
    pub label: String,
}

/// Whether a personal category is ordinary, special (Art. 9) or criminal
/// (Art. 10).
// [spec:pgorm:req:gdpr.records]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "category", rename_all = "snake_case")]
pub enum CategoryKind {
    /// Ordinary personal data (neither Art. 9 nor Art. 10).
    Ordinary,
    /// Special category of personal data under Art. 9(1), naming the category
    /// (e.g. `Health`).
    Special(String),
    /// Personal data relating to criminal convictions and offences (Art. 10).
    Criminal,
}

impl fmt::Display for CategoryKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ordinary => f.write_str("ordinary"),
            Self::Special(kind) => write!(f, "special ({kind})"),
            Self::Criminal => f.write_str("criminal (Art. 10)"),
        }
    }
}

/// One category of personal data processed by an activity in [`Records`].
// [spec:pgorm:req:gdpr.records]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct CategoryRecord {
    /// Machine identifier declared on the category.
    pub name: String,
    /// Human-readable label shown in reports.
    pub label: String,
    /// Ordinary, special (Art. 9) or criminal (Art. 10).
    pub kind: CategoryKind,
    /// Where its data comes from (`subject`, `derived`, or
    /// `third_party: <name>`).
    pub source: String,
    /// Time limit for erasure and erasure semantics (Art. 30(1)(f)).
    pub retention: RetentionRecord,
    /// Tables and columns holding this category.
    pub columns: Vec<ColumnRecord>,
}

/// Retention and erasure time-limit record for a category (Art. 30(1)(f)).
// [spec:pgorm:req:gdpr.records]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct RetentionRecord {
    /// Envisaged time limit for erasure (e.g. `"until erasure"`,
    /// `"5 years from issued_at"`).
    pub limit: String,
    /// Erasure strategy (`null`, `replace`, `pseudonymise`, or `delete_row`).
    pub erasure: String,
    /// `true` when the category erases by pseudonymisation, which keeps the
    /// data pseudonymised (still personal data under Art. 4(5) and Recital 26).
    pub kept_pseudonymised: bool,
    /// Explanatory note when `kept_pseudonymised` is `true`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Hold keeping the category past erasure until its period ends, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hold: Option<HoldRecord>,
}

/// Hold keeping a category past erasure, with its Art. 17(3) ground.
// [spec:pgorm:req:gdpr.records]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct HoldRecord {
    /// Machine identifier declared on the hold.
    pub name: String,
    /// Human-readable label of the hold.
    pub label: String,
    /// Art. 17(3) exception ground.
    pub ground: String,
}

/// One table column holding a category in [`Records`].
// [spec:pgorm:req:gdpr.records]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ColumnRecord {
    /// Table schema (`public` when unqualified).
    pub schema: String,
    /// Unqualified table name.
    pub table: String,
    /// Database column name.
    pub column: String,
    /// Rust field name (or column name when declared as data).
    pub field: String,
}

/// One recipient in [`Records`] or [`ProcessorRecords`](crate::ProcessorRecords),
/// with its kind and Chapter V transfers (Art. 30(1)(d)-(e) / Art. 30(2)(c)).
// [spec:pgorm:req:gdpr.records]
// [spec:pgorm:req:gdpr.processor-records]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct RecipientRecord {
    /// Machine identifier declared on the recipient.
    pub name: String,
    /// Human-readable label of the recipient.
    pub label: String,
    /// Recipient kind (`processor`, `controller`, or `third_party`).
    pub kind: String,
    /// Countries the recipient receives or holds the data in.
    pub countries: Vec<String>,
    /// Third-country transfers and their Chapter V safeguards under this
    /// regime.
    pub transfers: Vec<TransferRecord>,
    /// Chapter V safeguard if the recipient is an international organisation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub organisation: Option<String>,
}

/// One third-country transfer and its Chapter V safeguard in a report.
// [spec:pgorm:req:gdpr.records]
// [spec:pgorm:req:gdpr.processor-records]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct TransferRecord {
    /// ISO 3166-1 alpha-2 country code.
    pub country: String,
    /// Chapter V safeguard name.
    pub safeguard: String,
}

pub(crate) fn applied_gdpr_regimes(regimes: &[&str]) -> Vec<&'static str> {
    regimes
        .iter()
        .filter_map(|name| match *name {
            x if x == Gdpr::NAME => Some(Gdpr::NAME),
            x if x == UkGdpr::NAME => Some(UkGdpr::NAME),
            _ => None,
        })
        .collect()
}

pub(crate) fn category_kind(facts: &pgorm::personal::RegimeFacts, regime: &str) -> CategoryKind {
    let Some(json) = facts.get(regime) else {
        return CategoryKind::Ordinary;
    };
    let Ok(parsed) = serde_json::from_str::<OwnedCategoryFacts>(json) else {
        return CategoryKind::Ordinary;
    };
    if let Some(special) = parsed.special {
        CategoryKind::Special(special)
    } else if parsed.criminal {
        CategoryKind::Criminal
    } else {
        CategoryKind::Ordinary
    }
}

pub(crate) fn recipient_record(
    recipient: &pgorm::personal::RecipientDef,
    regime: &str,
) -> RecipientRecord {
    let parsed = recipient
        .facts()
        .get(regime)
        .and_then(|json| serde_json::from_str::<OwnedRecipientFacts>(json).ok())
        .unwrap_or_default();
    RecipientRecord {
        name: recipient.name().to_owned(),
        label: recipient.label().to_owned(),
        kind: recipient.kind().as_str().to_owned(),
        countries: recipient.countries().to_vec(),
        transfers: parsed
            .transfers
            .into_iter()
            .map(|t| TransferRecord {
                country: t.country,
                safeguard: t.safeguard,
            })
            .collect(),
        organisation: parsed.organisation,
    }
}

pub(crate) fn regime_heading(regime: &str) -> &'static str {
    match regime {
        "uk_gdpr" => "UK GDPR",
        _ => "GDPR",
    }
}

fn format_period(period: Period) -> String {
    match period {
        Period::Days(n) => format!("{n} days"),
        Period::Months(n) => format!("{n} months"),
        Period::Years(n) => format!("{n} years"),
    }
}

fn format_retention_limit(retain: &ReportRetention) -> String {
    match retain {
        ReportRetention::UntilErasure => "until erasure".to_owned(),
        ReportRetention::UntilDeleted => "until deleted".to_owned(),
        ReportRetention::For { period, from } => match from {
            Some(col) => format!("{} from {col}", format_period(*period)),
            None => format_period(*period),
        },
    }
}

impl Records {
    /// Compute the controller's Art. 30(1) record from `inventory` for each
    /// applied GDPR regime (`Gdpr`, `UkGdpr`, or both).
    // [spec:pgorm:req:gdpr.records]
    pub fn of<R: Regimes, Cx: ScopeContext>(inventory: &Inventory<R, Cx>) -> Self {
        let report = inventory.report();
        let regimes = applied_gdpr_regimes(&inventory.applied_regimes())
            .into_iter()
            .map(|regime| build_regime_records(inventory, &report, regime))
            .collect();
        Self { regimes }
    }

    /// Look up one regime's record by name (`"gdpr"` or `"uk_gdpr"`).
    pub fn regime(&self, name: &str) -> Option<&RegimeRecords> {
        self.regimes.iter().find(|r| r.regime == name)
    }
}

fn build_regime_records<R, Cx>(
    inventory: &Inventory<R, Cx>,
    report: &pgorm::personal::InventoryReport,
    regime: &str,
) -> RegimeRecords {
    let mut activities = Vec::new();
    for activity in inventory.activities() {
        if activity.is_processor() {
            continue;
        }
        let Some(json) = activity.facts().get(regime) else {
            continue;
        };
        let Ok(facts) = serde_json::from_str::<OwnedActivityFacts>(json) else {
            continue;
        };
        let Some(basis) = facts.basis else {
            continue;
        };
        let report_activity = report
            .activities
            .iter()
            .find(|ra| ra.name == activity.name());

        let subjects: Vec<SubjectEntry> = report_activity
            .map(|ra| {
                ra.subjects
                    .iter()
                    .map(|subject_name| {
                        let label = inventory
                            .subjects()
                            .iter()
                            .find(|s| s.name() == subject_name)
                            .map_or_else(|| subject_name.clone(), |s| s.label().to_owned());
                        SubjectEntry {
                            name: subject_name.clone(),
                            label,
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();

        let categories: Vec<CategoryRecord> = inventory
            .categories()
            .iter()
            .filter(|cat| {
                cat.is_personal()
                    && cat
                        .activities()
                        .iter()
                        .any(|serving| serving.name() == activity.name())
            })
            .map(|cat| {
                let report_cat = report.categories.iter().find(|rc| rc.name == cat.name());
                let source = report_cat
                    .map(|rc| rc.source.clone())
                    .unwrap_or_else(|| "subject".to_owned());
                let limit = report_cat
                    .map(|rc| format_retention_limit(&rc.retain))
                    .unwrap_or_else(|| "until erasure".to_owned());
                let kept_pseudonymised = matches!(cat.erase(), Erase::Pseudonymise);
                let note = kept_pseudonymised.then(|| {
                    "kept pseudonymised after erasure; pseudonymised data remains personal data \
                     (Art. 4(5), Recital 26)"
                        .to_owned()
                });
                let hold = cat.hold().map(|hold| {
                    let ground = hold
                        .facts()
                        .get(regime)
                        .and_then(|json| serde_json::from_str::<OwnedHoldFacts>(json).ok())
                        .and_then(|h| h.ground)
                        .unwrap_or_default();
                    HoldRecord {
                        name: hold.name().to_owned(),
                        label: hold.label().to_owned(),
                        ground,
                    }
                });
                let columns: Vec<ColumnRecord> = report_cat
                    .map(|rc| {
                        rc.columns
                            .iter()
                            .map(|col| ColumnRecord {
                                schema: col.schema.clone(),
                                table: col.table.clone(),
                                column: col.column.clone(),
                                field: col.field.clone(),
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                CategoryRecord {
                    name: cat.name().to_owned(),
                    label: cat.label().to_owned(),
                    kind: category_kind(cat.facts(), regime),
                    source,
                    retention: RetentionRecord {
                        limit,
                        erasure: cat.erase().as_str().to_owned(),
                        kept_pseudonymised,
                        note,
                        hold,
                    },
                    columns,
                }
            })
            .collect();

        if categories.is_empty() {
            continue;
        }

        let mut recipients: Vec<RecipientRecord> = activity
            .recipients()
            .iter()
            .map(|recipient| recipient_record(recipient, regime))
            .collect();
        recipients.sort_by(|a, b| a.name.cmp(&b.name));

        activities.push(ActivityRecord {
            name: activity.name().to_owned(),
            label: activity.label().to_owned(),
            purposes: activity.purposes().to_vec(),
            basis,
            special: facts.special,
            criminal: facts.criminal,
            automated_decisions: activity.automated_decisions().to_vec(),
            automated: facts.automated,
            direct_marketing: facts.direct_marketing.unwrap_or(false),
            subjects,
            categories,
            recipients,
        });
    }
    RegimeRecords {
        regime: regime.to_owned(),
        activities,
    }
}

impl RegimeReport for Records {
    type Regime = Gdpr;
}

impl ReportOfInventory for Records {
    type Supplied = ();

    fn of_inventory<R: Regimes, Cx: ScopeContext>(inventory: &Inventory<R, Cx>, (): &()) -> Self {
        Self::of(inventory)
    }
}

pub(crate) fn write_recipient_markdown(
    f: &mut fmt::Formatter<'_>,
    recipient: &RecipientRecord,
) -> fmt::Result {
    writeln!(
        f,
        "  - **{}** (`{}`, {}, countries: {})",
        recipient.label,
        recipient.name,
        recipient.kind,
        recipient.countries.join(", "),
    )?;
    if !recipient.transfers.is_empty() {
        let transfers: Vec<String> = recipient
            .transfers
            .iter()
            .map(|t| format!("{}: {}", t.country, t.safeguard))
            .collect();
        writeln!(f, "    - Transfers: {}", transfers.join(", "))?;
    }
    if let Some(org) = &recipient.organisation {
        writeln!(f, "    - International organisation safeguard: {org}")?;
    }
    Ok(())
}

fn write_activity_markdown(
    f: &mut fmt::Formatter<'_>,
    heading: &str,
    activity: &ActivityRecord,
) -> fmt::Result {
    writeln!(f)?;
    writeln!(f, "{heading} {} (`{}`)", activity.label, activity.name)?;
    writeln!(f)?;
    writeln!(f, "- Purposes: {}", activity.purposes.join(", "))?;
    writeln!(f, "- Lawful basis: {}", activity.basis)?;
    if let Some(special) = &activity.special {
        writeln!(f, "- Art. 9(2) condition: {special}")?;
    }
    if let Some(criminal) = &activity.criminal {
        writeln!(f, "- Art. 10 authority: {criminal}")?;
    }
    if !activity.automated_decisions.is_empty() {
        writeln!(
            f,
            "- Automated decisions: {}",
            activity.automated_decisions.join(", ")
        )?;
    }
    if let Some(automated) = &activity.automated {
        writeln!(f, "- Art. 22(2) ground: {automated}")?;
    }
    writeln!(
        f,
        "- Direct marketing: {}",
        if activity.direct_marketing {
            "yes"
        } else {
            "no"
        }
    )?;
    if activity.subjects.is_empty() {
        writeln!(f, "- Data subjects: none")?;
    } else {
        let subjects: Vec<String> = activity
            .subjects
            .iter()
            .map(|s| format!("{} (`{}`)", s.label, s.name))
            .collect();
        writeln!(f, "- Data subjects: {}", subjects.join(", "))?;
    }
    writeln!(f, "- Categories of personal data:")?;
    for category in &activity.categories {
        writeln!(
            f,
            "  - **{}** (`{}`, {}, source: {})",
            category.label, category.name, category.kind, category.source,
        )?;
        let mut retention = category.retention.limit.clone();
        if let Some(hold) = &category.retention.hold {
            retention.push_str(&format!(
                " (held for {} — Art. 17(3) {})",
                hold.label, hold.ground
            ));
        }
        if category.retention.kept_pseudonymised {
            writeln!(
                f,
                "    - Retention: {retention} — kept pseudonymised (pseudonymised data remains \
                 personal data, Art. 4(5), Recital 26)"
            )?;
        } else {
            writeln!(
                f,
                "    - Retention: {retention} (erasure: {})",
                category.retention.erasure
            )?;
        }
        if !category.columns.is_empty() {
            let cols: Vec<String> = category
                .columns
                .iter()
                .map(|c| format!("`{}.{}.{}`", c.schema, c.table, c.column))
                .collect();
            writeln!(f, "    - Columns: {}", cols.join(", "))?;
        }
    }
    if activity.recipients.is_empty() {
        writeln!(f, "- Recipients: none")?;
    } else {
        writeln!(f, "- Recipients:")?;
        for recipient in &activity.recipients {
            write_recipient_markdown(f, recipient)?;
        }
    }
    Ok(())
}

impl fmt::Display for Records {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.regimes.as_slice() {
            [] => {
                writeln!(f, "# Record of processing activities")?;
                writeln!(f)?;
                writeln!(f, "No GDPR or UK GDPR regime applied.")?;
            }
            [only] => {
                writeln!(
                    f,
                    "# Record of processing activities ({})",
                    regime_heading(&only.regime)
                )?;
                if only.activities.is_empty() {
                    writeln!(f)?;
                    writeln!(f, "No controller processing activities.")?;
                } else {
                    for activity in &only.activities {
                        write_activity_markdown(f, "##", activity)?;
                    }
                }
            }
            many => {
                writeln!(f, "# Record of processing activities")?;
                for regime in many {
                    writeln!(f)?;
                    writeln!(f, "## {}", regime_heading(&regime.regime))?;
                    if regime.activities.is_empty() {
                        writeln!(f)?;
                        writeln!(f, "No controller processing activities.")?;
                    } else {
                        for activity in &regime.activities {
                            write_activity_markdown(f, "###", activity)?;
                        }
                    }
                }
            }
        }
        Ok(())
    }
}
