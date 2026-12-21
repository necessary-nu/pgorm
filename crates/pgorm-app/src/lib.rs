//! The Australian Privacy Principles (APP) regime for pgorm's personal-data
//! declarations: Schedule 1 to the Privacy Act 1988 (Cth), as amended by the
//! Privacy and Other Legislation Amendment Act 2024.
//!
//! Its regime type is [`Apps`] (`NAME = "app"`), and its derives
//! ([`Recipient`], [`Activity`], [`Category`], and [`Hold`]) read `#[app(..)]`
//! beside pgorm's own derives, implement [`Under<Apps>`](pgorm::personal::Under),
//! refuse invalid combinations at compile time (and identically at run time
//! through [`Regime::refusals`]), and compute [`PolicyFacts`] for APP 1's
//! privacy policy (including APPs 1.7 to 1.9 on automated decisions).
//!
//! ```
//! use pgorm::personal::{Activity, Hold, PersonalData, Recipient, Under};
//! use pgorm_app as app;
//!
//! #[derive(Recipient, app::Recipient)]
//! #[pgorm(kind = Processor, countries = ["AU"])]
//! pub struct AustralianHosting;
//!
//! #[derive(Recipient, app::Recipient)]
//! #[pgorm(kind = Processor, countries = ["US"])]
//! #[app(overseas = [("US", ReasonableSteps)])]
//! pub struct MailService;
//!
//! #[derive(Activity, app::Activity)]
//! #[pgorm(
//!     purposes = ["delivering the service"],
//!     recipients = (AustralianHosting,),
//!     gate = none,
//!     automated_decisions = [],
//! )]
//! #[app(purpose = Primary, direct_marketing = false)]
//! pub struct ServiceDelivery;
//!
//! #[derive(Hold, app::Hold)]
//! #[app(reason = RequiredByLaw)]
//! pub struct TaxRecords;
//!
//! #[derive(PersonalData, app::Category)]
//! #[pgorm(activity = ServiceDelivery, retain = until_erasure, erase = null)]
//! pub struct ContactDetails;
//!
//! assert_eq!(
//!     <ServiceDelivery as Under<app::Apps>>::facts(),
//!     r#"{"purpose":"Primary","direct_marketing":false}"#,
//! );
//! assert_eq!(
//!     <MailService as Under<app::Apps>>::facts(),
//!     r#"{"overseas":{"US":"ReasonableSteps"}}"#,
//! );
//! ```
//!
//! # Boundary
//!
//! pgorm and `pgorm-app` supply an inventory of the personal information a
//! program's entities and models hold and the mechanics to act on it, checking
//! that declarations are complete and consistent; nothing here makes an
//! application compliant with the Privacy Act 1988 (Cth) or the Australian
//! Privacy Principles. Whether the principles apply to an entity (including
//! small business or employee record exemptions) and whether an exception
//! applies in fact are the application's judgement.

#![warn(missing_docs)]
#![deny(
    missing_debug_implementations,
    clippy::missing_panics_doc,
    clippy::unwrap_used,
    clippy::print_stderr,
    clippy::print_stdout
)]

pub mod check;
mod policy;

use std::collections::BTreeMap;
use std::fmt;

use pgorm::ScopeContext;
use pgorm::personal::check::Refusal;
use pgorm::personal::{
    self as declared, Declaration, Gate, Inventory, PersonalData, Regime, Regimes, Source,
};
use serde::{Deserialize, Serialize};

#[doc(hidden)]
pub use pgorm;
/// Derives adding the Australian Privacy Principles' facts to a recipient, an
/// activity, a personal category and a hold, each reading `#[app(..)]` and
/// implementing `Under<Apps>` and the regime's typed fact trait.
// [spec:pgorm:def:app.regime]
pub use pgorm_app_derive::{Activity, Category, Hold, Recipient};
pub use policy::{
    Disposal, OverseasDisclosure, PolicyActivity, PolicyAutomatedDecision, PolicyCategory,
    PolicyChoiceActivity, PolicyChoices, PolicyDecisionCategory, PolicyFacts, PolicyHold,
    PolicyOverseasRecipient, PolicyTable,
};
#[doc(hidden)]
pub use serde_json;

/// The Australian Privacy Principles regime (`NAME = "app"`).
// [spec:pgorm:def:app.regime]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Apps;

