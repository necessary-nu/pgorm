//! APP 1 privacy policy facts ([`PolicyFacts`]), computed from an inventory's
//! declarations and their `app` regime facts.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use pgorm::ScopeContext;
use pgorm::personal::{
    Gate, Inventory, InventoryReport, Period, RegimeReport, Regimes, ReportActivity,
    ReportCategory, ReportOfInventory, ReportRetention,
};
use serde::Serialize;

use crate::{
    ActivityFacts, Apps, CategoryFacts, CollectedFrom, HoldFacts, HoldReason, OverseasGround,
    Purpose, RecipientFacts, SensitiveCollection, SensitiveKind, facts_of,
};

/// A schema-qualified table holding personal information.
// [spec:pgorm:req:app.policy]
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct PolicyTable {
    /// The table's schema (`public` when unqualified).
    pub schema: String,
    /// The table's unqualified name.
    pub table: String,
}

/// What happens to a category's fields under APP 11.2 when erased or swept.
// [spec:pgorm:req:app.policy]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Disposal {
    /// Destroyed or de-identified (`null`, `replace`, or `delete_row`).
    DestroyedOrDeidentified,
    /// Kept pseudonymised: reported as kept, not de-identified, since a
    /// pseudonym remains reasonably linked to its subject by whoever holds
    /// the key.
    KeptPseudonymised,
}

/// A hold keeping a category past erasure under APP 11.2.
// [spec:pgorm:req:app.policy]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PolicyHold {
    /// Machine identifier of the hold.
    pub name: String,
    /// Human-readable label of the hold.
    pub label: String,
    /// The APP 11.2 reason the information is kept.
    pub reason: HoldReason,
}

/// One kind of personal information collected and held by the entity
/// (APP 1.4(a) and (b)).
// [spec:pgorm:req:app.policy]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PolicyCategory {
    /// Machine identifier of the category.
    pub name: String,
    /// Human-readable label of the category.
    pub label: String,
    /// The s 6(1) sensitive information kind, when sensitive.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sensitive: Option<SensitiveKind>,
    /// The APP 3.3 / 3.4 ground for collecting sensitive information.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sensitive_collection: Option<SensitiveCollection>,
    /// How the information is collected (`subject`, `derived`, or
    /// `third_party: <name>`).
    pub source: String,
    /// The APP 3.6 ground when collected from a third party.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub collected_from: Option<CollectedFrom>,
    /// Schema-qualified tables holding this category, sorted and deduplicated.
    pub tables: Vec<PolicyTable>,
    /// The names of the activities processing this category, sorted.
    pub activities: Vec<String>,
    /// The declared purposes of the activities processing this category,
    /// sorted and deduplicated.
    pub purposes: Vec<String>,
    /// How long the category is kept.
    pub retention: ReportRetention,
    /// The erasure strategy declared on the category (`null`, `replace`,
    /// `pseudonymise`, or `delete_row`).
    pub erasure: String,
    /// Whether erasing or sweeping destroys/de-identifies the category or
    /// keeps it pseudonymised (not de-identified).
    pub disposal: Disposal,
    /// The APP 11.2 hold keeping the category past erasure, when held.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hold: Option<PolicyHold>,
}

/// One processing activity in [`PolicyFacts`] (APP 1.4(c), APP 6, APP 7).
// [spec:pgorm:req:app.policy]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PolicyActivity {
    /// Machine identifier of the activity.
    pub name: String,
    /// Human-readable label of the activity.
    pub label: String,
    /// The purposes the activity processes personal information for.
    pub purposes: Vec<String>,
    /// The APP 6 ground for use or disclosure.
    pub app6_purpose: Purpose,
    /// Whether the activity uses or discloses data for direct marketing
    /// (APP 7).
    pub direct_marketing: bool,
    /// The gate governing the activity (`none`, `opt_out`, or `opt_in`).
    pub gate: String,
    /// The names of personal categories processed by this activity, sorted.
    pub categories: Vec<String>,
}

