//! Integration tests for `pgorm-ccpa`: regime registration, all statutory
//! enumerations, compile-time and run-time refusals, `Disclosures` (JSON and
//! Markdown), pseudonymisation reporting, multi-regime coexistence, and
//! trybuild compile-fail snapshots.

use std::fmt::Debug;

use pgorm::personal::check::Refusal;
use pgorm::personal::{
    ActivityDef, CategoryDef, Declaration, Erase, FunctionSecurity, Gate, HoldDef, Inventory,
    InventoryBuilder, Link, Period, PersonalError, RecipientDef,
    RecipientKind as CoreRecipientKind, Regime, RegimeFacts, Regimes, ReportOfInventory, Retain,
    SubjectDef, Under,
};
use pgorm::pgorm_query::{ColumnType, Name, TableName};
use pgorm::{ColumnTypeExt, Error, TableColumn, TableShape};
use pgorm_ccpa::{
    ActivityFacts, BusinessPurpose, CategoryFacts, Ccpa, DeletionException, Disclosures, HoldFacts,
    PersonalCategory, RecipientFacts, RecipientKind, SensitiveKind, SensitiveUse,
    SignificantDecision, check,
};

fn same<T: PartialEq + Debug>(what: &str, seen: T, expected: T) -> Result<(), String> {
    match seen == expected {
        true => Ok(()),
        false => Err(format!("{what}: {seen:?}, expected {expected:?}")),
    }
}

fn ccpa_facts(json: &str) -> RegimeFacts {
    RegimeFacts::new().with("ccpa", json)
}

fn table(name: &str) -> TableName {
    TableName::Table(Name::runtime(name))
}

fn snapshot_messages() -> String {
    let mut text = String::new();
    for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/compile-fail"))
        .expect("compile-fail directory")
    {
        let path = entry.expect("fixture entry").path();
        if path.extension().is_some_and(|ext| ext == "stderr") {
            text.push_str(&std::fs::read_to_string(&path).expect("stderr snapshot"));
        }
    }
    text
}

fn refused<R: Regimes>(builder: InventoryBuilder<R>) -> Vec<String> {
    match builder.build() {
        Ok(_) => Vec::new(),
        Err(Error::Personal(PersonalError::Declaration(refusals))) => refusals,
        Err(other) => vec![other.to_string()],
    }
}

fn consumer_shape(personal: Vec<(&str, CategoryDef)>) -> TableShape {
    let mut columns = vec![
        TableColumn::new(
            "id",
            ColumnType::BigInteger
                .def()
                .subject(SubjectDef::new("consumer", ColumnType::BigInteger)),
        ),
        TableColumn::new("created_at", ColumnType::TimestampWithTimeZone.def()),
    ];
    for (name, category) in personal {
        columns.push(TableColumn::new(
            name,
            ColumnType::Text
                .def()
                .nullable()
                .personal(category, Link::Row),
        ));
    }
    TableShape::new(table("consumer"), columns)
        .and_then(|shape| shape.with_primary_key(&["id"]))
        .expect("consumer shape")
}

mod domain {
    use pgorm::ValueType;
    use pgorm::personal::*;
    use pgorm_ccpa as ccpa;

    #[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Subject)]
    #[pgorm(subject(name = "consumer", label = "Consumers"))]
    pub struct ConsumerId(pub i64);

    #[derive(Recipient, ccpa::Recipient)]
    #[pgorm(label = "Cloud host", kind = Processor, countries = ["US"])]
    #[ccpa(kind = ServiceProvider)]
    pub struct CloudHost;

    #[derive(Recipient, ccpa::Recipient)]
    #[pgorm(label = "Fraud vendor", kind = Processor, countries = ["US"])]
    #[ccpa(kind = Contractor)]
    pub struct FraudVendor;

    #[derive(Recipient, ccpa::Recipient)]
    #[pgorm(label = "Ad network", kind = ThirdParty, countries = ["US"])]
    #[ccpa(kind = ThirdParty)]
    pub struct AdNetwork;

    #[derive(Activity, ccpa::Activity)]
    #[pgorm(
        label = "Account service",
        purposes = ["operating accounts"],
        recipients = (CloudHost,),
        gate = none,
        automated_decisions = ["spam check"],
    )]
    #[ccpa(
        business_purposes = [PerformingServices, Security],
        sold = false,
        shared = false,
        sensitive_use = Permitted,
        significant_decisions = [("spam check", NotSignificant)],
    )]
    pub struct AccountService;

    #[derive(Activity, ccpa::Activity)]
    #[pgorm(
        label = "Ad targeting",
        purposes = ["advertising"],
        recipients = (AdNetwork,),
        gate = opt_out,
        automated_decisions = ["credit prequalification"],
    )]
    #[ccpa(
        business_purposes = [AdvertisingAndMarketing],
        commercial_purposes = ["monetising audience segments"],
        sold = true,
        shared = true,
        sensitive_use = Beyond,
        significant_decisions = [("credit prequalification", FinancialOrLending)],
    )]
    pub struct AdTargeting;

    #[derive(Activity, ccpa::Activity)]
    #[pgorm(
        label = "Recruiting",
        purposes = ["evaluating candidates"],
        recipients = (FraudVendor,),
        gate = none,
        automated_decisions = ["candidate screening"],
    )]
    #[ccpa(
        commercial_purposes = ["matching applicants to roles"],
        sold = false,
        shared = false,
        sensitive_use = NotInferring,
        significant_decisions = [("candidate screening", Employment)],
        appeal,
    )]
    pub struct Recruiting;

    #[derive(Activity, ccpa::Activity)]
    #[pgorm(
        label = "Clinical triage",
        purposes = ["routing care requests"],
        recipients = (CloudHost,),
        gate = opt_in,
        automated_decisions = ["care priority"],
    )]
    #[ccpa(
        business_purposes = [PerformingServices],
        sold = false,
        shared = false,
        sensitive_use = Permitted,
        significant_decisions = [("care priority", Healthcare)],
        appeal,
    )]
    pub struct ClinicalTriage;

    #[derive(Hold, ccpa::Hold)]
    #[pgorm(label = "Legal records")]
    #[ccpa(exception = LegalObligation)]
    pub struct LegalRecords;

    #[derive(Hold, ccpa::Hold)]
    #[pgorm(label = "Security logs")]
    #[ccpa(exception = Security)]
    pub struct SecurityLogs;

    #[derive(PersonalData, ccpa::Category)]
    #[pgorm(
        label = "Account email",
        activity = (AccountService, AdTargeting),
        retain = until_erasure,
        erase = pseudonymise,
    )]
    #[ccpa(
        category = Identifiers,
        retention_criteria = "while the consumer maintains an active account",
    )]
    pub struct AccountEmail;

    #[derive(PersonalData, ccpa::Category)]
    #[pgorm(
        label = "Health notes",
        activity = (AccountService, ClinicalTriage, AdTargeting),
        retain(for = years(6), from = created_at),
        erase = null,
        hold = LegalRecords,
        source = third_party("Clinic partner"),
    )]
    #[ccpa(category = CustomerRecords, sensitive = Health)]
    pub struct HealthNotes;

    #[derive(PersonalData, ccpa::Category)]
    #[pgorm(
        label = "Applicant profile",
        activity = Recruiting,
        retain(for = months(18), from = created_at),
        erase = null,
        source = derived,
    )]
    #[ccpa(category = Professional, sensitive = GovernmentIdentifier)]
    pub struct ApplicantProfile;

    #[derive(ClassifiedData)]
    #[pgorm(label = "Internal secret", retain = until_deleted, erase = null)]
    pub struct InternalSecret;
}

