//! Shared domain declarations and entities used across `pgorm-app`'s
//! integration test suites.

use std::fmt::Debug;

pub fn same<T: PartialEq + Debug>(what: &str, seen: T, expected: T) -> Result<(), String> {
    match seen == expected {
        true => Ok(()),
        false => Err(format!("{what}: {seen:?}, expected {expected:?}")),
    }
}

pub mod declared {
    use pgorm::ValueType;
    use pgorm::personal::*;
    use pgorm_app as app;
    use pgorm_test_regime as ledger;

    #[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Subject)]
    #[pgorm(subject(name = "member", label = "Members"))]
    pub struct MemberId(pub i64);

    #[derive(Recipient, app::Recipient, ledger::Recipient)]
    #[pgorm(label = "Australian hosting", kind = Processor, countries = ["AU"])]
    #[ledger(vetted = true)]
    pub struct AuHosting;

    #[derive(Recipient, app::Recipient, ledger::Recipient)]
    #[pgorm(label = "Mail service", kind = Processor, countries = ["AU", "US", "GB"])]
    #[app(overseas = [("US", ReasonableSteps), ("GB", SimilarLaw)])]
    #[ledger(vetted = true)]
    pub struct MailService;

    #[derive(Recipient, app::Recipient)]
    #[pgorm(kind = ThirdParty, countries = ["JP", "SG", "NZ", "CA", "DE"])]
    #[app(overseas = [
        ("JP", Consent),
        ("SG", AuthorisedByLaw),
        ("NZ", PermittedGeneralSituation),
        ("CA", InternationalAgreement),
        ("DE", Enforcement),
    ])]
    pub struct GlobalPartner;

    #[derive(Activity, app::Activity, ledger::Activity)]
    #[pgorm(
        label = "Account service",
        purposes = ["delivering member accounts"],
        recipients = (AuHosting,),
        gate = none,
        automated_decisions = ["eligibility scoring"],
    )]
    #[app(purpose = Primary, direct_marketing = false)]
    #[ledger(basis = Contract, entry = 1, reviewed)]
    pub struct AccountService;

    #[derive(Activity, app::Activity, ledger::Activity)]
    #[pgorm(
        label = "Newsletter",
        purposes = ["sending the newsletter"],
        recipients = (AuHosting, MailService),
        gate = opt_in,
        automated_decisions = [],
    )]
    #[app(purpose = Consent, direct_marketing = true)]
    #[ledger(basis = Consent, entry = 2)]
    pub struct Newsletter;

    #[derive(Activity, app::Activity)]
    #[pgorm(
        label = "Promotions",
        purposes = ["sending promotional offers"],
        recipients = (MailService,),
        gate = opt_out,
        automated_decisions = [],
    )]
    #[app(purpose = Expected(Related), direct_marketing = true)]
    pub struct Promotions;

    #[derive(Activity, app::Activity)]
    #[pgorm(
        label = "Health triage",
        purposes = ["matching care plans"],
        recipients = (AuHosting,),
        gate = none,
        automated_decisions = ["eligibility scoring", "care priority"],
    )]
    #[app(purpose = Expected(DirectlyRelated), direct_marketing = false)]
    pub struct HealthTriage;

    #[derive(Activity, app::Activity)]
    #[pgorm(
        label = "Tax reporting",
        purposes = ["statutory tax reporting"],
        recipients = (AuHosting,),
        gate = none,
        automated_decisions = [],
    )]
    #[app(purpose = AuthorisedByLaw, direct_marketing = false)]
    pub struct TaxReporting;

    #[derive(Activity, app::Activity)]
    #[pgorm(
        label = "Emergency response",
        purposes = ["preventing serious threat to life"],
        recipients = (AuHosting,),
        gate = none,
        automated_decisions = [],
    )]
    #[app(purpose = PermittedGeneralSituation, direct_marketing = false)]
    pub struct EmergencyResponse;

    #[derive(Activity, app::Activity)]
    #[pgorm(
        label = "Medical research",
        purposes = ["health research under guidelines"],
        recipients = (AuHosting,),
        gate = none,
        automated_decisions = [],
    )]
    #[app(purpose = PermittedHealthSituation, direct_marketing = false)]
    pub struct MedicalResearch;

    #[derive(Activity, app::Activity)]
    #[pgorm(
        label = "Fraud referral",
        purposes = ["assisting enforcement body"],
        recipients = (GlobalPartner,),
        gate = none,
        automated_decisions = [],
    )]
    #[app(purpose = Enforcement, direct_marketing = false)]
    pub struct FraudReferral;

    #[derive(Activity, app::Activity)]
    #[pgorm(
        label = "Analytics opt-out",
        purposes = ["improving product features"],
        recipients = (AuHosting,),
        gate = opt_out,
        automated_decisions = [],
    )]
    #[app(purpose = Expected(Related), direct_marketing = false)]
    pub struct ProductAnalytics;

    #[derive(Hold, app::Hold, ledger::Hold)]
    #[pgorm(label = "Statutory tax retention")]
    #[app(reason = RequiredByLaw)]
    #[ledger(ground = Law)]
    pub struct TaxHold;

    #[derive(Hold, app::Hold, ledger::Hold)]
    #[pgorm(label = "Archive records")]
    #[app(reason = CommonwealthRecord)]
    #[ledger(ground = Claims)]
    pub struct ArchiveHold;

    #[derive(PersonalData, app::Category)]
    #[pgorm(
        label = "Contact details",
        activity = (AccountService, Newsletter, Promotions),
        retain = until_erasure,
        erase = null,
    )]
    pub struct ContactDetails;

    #[derive(PersonalData, app::Category)]
    #[pgorm(
        label = "Member handle",
        activity = (AccountService, ProductAnalytics),
        retain = until_erasure,
        erase = pseudonymise,
    )]
    pub struct MemberHandle;

    #[derive(PersonalData, app::Category)]
    #[pgorm(
        label = "Credit reference",
        activity = (AccountService, TaxReporting),
        retain(for = years(7), from = created_at),
        erase = null,
        hold = TaxHold,
        source = third_party("credit reporting body"),
    )]
    #[app(collected_from = AuthorisedByLaw)]
    pub struct CreditReference;

    #[derive(PersonalData, app::Category)]
    #[pgorm(
        label = "Health profile",
        activity = (HealthTriage, Newsletter),
        retain = until_erasure,
        erase = null,
        source = third_party("referring clinic"),
    )]
    #[app(
        sensitive = Health,
        sensitive_collection = Consent,
        collected_from = Consent,
    )]
    pub struct HealthProfile;

    #[derive(PersonalData, app::Category)]
    #[pgorm(
        label = "Criminal check",
        activity = FraudReferral,
        retain = until_erasure,
        erase = null,
        source = third_party("police service"),
    )]
    #[app(
        sensitive = CriminalRecord,
        sensitive_collection = Exception("APP 3.4(a) authorised by Australian law"),
        collected_from = Impracticable,
    )]
    pub struct CriminalCheck;

    // Classified category carries no regime facts and must stay out of PolicyFacts.
    #[derive(ClassifiedData)]
    #[pgorm(label = "Internal API key", retain = until_deleted, erase = null)]
    pub struct ApiKey;

    #[derive(PersonalData, app::Category)]
    #[pgorm(activity = AccountService, retain = until_erasure, erase = null)]
    #[app(sensitive = RacialOrEthnicOrigin, sensitive_collection = Consent)]
    pub struct S1;

    #[derive(PersonalData, app::Category)]
    #[pgorm(activity = AccountService, retain = until_erasure, erase = null)]
    #[app(sensitive = PoliticalOpinions, sensitive_collection = Consent)]
    pub struct S2;

    #[derive(PersonalData, app::Category)]
    #[pgorm(activity = AccountService, retain = until_erasure, erase = null)]
    #[app(sensitive = PoliticalAssociation, sensitive_collection = Consent)]
    pub struct S3;

    #[derive(PersonalData, app::Category)]
    #[pgorm(activity = AccountService, retain = until_erasure, erase = null)]
    #[app(sensitive = ReligiousBeliefs, sensitive_collection = Consent)]
    pub struct S4;

    #[derive(PersonalData, app::Category)]
    #[pgorm(activity = AccountService, retain = until_erasure, erase = null)]
    #[app(sensitive = PhilosophicalBeliefs, sensitive_collection = Consent)]
    pub struct S5;

    #[derive(PersonalData, app::Category)]
    #[pgorm(activity = AccountService, retain = until_erasure, erase = null)]
    #[app(sensitive = ProfessionalOrTradeAssociation, sensitive_collection = Consent)]
    pub struct S6;

    #[derive(PersonalData, app::Category)]
    #[pgorm(activity = AccountService, retain = until_erasure, erase = null)]
    #[app(sensitive = TradeUnion, sensitive_collection = Consent)]
    pub struct S7;

    #[derive(PersonalData, app::Category)]
    #[pgorm(activity = AccountService, retain = until_erasure, erase = null)]
    #[app(sensitive = SexualOrientationOrPractices, sensitive_collection = Consent)]
    pub struct S8;

    #[derive(PersonalData, app::Category)]
    #[pgorm(activity = MedicalResearch, retain = until_erasure, erase = null)]
    #[app(sensitive = Genetic, sensitive_collection = Exception("APP 3.4(c) permitted health situation"))]
    pub struct S9;

    #[derive(PersonalData, app::Category)]
    #[pgorm(activity = EmergencyResponse, retain = until_erasure, erase = null)]
    #[app(sensitive = BiometricForVerification, sensitive_collection = Exception("APP 3.4(b) permitted general situation"))]
    pub struct S10;

    #[derive(PersonalData, app::Category)]
    #[pgorm(activity = AccountService, retain = until_erasure, erase = null)]
    #[app(sensitive = BiometricTemplate, sensitive_collection = Consent)]
    pub struct S11;

    #[derive(PersonalData, app::Category, ledger::Category)]
    #[pgorm(label = "Local note", activity = AccountService, retain = until_erasure, erase = null)]
    pub struct LocalNote;
}

pub mod member {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "member")]
    pub struct Model {
        #[pgorm(primary_key, auto_increment = false)]
        pub id: super::declared::MemberId,
        #[pgorm(personal = super::declared::ContactDetails)]
        pub email: Option<String>,
        #[pgorm(personal = super::declared::MemberHandle)]
        pub handle: Option<String>,
        #[pgorm(personal = super::declared::HealthProfile)]
        pub health: Option<String>,
        #[pgorm(classified = super::declared::ApiKey)]
        pub api_key: Option<String>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

pub mod billing {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(schema_name = "finance", table_name = "credit_check")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        pub member_id: super::declared::MemberId,
        #[pgorm(personal = super::declared::CreditReference)]
        pub score: Option<String>,
        #[pgorm(personal = super::declared::ContactDetails)]
        pub billing_email: Option<String>,
        pub created_at: jiff::Timestamp,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

pub mod local_member {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "local_member")]
    pub struct Model {
        #[pgorm(primary_key, auto_increment = false)]
        pub id: super::declared::MemberId,
        #[pgorm(personal = super::declared::LocalNote)]
        pub note: Option<String>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}