/// The ground for disclosing personal information to an overseas recipient
/// under APP 8.
// [spec:pgorm:def:app.recipient]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OverseasGround {
    /// Taking reasonable steps to ensure the overseas recipient does not
    /// breach the APPs (APP 8.1).
    ReasonableSteps,
    /// Reasonable belief that the recipient is subject to a substantially
    /// similar law or binding scheme (APP 8.2(a)).
    SimilarLaw,
    /// Express consent after informing the individual that APP 8.1 will not
    /// apply (APP 8.2(b)).
    Consent,
    /// Required or authorised by or under an Australian law or a court or
    /// tribunal order (APP 8.2(c)).
    AuthorisedByLaw,
    /// A permitted general situation exists (APP 8.2(d)).
    PermittedGeneralSituation,
    /// For an agency: required or authorised under an international agreement
    /// relating to information sharing to which Australia is a party
    /// (APP 8.2(e)).
    InternationalAgreement,
    /// For an agency: reasonably necessary for enforcement related activities
    /// conducted by, or on behalf of, an enforcement body (APP 8.2(f)).
    Enforcement,
}

impl fmt::Display for OverseasGround {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ReasonableSteps => "ReasonableSteps",
            Self::SimilarLaw => "SimilarLaw",
            Self::Consent => "Consent",
            Self::AuthorisedByLaw => "AuthorisedByLaw",
            Self::PermittedGeneralSituation => "PermittedGeneralSituation",
            Self::InternationalAgreement => "InternationalAgreement",
            Self::Enforcement => "Enforcement",
        })
    }
}

/// How closely a reasonably expected secondary purpose relates to the primary
/// purpose of collection (APP 6.2(a)).
// [spec:pgorm:def:app.activity]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Relation {
    /// Related to the primary purpose (APP 6.2(a)(ii); non-sensitive
    /// information only).
    Related,
    /// Directly related to the primary purpose (APP 6.2(a)(i); required for
    /// sensitive information).
    DirectlyRelated,
}

impl fmt::Display for Relation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Related => "Related",
            Self::DirectlyRelated => "DirectlyRelated",
        })
    }
}

/// The ground on which an activity uses or discloses personal information
/// under APP 6.
// [spec:pgorm:def:app.activity]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Purpose {
    /// A primary purpose of collection (APP 6.1).
    Primary,
    /// Secondary purpose with the individual's consent (APP 6.1(a)).
    Consent,
    /// Secondary purpose the individual would reasonably expect (APP 6.2(a)).
    Expected(Relation),
    /// Required or authorised by or under an Australian law or a court or
    /// tribunal order (APP 6.2(b)).
    AuthorisedByLaw,
    /// A permitted general situation exists (APP 6.2(c)).
    PermittedGeneralSituation,
    /// A permitted health situation exists (APP 6.2(d)).
    PermittedHealthSituation,
    /// Reasonably necessary for enforcement related activities conducted by,
    /// or on behalf of, an enforcement body (APP 6.2(e)).
    Enforcement,
}

impl fmt::Display for Purpose {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Primary => f.write_str("Primary"),
            Self::Consent => f.write_str("Consent"),
            Self::Expected(relation) => write!(f, "Expected({relation})"),
            Self::AuthorisedByLaw => f.write_str("AuthorisedByLaw"),
            Self::PermittedGeneralSituation => f.write_str("PermittedGeneralSituation"),
            Self::PermittedHealthSituation => f.write_str("PermittedHealthSituation"),
            Self::Enforcement => f.write_str("Enforcement"),
        }
    }
}

/// The kind of sensitive information defined in s 6(1) of the Privacy Act
/// 1988 (Cth).
// [spec:pgorm:def:app.category]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SensitiveKind {
    /// Information or an opinion about an individual's racial or ethnic origin.
    RacialOrEthnicOrigin,
    /// Information or an opinion about an individual's political opinions.
    PoliticalOpinions,
    /// Information or an opinion about an individual's membership of a
    /// political association.
    PoliticalAssociation,
    /// Information or an opinion about an individual's religious beliefs or
    /// affiliations.
    ReligiousBeliefs,
    /// Information or an opinion about an individual's philosophical beliefs.
    PhilosophicalBeliefs,
    /// Information or an opinion about an individual's membership of a
    /// professional or trade association.
    ProfessionalOrTradeAssociation,
    /// Information or an opinion about an individual's membership of a trade
    /// union.
    TradeUnion,
    /// Information or an opinion about an individual's sexual orientation or
    /// practices.
    SexualOrientationOrPractices,
    /// Information or an opinion about an individual's criminal record.
    CriminalRecord,
    /// Health information about an individual.
    Health,
    /// Genetic information about an individual that is not otherwise health
    /// information.
    Genetic,
    /// Biometric information that is to be used for the purpose of automated
    /// biometric verification or biometric identification.
    BiometricForVerification,
    /// Biometric templates.
    BiometricTemplate,
}