mod consumer_entity {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "consumer")]
    pub struct Model {
        #[pgorm(primary_key, auto_increment = false)]
        pub id: super::domain::ConsumerId,
        #[pgorm(personal = super::domain::AccountEmail)]
        pub email: Option<String>,
        #[pgorm(personal = super::domain::HealthNotes)]
        pub health_notes: Option<String>,
        #[pgorm(personal = super::domain::ApplicantProfile)]
        pub applicant_profile: Option<String>,
        #[pgorm(classified = super::domain::InternalSecret)]
        pub internal_token: Option<String>,
        pub created_at: DateTimeWithTimeZone,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

/// A minimal second regime for multi-regime coexistence tests.
struct Audit;

impl Regime for Audit {
    const NAME: &'static str = "audit";

    fn refusals(declaration: Declaration<'_>, facts: &str) -> Vec<String> {
        match facts {
            r#"{"audited":true}"# => Vec::new(),
            _ => vec![format!(
                "the {} `{}` is not audited",
                declaration.kind(),
                declaration.name(),
            )],
        }
    }

    fn check<R: Regimes, Cx: pgorm::ScopeContext>(_: &Inventory<R, Cx>) -> Vec<String> {
        Vec::new()
    }
}

macro_rules! impl_audit {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl Under<Audit> for $ty {
                fn facts() -> String {
                    r#"{"audited":true}"#.to_owned()
                }
            }
        )+
    };
}

impl_audit!(
    domain::CloudHost,
    domain::FraudVendor,
    domain::AdNetwork,
    domain::AccountService,
    domain::AdTargeting,
    domain::Recruiting,
    domain::ClinicalTriage,
    domain::LegalRecords,
    domain::SecurityLogs,
    domain::AccountEmail,
    domain::HealthNotes,
    domain::ApplicantProfile,
);

