//! CCPA disclosures computed from an inventory (`Disclosures::of(&inventory)`).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use pgorm::ScopeContext;
use pgorm::personal::{
    ActivityDef, CategoryDef, Erase, Gate, Inventory, Period, RecipientDef, Regime, RegimeFacts,
    RegimeReport, Regimes, ReportOfInventory, Retain, Source,
};
use serde::Serialize;

use crate::Ccpa;
use crate::types::{
    BusinessPurpose, OwnedActivityFacts, OwnedCategoryFacts, OwnedRecipientFacts, PersonalCategory,
    RecipientKind, SensitiveKind, SensitiveUse, SignificantDecision,
};

/// A recipient as reported in [`Disclosures`], carrying its CCPA kind.
// [spec:pgorm:req:ccpa.disclosures]
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct DisclosedRecipient {
    /// Machine identifier declared on the recipient.
    pub name: String,
    /// Human-readable label shown in disclosures.
    pub label: String,
    /// Its CCPA classification (`ServiceProvider`, `Contractor` or `ThirdParty`).
    pub kind: RecipientKind,
}

/// How long a category is kept as reported in [`Disclosures`] (§1798.100(a)(3)).
// [spec:pgorm:req:ccpa.disclosures]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RetentionDisclosure {
    /// Kept for a stated period (for example, `6 years`).
    Period {
        /// The length of time stated by the category's period.
        period: String,
        /// The default clock column named on the category, if any.
        #[serde(skip_serializing_if = "Option::is_none")]
        from: Option<String>,
    },
    /// Kept until erasure under stated retention criteria (§1798.100(a)(3)).
    Criteria {
        /// Retention criteria stated under §1798.100(a)(3) when no fixed period applies.
        criteria: String,
    },
}

/// One declared personal category's disclosures under §1798.100, §1798.110,
/// §1798.115 and §1798.130.
// [spec:pgorm:req:ccpa.disclosures]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CategoryDisclosure {
    /// The declared category's machine name.
    pub name: String,
    /// The declared category's human-readable label.
    pub label: String,
    /// The §1798.140(v)(1)(A)–(K) category term.
    pub category: PersonalCategory,
    /// The §1798.140(ae) sensitive personal information kind, if sensitive
    /// (subparagraph (L) of §1798.140(v)(1)).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sensitive: Option<SensitiveKind>,
    /// The categories of sources from which this personal information is
    /// collected.
    pub sources: Vec<String>,
    /// The §1798.140 business purposes of the activities processing it.
    pub business_purposes: Vec<BusinessPurpose>,
    /// Commercial purposes disclosed under §1798.100(a)(1) across activities
    /// processing this category.
    pub commercial_purposes: Vec<String>,
    /// The recipients it is disclosed to, each with its CCPA kind.
    pub recipients: Vec<DisclosedRecipient>,
    /// Whether any activity processing it sells personal information.
    pub sold: bool,
    /// The recipients to whom it is sold.
    pub sold_to: Vec<DisclosedRecipient>,
    /// Whether any activity processing it shares personal information for
    /// cross-context behavioral advertising.
    pub shared: bool,
    /// The recipients with whom it is shared.
    pub shared_with: Vec<DisclosedRecipient>,
    /// Its retention period or retention criteria (§1798.100(a)(3)).
    pub retention: RetentionDisclosure,
    /// Whether erasure pseudonymises this category: reported as kept
    /// pseudonymised, since pseudonymised data is not deidentified as
    /// §1798.140 defines it.
    pub kept_pseudonymised: bool,
}

/// Disclosures for one §1798.140(ae) kind of sensitive personal information.
// [spec:pgorm:req:ccpa.disclosures]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SensitiveDisclosure {
    /// The §1798.140(ae) kind of sensitive personal information.
    pub kind: SensitiveKind,
    /// The labels of the categories carrying this kind of sensitive personal
    /// information.
    pub categories: Vec<String>,
    /// The §1798.140 business purposes of the activities processing it.
    pub business_purposes: Vec<BusinessPurpose>,
    /// Commercial purposes disclosed under §1798.100(a)(1) for this sensitive
    /// personal information kind.
    pub commercial_purposes: Vec<String>,
    /// The `sensitive_use` classifications declared by the activities
    /// processing it under §1798.121.
    pub sensitive_uses: Vec<SensitiveUse>,
}

