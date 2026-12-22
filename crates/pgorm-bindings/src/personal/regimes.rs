//! First-party regimes (`gdpr`, `uk_gdpr`, `ccpa`, `app`) compiled into
//! `pgorm-bindings` and custom host-language regimes (`HostRegime`).
// [spec:pgorm:req:bindings.personal-regimes]

use std::fmt;
use std::sync::Arc;

use pgorm::personal::{Customer, Declaration, DynamicRegime, InventoryReport, Regime};
use serde_json::Value as Json;

use super::declare::pick_dialect;
use super::{BindingInventory, dialect_json};
use crate::{Dialect, Failure};

/// One of pgorm's four built-in first-party regimes.
// [spec:pgorm:req:bindings.personal-regimes]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BuiltInRegime {
    /// Regulation (EU) 2016/679 (`gdpr`).
    Gdpr,
    /// UK GDPR (`uk_gdpr`).
    UkGdpr,
    /// California Consumer Privacy Act / CPRA (`ccpa`).
    Ccpa,
    /// Australian Privacy Principles (`app`).
    App,
}

impl BuiltInRegime {
    /// The regime's canonical name (`"gdpr"`, `"uk_gdpr"`, `"ccpa"`, `"app"`).
    pub const fn name(self) -> &'static str {
        match self {
            Self::Gdpr => pgorm_gdpr::Gdpr::NAME,
            Self::UkGdpr => pgorm_gdpr::UkGdpr::NAME,
            Self::Ccpa => pgorm_ccpa::Ccpa::NAME,
            Self::App => pgorm_app::Apps::NAME,
        }
    }

    /// Run this built-in regime's declaration-level refusal checks.
    pub fn refusals(self, declaration: Declaration<'_>, facts: &str) -> Vec<String> {
        match self {
            Self::Gdpr => pgorm_gdpr::Gdpr::refusals(declaration, facts),
            Self::UkGdpr => pgorm_gdpr::UkGdpr::refusals(declaration, facts),
            Self::Ccpa => pgorm_ccpa::Ccpa::refusals(declaration, facts),
            Self::App => pgorm_app::Apps::refusals(declaration, facts),
        }
    }

    pub(super) fn into_dynamic(self) -> DynamicRegime {
        DynamicRegime {
            name: self.name().to_owned(),
            refusals: Box::new(move |decl, facts| self.refusals(decl, facts)),
            check: Box::new(move |inv| match self {
                Self::Gdpr => pgorm_gdpr::Gdpr::check(inv),
                Self::UkGdpr => pgorm_gdpr::UkGdpr::check(inv),
                Self::Ccpa => pgorm_ccpa::Ccpa::check(inv),
                Self::App => pgorm_app::Apps::check(inv),
            }),
        }
    }
}

/// A regime written in a binding's host language (Python or JavaScript).
///
/// Its `read_facts` hook validates and normalizes plain JSON facts on each
/// declaration; its `check` hook checks the built inventory's neutral
/// [`InventoryReport`]; and it writes no SQL (`[spec:pgorm:req:personal.regime-sql]`).
// [spec:pgorm:req:bindings.personal-regimes]
pub trait HostRegime: fmt::Debug + Send + Sync + 'static {
    /// The regime's name (`lowercase_snake_case`, 1..=63 bytes).
    fn name(&self) -> &str;

    /// Validate a declaration's facts under this regime, returning normalized
    /// plain JSON object facts or a [`Failure::Construction`] refusal.
    fn read_facts(&self, declaration: Declaration<'_>, facts: &Json) -> Result<Json, Failure>;

    /// Check the whole inventory via its neutral [`InventoryReport`] at build
    /// time, returning [`Failure::Construction`] on refusal.
    fn check(&self, report: &InventoryReport) -> Result<(), Failure>;
}