/// One recipient receiving or holding personal information outside Australia
/// (APP 1.4(f)–(g), APP 8).
// [spec:pgorm:req:app.policy]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PolicyOverseasRecipient {
    /// Machine identifier of the recipient.
    pub name: String,
    /// Human-readable label of the recipient.
    pub label: String,
    /// What the recipient is to the program (`processor`, `controller`, or
    /// `third_party`).
    pub kind: String,
    /// Non-Australian countries disclosed to and each country's APP 8 ground.
    pub overseas: BTreeMap<String, OverseasGround>,
}

/// Overseas disclosure likelihood, countries, and recipients
/// (APP 1.4(f) and (g)).
// [spec:pgorm:req:app.policy]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct OverseasDisclosure {
    /// Whether the entity is likely to disclose personal information to
    /// overseas recipients.
    pub likely: bool,
    /// Sorted, deduplicated ISO 3166-1 alpha-2 country codes outside
    /// Australia.
    pub countries: Vec<String>,
    /// Each recipient disclosing outside Australia, in name order.
    pub recipients: Vec<PolicyOverseasRecipient>,
}

/// One gated activity controlled by opt-out or consent.
// [spec:pgorm:req:app.policy]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PolicyChoiceActivity {
    /// Machine identifier of the activity.
    pub name: String,
    /// Human-readable label of the activity.
    pub label: String,
    /// Whether the activity is direct marketing (APP 7).
    pub direct_marketing: bool,
    /// The purposes of the activity.
    pub purposes: Vec<String>,
}

/// Which activities a subject's opt-out stops and which their consent starts,
/// from the gates.
// [spec:pgorm:req:app.policy]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PolicyChoices {
    /// Activities stopped by a subject's opt-out (`gate = opt_out`).
    pub stopped_by_opt_out: Vec<PolicyChoiceActivity>,
    /// Activities started only by a subject's consent (`gate = opt_in`).
    pub started_by_consent: Vec<PolicyChoiceActivity>,
}

/// One kind of personal information used in an automated decision
/// (APPs 1.7 to 1.9).
// [spec:pgorm:req:app.policy]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PolicyDecisionCategory {
    /// Machine identifier of the category.
    pub name: String,
    /// Human-readable label of the category.
    pub label: String,
    /// The s 6(1) sensitive information kind, when sensitive.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sensitive: Option<SensitiveKind>,
}

/// One kind of automated decision (APPs 1.7 to 1.9) and the kinds of personal
/// information used in the program's operation.
// [spec:pgorm:req:app.policy]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PolicyAutomatedDecision {
    /// The kind of decision named in `automated_decisions`.
    pub decision: String,
    /// The names of the activities making or substantially informing this
    /// kind of decision, sorted.
    pub activities: Vec<String>,
    /// The kinds of personal information used in making this decision, sorted
    /// by category name.
    pub categories: Vec<PolicyDecisionCategory>,
}

/// What the declarations say of an APP entity's privacy policy (APP 1).
///
/// Computed by [`PolicyFacts::of`] (or via [`ReportOfInventory::of_inventory`]).
/// Serializes as structured data and displays as Markdown.
///
/// How an individual may seek access and correction, how to complain, and the
/// privacy policy itself are the entity's to write.
// [spec:pgorm:req:app.policy]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PolicyFacts {
    /// The kinds of personal information collected and held, by category, and
    /// how (APP 1.4(a) and (b)).
    pub categories: Vec<PolicyCategory>,
    /// Distinct purposes across all activities, sorted (APP 1.4(c)).
    pub purposes: Vec<String>,
    /// Each processing activity with its purposes, APP 6 ground, direct
    /// marketing status, gate and categories.
    pub activities: Vec<PolicyActivity>,
    /// Overseas disclosure likelihood, countries and recipients
    /// (APP 1.4(f) and (g)).
    pub overseas: OverseasDisclosure,
    /// Which activities opt-out stops and which consent starts, from the gates.
    pub choices: PolicyChoices,
    /// For each kind of decision named in `automated_decisions`, the kinds of
    /// personal information used in its operation (APPs 1.7 to 1.9).
    pub automated_decisions: Vec<PolicyAutomatedDecision>,
}

