//! CCPA/CPRA domain types and serializable facts structures.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Byte-wise equality of two string slices in `const` contexts.
pub(crate) const fn same_str(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut index = 0;
    while index < a.len() {
        if a[index] != b[index] {
            return false;
        }
        index += 1;
    }
    true
}

macro_rules! impl_named {
    ($ty:ident, [$( $variant:ident ),+ $(,)?]) => {
        impl $ty {
            /// Parse a variant from its identifier spelling as written in `#[ccpa(..)]`.
            pub const fn from_name(name: &str) -> Option<Self> {
                $(
                    if same_str(name, stringify!($variant)) {
                        return Some(Self::$variant);
                    }
                )+
                None
            }

            /// The variant's identifier spelling.
            pub const fn as_str(self) -> &'static str {
                match self {
                    $( Self::$variant => stringify!($variant), )+
                }
            }
        }
    };
}

/// A recipient's classification under California Civil Code §1798.140.
///
/// The core's recipient kind does not decide this: a processor is a service
/// provider or a contractor only under the written contract the Act requires.
// [spec:pgorm:def:ccpa.recipient]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum RecipientKind {
    /// A service provider as defined in §1798.140(ag).
    ServiceProvider,
    /// A contractor as defined in §1798.140(j).
    Contractor,
    /// A third party as defined in §1798.140(ai).
    ThirdParty,
}

impl_named!(RecipientKind, [ServiceProvider, Contractor, ThirdParty]);

impl RecipientKind {
    /// Human-readable description for disclosures.
    pub const fn label(self) -> &'static str {
        match self {
            Self::ServiceProvider => "service provider",
            Self::Contractor => "contractor",
            Self::ThirdParty => "third party",
        }
    }
}

impl fmt::Display for RecipientKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// A statutory business purpose under California Civil Code §1798.140(e).
// [spec:pgorm:def:ccpa.activity]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum BusinessPurpose {
    /// Auditing related to counting ad impressions, verifying positioning and
    /// quality of ad impressions, and auditing compliance.
    Auditing,
    /// Helping to ensure security and integrity.
    Security,
    /// Debugging to identify and repair errors that impair existing intended
    /// functionality.
    Debugging,
    /// Short-term, transient use, including nonpersonalized advertising shown
    /// as part of a consumer's current interaction.
    ShortTermTransient,
    /// Performing services on behalf of the business (maintaining accounts,
    /// customer service, processing orders, verifying information, etc.).
    PerformingServices,
    /// Providing advertising and marketing services, excluding cross-context
    /// behavioral advertising.
    AdvertisingAndMarketing,
    /// Undertaking internal research for technological development and
    /// demonstration.
    InternalResearch,
    /// Undertaking activities to verify or maintain the quality or safety of a
    /// service or device, and to improve, upgrade or enhance it.
    QualityAndSafety,
}

impl_named!(
    BusinessPurpose,
    [
        Auditing,
        Security,
        Debugging,
        ShortTermTransient,
        PerformingServices,
        AdvertisingAndMarketing,
        InternalResearch,
        QualityAndSafety,
    ]
);

impl fmt::Display for BusinessPurpose {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How California Civil Code §1798.121's right to limit sensitive personal
/// information reaches an activity.
// [spec:pgorm:def:ccpa.activity]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum SensitiveUse {
    /// Only the uses §1798.121(a) leaves a business after a consumer's limit
    /// request.
    Permitted,
    /// Processing without the purpose of inferring characteristics about a
    /// consumer (§1798.121(d)), which the right to limit does not reach.
    NotInferring,
    /// Any use beyond those permitted by §1798.121(a) that is subject to the
    /// consumer's right to limit.
    Beyond,
}

impl_named!(SensitiveUse, [Permitted, NotInferring, Beyond]);