impl fmt::Display for SensitiveKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::RacialOrEthnicOrigin => "RacialOrEthnicOrigin",
            Self::PoliticalOpinions => "PoliticalOpinions",
            Self::PoliticalAssociation => "PoliticalAssociation",
            Self::ReligiousBeliefs => "ReligiousBeliefs",
            Self::PhilosophicalBeliefs => "PhilosophicalBeliefs",
            Self::ProfessionalOrTradeAssociation => "ProfessionalOrTradeAssociation",
            Self::TradeUnion => "TradeUnion",
            Self::SexualOrientationOrPractices => "SexualOrientationOrPractices",
            Self::CriminalRecord => "CriminalRecord",
            Self::Health => "Health",
            Self::Genetic => "Genetic",
            Self::BiometricForVerification => "BiometricForVerification",
            Self::BiometricTemplate => "BiometricTemplate",
        })
    }
}

/// The ground for collecting sensitive information under APP 3.3 and APP 3.4.
// [spec:pgorm:def:app.category]
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SensitiveCollection {
    /// Collected with the individual's consent (APP 3.3(a)).
    Consent,
    /// Collected under a named APP 3.4 exception.
    Exception(String),
}

impl SensitiveCollection {
    /// Whether this is an `Exception` naming a blank string.
    pub fn is_empty_exception(&self) -> bool {
        match self {
            Self::Consent => false,
            Self::Exception(text) => check::is_blank(text),
        }
    }
}

impl fmt::Display for SensitiveCollection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Consent => f.write_str("Consent"),
            Self::Exception(text) => write!(f, "Exception({text:?})"),
        }
    }
}

/// Why personal information whose source is a third party is not collected
/// directly from the individual (APP 3.6).
// [spec:pgorm:def:app.category]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CollectedFrom {
    /// The individual consented to collection from someone other than
    /// themselves (APP 3.6(a)(i)).
    Consent,
    /// Required or authorised by or under an Australian law or a court or
    /// tribunal order (APP 3.6(a)(ii)).
    AuthorisedByLaw,
    /// It is unreasonable or impracticable to collect the information from the
    /// individual (APP 3.6(b)).
    Impracticable,
}

impl fmt::Display for CollectedFrom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Consent => "Consent",
            Self::AuthorisedByLaw => "AuthorisedByLaw",
            Self::Impracticable => "Impracticable",
        })
    }
}

/// The reason APP 11.2 does not require personal information to be destroyed
/// or de-identified.
// [spec:pgorm:def:app.hold]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum HoldReason {
    /// Required by or under an Australian law, or a court or tribunal order,
    /// to retain the information (APP 11.2(d)).
    RequiredByLaw,
    /// The information is contained in a Commonwealth record (APP 11.2(c)).
    CommonwealthRecord,
}

impl fmt::Display for HoldReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::RequiredByLaw => "RequiredByLaw",
            Self::CommonwealthRecord => "CommonwealthRecord",
        })
    }
}

/// A recipient's facts under the Australian Privacy Principles.
// [spec:pgorm:def:app.recipient]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecipientFacts {
    /// For each country other than `"AU"`, the APP 8 ground for disclosing to
    /// it. Empty for Australia-only recipients.
    #[serde(default)]
    pub overseas: BTreeMap<String, OverseasGround>,
}

impl RecipientFacts {
    /// Construct recipient facts from `(country, ground)` pairs, sorted by
    /// country code.
    pub fn from_pairs(pairs: &[(&str, OverseasGround)]) -> Self {
        let mut overseas = BTreeMap::new();
        for &(country, ground) in pairs {
            overseas.insert(country.to_owned(), ground);
        }
        Self { overseas }
    }
}

/// An activity's facts under the Australian Privacy Principles.
// [spec:pgorm:def:app.activity]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivityFacts {
    /// The APP 6 ground for using or disclosing personal information:
    /// required.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purpose: Option<Purpose>,
    /// Whether the activity uses or discloses personal information for direct
    /// marketing under APP 7: required.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direct_marketing: Option<bool>,
}