/// Disclosures for one significant automated decision under the CPPA's
/// automated decisionmaking technology regulations (11 CCR §7200+).
// [spec:pgorm:req:ccpa.disclosures]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SignificantDecisionDisclosure {
    /// The decision description from the activity's `automated_decisions`.
    pub decision: String,
    /// Statutory ADMT category under 11 CCR §7200 (never `NotSignificant`).
    pub kind: SignificantDecision,
    /// The machine name of the activity making or substantially informing it.
    pub activity: String,
    /// Display label declared on the activity (defaults to its machine name).
    pub activity_label: String,
    /// Whether a consumer may opt out of this decision's technology (true when
    /// the activity's gate is `opt_out` or `opt_in`).
    pub opt_out: bool,
    /// Whether a consumer may appeal the decision to a human reviewer.
    pub appeal: bool,
}

/// What the declarations say of the CCPA disclosures a business makes at
/// collection (§1798.100) and in its privacy policy (§1798.130).
///
/// Computed from an [`Inventory`] via [`Disclosures::of`] (or
/// [`ReportOfInventory::of_inventory`]). Implements [`Serialize`] and
/// [`Display`](fmt::Display), the latter formatting a Markdown document with
/// one section per category. The notice, the policy and the links they carry
/// remain the business's to write.
// [spec:pgorm:req:ccpa.disclosures]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Disclosures {
    /// Each personal category declared under CCPA, ordered by its
    /// §1798.140(v)(1)(A)–(K) subparagraph and then by category name.
    pub categories: Vec<CategoryDisclosure>,
    /// Each §1798.140(ae) kind of sensitive personal information held by the
    /// inventory, with its purposes and `sensitive_use`.
    pub sensitive: Vec<SensitiveDisclosure>,
    /// Each significant automated decision declared under the Agency's
    /// regulations, with the activity making it and whether a consumer may opt
    /// out or appeal.
    pub significant_decisions: Vec<SignificantDecisionDisclosure>,
}

impl RegimeReport for Disclosures {
    type Regime = Ccpa;
}

impl ReportOfInventory for Disclosures {
    type Supplied = ();

    fn of_inventory<R: Regimes, Cx: ScopeContext>(inventory: &Inventory<R, Cx>, (): &()) -> Self {
        Self::of(inventory)
    }
}

impl Disclosures {
    /// Compute the CCPA disclosures declared by `inventory`.
    ///
    /// An inventory that does not apply [`Ccpa`] carries none of its facts and
    /// yields empty disclosure lists.
    // [spec:pgorm:req:ccpa.disclosures]
    pub fn of<R: Regimes, Cx: ScopeContext>(inventory: &Inventory<R, Cx>) -> Self {
        let mut categories = Vec::new();
        let mut sensitive_acc: BTreeMap<SensitiveKind, SensitiveAccumulator> = BTreeMap::new();

        for category in inventory.categories() {
            if !category.is_personal() {
                continue;
            }
            let Some(facts) = read_facts::<OwnedCategoryFacts>(category.facts()) else {
                continue;
            };
            let Some(term) = facts
                .category
                .as_deref()
                .and_then(PersonalCategory::from_name)
            else {
                continue;
            };
            let sensitive = facts
                .sensitive
                .as_deref()
                .and_then(SensitiveKind::from_name);

            let disclosure = build_category_disclosure(category, term, sensitive, &facts);
            if let Some(kind) = sensitive {
                accumulate_sensitive(&mut sensitive_acc, kind, category, &disclosure);
            }
            categories.push(disclosure);
        }

        categories.sort_by(|a, b| (a.category, &a.name).cmp(&(b.category, &b.name)));

        let sensitive = sensitive_acc
            .into_iter()
            .map(|(kind, acc)| SensitiveDisclosure {
                kind,
                categories: acc.categories.into_iter().collect(),
                business_purposes: acc.business_purposes.into_iter().collect(),
                commercial_purposes: acc.commercial_purposes.into_iter().collect(),
                sensitive_uses: acc.sensitive_uses.into_iter().collect(),
            })
            .collect();

        let significant_decisions = collect_significant_decisions(inventory.activities());

        Self {
            categories,
            sensitive,
            significant_decisions,
        }
    }
}

#[derive(Default)]
struct SensitiveAccumulator {
    categories: BTreeSet<String>,
    business_purposes: BTreeSet<BusinessPurpose>,
    commercial_purposes: BTreeSet<String>,
    sensitive_uses: BTreeSet<SensitiveUse>,
}

fn accumulate_sensitive(
    acc_map: &mut BTreeMap<SensitiveKind, SensitiveAccumulator>,
    kind: SensitiveKind,
    category: &CategoryDef,
    disclosure: &CategoryDisclosure,
) {
    let entry = acc_map.entry(kind).or_default();
    entry.categories.insert(disclosure.label.clone());
    entry
        .business_purposes
        .extend(disclosure.business_purposes.iter().copied());
    entry
        .commercial_purposes
        .extend(disclosure.commercial_purposes.iter().cloned());
    for activity in category.activities() {
        if let Some(act_facts) = read_facts::<OwnedActivityFacts>(activity.facts())
            && let Some(use_kind) = act_facts
                .sensitive_use
                .as_deref()
                .and_then(SensitiveUse::from_name)
        {
            entry.sensitive_uses.insert(use_kind);
        }
    }
}