impl PolicyFacts {
    /// Compute the APP 1 privacy policy facts from `inventory`.
    ///
    /// An inventory that does not apply [`Apps`] carries no `app` facts and
    /// produces empty policy facts. Classified categories relate to no
    /// individual and are excluded.
    // [spec:pgorm:req:app.policy]
    pub fn of<R: Regimes, Cx: ScopeContext>(inventory: &Inventory<R, Cx>) -> Self {
        let report = inventory.report();
        let (categories, personal_by_name) = build_categories(&report);
        let (purposes, activities, choices, decision_map) =
            build_activities(&report.activities, &personal_by_name);
        let overseas = build_overseas(&report);
        let automated_decisions = build_automated_decisions(decision_map, &personal_by_name);

        Self {
            categories,
            purposes,
            activities,
            overseas,
            choices,
            automated_decisions,
        }
    }
}

type CategoryIndex<'a> = BTreeMap<&'a str, (&'a str, Option<SensitiveKind>)>;
type DecisionAccumulator = BTreeMap<String, (BTreeSet<String>, BTreeSet<String>)>;

fn build_categories(report: &InventoryReport) -> (Vec<PolicyCategory>, CategoryIndex<'_>) {
    let holds_by_name: BTreeMap<&str, (&str, HoldReason)> = report
        .holds
        .iter()
        .filter_map(|hold| {
            let reason = facts_of::<HoldFacts>(&hold.facts)?.reason?;
            Some((hold.name.as_str(), (hold.label.as_str(), reason)))
        })
        .collect();
    let activity_purposes: BTreeMap<&str, &[String]> = report
        .activities
        .iter()
        .filter(|activity| facts_of::<ActivityFacts>(&activity.facts).is_some())
        .map(|activity| (activity.name.as_str(), activity.purposes.as_slice()))
        .collect();

    let mut categories = Vec::new();
    let mut index = BTreeMap::new();
    for category in &report.categories {
        if !category.personal {
            continue;
        }
        let Some(facts) = facts_of::<CategoryFacts>(&category.facts) else {
            continue;
        };
        index.insert(
            category.name.as_str(),
            (category.label.as_str(), facts.sensitive),
        );
        categories.push(build_policy_category(
            category,
            facts,
            &activity_purposes,
            &holds_by_name,
        ));
    }
    (categories, index)
}

fn build_policy_category(
    category: &ReportCategory,
    facts: CategoryFacts,
    activity_purposes: &BTreeMap<&str, &[String]>,
    holds_by_name: &BTreeMap<&str, (&str, HoldReason)>,
) -> PolicyCategory {
    let mut tables: Vec<PolicyTable> = category
        .columns
        .iter()
        .map(|col| PolicyTable {
            schema: col.schema.clone(),
            table: col.table.clone(),
        })
        .collect();
    tables.sort();
    tables.dedup();

    let purposes: BTreeSet<String> = category
        .activities
        .iter()
        .filter_map(|name| activity_purposes.get(name.as_str()))
        .flat_map(|list| list.iter().cloned())
        .collect();

    let disposal = if category.erasure == "pseudonymise" {
        Disposal::KeptPseudonymised
    } else {
        Disposal::DestroyedOrDeidentified
    };

    let hold = category.hold.as_deref().and_then(|hold_name| {
        let &(hold_label, reason) = holds_by_name.get(hold_name)?;
        Some(PolicyHold {
            name: hold_name.to_owned(),
            label: hold_label.to_owned(),
            reason,
        })
    });

    PolicyCategory {
        name: category.name.clone(),
        label: category.label.clone(),
        sensitive: facts.sensitive,
        sensitive_collection: facts.sensitive_collection,
        source: category.source.clone(),
        collected_from: facts.collected_from,
        tables,
        activities: category.activities.clone(),
        purposes: purposes.into_iter().collect(),
        retention: category.retain.clone(),
        erasure: category.erasure.clone(),
        disposal,
        hold,
    }
}

fn build_activities(
    report_activities: &[ReportActivity],
    personal_by_name: &CategoryIndex<'_>,
) -> (
    Vec<String>,
    Vec<PolicyActivity>,
    PolicyChoices,
    DecisionAccumulator,
) {
    let mut all_purposes = BTreeSet::new();
    let mut activities = Vec::new();
    let mut stopped_by_opt_out = Vec::new();
    let mut started_by_consent = Vec::new();
    let mut decision_map: DecisionAccumulator = BTreeMap::new();

    for activity in report_activities {
        let Some(facts) = facts_of::<ActivityFacts>(&activity.facts) else {
            continue;
        };
        let (Some(app6_purpose), Some(direct_marketing)) = (facts.purpose, facts.direct_marketing)
        else {
            continue;
        };
        all_purposes.extend(activity.purposes.iter().cloned());
        let act_categories: Vec<String> = activity
            .categories
            .iter()
            .filter(|name| personal_by_name.contains_key(name.as_str()))
            .cloned()
            .collect();

        let choice_entry = || PolicyChoiceActivity {
            name: activity.name.clone(),
            label: activity.label.clone(),
            direct_marketing,
            purposes: activity.purposes.clone(),
        };
        match activity.gate {
            Gate::OptOut => stopped_by_opt_out.push(choice_entry()),
            Gate::OptIn => started_by_consent.push(choice_entry()),
            Gate::None => {}
        }

        for decision in &activity.automated_decisions {
            let entry = decision_map.entry(decision.clone()).or_default();
            entry.0.insert(activity.name.clone());
            entry.1.extend(act_categories.iter().cloned());
        }

        activities.push(PolicyActivity {
            name: activity.name.clone(),
            label: activity.label.clone(),
            purposes: activity.purposes.clone(),
            app6_purpose,
            direct_marketing,
            gate: activity.gate.as_str().to_owned(),
            categories: act_categories,
        });
    }

    let choices = PolicyChoices {
        stopped_by_opt_out,
        started_by_consent,
    };
    (
        all_purposes.into_iter().collect(),
        activities,
        choices,
        decision_map,
    )
}

fn build_overseas(report: &InventoryReport) -> OverseasDisclosure {
    let mut countries = BTreeSet::new();
    let mut recipients = Vec::new();
    for recipient in &report.recipients {
        let Some(facts) = facts_of::<RecipientFacts>(recipient.facts()) else {
            continue;
        };
        let mut recipient_overseas = BTreeMap::new();
        for country in recipient.countries() {
            if country != crate::check::AUSTRALIA {
                countries.insert(country.clone());
                if let Some(&ground) = facts.overseas.get(country) {
                    recipient_overseas.insert(country.clone(), ground);
                }
            }
        }
        if !recipient_overseas.is_empty() {
            recipients.push(PolicyOverseasRecipient {
                name: recipient.name().to_owned(),
                label: recipient.label().to_owned(),
                kind: recipient.kind().as_str().to_owned(),
                overseas: recipient_overseas,
            });
        }
    }
    OverseasDisclosure {
        likely: !countries.is_empty(),
        countries: countries.into_iter().collect(),
        recipients,
    }
}

fn build_automated_decisions(
    decision_map: DecisionAccumulator,
    personal_by_name: &CategoryIndex<'_>,
) -> Vec<PolicyAutomatedDecision> {
    decision_map
        .into_iter()
        .map(|(decision, (acts, cats))| {
            let categories = cats
                .into_iter()
                .filter_map(|cat_name| {
                    let &(label, sensitive) = personal_by_name.get(cat_name.as_str())?;
                    Some(PolicyDecisionCategory {
                        name: cat_name,
                        label: label.to_owned(),
                        sensitive,
                    })
                })
                .collect();
            PolicyAutomatedDecision {
                decision,
                activities: acts.into_iter().collect(),
                categories,
            }
        })
        .collect()
}

// [spec:pgorm:req:app.policy]
impl RegimeReport for PolicyFacts {
    type Regime = Apps;
}

// [spec:pgorm:req:app.policy]
impl ReportOfInventory for PolicyFacts {
    type Supplied = ();

    fn of_inventory<R: Regimes, Cx: ScopeContext>(inventory: &Inventory<R, Cx>, (): &()) -> Self {
        Self::of(inventory)
    }
}

fn spell_period(period: Period) -> String {
    match period {
        Period::Days(1) => "1 day".to_owned(),
        Period::Days(n) => format!("{n} days"),
        Period::Months(1) => "1 month".to_owned(),
        Period::Months(n) => format!("{n} months"),
        Period::Years(1) => "1 year".to_owned(),
        Period::Years(n) => format!("{n} years"),
    }
}

fn format_retention(retain: &ReportRetention) -> String {
    match retain {
        ReportRetention::UntilErasure => "until erasure".to_owned(),
        ReportRetention::UntilDeleted => "until deleted".to_owned(),
        ReportRetention::For { period, from } => match from {
            Some(col) => format!("{} from `{col}`", spell_period(*period)),
            None => spell_period(*period),
        },
    }
}

fn write_choice_list(
    f: &mut fmt::Formatter<'_>,
    heading: &str,
    items: &[PolicyChoiceActivity],
) -> fmt::Result {
    writeln!(f)?;
    writeln!(f, "### {heading}")?;
    writeln!(f)?;
    if items.is_empty() {
        return writeln!(f, "None.");
    }
    for item in items {
        if item.direct_marketing {
            writeln!(
                f,
                "- **{}** (`{}`, direct marketing): {}",
                item.label,
                item.name,
                item.purposes.join("; ")
            )?;
        } else {
            writeln!(
                f,
                "- **{}** (`{}`): {}",
                item.label,
                item.name,
                item.purposes.join("; ")
            )?;
        }
    }
    Ok(())
}

fn write_category(f: &mut fmt::Formatter<'_>, category: &PolicyCategory) -> fmt::Result {
    writeln!(f)?;
    writeln!(f, "### {} (`{}`)", category.label, category.name)?;
    writeln!(f)?;
    if let Some(sensitive) = category.sensitive {
        writeln!(f, "- Sensitive: {sensitive}")?;
    }
    if let Some(collection) = &category.sensitive_collection {
        writeln!(f, "- Sensitive collection (APP 3.3–3.4): {collection}")?;
    }
    writeln!(f, "- Source: {}", category.source)?;
    if let Some(collected_from) = category.collected_from {
        writeln!(
            f,
            "- Collected from third party (APP 3.6): {collected_from}"
        )?;
    }
    let tables: Vec<String> = category
        .tables
        .iter()
        .map(|t| format!("`{}.{}`", t.schema, t.table))
        .collect();
    if tables.is_empty() {
        writeln!(f, "- Tables: none")?;
    } else {
        writeln!(f, "- Tables: {}", tables.join(", "))?;
    }
    let acts: Vec<String> = category
        .activities
        .iter()
        .map(|a| format!("`{a}`"))
        .collect();
    writeln!(f, "- Activities: {}", acts.join(", "))?;
    if !category.purposes.is_empty() {
        writeln!(f, "- Purposes: {}", category.purposes.join("; "))?;
    }
    writeln!(f, "- Retention: {}", format_retention(&category.retention))?;
    match category.disposal {
        Disposal::DestroyedOrDeidentified => writeln!(
            f,
            "- Disposal: destroyed or de-identified (`{}`)",
            category.erasure
        )?,
        Disposal::KeptPseudonymised => {
            writeln!(f, "- Disposal: kept (pseudonymised; not de-identified)")?
        }
    }
    if let Some(hold) = &category.hold {
        writeln!(
            f,
            "- Hold (APP 11.2): {} (`{}`, {})",
            hold.label, hold.name, hold.reason
        )?;
    }
    Ok(())
}

fn write_purposes_section(f: &mut fmt::Formatter<'_>, policy: &PolicyFacts) -> fmt::Result {
    writeln!(f)?;
    writeln!(f, "## Purposes (APP 1.4(c))")?;
    writeln!(f)?;
    if policy.purposes.is_empty() {
        writeln!(f, "No purposes declared.")?;
    } else {
        for purpose in &policy.purposes {
            writeln!(f, "- {purpose}")?;
        }
    }
    if policy.activities.is_empty() {
        return Ok(());
    }
    writeln!(f)?;
    writeln!(f, "### Activities")?;
    writeln!(f)?;
    for activity in &policy.activities {
        let dm = if activity.direct_marketing {
            "yes"
        } else {
            "no"
        };
        let cats: Vec<String> = activity
            .categories
            .iter()
            .map(|c| format!("`{c}`"))
            .collect();
        let cats_text = if cats.is_empty() {
            "none".to_owned()
        } else {
            cats.join(", ")
        };
        writeln!(
            f,
            "- **{}** (`{}`): {} — APP 6: {}; direct marketing: {dm}; gate: {}; \
             categories: {cats_text}",
            activity.label,
            activity.name,
            activity.purposes.join("; "),
            activity.app6_purpose,
            activity.gate,
        )?;
    }
    Ok(())
}

fn write_overseas_section(
    f: &mut fmt::Formatter<'_>,
    overseas: &OverseasDisclosure,
) -> fmt::Result {
    writeln!(f)?;
    writeln!(f, "## Overseas disclosure (APP 1.4(f)–(g))")?;
    writeln!(f)?;
    writeln!(
        f,
        "- Likely to disclose to overseas recipients: {}",
        if overseas.likely { "yes" } else { "no" }
    )?;
    if !overseas.countries.is_empty() {
        writeln!(f, "- Countries: {}", overseas.countries.join(", "))?;
    }
    for recipient in &overseas.recipients {
        let grounds: Vec<String> = recipient
            .overseas
            .iter()
            .map(|(country, ground)| format!("{country} ({ground})"))
            .collect();
        writeln!(
            f,
            "- **{}** (`{}`, {}): {}",
            recipient.label,
            recipient.name,
            recipient.kind,
            grounds.join(", ")
        )?;
    }
    Ok(())
}

fn write_automated_decisions_section(
    f: &mut fmt::Formatter<'_>,
    decisions: &[PolicyAutomatedDecision],
) -> fmt::Result {
    writeln!(f)?;
    writeln!(f, "## Automated decisions (APPs 1.7–1.9)")?;
    if decisions.is_empty() {
        writeln!(f)?;
        return writeln!(f, "No automated decisions declared.");
    }
    for decision in decisions {
        writeln!(f)?;
        writeln!(f, "### {}", decision.decision)?;
        writeln!(f)?;
        let acts: Vec<String> = decision
            .activities
            .iter()
            .map(|a| format!("`{a}`"))
            .collect();
        writeln!(f, "- Activities: {}", acts.join(", "))?;
        let cats: Vec<String> = decision
            .categories
            .iter()
            .map(|c| match c.sensitive {
                Some(kind) => format!("{} (`{}`, sensitive: {kind})", c.label, c.name),
                None => format!("{} (`{}`)", c.label, c.name),
            })
            .collect();
        let cats_text = if cats.is_empty() {
            "none".to_owned()
        } else {
            cats.join(", ")
        };
        writeln!(f, "- Personal information used: {cats_text}")?;
    }
    Ok(())
}

// [spec:pgorm:req:app.policy]
impl fmt::Display for PolicyFacts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "# Privacy policy facts (Australian Privacy Principles)")?;
        writeln!(f)?;
        writeln!(
            f,
            "## Kinds of personal information collected and held (APP 1.4(a)–(b))"
        )?;
        if self.categories.is_empty() {
            writeln!(f)?;
            writeln!(f, "No personal information categories declared.")?;
        } else {
            for category in &self.categories {
                write_category(f, category)?;
            }
        }
        write_purposes_section(f, self)?;
        write_overseas_section(f, &self.overseas)?;
        writeln!(f)?;
        writeln!(f, "## Choices and consent")?;
        write_choice_list(
            f,
            "Activities stopped by opt-out",
            &self.choices.stopped_by_opt_out,
        )?;
        write_choice_list(
            f,
            "Activities started by consent",
            &self.choices.started_by_consent,
        )?;
        write_automated_decisions_section(f, &self.automated_decisions)
    }
}