/// Validate and serialize a custom host-language regime's facts for
/// `declaration`, refusing non-object JSON or host-regime refusals as
/// [`Failure::Construction`].
// [spec:pgorm:req:bindings.personal-regimes]
pub fn host_regime_facts(
    regime: &dyn HostRegime,
    declaration: Declaration<'_>,
    facts: &Json,
) -> Result<String, Failure> {
    let normalized = regime.read_facts(declaration, facts)?;
    if !normalized.is_object() {
        return Err(Failure::Construction(format!(
            "the {} `{}`'s facts under `{}` must be a JSON object",
            declaration.kind(),
            declaration.name(),
            regime.name()
        )));
    }
    serialize_facts(&normalized)
}

/// Any regime applied to a [`BindingInventory`]: one of pgorm's four built-in
/// regimes or a custom host-language regime.
// [spec:pgorm:req:bindings.personal-regimes]
#[derive(Clone, Debug)]
pub enum BindingRegime {
    /// Built-in first-party regime (`gdpr`, `uk_gdpr`, `ccpa`, `app`).
    BuiltIn(BuiltInRegime),
    /// Custom regime written in the host language.
    Host(Arc<dyn HostRegime>),
}

impl BindingRegime {
    /// The regime's name.
    pub fn name(&self) -> &str {
        match self {
            Self::BuiltIn(regime) => regime.name(),
            Self::Host(regime) => regime.name(),
        }
    }