fn build_category_disclosure(
    category: &CategoryDef,
    term: PersonalCategory,
    sensitive: Option<SensitiveKind>,
    facts: &OwnedCategoryFacts,
) -> CategoryDisclosure {
    let mut business_purposes = BTreeSet::new();
    let mut commercial_purposes = BTreeSet::new();
    let mut recipients = BTreeMap::new();
    let mut sold = false;
    let mut sold_to = BTreeMap::new();
    let mut shared = false;
    let mut shared_with = BTreeMap::new();

    for activity in category.activities() {
        let Some(act_facts) = read_facts::<OwnedActivityFacts>(activity.facts()) else {
            continue;
        };
        for raw_purpose in &act_facts.business_purposes {
            if let Some(purpose) = BusinessPurpose::from_name(raw_purpose) {
                business_purposes.insert(purpose);
            }
        }
        for purpose in &act_facts.commercial_purposes {
            commercial_purposes.insert(purpose.clone());
        }
        let act_sells = act_facts.sold == Some(true);
        let act_shares = act_facts.shared == Some(true);
        if act_sells {
            sold = true;
        }
        if act_shares {
            shared = true;
        }
        for recipient in activity.recipients() {
            if let Some(disclosed) = disclosed_recipient(recipient) {
                recipients
                    .entry(disclosed.name.clone())
                    .or_insert_with(|| disclosed.clone());
                if act_sells {
                    sold_to
                        .entry(disclosed.name.clone())
                        .or_insert_with(|| disclosed.clone());
                }
                if act_shares {
                    shared_with
                        .entry(disclosed.name.clone())
                        .or_insert(disclosed);
                }
            }
        }
    }

    let retention = match category.retain() {
        Retain::For { period, from } => RetentionDisclosure::Period {
            period: spell_period(*period),
            from: from.clone(),
        },
        Retain::UntilErasure | Retain::UntilDeleted => RetentionDisclosure::Criteria {
            criteria: facts.retention_criteria.clone().unwrap_or_default(),
        },
    };

    CategoryDisclosure {
        name: category.name().to_owned(),
        label: category.label().to_owned(),
        category: term,
        sensitive,
        sources: vec![source_category(category.source())],
        business_purposes: business_purposes.into_iter().collect(),
        commercial_purposes: commercial_purposes.into_iter().collect(),
        recipients: recipients.into_values().collect(),
        sold,
        sold_to: sold_to.into_values().collect(),
        shared,
        shared_with: shared_with.into_values().collect(),
        retention,
        kept_pseudonymised: matches!(category.erase(), Erase::Pseudonymise),
    }
}

fn collect_significant_decisions(activities: &[ActivityDef]) -> Vec<SignificantDecisionDisclosure> {
    let mut decisions = Vec::new();
    for activity in activities {
        let Some(facts) = read_facts::<OwnedActivityFacts>(activity.facts()) else {
            continue;
        };
        let opt_out = activity.gate() != Gate::None;
        for (decision, raw_kind) in &facts.significant_decisions {
            if let Some(kind) = SignificantDecision::from_name(raw_kind)
                && kind.is_significant()
            {
                decisions.push(SignificantDecisionDisclosure {
                    decision: decision.clone(),
                    kind,
                    activity: activity.name().to_owned(),
                    activity_label: activity.label().to_owned(),
                    opt_out,
                    appeal: facts.appeal,
                });
            }
        }
    }
    decisions.sort_by(|a, b| {
        (&a.activity, &a.decision, a.kind).cmp(&(&b.activity, &b.decision, b.kind))
    });
    decisions
}

fn read_facts<T: serde::de::DeserializeOwned>(facts: &RegimeFacts) -> Option<T> {
    serde_json::from_str(facts.get(Ccpa::NAME)?).ok()
}

fn disclosed_recipient(recipient: &RecipientDef) -> Option<DisclosedRecipient> {
    let facts = read_facts::<OwnedRecipientFacts>(recipient.facts())?;
    let kind = RecipientKind::from_name(facts.kind.as_deref()?)?;
    Some(DisclosedRecipient {
        name: recipient.name().to_owned(),
        label: recipient.label().to_owned(),
        kind,
    })
}