impl fmt::Display for SensitiveUse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Whether an activity's automated decision is a significant decision under
/// the CPPA's automated decisionmaking technology regulations (11 CCR §7200+).
// [spec:pgorm:def:ccpa.activity]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum SignificantDecision {
    /// Credit, lending, or other financial services decision (11 CCR §7200).
    FinancialOrLending,
    /// Rental, leasing, or housing allocation decision (11 CCR §7200).
    Housing,
    /// Education enrollment or opportunity decision.
    Education,
    /// Employment or independent contracting decision.
    Employment,
    /// Healthcare services decision.
    Healthcare,
    /// Not a significant decision under the Agency's regulations.
    NotSignificant,
}

impl_named!(
    SignificantDecision,
    [
        FinancialOrLending,
        Housing,
        Education,
        Employment,
        Healthcare,
        NotSignificant,
    ]
);

impl SignificantDecision {
    /// Whether this classification represents a significant decision requiring
    /// an opt-out gate or human-reviewer appeal.
    pub const fn is_significant(self) -> bool {
        !matches!(self, Self::NotSignificant)
    }
}

impl fmt::Display for SignificantDecision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The statutory categories of personal information under California Civil Code
/// §1798.140(v)(1), subparagraphs (A) through (K).
// [spec:pgorm:def:ccpa.category]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum PersonalCategory {
    /// Subparagraph (A): identifiers (name, alias, postal address, email, IP, etc.).
    Identifiers,
    /// Subparagraph (B): personal information categories listed in Cal. Civ. Code
    /// §1798.80(e) (customer records).
    CustomerRecords,
    /// Subparagraph (C): characteristics of protected classifications under
    /// California or federal law.
    ProtectedClassifications,
    /// Subparagraph (D): commercial information (records of personal property,
    /// products or services purchased, purchasing histories or tendencies).
    Commercial,
    /// Subparagraph (E): biometric information.
    Biometric,
    /// Subparagraph (F): internet or other electronic network activity information.
    InternetActivity,
    /// Subparagraph (G): geolocation data.
    Geolocation,
    /// Subparagraph (H): audio, electronic, visual, thermal, olfactory or similar
    /// information.
    Sensory,
    /// Subparagraph (I): professional or employment-related information.
    Professional,
    /// Subparagraph (J): non-public education information (20 U.S.C. §1232g).
    Education,
    /// Subparagraph (K): inferences drawn from any of the information above to
    /// create a profile about a consumer.
    Inferences,
}

impl_named!(
    PersonalCategory,
    [
        Identifiers,
        CustomerRecords,
        ProtectedClassifications,
        Commercial,
        Biometric,
        InternetActivity,
        Geolocation,
        Sensory,
        Professional,
        Education,
        Inferences,
    ]
);

const CATEGORY_META: [(&str, &str); 11] = [
    ("§1798.140(v)(1)(A)", "Identifiers"),
    ("§1798.140(v)(1)(B)", "Customer records"),
    ("§1798.140(v)(1)(C)", "Protected classifications"),
    ("§1798.140(v)(1)(D)", "Commercial information"),
    ("§1798.140(v)(1)(E)", "Biometric information"),
    (
        "§1798.140(v)(1)(F)",
        "Internet or other electronic network activity",
    ),
    ("§1798.140(v)(1)(G)", "Geolocation data"),
    ("§1798.140(v)(1)(H)", "Sensory data"),
    (
        "§1798.140(v)(1)(I)",
        "Professional or employment-related information",
    ),
    ("§1798.140(v)(1)(J)", "Education information"),
    ("§1798.140(v)(1)(K)", "Inferences"),
];

impl PersonalCategory {
    /// The statutory citation in §1798.140(v)(1).
    pub const fn subparagraph(self) -> &'static str {
        CATEGORY_META[self as usize].0
    }

    /// The statutory category term as displayed in disclosures.
    pub const fn term(self) -> &'static str {
        CATEGORY_META[self as usize].1
    }
}

impl fmt::Display for PersonalCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.term(), self.subparagraph())
    }
}