// [spec:pgorm:def:ccpa.recipient/test] all three §1798.140 recipient kinds round-trip by name and label
// [spec:pgorm:def:ccpa.activity/test]  all eight business purposes, three sensitive uses and six significant-decision kinds round-trip
// [spec:pgorm:def:ccpa.category/test]  all eleven §1798.140(v)(1)(A)-(K) categories and thirteen §1798.140(ae) sensitive kinds round-trip
// [spec:pgorm:def:ccpa.hold/test]      all eight §1798.105(d)(1)-(8) deletion exceptions round-trip with citations
#[test]
fn all_statutory_enums_round_trip() -> Result<(), String> {
    struct RoundTripped {
        recipient_kinds: Vec<(Option<RecipientKind>, &'static str, String)>,
        unknown_recipient: Option<RecipientKind>,
        business_purposes: Vec<(Option<BusinessPurpose>, String)>,
        sensitive_uses: Vec<(Option<SensitiveUse>, String)>,
        decisions: Vec<(Option<SignificantDecision>, bool, String)>,
        categories: Vec<(Option<PersonalCategory>, &'static str, bool)>,
        sensitive_kinds: Vec<(Option<SensitiveKind>, String)>,
        exceptions: Vec<(Option<DeletionException>, &'static str, bool)>,
    }
    fn round_tripped() -> RoundTripped {
        RoundTripped {
            recipient_kinds: [
                ("ServiceProvider", RecipientKind::ServiceProvider),
                ("Contractor", RecipientKind::Contractor),
                ("ThirdParty", RecipientKind::ThirdParty),
            ]
            .into_iter()
            .map(|(name, variant)| {
                (
                    RecipientKind::from_name(name),
                    variant.as_str(),
                    variant.to_string(),
                )
            })
            .collect(),
            unknown_recipient: RecipientKind::from_name("Processor"),
            business_purposes: [
                ("Auditing", BusinessPurpose::Auditing),
                ("Security", BusinessPurpose::Security),
                ("Debugging", BusinessPurpose::Debugging),
                ("ShortTermTransient", BusinessPurpose::ShortTermTransient),
                ("PerformingServices", BusinessPurpose::PerformingServices),
                (
                    "AdvertisingAndMarketing",
                    BusinessPurpose::AdvertisingAndMarketing,
                ),
                ("InternalResearch", BusinessPurpose::InternalResearch),
                ("QualityAndSafety", BusinessPurpose::QualityAndSafety),
            ]
            .into_iter()
            .map(|(name, variant)| (BusinessPurpose::from_name(name), variant.to_string()))
            .collect(),
            sensitive_uses: [
                ("Permitted", SensitiveUse::Permitted),
                ("NotInferring", SensitiveUse::NotInferring),
                ("Beyond", SensitiveUse::Beyond),
            ]
            .into_iter()
            .map(|(name, variant)| (SensitiveUse::from_name(name), variant.to_string()))
            .collect(),
            decisions: [
                (
                    "FinancialOrLending",
                    SignificantDecision::FinancialOrLending,
                ),
                ("Housing", SignificantDecision::Housing),
                ("Education", SignificantDecision::Education),
                ("Employment", SignificantDecision::Employment),
                ("Healthcare", SignificantDecision::Healthcare),
                ("NotSignificant", SignificantDecision::NotSignificant),
            ]
            .into_iter()
            .map(|(name, variant)| {
                (
                    SignificantDecision::from_name(name),
                    variant.is_significant(),
                    variant.to_string(),
                )
            })
            .collect(),
            categories: [
                ("Identifiers", PersonalCategory::Identifiers),
                ("CustomerRecords", PersonalCategory::CustomerRecords),
                (
                    "ProtectedClassifications",
                    PersonalCategory::ProtectedClassifications,
                ),
                ("Commercial", PersonalCategory::Commercial),
                ("Biometric", PersonalCategory::Biometric),
                ("InternetActivity", PersonalCategory::InternetActivity),
                ("Geolocation", PersonalCategory::Geolocation),
                ("Sensory", PersonalCategory::Sensory),
                ("Professional", PersonalCategory::Professional),
                ("Education", PersonalCategory::Education),
                ("Inferences", PersonalCategory::Inferences),
            ]
            .into_iter()
            .map(|(name, variant)| {
                (
                    PersonalCategory::from_name(name),
                    variant.subparagraph(),
                    variant.to_string().contains(variant.subparagraph()),
                )
            })
            .collect(),
            sensitive_kinds: [
                ("GovernmentIdentifier", SensitiveKind::GovernmentIdentifier),
                ("AccountCredentials", SensitiveKind::AccountCredentials),
                ("PreciseGeolocation", SensitiveKind::PreciseGeolocation),
                ("RacialOrEthnicOrigin", SensitiveKind::RacialOrEthnicOrigin),
                (
                    "CitizenshipOrImmigrationStatus",
                    SensitiveKind::CitizenshipOrImmigrationStatus,
                ),
                (
                    "ReligiousOrPhilosophicalBeliefs",
                    SensitiveKind::ReligiousOrPhilosophicalBeliefs,
                ),
                ("UnionMembership", SensitiveKind::UnionMembership),
                (
                    "CommunicationContents",
                    SensitiveKind::CommunicationContents,
                ),
                ("Genetic", SensitiveKind::Genetic),
                ("Neural", SensitiveKind::Neural),
                ("Biometric", SensitiveKind::Biometric),
                ("Health", SensitiveKind::Health),
                ("SexLifeOrOrientation", SensitiveKind::SexLifeOrOrientation),
            ]
            .into_iter()
            .map(|(name, variant)| (SensitiveKind::from_name(name), variant.to_string()))
            .collect(),
            exceptions: [
                ("Transaction", DeletionException::Transaction),
                ("Security", DeletionException::Security),
                ("Debugging", DeletionException::Debugging),
                ("FreeSpeech", DeletionException::FreeSpeech),
                ("CalEcpa", DeletionException::CalEcpa),
                ("Research", DeletionException::Research),
                ("InternalUses", DeletionException::InternalUses),
                ("LegalObligation", DeletionException::LegalObligation),
            ]
            .into_iter()
            .map(|(name, variant)| {
                (
                    DeletionException::from_name(name),
                    variant.paragraph(),
                    variant.to_string().contains(variant.paragraph()),
                )
            })
            .collect(),
        }
    }
    fn matches_statute(
        RoundTripped {
            recipient_kinds,
            unknown_recipient,
            business_purposes,
            sensitive_uses,
            decisions,
            categories,
            sensitive_kinds,
            exceptions,
        }: RoundTripped,
    ) -> Result<(), String> {
        same(
            "recipient kinds",
            recipient_kinds,
            vec![
                (
                    Some(RecipientKind::ServiceProvider),
                    "ServiceProvider",
                    "service provider".to_owned(),
                ),
                (
                    Some(RecipientKind::Contractor),
                    "Contractor",
                    "contractor".to_owned(),
                ),
                (
                    Some(RecipientKind::ThirdParty),
                    "ThirdParty",
                    "third party".to_owned(),
                ),
            ],
        )?;
        same("unknown recipient kind", unknown_recipient, None)?;
        same(
            "business purposes",
            business_purposes,
            vec![
                (Some(BusinessPurpose::Auditing), "Auditing".to_owned()),
                (Some(BusinessPurpose::Security), "Security".to_owned()),
                (Some(BusinessPurpose::Debugging), "Debugging".to_owned()),
                (
                    Some(BusinessPurpose::ShortTermTransient),
                    "ShortTermTransient".to_owned(),
                ),
                (
                    Some(BusinessPurpose::PerformingServices),
                    "PerformingServices".to_owned(),
                ),
                (
                    Some(BusinessPurpose::AdvertisingAndMarketing),
                    "AdvertisingAndMarketing".to_owned(),
                ),
                (
                    Some(BusinessPurpose::InternalResearch),
                    "InternalResearch".to_owned(),
                ),
                (
                    Some(BusinessPurpose::QualityAndSafety),
                    "QualityAndSafety".to_owned(),
                ),
            ],
        )?;
        same(
            "sensitive uses",
            sensitive_uses,
            vec![
                (Some(SensitiveUse::Permitted), "Permitted".to_owned()),
                (Some(SensitiveUse::NotInferring), "NotInferring".to_owned()),
                (Some(SensitiveUse::Beyond), "Beyond".to_owned()),
            ],
        )?;
        same(
            "significant decisions",
            decisions,
            vec![
                (
                    Some(SignificantDecision::FinancialOrLending),
                    true,
                    "FinancialOrLending".to_owned(),
                ),
                (
                    Some(SignificantDecision::Housing),
                    true,
                    "Housing".to_owned(),
                ),
                (
                    Some(SignificantDecision::Education),
                    true,
                    "Education".to_owned(),
                ),
                (
                    Some(SignificantDecision::Employment),
                    true,
                    "Employment".to_owned(),
                ),
                (
                    Some(SignificantDecision::Healthcare),
                    true,
                    "Healthcare".to_owned(),
                ),
                (
                    Some(SignificantDecision::NotSignificant),
                    false,
                    "NotSignificant".to_owned(),
                ),
            ],
        )?;
        same(
            "personal categories",
            categories,
            vec![
                (
                    Some(PersonalCategory::Identifiers),
                    "§1798.140(v)(1)(A)",
                    true,
                ),
                (
                    Some(PersonalCategory::CustomerRecords),
                    "§1798.140(v)(1)(B)",
                    true,
                ),
                (
                    Some(PersonalCategory::ProtectedClassifications),
                    "§1798.140(v)(1)(C)",
                    true,
                ),
                (
                    Some(PersonalCategory::Commercial),
                    "§1798.140(v)(1)(D)",
                    true,
                ),
                (
                    Some(PersonalCategory::Biometric),
                    "§1798.140(v)(1)(E)",
                    true,
                ),
                (
                    Some(PersonalCategory::InternetActivity),
                    "§1798.140(v)(1)(F)",
                    true,
                ),
                (
                    Some(PersonalCategory::Geolocation),
                    "§1798.140(v)(1)(G)",
                    true,
                ),
                (Some(PersonalCategory::Sensory), "§1798.140(v)(1)(H)", true),
                (
                    Some(PersonalCategory::Professional),
                    "§1798.140(v)(1)(I)",
                    true,
                ),
                (
                    Some(PersonalCategory::Education),
                    "§1798.140(v)(1)(J)",
                    true,
                ),
                (
                    Some(PersonalCategory::Inferences),
                    "§1798.140(v)(1)(K)",
                    true,
                ),
            ],
        )?;
        same(
            "sensitive kinds",
            sensitive_kinds,
            vec![
                (
                    Some(SensitiveKind::GovernmentIdentifier),
                    "GovernmentIdentifier".to_owned(),
                ),
                (
                    Some(SensitiveKind::AccountCredentials),
                    "AccountCredentials".to_owned(),
                ),
                (
                    Some(SensitiveKind::PreciseGeolocation),
                    "PreciseGeolocation".to_owned(),
                ),
                (
                    Some(SensitiveKind::RacialOrEthnicOrigin),
                    "RacialOrEthnicOrigin".to_owned(),
                ),
                (
                    Some(SensitiveKind::CitizenshipOrImmigrationStatus),
                    "CitizenshipOrImmigrationStatus".to_owned(),
                ),
                (
                    Some(SensitiveKind::ReligiousOrPhilosophicalBeliefs),
                    "ReligiousOrPhilosophicalBeliefs".to_owned(),
                ),
                (
                    Some(SensitiveKind::UnionMembership),
                    "UnionMembership".to_owned(),
                ),
                (
                    Some(SensitiveKind::CommunicationContents),
                    "CommunicationContents".to_owned(),
                ),
                (Some(SensitiveKind::Genetic), "Genetic".to_owned()),
                (Some(SensitiveKind::Neural), "Neural".to_owned()),
                (Some(SensitiveKind::Biometric), "Biometric".to_owned()),
                (Some(SensitiveKind::Health), "Health".to_owned()),
                (
                    Some(SensitiveKind::SexLifeOrOrientation),
                    "SexLifeOrOrientation".to_owned(),
                ),
            ],
        )?;
        same(
            "deletion exceptions",
            exceptions,
            vec![
                (
                    Some(DeletionException::Transaction),
                    "§1798.105(d)(1)",
                    true,
                ),
                (Some(DeletionException::Security), "§1798.105(d)(2)", true),
                (Some(DeletionException::Debugging), "§1798.105(d)(3)", true),
                (Some(DeletionException::FreeSpeech), "§1798.105(d)(4)", true),
                (Some(DeletionException::CalEcpa), "§1798.105(d)(5)", true),
                (Some(DeletionException::Research), "§1798.105(d)(6)", true),
                (
                    Some(DeletionException::InternalUses),
                    "§1798.105(d)(7)",
                    true,
                ),
                (
                    Some(DeletionException::LegalObligation),
                    "§1798.105(d)(8)",
                    true,
                ),
            ],
        )
    }
    matches_statute(round_tripped())
}

// [spec:pgorm:req:ccpa.checks/test]    check functions evaluate as constants for valid and invalid facts
#[test]
fn checks_evaluate_as_constants() -> Result<(), String> {
    struct Evaluated {
        no_kind: bool,
        valid_kind: bool,
        ungated_sale: bool,
        gated_sale: bool,
        no_criteria: bool,
        no_exception: bool,
    }
    fn evaluated() -> Evaluated {
        const NO_KIND: Refusal<'static> =
            check::recipient_kind("host", &RecipientFacts { kind: None });
        const VALID_KIND: Refusal<'static> = check::recipient_kind(
            "host",
            &RecipientFacts {
                kind: Some("ServiceProvider"),
            },
        );
        const UNGATED_SALE: Refusal<'static> = check::sale_or_sharing_gate(
            "ads",
            Gate::None,
            &ActivityFacts {
                business_purposes: &["AdvertisingAndMarketing"],
                commercial_purposes: &[],
                sold: Some(true),
                shared: Some(false),
                sensitive_use: None,
                significant_decisions: &[],
                appeal: false,
            },
        );
        const GATED_SALE: Refusal<'static> = check::sale_or_sharing_gate(
            "ads",
            Gate::OptOut,
            &ActivityFacts {
                business_purposes: &["AdvertisingAndMarketing"],
                commercial_purposes: &[],
                sold: Some(true),
                shared: Some(false),
                sensitive_use: None,
                significant_decisions: &[],
                appeal: false,
            },
        );
        const NO_CRITERIA: Refusal<'static> = check::retention_criteria(
            "email",
            false,
            &CategoryFacts {
                category: Some("Identifiers"),
                sensitive: None,
                retention_criteria: None,
            },
        );
        const NO_EXCEPTION: Refusal<'static> =
            check::deletion_exception("tax", &HoldFacts { exception: None });
        Evaluated {
            no_kind: NO_KIND.is_refused(),
            valid_kind: VALID_KIND.is_refused(),
            ungated_sale: UNGATED_SALE.is_refused(),
            gated_sale: GATED_SALE.is_refused(),
            no_criteria: NO_CRITERIA.is_refused(),
            no_exception: NO_EXCEPTION.is_refused(),
        }
    }
    fn as_constants(
        Evaluated {
            no_kind,
            valid_kind,
            ungated_sale,
            gated_sale,
            no_criteria,
            no_exception,
        }: Evaluated,
    ) -> Result<(), String> {
        same("missing kind refused", no_kind, true)?;
        same("valid kind accepted", valid_kind, false)?;
        same("ungated sale refused", ungated_sale, true)?;
        same("gated sale accepted", gated_sale, false)?;
        same("missing retention criteria refused", no_criteria, true)?;
        same("missing hold exception refused", no_exception, true)
    }
    as_constants(evaluated())
}