fn source_category(source: &Source) -> String {
    match source {
        Source::Subject => "directly from the consumer".to_owned(),
        Source::Derived => "inferred or derived".to_owned(),
        Source::ThirdParty(name) => format!("third party: {name}"),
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

fn format_recipients(recipients: &[DisclosedRecipient]) -> String {
    if recipients.is_empty() {
        return "none".to_owned();
    }
    recipients
        .iter()
        .map(|r| format!("{} ({})", r.label, r.kind))
        .collect::<Vec<_>>()
        .join(", ")
}

fn format_business_purposes(purposes: &[BusinessPurpose]) -> String {
    if purposes.is_empty() {
        return "none".to_owned();
    }
    purposes
        .iter()
        .copied()
        .map(BusinessPurpose::as_str)
        .collect::<Vec<_>>()
        .join(", ")
}

fn format_commercial_purposes(purposes: &[String]) -> String {
    if purposes.is_empty() {
        return "none".to_owned();
    }
    purposes.join(", ")
}

fn write_category_section(f: &mut fmt::Formatter<'_>, cat: &CategoryDisclosure) -> fmt::Result {
    writeln!(f)?;
    writeln!(f, "## {}: {}", cat.category, cat.label)?;
    writeln!(f)?;
    writeln!(f, "- Category: `{}`", cat.name)?;
    if let Some(sensitive) = cat.sensitive {
        writeln!(
            f,
            "- Sensitive personal information (§1798.140(v)(1)(L)): {sensitive}"
        )?;
    }
    writeln!(f, "- Sources: {}", cat.sources.join(", "))?;
    writeln!(
        f,
        "- Business purposes: {}",
        format_business_purposes(&cat.business_purposes)
    )?;
    writeln!(
        f,
        "- Commercial purposes: {}",
        format_commercial_purposes(&cat.commercial_purposes)
    )?;
    writeln!(f, "- Recipients: {}", format_recipients(&cat.recipients))?;
    match (cat.sold, cat.sold_to.is_empty()) {
        (false, _) => writeln!(f, "- Sold: no")?,
        (true, true) => writeln!(f, "- Sold: yes")?,
        (true, false) => writeln!(f, "- Sold: yes ({})", format_recipients(&cat.sold_to))?,
    }
    match (cat.shared, cat.shared_with.is_empty()) {
        (false, _) => writeln!(f, "- Shared: no")?,
        (true, true) => writeln!(f, "- Shared: yes")?,
        (true, false) => writeln!(f, "- Shared: yes ({})", format_recipients(&cat.shared_with))?,
    }
    match &cat.retention {
        RetentionDisclosure::Period {
            period,
            from: Some(from),
        } => writeln!(f, "- Retention: {period} from `{from}`")?,
        RetentionDisclosure::Period { period, from: None } => {
            writeln!(f, "- Retention: {period}")?;
        }
        RetentionDisclosure::Criteria { criteria } => {
            writeln!(f, "- Retention: until erasure ({criteria})")?;
        }
    }
    if cat.kept_pseudonymised {
        writeln!(
            f,
            "- Pseudonymisation: kept pseudonymised (not deidentified under §1798.140)"
        )?;
    }
    Ok(())
}

// [spec:pgorm:req:ccpa.disclosures]
impl fmt::Display for Disclosures {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "# CCPA disclosures")?;
        if self.categories.is_empty() {
            writeln!(f)?;
            writeln!(f, "No categories declared under CCPA.")?;
            return Ok(());
        }
        for category in &self.categories {
            write_category_section(f, category)?;
        }
        if !self.sensitive.is_empty() {
            writeln!(f)?;
            writeln!(f, "## Sensitive personal information (§1798.140(ae))")?;
            writeln!(f)?;
            for item in &self.sensitive {
                let business = format_business_purposes(&item.business_purposes);
                let commercial = format_commercial_purposes(&item.commercial_purposes);
                let uses = item
                    .sensitive_uses
                    .iter()
                    .copied()
                    .map(SensitiveUse::as_str)
                    .collect::<Vec<_>>()
                    .join(", ");
                writeln!(
                    f,
                    "- **{}** ({}): business purposes: {business}; commercial purposes: \
                     {commercial}; sensitive use: {uses}",
                    item.kind,
                    item.categories.join(", "),
                )?;
            }
        }
        if !self.significant_decisions.is_empty() {
            writeln!(f)?;
            writeln!(
                f,
                "## Automated decisionmaking technology (significant decisions)"
            )?;
            writeln!(f)?;
            for item in &self.significant_decisions {
                let rights = match (item.opt_out, item.appeal) {
                    (true, true) => "opt out or appeal to a human reviewer",
                    (true, false) => "opt out",
                    (false, true) => "appeal to a human reviewer",
                    (false, false) => "none",
                };
                writeln!(
                    f,
                    "- **{}** ({}), activity `{}` ({}): consumer may {rights}",
                    item.decision, item.kind, item.activity, item.activity_label,
                )?;
            }
        }
        Ok(())
    }
}