/// The kinds of sensitive personal information under California Civil Code
/// §1798.140(ae) (subparagraph (L) of §1798.140(v)(1)).
// [spec:pgorm:def:ccpa.category]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum SensitiveKind {
    /// Social security, driver's license, state identification card, or
    /// passport number.
    GovernmentIdentifier,
    /// Account log-in, financial account, debit card, or credit card number in
    /// combination with any required security or access code, password, or
    /// credentials allowing access to an account.
    AccountCredentials,
    /// Precise geolocation within a radius of 1,850 feet (§1798.140(w)).
    PreciseGeolocation,
    /// Racial or ethnic origin.
    RacialOrEthnicOrigin,
    /// Citizenship or immigration status.
    CitizenshipOrImmigrationStatus,
    /// Religious or philosophical beliefs.
    ReligiousOrPhilosophicalBeliefs,
    /// Union membership.
    UnionMembership,
    /// Contents of a consumer's mail, email, and text messages unless the
    /// business is the intended recipient of the communication.
    CommunicationContents,
    /// Genetic data.
    Genetic,
    /// Neural data.
    Neural,
    /// Biometric information processed for the purpose of uniquely identifying
    /// a consumer.
    Biometric,
    /// Personal information collected and analyzed concerning a consumer's
    /// health.
    Health,
    /// Personal information collected and analyzed concerning a consumer's sex
    /// life or sexual orientation.
    SexLifeOrOrientation,
}

impl_named!(
    SensitiveKind,
    [
        GovernmentIdentifier,
        AccountCredentials,
        PreciseGeolocation,
        RacialOrEthnicOrigin,
        CitizenshipOrImmigrationStatus,
        ReligiousOrPhilosophicalBeliefs,
        UnionMembership,
        CommunicationContents,
        Genetic,
        Neural,
        Biometric,
        Health,
        SexLifeOrOrientation,
    ]
);

impl fmt::Display for SensitiveKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A statutory exception to a consumer's right to delete under California
/// Civil Code §1798.105(d)(1)–(8).
// [spec:pgorm:def:ccpa.hold]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum DeletionException {
    /// Paragraph (1): complete the transaction, provide a reasonably
    /// anticipated good or service, or perform a contract with the consumer.
    Transaction,
    /// Paragraph (2): help to ensure security and integrity.
    Security,
    /// Paragraph (3): debug to identify and repair errors that impair existing
    /// intended functionality.
    Debugging,
    /// Paragraph (4): exercise free speech or another right provided for by law.
    FreeSpeech,
    /// Paragraph (5): comply with the California Electronic Communications
    /// Privacy Act.
    CalEcpa,
    /// Paragraph (6): engage in public or peer-reviewed scientific, historical,
    /// or statistical research in the public interest.
    Research,
    /// Paragraph (7): enable solely internal uses reasonably aligned with the
    /// consumer's expectations and compatible with the context.
    InternalUses,
    /// Paragraph (8): comply with a legal obligation.
    LegalObligation,
}

impl_named!(
    DeletionException,
    [
        Transaction,
        Security,
        Debugging,
        FreeSpeech,
        CalEcpa,
        Research,
        InternalUses,
        LegalObligation,
    ]
);

const EXCEPTION_PARAGRAPHS: [&str; 8] = [
    "§1798.105(d)(1)",
    "§1798.105(d)(2)",
    "§1798.105(d)(3)",
    "§1798.105(d)(4)",
    "§1798.105(d)(5)",
    "§1798.105(d)(6)",
    "§1798.105(d)(7)",
    "§1798.105(d)(8)",
];

impl DeletionException {
    /// The statutory citation in §1798.105(d).
    pub const fn paragraph(self) -> &'static str {
        EXCEPTION_PARAGRAPHS[self as usize]
    }
}

impl fmt::Display for DeletionException {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.as_str(), self.paragraph())
    }
}

/// A recipient's typed CCPA facts, evaluated as a constant by `ccpa::Recipient`.
// [spec:pgorm:def:ccpa.recipient]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct RecipientFacts<'a> {
    /// Its CCPA kind as written: `ServiceProvider`, `Contractor` or `ThirdParty`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<&'a str>,
}