// [spec:pgorm:req:ccpa.checks/test]    run-time Ccpa::refusals and Inventory::build refuse every invalid declaration in the exact words of the compile-fail snapshots
#[test]
fn runtime_refusals_match_compile_fail_snapshots() -> Result<(), String> {
    struct Checked {
        cases: Vec<(&'static str, Vec<String>, &'static str)>,
        snapshots: String,
        bad_json: Vec<String>,
    }
    fn checked() -> Checked {
        let valid_recipient = RecipientDef::new("host", CoreRecipientKind::Processor, ["US"])
            .with_facts(ccpa_facts(r#"{"kind":"ServiceProvider"}"#));
        let valid_activity = |name: &str, gate: Gate, automated: &[&str], json: &str| {
            ActivityDef::new(name, ["ops"], gate, automated.iter().copied())
                .with_recipient(valid_recipient.clone())
                .with_facts(ccpa_facts(json))
        };
        let valid_hold =
            HoldDef::new("evidence").with_facts(ccpa_facts(r#"{"exception":"LegalObligation"}"#));
        let build_with = |cat: CategoryDef| {
            refused(
                Inventory::<(Ccpa,)>::new()
                    .functions(FunctionSecurity::Invoker)
                    .evidence(Period::Years(2), valid_hold.clone())
                    .shape(consumer_shape(vec![("val", cat)])),
            )
        };
        let timed_cat = |name: &str, act: ActivityDef, json: &str| {
            CategoryDef::personal(
                name,
                [act],
                Retain::For {
                    period: Period::Years(1),
                    from: Some("created_at".to_owned()),
                },
                Erase::Null,
            )
            .with_facts(ccpa_facts(json))
        };

        let cases: Vec<(&'static str, Vec<String>, &'static str)> = vec![
            (
                "activity without purposes",
                build_with(timed_cat(
                    "email",
                    valid_activity(
                        "no_purposes",
                        Gate::None,
                        &[],
                        r#"{"sold":false,"shared":false}"#,
                    ),
                    r#"{"category":"Identifiers"}"#,
                )),
                "the activity `no_purposes` names no business or commercial purpose: CCPA asks at \
                 least one `business_purposes` or `commercial_purposes` entry",
            ),
            (
                "activity with unknown business purpose",
                build_with(timed_cat(
                    "email",
                    valid_activity(
                        "bad_business_purpose",
                        Gate::None,
                        &[],
                        r#"{"business_purposes":["BogusPurpose"],"sold":false,"shared":false}"#,
                    ),
                    r#"{"category":"Identifiers"}"#,
                )),
                "the activity `bad_business_purpose` names business purpose `BogusPurpose`, which \
                 is no §1798.140 business purpose: a business purpose is `Auditing`, `Security`, \
                 `Debugging`, `ShortTermTransient`, `PerformingServices`, \
                 `AdvertisingAndMarketing`, `InternalResearch` or `QualityAndSafety`",
            ),
            (
                "activity missing sold",
                build_with(timed_cat(
                    "email",
                    valid_activity(
                        "missing_sold",
                        Gate::None,
                        &[],
                        r#"{"business_purposes":["Security"],"shared":false}"#,
                    ),
                    r#"{"category":"Identifiers"}"#,
                )),
                "the activity `missing_sold` does not say whether it sells personal information: \
                 CCPA asks `sold = true` or `false`",
            ),
            (
                "activity missing shared",
                build_with(timed_cat(
                    "email",
                    valid_activity(
                        "missing_shared",
                        Gate::None,
                        &[],
                        r#"{"business_purposes":["Security"],"sold":false}"#,
                    ),
                    r#"{"category":"Identifiers"}"#,
                )),
                "the activity `missing_shared` does not say whether it shares personal \
                 information: CCPA asks `shared = true` or `false`",
            ),
            (
                "ungated sale",
                build_with(timed_cat(
                    "email",
                    valid_activity(
                        "ungated_sale",
                        Gate::None,
                        &[],
                        r#"{"commercial_purposes":["selling leads"],"sold":true,"shared":false}"#,
                    ),
                    r#"{"category":"Identifiers"}"#,
                )),
                "the activity `ungated_sale` sells personal information and its gate is `none`: \
                 §1798.120 requires a gate of `opt_out` or `opt_in`",
            ),
            (
                "ungated sharing",
                build_with(timed_cat(
                    "email",
                    valid_activity(
                        "ungated_sharing",
                        Gate::None,
                        &[],
                        r#"{"commercial_purposes":["retargeting"],"sold":false,"shared":true}"#,
                    ),
                    r#"{"category":"Identifiers"}"#,
                )),
                "the activity `ungated_sharing` shares personal information and its gate is \
                 `none`: §1798.120 requires a gate of `opt_out` or `opt_in`",
            ),
            (
                "ungated sale and sharing",
                build_with(timed_cat(
                    "email",
                    valid_activity(
                        "ungated_sale_and_sharing",
                        Gate::None,
                        &[],
                        r#"{"commercial_purposes":["ad brokerage"],"sold":true,"shared":true}"#,
                    ),
                    r#"{"category":"Identifiers"}"#,
                )),
                "the activity `ungated_sale_and_sharing` sells and shares personal information \
                 and its gate is `none`: §1798.120 requires a gate of `opt_out` or `opt_in`",
            ),
            (
                "unknown sensitive_use",
                build_with(timed_cat(
                    "email",
                    valid_activity(
                        "bad_sensitive_use",
                        Gate::OptOut,
                        &[],
                        r#"{"business_purposes":["PerformingServices"],"sold":false,"shared":false,"sensitive_use":"Unlimited"}"#,
                    ),
                    r#"{"category":"Identifiers"}"#,
                )),
                "the activity `bad_sensitive_use` declares `sensitive_use = Unlimited`, which is \
                 no CCPA sensitive use: `sensitive_use` is `Permitted`, `NotInferring` or `Beyond`",
            ),
            (
                "missing significant decision",
                build_with(timed_cat(
                    "email",
                    valid_activity(
                        "missing_decision",
                        Gate::OptOut,
                        &["resume scoring", "interview ranking"],
                        r#"{"business_purposes":["PerformingServices"],"sold":false,"shared":false,"significant_decisions":[["resume scoring","Employment"]]}"#,
                    ),
                    r#"{"category":"Identifiers"}"#,
                )),
                "the activity `missing_decision` does not classify its automated decision \
                 `interview ranking` in `significant_decisions`: name each core \
                 `automated_decisions` entry exactly once",
            ),
            (
                "extra significant decision",
                build_with(timed_cat(
                    "email",
                    valid_activity(
                        "extra_decision",
                        Gate::OptOut,
                        &[],
                        r#"{"business_purposes":["PerformingServices"],"sold":false,"shared":false,"significant_decisions":[["ghost","Employment"]]}"#,
                    ),
                    r#"{"category":"Identifiers"}"#,
                )),
                "the activity `extra_decision` names `ghost` in `significant_decisions`, which is \
                 not in its core `automated_decisions`",
            ),
            (
                "duplicate significant decision",
                build_with(timed_cat(
                    "email",
                    valid_activity(
                        "duplicate_decision",
                        Gate::OptOut,
                        &["resume scoring"],
                        r#"{"business_purposes":["PerformingServices"],"sold":false,"shared":false,"significant_decisions":[["resume scoring","Employment"],["resume scoring","Housing"]]}"#,
                    ),
                    r#"{"category":"Identifiers"}"#,
                )),
                "the activity `duplicate_decision` names `resume scoring` more than once in \
                 `significant_decisions`: each core `automated_decisions` entry must be named \
                 exactly once",
            ),
            (
                "unknown significant decision kind",
                build_with(timed_cat(
                    "email",
                    valid_activity(
                        "bad_decision_kind",
                        Gate::OptOut,
                        &["resume scoring"],
                        r#"{"business_purposes":["PerformingServices"],"sold":false,"shared":false,"significant_decisions":[["resume scoring","Major"]]}"#,
                    ),
                    r#"{"category":"Identifiers"}"#,
                )),
                "the activity `bad_decision_kind` classifies automated decision `resume scoring` \
                 as `Major`, which is no CCPA significant-decision kind: use \
                 `FinancialOrLending`, `Housing`, `Education`, `Employment`, `Healthcare` or \
                 `NotSignificant`",
            ),
            (
                "ungated significant decision without appeal",
                build_with(timed_cat(
                    "email",
                    valid_activity(
                        "ungated_significant_decision",
                        Gate::None,
                        &["loan approval"],
                        r#"{"business_purposes":["PerformingServices"],"sold":false,"shared":false,"significant_decisions":[["loan approval","FinancialOrLending"]]}"#,
                    ),
                    r#"{"category":"Identifiers"}"#,
                )),
                "the activity `ungated_significant_decision` makes significant automated decision \
                 `loan approval` without `appeal` and its gate is `none`: the Agency's \
                 regulations require an `opt_out` or `opt_in` gate or a human-reviewer `appeal`",
            ),
            (
                "missing recipient kind",
                build_with(timed_cat(
                    "email",
                    ActivityDef::new("ops", ["ops"], Gate::None, Vec::<String>::new())
                        .with_recipient(
                            RecipientDef::new(
                                "missing_recipient_kind",
                                CoreRecipientKind::Processor,
                                ["US"],
                            )
                            .with_facts(ccpa_facts("{}")),
                        )
                        .with_facts(ccpa_facts(
                            r#"{"business_purposes":["Security"],"sold":false,"shared":false}"#,
                        )),
                    r#"{"category":"Identifiers"}"#,
                )),
                "the recipient `missing_recipient_kind` names no CCPA kind: CCPA asks `kind = \
                 ServiceProvider`, `Contractor` or `ThirdParty`",
            ),
            (
                "missing category",
                build_with(timed_cat(
                    "missing_category",
                    valid_activity(
                        "ops",
                        Gate::None,
                        &[],
                        r#"{"business_purposes":["Security"],"sold":false,"shared":false}"#,
                    ),
                    "{}",
                )),
                "the category `missing_category` names no CCPA category: CCPA asks `category` from \
                 §1798.140(v)(1)(A)-(K)",
            ),
            (
                "sensitive category whose activity omits sensitive_use",
                build_with(timed_cat(
                    "sensitive_missing_activity_use",
                    valid_activity(
                        "no_sensitive_use",
                        Gate::None,
                        &[],
                        r#"{"business_purposes":["PerformingServices"],"sold":false,"shared":false}"#,
                    ),
                    r#"{"category":"CustomerRecords","sensitive":"Health"}"#,
                )),
                "the sensitive category `sensitive_missing_activity_use` is processed by the \
                 activity `no_sensitive_use`, which does not state `sensitive_use`: CCPA asks \
                 `Permitted`, `NotInferring` or `Beyond`",
            ),
            (
                "sensitive category whose activity has Beyond with gate = none",
                build_with(timed_cat(
                    "sensitive_ungated_beyond",
                    valid_activity(
                        "ungated_beyond",
                        Gate::None,
                        &[],
                        r#"{"business_purposes":["InternalResearch"],"sold":false,"shared":false,"sensitive_use":"Beyond"}"#,
                    ),
                    r#"{"category":"Geolocation","sensitive":"PreciseGeolocation"}"#,
                )),
                "the sensitive category `sensitive_ungated_beyond` is processed by the activity \
                 `ungated_beyond` with `sensitive_use = Beyond` under a gate of `none`: §1798.121 \
                 requires an `opt_out` or `opt_in` gate to honour the right to limit",
            ),
            (
                "until_erasure without retention_criteria",
                build_with(
                    CategoryDef::personal(
                        "missing_retention_criteria",
                        [valid_activity(
                            "ops",
                            Gate::None,
                            &[],
                            r#"{"business_purposes":["Security"],"sold":false,"shared":false}"#,
                        )],
                        Retain::UntilErasure,
                        Erase::Null,
                    )
                    .with_facts(ccpa_facts(r#"{"category":"Identifiers"}"#)),
                ),
                "the category `missing_retention_criteria` is retained until erasure without \
                 `retention_criteria`: §1798.100(a)(3) requires stating the criteria used to \
                 determine its retention period",
            ),
            (
                "missing hold exception",
                refused(
                    Inventory::<(Ccpa,)>::new()
                        .functions(FunctionSecurity::Invoker)
                        .evidence(
                            Period::Years(2),
                            HoldDef::new("missing_exception").with_facts(ccpa_facts("{}")),
                        ),
                ),
                "the hold `missing_exception` names no CCPA deletion exception: CCPA asks \
                 `exception` from §1798.105(d)(1)-(8)",
            ),
        ];

        let hold = HoldDef::new("tax");
        let bad_json = Ccpa::refusals(Declaration::Hold(&hold), r#"{"ground":"Law"}"#);
        Checked {
            cases,
            snapshots: snapshot_messages(),
            bad_json,
        }
    }
    fn matches_snapshots(
        Checked {
            cases,
            snapshots,
            bad_json,
        }: Checked,
    ) -> Result<(), String> {
        for (what, actual, expected_words) in cases {
            let expected = vec![format!("under the regime `ccpa`: {expected_words}")];
            same(what, actual, expected)?;
            if !snapshots.contains(expected_words) {
                return Err(format!(
                    "{what}: `{expected_words}` not found in compile-fail snapshots"
                ));
            }
        }
        same("unknown JSON field refusal count", bad_json.len(), 1)?;
        if !bad_json[0].contains("cannot be read")
            || !bad_json[0].contains("unknown field `ground`")
        {
            return Err(format!("unexpected bad JSON refusal: {:?}", bad_json));
        }
        Ok(())
    }
    matches_snapshots(checked())
}

// [spec:pgorm:req:ccpa.disclosures/test] Disclosures::of reports categories by §1798.140(v)(1) term, sources, business/commercial purposes, recipients with CCPA kind, sale/sharing recipients, retention/criteria, pseudonymisation as kept pseudonymised, sensitive kinds and significant decisions as JSON and Markdown
// [spec:pgorm:def:ccpa.regime/test]      Ccpa applies alone and alongside another regime; unapplied inventory produces empty Disclosures
#[test]
fn disclosures_report_json_markdown_and_multi_regime() -> Result<(), String> {
    struct Reported {
        regimes: Vec<&'static str>,
        disclosures: Disclosures,
        via_trait: Disclosures,
        json: serde_json::Value,
        markdown: String,
        multi_regimes: Vec<&'static str>,
        multi_disclosures: Disclosures,
        empty: Disclosures,
    }
    fn reported() -> Reported {
        let inventory = Inventory::<(Ccpa,)>::new()
            .functions(FunctionSecurity::Invoker)
            .evidence(Period::Years(2), domain::SecurityLogs)
            .entity::<consumer_entity::Entity>()
            .build()
            .expect("valid CCPA inventory");
        let disclosures = Disclosures::of(&inventory);
        let via_trait = <Disclosures as ReportOfInventory>::of_inventory(&inventory, &());
        let json = serde_json::to_value(&disclosures).expect("Disclosures serializes");
        let markdown = disclosures.to_string();

        let multi = Inventory::<(Ccpa, Audit)>::new()
            .functions(FunctionSecurity::Invoker)
            .evidence(Period::Years(2), domain::SecurityLogs)
            .entity::<consumer_entity::Entity>()
            .build()
            .expect("multi-regime inventory");
        let multi_disclosures = Disclosures::of(&multi);

        let unapplied = Inventory::<()>::new()
            .functions(FunctionSecurity::Invoker)
            .evidence(Period::Years(2), domain::SecurityLogs)
            .entity::<consumer_entity::Entity>()
            .build()
            .expect("unapplied inventory");
        let empty = Disclosures::of(&unapplied);

        Reported {
            regimes: inventory.regimes().to_vec(),
            disclosures,
            via_trait,
            json,
            markdown,
            multi_regimes: multi.regimes().to_vec(),
            multi_disclosures,
            empty,
        }
    }
    fn as_disclosed(
        Reported {
            regimes,
            disclosures,
            via_trait,
            json,
            markdown,
            multi_regimes,
            multi_disclosures,
            empty,
        }: Reported,
    ) -> Result<(), String> {
        same("applied regime name", regimes, vec!["ccpa"])?;
        same("of matches ReportOfInventory", &disclosures, &via_trait)?;
        same(
            "Disclosures JSON",
            json,
            serde_json::json!({
                "categories": [
                    {
                        "name": "account_email",
                        "label": "Account email",
                        "category": "Identifiers",
                        "sources": ["directly from the consumer"],
                        "business_purposes": ["Security", "PerformingServices", "AdvertisingAndMarketing"],
                        "commercial_purposes": ["monetising audience segments"],
                        "recipients": [
                            { "name": "ad_network", "label": "Ad network", "kind": "ThirdParty" },
                            { "name": "cloud_host", "label": "Cloud host", "kind": "ServiceProvider" }
                        ],
                        "sold": true,
                        "sold_to": [
                            { "name": "ad_network", "label": "Ad network", "kind": "ThirdParty" }
                        ],
                        "shared": true,
                        "shared_with": [
                            { "name": "ad_network", "label": "Ad network", "kind": "ThirdParty" }
                        ],
                        "retention": {
                            "kind": "criteria",
                            "criteria": "while the consumer maintains an active account"
                        },
                        "kept_pseudonymised": true
                    },
                    {
                        "name": "health_notes",
                        "label": "Health notes",
                        "category": "CustomerRecords",
                        "sensitive": "Health",
                        "sources": ["third party: Clinic partner"],
                        "business_purposes": ["Security", "PerformingServices", "AdvertisingAndMarketing"],
                        "commercial_purposes": ["monetising audience segments"],
                        "recipients": [
                            { "name": "ad_network", "label": "Ad network", "kind": "ThirdParty" },
                            { "name": "cloud_host", "label": "Cloud host", "kind": "ServiceProvider" }
                        ],
                        "sold": true,
                        "sold_to": [
                            { "name": "ad_network", "label": "Ad network", "kind": "ThirdParty" }
                        ],
                        "shared": true,
                        "shared_with": [
                            { "name": "ad_network", "label": "Ad network", "kind": "ThirdParty" }
                        ],
                        "retention": {
                            "kind": "period",
                            "period": "6 years",
                            "from": "created_at"
                        },
                        "kept_pseudonymised": false
                    },
                    {
                        "name": "applicant_profile",
                        "label": "Applicant profile",
                        "category": "Professional",
                        "sensitive": "GovernmentIdentifier",
                        "sources": ["inferred or derived"],
                        "business_purposes": [],
                        "commercial_purposes": ["matching applicants to roles"],
                        "recipients": [
                            { "name": "fraud_vendor", "label": "Fraud vendor", "kind": "Contractor" }
                        ],
                        "sold": false,
                        "sold_to": [],
                        "shared": false,
                        "shared_with": [],
                        "retention": {
                            "kind": "period",
                            "period": "18 months",
                            "from": "created_at"
                        },
                        "kept_pseudonymised": false
                    }
                ],
                "sensitive": [
                    {
                        "kind": "GovernmentIdentifier",
                        "categories": ["Applicant profile"],
                        "business_purposes": [],
                        "commercial_purposes": ["matching applicants to roles"],
                        "sensitive_uses": ["NotInferring"]
                    },
                    {
                        "kind": "Health",
                        "categories": ["Health notes"],
                        "business_purposes": ["Security", "PerformingServices", "AdvertisingAndMarketing"],
                        "commercial_purposes": ["monetising audience segments"],
                        "sensitive_uses": ["Permitted", "Beyond"]
                    }
                ],
                "significant_decisions": [
                    {
                        "decision": "credit prequalification",
                        "kind": "FinancialOrLending",
                        "activity": "ad_targeting",
                        "activity_label": "Ad targeting",
                        "opt_out": true,
                        "appeal": false
                    },
                    {
                        "decision": "care priority",
                        "kind": "Healthcare",
                        "activity": "clinical_triage",
                        "activity_label": "Clinical triage",
                        "opt_out": true,
                        "appeal": true
                    },
                    {
                        "decision": "candidate screening",
                        "kind": "Employment",
                        "activity": "recruiting",
                        "activity_label": "Recruiting",
                        "opt_out": false,
                        "appeal": true
                    }
                ]
            }),
        )?;
        same(
            "Disclosures Markdown",
            markdown.as_str(),
            "# CCPA disclosures\n\
             \n\
             ## Identifiers (§1798.140(v)(1)(A)): Account email\n\
             \n\
             - Category: `account_email`\n\
             - Sources: directly from the consumer\n\
             - Business purposes: Security, PerformingServices, AdvertisingAndMarketing\n\
             - Commercial purposes: monetising audience segments\n\
             - Recipients: Ad network (third party), Cloud host (service provider)\n\
             - Sold: yes (Ad network (third party))\n\
             - Shared: yes (Ad network (third party))\n\
             - Retention: until erasure (while the consumer maintains an active account)\n\
             - Pseudonymisation: kept pseudonymised (not deidentified under §1798.140)\n\
             \n\
             ## Customer records (§1798.140(v)(1)(B)): Health notes\n\
             \n\
             - Category: `health_notes`\n\
             - Sensitive personal information (§1798.140(v)(1)(L)): Health\n\
             - Sources: third party: Clinic partner\n\
             - Business purposes: Security, PerformingServices, AdvertisingAndMarketing\n\
             - Commercial purposes: monetising audience segments\n\
             - Recipients: Ad network (third party), Cloud host (service provider)\n\
             - Sold: yes (Ad network (third party))\n\
             - Shared: yes (Ad network (third party))\n\
             - Retention: 6 years from `created_at`\n\
             \n\
             ## Professional or employment-related information (§1798.140(v)(1)(I)): Applicant profile\n\
             \n\
             - Category: `applicant_profile`\n\
             - Sensitive personal information (§1798.140(v)(1)(L)): GovernmentIdentifier\n\
             - Sources: inferred or derived\n\
             - Business purposes: none\n\
             - Commercial purposes: matching applicants to roles\n\
             - Recipients: Fraud vendor (contractor)\n\
             - Sold: no\n\
             - Shared: no\n\
             - Retention: 18 months from `created_at`\n\
             \n\
             ## Sensitive personal information (§1798.140(ae))\n\
             \n\
             - **GovernmentIdentifier** (Applicant profile): business purposes: none; commercial purposes: matching applicants to roles; sensitive use: NotInferring\n\
             - **Health** (Health notes): business purposes: Security, PerformingServices, AdvertisingAndMarketing; commercial purposes: monetising audience segments; sensitive use: Permitted, Beyond\n\
             \n\
             ## Automated decisionmaking technology (significant decisions)\n\
             \n\
             - **credit prequalification** (FinancialOrLending), activity `ad_targeting` (Ad targeting): consumer may opt out\n\
             - **care priority** (Healthcare), activity `clinical_triage` (Clinical triage): consumer may opt out or appeal to a human reviewer\n\
             - **candidate screening** (Employment), activity `recruiting` (Recruiting): consumer may appeal to a human reviewer\n",
        )?;
        same("multi-regime names", multi_regimes, vec!["ccpa", "audit"])?;
        same(
            "Disclosures unchanged under multi-regime",
            multi_disclosures,
            disclosures,
        )?;
        same(
            "unapplied inventory has no disclosures",
            (
                empty.categories.is_empty(),
                empty.sensitive.is_empty(),
                empty.significant_decisions.is_empty(),
                empty.to_string(),
            ),
            (
                true,
                true,
                true,
                "# CCPA disclosures\n\nNo categories declared under CCPA.\n".to_owned(),
            ),
        )
    }
    as_disclosed(reported())
}

// [spec:pgorm:req:ccpa.checks/test]    compile-fail snapshots hold every CCPA refusal at compile time
#[test]
fn compile_fail_snapshots() -> Result<(), String> {
    struct Compiled {
        snapshots: String,
        runtime_hold_refusal: Vec<String>,
    }
    fn compiled() -> Compiled {
        trybuild::TestCases::new().compile_fail("tests/compile-fail/*.rs");
        let hold = HoldDef::new("missing_exception");
        Compiled {
            snapshots: snapshot_messages(),
            runtime_hold_refusal: Ccpa::refusals(Declaration::Hold(&hold), "{}"),
        }
    }
    fn holds_ccpa_refusals(
        Compiled {
            snapshots,
            runtime_hold_refusal,
        }: Compiled,
    ) -> Result<(), String> {
        for phrase in [
            "§1798.120 requires a gate of `opt_out` or `opt_in`",
            "§1798.121 requires an `opt_out` or `opt_in` gate to honour the right to limit",
            "§1798.100(a)(3) requires stating the criteria used to determine its retention period",
            "CCPA asks `exception` from §1798.105(d)(1)-(8)",
            "`UndecoratedCategory` declares no facts of the regime `Ccpa`",
        ] {
            if !snapshots.contains(phrase) {
                return Err(format!("compile-fail snapshots missing `{phrase}`"));
            }
        }
        same(
            "runtime hold refusal matches snapshot",
            runtime_hold_refusal,
            vec![
                "the hold `missing_exception` names no CCPA deletion exception: CCPA asks \
                 `exception` from §1798.105(d)(1)-(8)"
                    .to_owned(),
            ],
        )
    }
    holds_ccpa_refusals(compiled())
}