    pub(super) fn into_dynamic(self) -> DynamicRegime {
        match self {
            Self::BuiltIn(regime) => regime.into_dynamic(),
            Self::Host(regime) => {
                let name = regime.name().to_owned();
                let reader = Arc::clone(&regime);
                let checker = regime;
                DynamicRegime {
                    name,
                    refusals: Box::new(move |decl, raw| match serde_json::from_str::<Json>(raw) {
                        Ok(value) => match reader.read_facts(decl, &value) {
                            Ok(Json::Object(_)) => Vec::new(),
                            Ok(_) => vec![format!(
                                "the {} `{}`'s facts must be a JSON object",
                                decl.kind(),
                                decl.name()
                            )],
                            Err(failure) => vec![failure.message().to_owned()],
                        },
                        Err(err) => vec![format!(
                            "the {} `{}`'s facts cannot be read: {err}",
                            decl.kind(),
                            decl.name()
                        )],
                    }),
                    check: Box::new(move |inv| match checker.check(&inv.report()) {
                        Ok(()) => Vec::new(),
                        Err(failure) => vec![failure.message().to_owned()],
                    }),
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// GDPR & UK GDPR fact parsers
// ---------------------------------------------------------------------------

/// An Art. 10 or Art. 22(2) ground value: either a bare choice (`contract`,
/// `explicit_consent`, `official_authority`) or `authorised_by_law` naming a
/// law string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GdprGroundInput {
    /// Bare closed choice (dialect-spelled).
    Kind(String),
    /// `AuthorisedByLaw(law)`.
    AuthorisedByLaw(String),
}

/// Inputs for `gdpr` / `uk_gdpr` recipient facts.
#[derive(Clone, Debug, Default)]
pub struct GdprRecipientInput {
    /// `(country, safeguard)` pairs where `safeguard` is dialect-spelled.
    pub transfers: Vec<(String, String)>,
    /// Optional international-organisation safeguard (dialect-spelled).
    pub organisation: Option<String>,
}

/// Inputs for `gdpr` / `uk_gdpr` activity facts.
#[derive(Clone, Debug, Default)]
pub struct GdprActivityInput {
    /// Art. 6(1) lawful basis (dialect-spelled).
    pub basis: Option<String>,
    /// Art. 9(2) special-category condition (dialect-spelled).
    pub special: Option<String>,
    /// Art. 10 criminal data authority.
    pub criminal: Option<GdprGroundInput>,
    /// Art. 21(2) direct marketing flag.
    pub direct_marketing: Option<bool>,
    /// Art. 22(2) automated-decision ground.
    pub automated: Option<GdprGroundInput>,
    /// Art. 18(2) ground for continuing under restriction (dialect-spelled).
    pub restricted: Option<String>,
}

/// Inputs for `gdpr` / `uk_gdpr` personal category facts.
#[derive(Clone, Debug, Default)]
pub struct GdprCategoryInput {
    /// Art. 9(1) special category (dialect-spelled).
    pub special: Option<String>,
    /// Art. 10 criminal convictions/offences flag.
    pub criminal: bool,
}

/// Inputs for `gdpr` / `uk_gdpr` hold facts.
#[derive(Clone, Debug, Default)]
pub struct GdprHoldInput {
    /// Art. 17(3) exception ground (dialect-spelled).
    pub ground: Option<String>,
}

fn pick_gdpr_safeguard(
    uk: bool,
    value: &str,
    option: &str,
    dialect: Dialect,
) -> Result<&'static str, Failure> {
    if uk {
        pick_dialect(
            Some(value),
            option,
            dialect,
            &[
                ("adequacy", "Adequacy"),
                ("binding_corporate_rules", "BindingCorporateRules"),
                ("idta", "Idta"),
                ("addendum", "Addendum"),
                ("derogation", "Derogation"),
            ],
        )
    } else {
        pick_dialect(
            Some(value),
            option,
            dialect,
            &[
                ("adequacy", "Adequacy"),
                ("binding_corporate_rules", "BindingCorporateRules"),
                ("standard_clauses", "StandardClauses"),
                ("code_of_conduct", "CodeOfConduct"),
                ("certification", "Certification"),
                ("authorised_clauses", "AuthorisedClauses"),
                ("derogation", "Derogation"),
            ],
        )
    }
}

fn pick_gdpr_basis(uk: bool, value: &str, dialect: Dialect) -> Result<&'static str, Failure> {
    if uk {
        pick_dialect(
            Some(value),
            "basis",
            dialect,
            &[
                ("consent", "Consent"),
                ("contract", "Contract"),
                ("legal_obligation", "LegalObligation"),
                ("vital_interests", "VitalInterests"),
                ("public_task", "PublicTask"),
                ("legitimate_interests", "LegitimateInterests"),
                (
                    "recognised_legitimate_interest",
                    "RecognisedLegitimateInterest",
                ),
            ],
        )
    } else {
        pick_dialect(
            Some(value),
            "basis",
            dialect,
            &[
                ("consent", "Consent"),
                ("contract", "Contract"),
                ("legal_obligation", "LegalObligation"),
                ("vital_interests", "VitalInterests"),
                ("public_task", "PublicTask"),
                ("legitimate_interests", "LegitimateInterests"),
            ],
        )
    }
}

/// Parse `gdpr` (`uk = false`) or `uk_gdpr` (`uk = true`) recipient facts into
/// the exact canonical JSON Rust's derive emits.
// [spec:pgorm:req:bindings.personal-regimes]
pub fn gdpr_recipient_facts(
    input: &GdprRecipientInput,
    uk: bool,
    dialect: Dialect,
) -> Result<String, Failure> {
    let mut transfers = Vec::with_capacity(input.transfers.len());
    for (country, safeguard) in &input.transfers {
        let canonical = pick_gdpr_safeguard(uk, safeguard, "safeguard", dialect)?;
        transfers.push(pgorm_gdpr::Transfer {
            country: country.as_str(),
            safeguard: canonical,
        });
    }
    let organisation = match &input.organisation {
        Some(s) => Some(pick_gdpr_safeguard(uk, s, "organisation", dialect)?),
        None => None,
    };
    let facts = pgorm_gdpr::RecipientFacts {
        transfers: &transfers,
        organisation,
    };
    serialize_facts(&facts)
}

/// Parse `gdpr` or `uk_gdpr` activity facts into canonical JSON.
// [spec:pgorm:req:bindings.personal-regimes]
pub fn gdpr_activity_facts(
    input: &GdprActivityInput,
    uk: bool,
    dialect: Dialect,
) -> Result<String, Failure> {
    let basis = match &input.basis {
        Some(b) => Some(pick_gdpr_basis(uk, b, dialect)?),
        None => None,
    };
    let special = match &input.special {
        Some(s) => Some(pick_dialect(
            Some(s),
            "special",
            dialect,
            &[
                ("explicit_consent", "ExplicitConsent"),
                ("employment", "Employment"),
                ("vital_interests", "VitalInterests"),
                ("not_for_profit", "NotForProfit"),
                ("made_public", "MadePublic"),
                ("legal_claims", "LegalClaims"),
                ("substantial_public_interest", "SubstantialPublicInterest"),
                ("health_or_social_care", "HealthOrSocialCare"),
                ("public_health", "PublicHealth"),
                ("archiving_or_research", "ArchivingOrResearch"),
            ],
        )?),
        None => None,
    };
    let criminal = match &input.criminal {
        Some(GdprGroundInput::Kind(k)) => Some(pgorm_gdpr::Ground {
            kind: pick_dialect(
                Some(k),
                "criminal",
                dialect,
                &[("official_authority", "OfficialAuthority")],
            )?,
            law: None,
        }),
        Some(GdprGroundInput::AuthorisedByLaw(law)) => Some(pgorm_gdpr::Ground {
            kind: "AuthorisedByLaw",
            law: Some(law.as_str()),
        }),
        None => None,
    };
    let automated = match &input.automated {
        Some(GdprGroundInput::Kind(k)) => Some(pgorm_gdpr::Ground {
            kind: pick_dialect(
                Some(k),
                "automated",
                dialect,
                &[
                    ("contract", "Contract"),
                    ("explicit_consent", "ExplicitConsent"),
                ],
            )?,
            law: None,
        }),
        Some(GdprGroundInput::AuthorisedByLaw(law)) => Some(pgorm_gdpr::Ground {
            kind: "AuthorisedByLaw",
            law: Some(law.as_str()),
        }),
        None => None,
    };
    let restricted = match &input.restricted {
        Some(r) => Some(pick_dialect(
            Some(r),
            "restricted",
            dialect,
            &[
                ("consent", "Consent"),
                ("legal_claims", "LegalClaims"),
                ("others_rights", "OthersRights"),
                ("public_interest", "PublicInterest"),
            ],
        )?),
        None => None,
    };
    let facts = pgorm_gdpr::ActivityFacts {
        basis,
        special,
        criminal,
        direct_marketing: input.direct_marketing,
        automated,
        restricted,
    };
    serialize_facts(&facts)
}

/// Parse `gdpr` or `uk_gdpr` personal category facts into canonical JSON.
// [spec:pgorm:req:bindings.personal-regimes]
pub fn gdpr_category_facts(input: &GdprCategoryInput, dialect: Dialect) -> Result<String, Failure> {
    let special = match &input.special {
        Some(s) => Some(pick_dialect(
            Some(s),
            "special",
            dialect,
            &[
                ("racial_or_ethnic_origin", "RacialOrEthnicOrigin"),
                ("political_opinions", "PoliticalOpinions"),
                (
                    "religious_or_philosophical_beliefs",
                    "ReligiousOrPhilosophicalBeliefs",
                ),
                ("trade_union_membership", "TradeUnionMembership"),
                ("genetic", "Genetic"),
                ("biometric", "Biometric"),
                ("health", "Health"),
                ("sex_life_or_orientation", "SexLifeOrOrientation"),
            ],
        )?),
        None => None,
    };
    let facts = pgorm_gdpr::CategoryFacts {
        special,
        criminal: input.criminal,
    };
    serialize_facts(&facts)
}

/// Parse `gdpr` or `uk_gdpr` hold facts into canonical JSON.
// [spec:pgorm:req:bindings.personal-regimes]
pub fn gdpr_hold_facts(input: &GdprHoldInput, dialect: Dialect) -> Result<String, Failure> {
    let ground = match &input.ground {
        Some(g) => Some(pick_dialect(
            Some(g),
            "ground",
            dialect,
            &[
                ("expression", "Expression"),
                ("legal_obligation", "LegalObligation"),
                ("public_health", "PublicHealth"),
                ("archiving_or_research", "ArchivingOrResearch"),
                ("legal_claims", "LegalClaims"),
            ],
        )?),
        None => None,
    };
    serialize_facts(&pgorm_gdpr::HoldFacts { ground })
}

pub(super) fn serialize_facts<T: serde::Serialize>(value: &T) -> Result<String, Failure> {
    serde_json::to_string(value)
        .map_err(|err| Failure::Construction(format!("facts could not be serialized: {err}")))
}

// ---------------------------------------------------------------------------
// First-party regime reports
// ---------------------------------------------------------------------------

/// A first-party regime report together with its dialect-spelled JSON value.
// [spec:pgorm:req:bindings.personal-regimes]
#[derive(Clone, Debug)]
pub struct RenderedReport<T> {
    /// The typed Rust regime report (whose `Display` formats Markdown).
    pub report: T,
    /// Structured JSON representation with keys spelled for the binding's
    /// [`Dialect`].
    pub json: Json,
}

/// Art. 30(1) controller records (`gdpr.records(inventory)`), returning both
/// the typed [`pgorm_gdpr::Records`] and its dialect-spelled JSON value.
// [spec:pgorm:req:bindings.personal-regimes]
pub fn gdpr_records(
    inventory: &BindingInventory,
    dialect: Dialect,
) -> Result<RenderedReport<pgorm_gdpr::Records>, Failure> {
    let report = pgorm_gdpr::Records::of(inventory.inner());
    let json = report_to_json(&report, dialect, &[])?;
    Ok(RenderedReport { report, json })
}

/// Art. 30(2) processor records (`gdpr.processor_records(inventory, customers)`),
/// returning both [`pgorm_gdpr::ProcessorRecords`] and its dialect-spelled JSON.
// [spec:pgorm:req:bindings.personal-regimes]
pub fn gdpr_processor_records(
    inventory: &BindingInventory,
    customers: &[Customer],
    dialect: Dialect,
) -> Result<RenderedReport<pgorm_gdpr::ProcessorRecords>, Failure> {
    let report = pgorm_gdpr::ProcessorRecords::of(inventory.inner(), customers);
    let json = report_to_json(&report, dialect, &[])?;
    Ok(RenderedReport { report, json })
}

/// CCPA disclosures (`ccpa.disclosures(inventory)`), returning both
/// [`pgorm_ccpa::Disclosures`] and its dialect-spelled JSON value.
// [spec:pgorm:req:bindings.personal-regimes]
pub fn ccpa_disclosures(
    inventory: &BindingInventory,
    dialect: Dialect,
) -> Result<RenderedReport<pgorm_ccpa::Disclosures>, Failure> {
    let report = pgorm_ccpa::Disclosures::of(inventory.inner());
    let json = report_to_json(&report, dialect, &[])?;
    Ok(RenderedReport { report, json })
}

/// APP 1 privacy policy facts (`app.policy_facts(inventory)`), returning both
/// [`pgorm_app::PolicyFacts`] and its dialect-spelled JSON value.
// [spec:pgorm:req:bindings.personal-regimes]
pub fn app_policy_facts(
    inventory: &BindingInventory,
    dialect: Dialect,
) -> Result<RenderedReport<pgorm_app::PolicyFacts>, Failure> {
    let report = pgorm_app::PolicyFacts::of(inventory.inner());
    let json = report_to_json(&report, dialect, &["overseas"])?;
    Ok(RenderedReport { report, json })
}

fn report_to_json<T: serde::Serialize>(
    value: &T,
    dialect: Dialect,
    preserve_map_keys: &[&str],
) -> Result<Json, Failure> {
    let raw = serde_json::to_value(value)
        .map_err(|err| Failure::Internal(format!("report serialization failed: {err}")))?;
    Ok(dialect_json(raw, dialect, preserve_map_keys))
}