/// An activity's typed CCPA facts, evaluated as a constant by `ccpa::Activity`.
// [spec:pgorm:def:ccpa.activity]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ActivityFacts<'a> {
    /// The §1798.140 business purposes the activity serves, as written.
    pub business_purposes: &'a [&'a str],
    /// The commercial purposes the activity serves, each described.
    pub commercial_purposes: &'a [&'a str],
    /// Whether the activity sells personal information (§1798.140(ad)).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sold: Option<bool>,
    /// Whether the activity shares personal information for cross-context
    /// behavioral advertising (§1798.140(ah)).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shared: Option<bool>,
    /// How §1798.121's right to limit reaches sensitive personal information
    /// processed by this activity: `Permitted`, `NotInferring` or `Beyond`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sensitive_use: Option<&'a str>,
    /// Each core `automated_decisions` entry paired with its CCPA
    /// significant-decision classification.
    pub significant_decisions: &'a [(&'a str, &'a str)],
    /// Whether a consumer may appeal a significant automated decision to a
    /// human reviewer.
    pub appeal: bool,
}

/// A personal category's typed CCPA facts, evaluated as a constant by
/// `ccpa::Category`.
// [spec:pgorm:def:ccpa.category]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct CategoryFacts<'a> {
    /// The §1798.140(v)(1)(A)–(K) category term, as written.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<&'a str>,
    /// The §1798.140(ae) sensitive personal information kind, if sensitive.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sensitive: Option<&'a str>,
    /// The criteria by which retention is determined (§1798.100(a)(3)), for a
    /// category retained until erasure.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retention_criteria: Option<&'a str>,
}

/// A hold's typed CCPA facts, evaluated as a constant by `ccpa::Hold`.
// [spec:pgorm:def:ccpa.hold]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct HoldFacts<'a> {
    /// The §1798.105(d)(1)–(8) deletion exception the hold rests on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exception: Option<&'a str>,
}

/// Deserialized recipient facts for run-time validation and disclosures.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OwnedRecipientFacts {
    #[serde(default)]
    pub(crate) kind: Option<String>,
}

impl OwnedRecipientFacts {
    pub(crate) fn borrowed(&self) -> RecipientFacts<'_> {
        RecipientFacts {
            kind: self.kind.as_deref(),
        }
    }
}

/// Deserialized activity facts for run-time validation and disclosures.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OwnedActivityFacts {
    #[serde(default)]
    pub(crate) business_purposes: Vec<String>,
    #[serde(default)]
    pub(crate) commercial_purposes: Vec<String>,
    #[serde(default)]
    pub(crate) sold: Option<bool>,
    #[serde(default)]
    pub(crate) shared: Option<bool>,
    #[serde(default)]
    pub(crate) sensitive_use: Option<String>,
    #[serde(default)]
    pub(crate) significant_decisions: Vec<(String, String)>,
    #[serde(default)]
    pub(crate) appeal: bool,
}

/// Deserialized category facts for run-time validation and disclosures.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OwnedCategoryFacts {
    #[serde(default)]
    pub(crate) category: Option<String>,
    #[serde(default)]
    pub(crate) sensitive: Option<String>,
    #[serde(default)]
    pub(crate) retention_criteria: Option<String>,
}

impl OwnedCategoryFacts {
    pub(crate) fn borrowed(&self) -> CategoryFacts<'_> {
        CategoryFacts {
            category: self.category.as_deref(),
            sensitive: self.sensitive.as_deref(),
            retention_criteria: self.retention_criteria.as_deref(),
        }
    }
}

/// Deserialized hold facts for run-time validation.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OwnedHoldFacts {
    #[serde(default)]
    pub(crate) exception: Option<String>,
}

impl OwnedHoldFacts {
    pub(crate) fn borrowed(&self) -> HoldFacts<'_> {
        HoldFacts {
            exception: self.exception.as_deref(),
        }
    }
}
