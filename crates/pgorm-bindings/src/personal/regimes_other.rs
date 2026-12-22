//! CCPA/CPRA and Australian Privacy Principles (APP) fact parsers for
//! `pgorm-bindings`, reading dialect-spelled options and closed choices into
//! the exact canonical JSON that `pgorm-ccpa` and `pgorm-app`'s derives emit.
// [spec:pgorm:req:bindings.personal-regimes]

use std::collections::BTreeMap;

use super::declare::pick_dialect;
use super::regimes::serialize_facts;
use crate::{Dialect, Failure};

// ---------------------------------------------------------------------------
// CCPA fact parsers
// ---------------------------------------------------------------------------

/// Inputs for `ccpa` recipient facts.
#[derive(Clone, Debug, Default)]
pub struct CcpaRecipientInput {
    /// CCPA recipient kind (dialect-spelled).
    pub kind: Option<String>,
}

/// Inputs for `ccpa` activity facts.
#[derive(Clone, Debug, Default)]
pub struct CcpaActivityInput {
    /// Statutory §1798.140 business purposes (dialect-spelled).
    pub business_purposes: Vec<String>,
    /// Free-text commercial purposes.
    pub commercial_purposes: Vec<String>,
    /// Whether personal information is sold.
    pub sold: Option<bool>,
    /// Whether personal information is shared.
    pub shared: Option<bool>,
    /// §1798.121 sensitive-use classification (dialect-spelled).
    pub sensitive_use: Option<String>,
    /// `(decision, kind)` pairs where `kind` is dialect-spelled.
    pub significant_decisions: Vec<(String, String)>,
    /// Whether human-reviewer appeal is offered.
    pub appeal: bool,
}

/// Inputs for `ccpa` personal category facts.
#[derive(Clone, Debug, Default)]
pub struct CcpaCategoryInput {
    /// §1798.140(v)(1)(A)-(K) category (dialect-spelled).
    pub category: Option<String>,
    /// §1798.140(ae) sensitive personal information kind (dialect-spelled).
    pub sensitive: Option<String>,
    /// §1798.100(a)(3) retention criteria text.
    pub retention_criteria: Option<String>,
}

/// Inputs for `ccpa` hold facts.
#[derive(Clone, Debug, Default)]
pub struct CcpaHoldInput {
    /// §1798.105(d) deletion exception (dialect-spelled).
    pub exception: Option<String>,
}

/// Parse `ccpa` recipient facts into canonical JSON.
// [spec:pgorm:req:bindings.personal-regimes]
pub fn ccpa_recipient_facts(
    input: &CcpaRecipientInput,
    dialect: Dialect,
) -> Result<String, Failure> {
    let kind = match &input.kind {
        Some(k) => Some(pick_dialect(
            Some(k),
            "kind",
            dialect,
            &[
                ("service_provider", "ServiceProvider"),
                ("contractor", "Contractor"),
                ("third_party", "ThirdParty"),
            ],
        )?),
        None => None,
    };
    serialize_facts(&pgorm_ccpa::RecipientFacts { kind })
}