/// A personal category's facts under the Australian Privacy Principles.
// [spec:pgorm:def:app.category]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CategoryFacts {
    /// The s 6(1) sensitive information kind, when the category is sensitive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sensitive: Option<SensitiveKind>,
    /// The APP 3.3 / 3.4 ground for collecting sensitive information.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sensitive_collection: Option<SensitiveCollection>,
    /// The APP 3.6 ground for collecting from a third party rather than the
    /// individual.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collected_from: Option<CollectedFrom>,
}

impl CategoryFacts {
    /// The `Copy` summary of these facts read by [`check`]'s constant checks.
    pub fn check_facts(&self) -> CategoryCheckFacts {
        CategoryCheckFacts {
            sensitive: self.sensitive,
            has_sensitive_collection: self.sensitive_collection.is_some(),
            empty_sensitive_exception: self
                .sensitive_collection
                .as_ref()
                .is_some_and(SensitiveCollection::is_empty_exception),
            collected_from: self.collected_from,
        }
    }
}

/// The `Copy` view of a personal category's facts evaluated by [`check`]'s
/// constant checks at compile time and run time alike.
// [spec:pgorm:def:app.category]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CategoryCheckFacts {
    /// The s 6(1) sensitive information kind, when the category is sensitive.
    pub sensitive: Option<SensitiveKind>,
    /// Whether `sensitive_collection` was provided.
    pub has_sensitive_collection: bool,
    /// Whether `sensitive_collection` is an `Exception` with a blank message.
    pub empty_sensitive_exception: bool,
    /// The APP 3.6 ground for collecting from a third party.
    pub collected_from: Option<CollectedFrom>,
}

/// A hold's facts under the Australian Privacy Principles.
// [spec:pgorm:def:app.hold]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HoldFacts {
    /// The APP 11.2 reason the data is kept past erasure: required.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<HoldReason>,
}

/// A recipient's typed facts under [`Apps`], used by the derive's constant
/// checks.
// [spec:pgorm:def:app.recipient]
#[diagnostic::on_unimplemented(message = "`{Self}` declares no facts of the regime `Apps`")]
pub trait AppRecipient: declared::Recipient {
    /// Each non-Australian country disclosed to and its APP 8 ground.
    const OVERSEAS: &'static [(&'static str, OverseasGround)];
}

/// An activity's typed facts under [`Apps`], used by the derives' constant
/// checks.
// [spec:pgorm:def:app.activity]
#[diagnostic::on_unimplemented(message = "`{Self}` declares no facts of the regime `Apps`")]
pub trait AppActivity: declared::Activity {
    /// The activity's APP 6 purpose and APP 7 direct marketing facts.
    const FACTS: ActivityFacts;
}

/// A personal category's typed facts under [`Apps`], used by the derive's
/// constant checks.
// [spec:pgorm:def:app.category]
#[diagnostic::on_unimplemented(message = "`{Self}` declares no facts of the regime `Apps`")]
pub trait AppCategory: PersonalData {
    /// The category's check facts evaluated at compile time.
    const FACTS: CategoryCheckFacts;
}

/// A hold's typed facts under [`Apps`], used by the derive's constant checks.
// [spec:pgorm:def:app.hold]
#[diagnostic::on_unimplemented(message = "`{Self}` declares no facts of the regime `Apps`")]
pub trait AppHold: declared::Hold {
    /// The hold's APP 11.2 reason.
    const FACTS: HoldFacts;
}

/// A category's activities list walked in a constant by `app::Category`'s
/// derive to enforce APP 6.2(a) and APP 7.4 for sensitive information.
// [spec:pgorm:req:app.checks]
#[doc(hidden)]
pub trait AppActivities {
    /// The first activity resting on `Purpose::Expected(Relation::Related)`.
    const EXPECTED_RELATED: Option<&'static str>;
    /// The first `direct_marketing` activity whose gate is not `Gate::OptIn`.
    const UNCONSENTED_DIRECT_MARKETING: Option<&'static str>;
}

impl AppActivities for () {
    const EXPECTED_RELATED: Option<&'static str> = None;
    const UNCONSENTED_DIRECT_MARKETING: Option<&'static str> = None;
}