/// Parse `ccpa` activity facts into canonical JSON.
// [spec:pgorm:req:bindings.personal-regimes]
pub fn ccpa_activity_facts(input: &CcpaActivityInput, dialect: Dialect) -> Result<String, Failure> {
    let mut business: Vec<&'static str> = Vec::with_capacity(input.business_purposes.len());
    for item in &input.business_purposes {
        business.push(pick_dialect(
            Some(item),
            "business_purposes",
            dialect,
            &[
                ("auditing", "Auditing"),
                ("security", "Security"),
                ("debugging", "Debugging"),
                ("short_term_transient", "ShortTermTransient"),
                ("performing_services", "PerformingServices"),
                ("advertising_and_marketing", "AdvertisingAndMarketing"),
                ("internal_research", "InternalResearch"),
                ("quality_and_safety", "QualityAndSafety"),
            ],
        )?);
    }
    let commercial: Vec<&str> = input
        .commercial_purposes
        .iter()
        .map(String::as_str)
        .collect();
    let sensitive_use = match &input.sensitive_use {
        Some(u) => Some(pick_dialect(
            Some(u),
            "sensitive_use",
            dialect,
            &[
                ("permitted", "Permitted"),
                ("not_inferring", "NotInferring"),
                ("beyond", "Beyond"),
            ],
        )?),
        None => None,
    };
    let mut decisions: Vec<(&str, &'static str)> =
        Vec::with_capacity(input.significant_decisions.len());
    for (decision, kind) in &input.significant_decisions {
        let canonical = pick_dialect(
            Some(kind),
            "significant_decisions",
            dialect,
            &[
                ("financial_or_lending", "FinancialOrLending"),
                ("housing", "Housing"),
                ("education", "Education"),
                ("employment", "Employment"),
                ("healthcare", "Healthcare"),
                ("not_significant", "NotSignificant"),
            ],
        )?;
        decisions.push((decision.as_str(), canonical));
    }
    let facts = pgorm_ccpa::ActivityFacts {
        business_purposes: &business,
        commercial_purposes: &commercial,
        sold: input.sold,
        shared: input.shared,
        sensitive_use,
        significant_decisions: &decisions,
        appeal: input.appeal,
    };
    serialize_facts(&facts)
}

/// Parse `ccpa` personal category facts into canonical JSON.
// [spec:pgorm:req:bindings.personal-regimes]
pub fn ccpa_category_facts(input: &CcpaCategoryInput, dialect: Dialect) -> Result<String, Failure> {
    let category = match &input.category {
        Some(c) => Some(pick_dialect(
            Some(c),
            "category",
            dialect,
            &[
                ("identifiers", "Identifiers"),
                ("customer_records", "CustomerRecords"),
                ("protected_classifications", "ProtectedClassifications"),
                ("commercial", "Commercial"),
                ("biometric", "Biometric"),
                ("internet_activity", "InternetActivity"),
                ("geolocation", "Geolocation"),
                ("sensory", "Sensory"),
                ("professional", "Professional"),
                ("education", "Education"),
                ("inferences", "Inferences"),
            ],
        )?),
        None => None,
    };
    let sensitive = match &input.sensitive {
        Some(s) => Some(pick_dialect(
            Some(s),
            "sensitive",
            dialect,
            &[
                ("government_identifier", "GovernmentIdentifier"),
                ("account_credentials", "AccountCredentials"),
                ("precise_geolocation", "PreciseGeolocation"),
                ("racial_or_ethnic_origin", "RacialOrEthnicOrigin"),
                (
                    "citizenship_or_immigration_status",
                    "CitizenshipOrImmigrationStatus",
                ),
                (
                    "religious_or_philosophical_beliefs",
                    "ReligiousOrPhilosophicalBeliefs",
                ),
                ("union_membership", "UnionMembership"),
                ("communication_contents", "CommunicationContents"),
                ("genetic", "Genetic"),
                ("neural", "Neural"),
                ("biometric", "Biometric"),
                ("health", "Health"),
                ("sex_life_or_orientation", "SexLifeOrOrientation"),
            ],
        )?),
        None => None,
    };
    let facts = pgorm_ccpa::CategoryFacts {
        category,
        sensitive,
        retention_criteria: input.retention_criteria.as_deref(),
    };
    serialize_facts(&facts)
}

/// Parse `ccpa` hold facts into canonical JSON.
// [spec:pgorm:req:bindings.personal-regimes]
pub fn ccpa_hold_facts(input: &CcpaHoldInput, dialect: Dialect) -> Result<String, Failure> {
    let exception = match &input.exception {
        Some(e) => Some(pick_dialect(
            Some(e),
            "exception",
            dialect,
            &[
                ("transaction", "Transaction"),
                ("security", "Security"),
                ("debugging", "Debugging"),
                ("free_speech", "FreeSpeech"),
                ("cal_ecpa", "CalEcpa"),
                ("research", "Research"),
                ("internal_uses", "InternalUses"),
                ("legal_obligation", "LegalObligation"),
            ],
        )?),
        None => None,
    };
    serialize_facts(&pgorm_ccpa::HoldFacts { exception })
}

// ---------------------------------------------------------------------------
// APP (Australian Privacy Principles) fact parsers
// ---------------------------------------------------------------------------

/// Inputs for `app` recipient facts.
#[derive(Clone, Debug, Default)]
pub struct AppRecipientInput {
    /// `(country, ground)` pairs for non-AU disclosures where `ground` is
    /// dialect-spelled.
    pub overseas: Vec<(String, String)>,
}

/// Inputs for `app` activity facts.
#[derive(Clone, Debug, Default)]
pub struct AppActivityInput {
    /// APP 6 purpose (`primary`, `consent`, `expected`, `authorised_by_law`,
    /// `permitted_general_situation`, `permitted_health_situation`,
    /// `enforcement`, dialect-spelled).
    pub purpose: Option<String>,
    /// When `purpose` is `expected`, the APP 6.2(a) relation (`related` or
    /// `directly_related`, dialect-spelled).
    pub expected_relation: Option<String>,
    /// APP 7 direct marketing flag.
    pub direct_marketing: Option<bool>,
}

/// Inputs for `app` personal category facts.
#[derive(Clone, Debug, Default)]
pub struct AppCategoryInput {
    /// s 6(1) sensitive information kind (dialect-spelled).
    pub sensitive: Option<String>,
    /// APP 3.3 / 3.4 collection ground: `Some(None)` for `consent`, or
    /// `Some(Some(exception_text))` for `exception(...)`.
    pub sensitive_collection: Option<Option<String>>,
    /// APP 3.6 third-party collection ground (dialect-spelled).
    pub collected_from: Option<String>,
}

/// Inputs for `app` hold facts.
#[derive(Clone, Debug, Default)]
pub struct AppHoldInput {
    /// APP 11.2 hold reason (dialect-spelled).
    pub reason: Option<String>,
}

/// Parse `app` recipient facts into canonical JSON.
// [spec:pgorm:req:bindings.personal-regimes]
pub fn app_recipient_facts(input: &AppRecipientInput, dialect: Dialect) -> Result<String, Failure> {
    let mut overseas = BTreeMap::new();
    for (country, ground) in &input.overseas {
        let parsed = pick_dialect(
            Some(ground),
            "overseas",
            dialect,
            &[
                (
                    "reasonable_steps",
                    pgorm_app::OverseasGround::ReasonableSteps,
                ),
                ("similar_law", pgorm_app::OverseasGround::SimilarLaw),
                ("consent", pgorm_app::OverseasGround::Consent),
                (
                    "authorised_by_law",
                    pgorm_app::OverseasGround::AuthorisedByLaw,
                ),
                (
                    "permitted_general_situation",
                    pgorm_app::OverseasGround::PermittedGeneralSituation,
                ),
                (
                    "international_agreement",
                    pgorm_app::OverseasGround::InternationalAgreement,
                ),
                ("enforcement", pgorm_app::OverseasGround::Enforcement),
            ],
        )?;
        overseas.insert(country.clone(), parsed);
    }
    serialize_facts(&pgorm_app::RecipientFacts { overseas })
}

/// Parse `app` activity facts into canonical JSON.
// [spec:pgorm:req:bindings.personal-regimes]
pub fn app_activity_facts(input: &AppActivityInput, dialect: Dialect) -> Result<String, Failure> {
    let purpose = match &input.purpose {
        None => None,
        Some(p) if p == &dialect.option("expected") => {
            let rel = pick_dialect(
                input.expected_relation.as_deref(),
                "relation",
                dialect,
                &[
                    ("related", pgorm_app::Relation::Related),
                    ("directly_related", pgorm_app::Relation::DirectlyRelated),
                ],
            )?;
            Some(pgorm_app::Purpose::Expected(rel))
        }
        Some(p) => Some(pick_dialect(
            Some(p),
            "purpose",
            dialect,
            &[
                ("primary", pgorm_app::Purpose::Primary),
                ("consent", pgorm_app::Purpose::Consent),
                ("authorised_by_law", pgorm_app::Purpose::AuthorisedByLaw),
                (
                    "permitted_general_situation",
                    pgorm_app::Purpose::PermittedGeneralSituation,
                ),
                (
                    "permitted_health_situation",
                    pgorm_app::Purpose::PermittedHealthSituation,
                ),
                ("enforcement", pgorm_app::Purpose::Enforcement),
            ],
        )?),
    };
    serialize_facts(&pgorm_app::ActivityFacts {
        purpose,
        direct_marketing: input.direct_marketing,
    })
}

/// Parse `app` personal category facts into canonical JSON.
// [spec:pgorm:req:bindings.personal-regimes]
pub fn app_category_facts(input: &AppCategoryInput, dialect: Dialect) -> Result<String, Failure> {
    let sensitive = match &input.sensitive {
        Some(s) => Some(pick_dialect(
            Some(s),
            "sensitive",
            dialect,
            &[
                (
                    "racial_or_ethnic_origin",
                    pgorm_app::SensitiveKind::RacialOrEthnicOrigin,
                ),
                (
                    "political_opinions",
                    pgorm_app::SensitiveKind::PoliticalOpinions,
                ),
                (
                    "political_association",
                    pgorm_app::SensitiveKind::PoliticalAssociation,
                ),
                (
                    "religious_beliefs",
                    pgorm_app::SensitiveKind::ReligiousBeliefs,
                ),
                (
                    "philosophical_beliefs",
                    pgorm_app::SensitiveKind::PhilosophicalBeliefs,
                ),
                (
                    "professional_or_trade_association",
                    pgorm_app::SensitiveKind::ProfessionalOrTradeAssociation,
                ),
                ("trade_union", pgorm_app::SensitiveKind::TradeUnion),
                (
                    "sexual_orientation_or_practices",
                    pgorm_app::SensitiveKind::SexualOrientationOrPractices,
                ),
                ("criminal_record", pgorm_app::SensitiveKind::CriminalRecord),
                ("health", pgorm_app::SensitiveKind::Health),
                ("genetic", pgorm_app::SensitiveKind::Genetic),
                (
                    "biometric_for_verification",
                    pgorm_app::SensitiveKind::BiometricForVerification,
                ),
                (
                    "biometric_template",
                    pgorm_app::SensitiveKind::BiometricTemplate,
                ),
            ],
        )?),
        None => None,
    };
    let sensitive_collection = input
        .sensitive_collection
        .as_ref()
        .map(|inner| match inner {
            None => pgorm_app::SensitiveCollection::Consent,
            Some(text) => pgorm_app::SensitiveCollection::Exception(text.clone()),
        });
    let collected_from = match &input.collected_from {
        Some(c) => Some(pick_dialect(
            Some(c),
            "collected_from",
            dialect,
            &[
                ("consent", pgorm_app::CollectedFrom::Consent),
                (
                    "authorised_by_law",
                    pgorm_app::CollectedFrom::AuthorisedByLaw,
                ),
                ("impracticable", pgorm_app::CollectedFrom::Impracticable),
            ],
        )?),
        None => None,
    };
    serialize_facts(&pgorm_app::CategoryFacts {
        sensitive,
        sensitive_collection,
        collected_from,
    })
}

/// Parse `app` hold facts into canonical JSON.
// [spec:pgorm:req:bindings.personal-regimes]
pub fn app_hold_facts(input: &AppHoldInput, dialect: Dialect) -> Result<String, Failure> {
    let reason = match &input.reason {
        Some(r) => Some(pick_dialect(
            Some(r),
            "reason",
            dialect,
            &[
                ("required_by_law", pgorm_app::HoldReason::RequiredByLaw),
                (
                    "commonwealth_record",
                    pgorm_app::HoldReason::CommonwealthRecord,
                ),
            ],
        )?),
        None => None,
    };
    serialize_facts(&pgorm_app::HoldFacts { reason })
}