impl<A: AppActivity, T: AppActivities> AppActivities for (A, T) {
    const EXPECTED_RELATED: Option<&'static str> =
        if matches!(A::FACTS.purpose, Some(Purpose::Expected(Relation::Related))) {
            Some(<A as declared::Activity>::NAME)
        } else {
            T::EXPECTED_RELATED
        };

    const UNCONSENTED_DIRECT_MARKETING: Option<&'static str> =
        if matches!(A::FACTS.direct_marketing, Some(true))
            && !matches!(<A as declared::Activity>::GATE, Gate::OptIn)
        {
            Some(<A as declared::Activity>::NAME)
        } else {
            T::UNCONSENTED_DIRECT_MARKETING
        };
}

/// Deserialize `facts` for `declaration` and collect all refusal messages.
fn read<'a, T: Deserialize<'a>>(
    declaration: Declaration<'a>,
    facts: &'a str,
    checks: impl FnOnce(T) -> Vec<Refusal<'a>>,
) -> Vec<String> {
    match serde_json::from_str::<T>(facts) {
        Ok(facts) => checks(facts).iter().filter_map(Refusal::message).collect(),
        Err(error) => vec![format!(
            "the {} `{}`'s facts cannot be read: {error}",
            declaration.kind(),
            declaration.name()
        )],
    }
}

/// Deserialize a declaration's `app` facts when present and readable.
pub(crate) fn facts_of<'a, T: Deserialize<'a>>(facts: &'a declared::RegimeFacts) -> Option<T> {
    serde_json::from_str(facts.get(Apps::NAME)?).ok()
}

// [spec:pgorm:def:app.regime]
// [spec:pgorm:req:app.checks]
impl Regime for Apps {
    const NAME: &'static str = "app";

    fn refusals(declaration: Declaration<'_>, facts: &str) -> Vec<String> {
        let name = declaration.name();
        match declaration {
            Declaration::Recipient(recipient) => {
                match serde_json::from_str::<RecipientFacts>(facts) {
                    Ok(facts) => {
                        let countries: Vec<&str> =
                            recipient.countries().iter().map(String::as_str).collect();
                        let overseas: Vec<&str> =
                            facts.overseas.keys().map(String::as_str).collect();
                        let mut refusals = Vec::new();
                        for index in 0..overseas.len() {
                            if let Some(msg) =
                                check::overseas_entry(name, &countries, &overseas, index).message()
                            {
                                refusals.push(msg);
                            }
                        }
                        for &code in &countries {
                            if let Some(msg) =
                                check::overseas_country_covered(name, code, &overseas).message()
                            {
                                refusals.push(msg);
                            }
                        }
                        refusals
                    }
                    Err(error) => vec![format!(
                        "the recipient `{name}`'s facts cannot be read: {error}"
                    )],
                }
            }
            Declaration::Activity(activity) => read(declaration, facts, |facts: ActivityFacts| {
                vec![
                    check::purpose(name, &facts),
                    check::direct_marketing(name, &facts),
                    check::consent_gate(name, activity.gate(), &facts),
                    check::direct_marketing_gate(name, activity.gate(), &facts),
                ]
            }),
            Declaration::Category(category) => read(declaration, facts, |facts: CategoryFacts| {
                let is_third_party = matches!(category.source(), Source::ThirdParty(_));
                let expected_related = category.activities().iter().find(|activity| {
                    facts_of::<ActivityFacts>(activity.facts()).is_some_and(|af| {
                        matches!(af.purpose, Some(Purpose::Expected(Relation::Related)))
                    })
                });
                let unconsented_dm = category.activities().iter().find(|activity| {
                    facts_of::<ActivityFacts>(activity.facts())
                        .is_some_and(|af| af.direct_marketing == Some(true))
                        && activity.gate() != Gate::OptIn
                });
                let cf = facts.check_facts();
                vec![
                    check::sensitive_collection(name, &cf),
                    check::collected_from(name, is_third_party, &cf),
                    check::sensitive_expected_related(
                        name,
                        &cf,
                        expected_related.map(|activity| activity.name()),
                    ),
                    check::sensitive_direct_marketing(
                        name,
                        &cf,
                        unconsented_dm.map(|activity| activity.name()),
                    ),
                ]
            }),
            Declaration::Hold(_) => read(declaration, facts, |facts: HoldFacts| {
                vec![check::hold_reason(name, &facts)]
            }),
        }
    }

    fn check<R: Regimes, Cx: ScopeContext>(_: &Inventory<R, Cx>) -> Vec<String> {
        Vec::new()
    }
}
