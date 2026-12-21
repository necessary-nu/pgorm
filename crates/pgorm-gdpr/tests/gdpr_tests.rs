//! Integration and live-database tests for `pgorm-gdpr`:
//! - `Gdpr` and `UkGdpr` regimes, inheritance, and `#[uk_gdpr]`-only isolation
//! - All recipient safeguards, EEA (30 states) and UK (`GB`) third-country rules
//! - All activity bases, Art. 9(2) conditions, Art. 10 authorities, direct
//!   marketing, Art. 22(2) automated grounds, Art. 18(2) restriction grounds
//! - All Art. 9(1) special categories, Art. 10 criminal categories, and ordinary
//!   categories
//! - All Art. 17(3) hold grounds
//! - Runtime `Regime::refusals` parity with every compile-fail snapshot in
//!   `tests/gdpr-fail/`
//! - Art. 30(1) `Records` (JSON + Markdown, pseudonymisation note, processor
//!   exclusion, no controller/security info)
//! - Art. 30(2) `ProcessorRecords` (JSON + Markdown, per-customer sections,
//!   processor-only activities, transfers & safeguards, no security info)
//! - Art. 20(1) `portable(&export)` against a live PostgreSQL export

use std::fmt::Debug;

use pgorm::personal::{
    ActivityDef, CategoryDef, Customer, Declaration, Erase, FunctionSecurity, Gate, HoldDef,
    Inventory, Link, Period, PersonalError, RecipientDef, RecipientKind, Regime, RegimeFacts,
    ReportOfInventory, Retain, SubjectDef, Under, UnderAll, WhenRestricted,
};
use pgorm::pgorm_query::{ColumnType, Name, TableName};
use pgorm::{ColumnTypeExt, Connection, Error, TableColumn, TableShape};
use pgorm_gdpr::{
    CategoryKind, EEA_COUNTRIES, Gdpr, OwnedGround, ProcessorRecords, Records, RegimeKind,
    UK_COUNTRY, UkGdpr, check, portable,
};

fn same<T: PartialEq<U> + Debug, U: Debug>(what: &str, seen: T, expected: U) -> Result<(), String> {
    if seen == expected {
        Ok(())
    } else {
        Err(format!("{what}: got {seen:?}, expected {expected:?}"))
    }
}

fn ensure(what: &str, cond: bool) -> Result<(), String> {
    if cond {
        Ok(())
    } else {
        Err(format!("assertion failed: {what}"))
    }
}

mod domain {
    use pgorm::personal::*;
    use pgorm::{Scope, ValueType};
    use pgorm_gdpr as gdpr;

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, ValueType, Subject)]
    #[pgorm(subject(name = "customer", label = "Customers"))]
    pub struct CustomerId(pub i64);

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, ValueType, Scope)]
    pub struct TenantId(pub i64);

    #[derive(Recipient, gdpr::Recipient)]
    #[pgorm(label = "Frankfurt Hosting", kind = Processor, countries = ["DE"])]
    #[gdpr]
    #[uk_gdpr(transfers = [("DE", Adequacy)])]
    pub struct EuHosting;

    #[derive(Recipient, gdpr::Recipient)]
    #[pgorm(label = "US Mailer", kind = Processor, countries = ["US"])]
    #[gdpr(transfers = [("US", StandardClauses)])]
    #[uk_gdpr(transfers = [("US", Addendum)])]
    pub struct UsMailer;

    #[derive(Recipient, gdpr::Recipient)]
    #[pgorm(label = "Japan Analytics", kind = ThirdParty, countries = ["JP"])]
    #[gdpr(transfers = [("JP", Adequacy)])]
    pub struct JpAnalytics;

    #[derive(Recipient, gdpr::Recipient)]
    #[pgorm(label = "Global Health Org", kind = Controller, countries = ["CH"])]
    #[gdpr(transfers = [("CH", Adequacy)], organisation = Derogation)]
    pub struct GlobalOrg;

    #[derive(Recipient, gdpr::Recipient)]
    #[pgorm(label = "London Hosting", kind = Processor, countries = ["GB"])]
    #[uk_gdpr]
    pub struct UkOnlyHosting;

    #[derive(Activity, gdpr::Activity)]
    #[pgorm(
        label = "Order fulfilment",
        purposes = ["taking and fulfilling orders"],
        recipients = (EuHosting, JpAnalytics),
        gate = none,
        automated_decisions = [],
    )]
    #[gdpr(basis = Contract, direct_marketing = false)]
    pub struct Orders;

    #[derive(Activity, gdpr::Activity)]
    #[pgorm(
        label = "Newsletter",
        purposes = ["sending promotional newsletters"],
        recipients = (UsMailer,),
        gate = opt_in,
        automated_decisions = [],
    )]
    #[gdpr(basis = Consent, direct_marketing = true)]
    pub struct Newsletter;

    #[derive(Activity, gdpr::Activity)]
    #[pgorm(
        label = "Health triage",
        purposes = ["clinical triage"],
        recipients = (EuHosting, GlobalOrg),
        gate = opt_in,
        automated_decisions = ["triage priority"],
        when_restricted = continue,
    )]
    #[gdpr(
        basis = Consent,
        special = ExplicitConsent,
        direct_marketing = false,
        automated = ExplicitConsent,
        restricted = LegalClaims,
    )]
    pub struct HealthTriage;

    #[derive(Activity, gdpr::Activity)]
    #[pgorm(
        label = "Background vetting",
        purposes = ["statutory employment vetting"],
        recipients = (EuHosting,),
        gate = none,
        automated_decisions = [],
    )]
    #[gdpr(
        basis = LegalObligation,
        criminal = AuthorisedByLaw("Police Act 1997"),
        direct_marketing = false,
    )]
    pub struct Vetting;

    #[derive(Activity, gdpr::Activity)]
    #[pgorm(
        label = "Fraud monitoring",
        purposes = ["detecting fraudulent transactions"],
        recipients = (EuHosting,),
        gate = opt_out,
        automated_decisions = ["fraud block"],
    )]
    #[gdpr(
        basis = LegitimateInterests,
        direct_marketing = false,
        automated = AuthorisedByLaw("Payment Services Directive"),
    )]
    #[uk_gdpr(
        basis = RecognisedLegitimateInterest,
        direct_marketing = false,
        automated = AuthorisedByLaw("Payment Services Regulations 2017"),
    )]
    pub struct FraudMonitoring;

    #[derive(Activity, gdpr::Activity)]
    #[pgorm(
        label = "Tenant email delivery",
        purposes = ["delivering messages for tenant customers"],
        recipients = (EuHosting, UsMailer),
        gate = none,
        automated_decisions = [],
        processor,
    )]
    #[gdpr(basis = Contract, direct_marketing = false)]
    pub struct TenantMail;

    #[derive(Hold, gdpr::Hold)]
    #[pgorm(label = "Tax legislation")]
    #[gdpr(ground = LegalObligation)]
    pub struct TaxHold;

    #[derive(Hold, gdpr::Hold)]
    #[pgorm(label = "Consent audit trail")]
    #[gdpr(ground = LegalClaims)]
    pub struct EvidenceHold;

    #[derive(PersonalData, gdpr::Category)]
    #[pgorm(
        label = "Email address",
        activity = (Orders, Newsletter),
        retain = until_erasure,
        erase = pseudonymise,
    )]
    pub struct Email;

    #[derive(PersonalData, gdpr::Category)]
    #[pgorm(
        label = "Billing address",
        activity = Orders,
        retain(for = years(6), from = created_at),
        erase = null,
        hold = TaxHold,
    )]
    pub struct BillingAddress;

    #[derive(PersonalData, gdpr::Category)]
    #[pgorm(
        label = "Medical notes",
        activity = HealthTriage,
        retain = until_erasure,
        erase = null,
    )]
    #[gdpr(special = Health)]
    pub struct MedicalNotes;

    #[derive(PersonalData, gdpr::Category)]
    #[pgorm(
        label = "DBS check",
        activity = Vetting,
        retain = until_erasure,
        erase = null,
    )]
    #[gdpr(criminal)]
    pub struct CriminalCheck;

    #[derive(PersonalData, gdpr::Category)]
    #[pgorm(
        label = "Marketing segment",
        activity = Newsletter,
        retain = until_erasure,
        erase = null,
        source = derived,
    )]
    pub struct DerivedSegment;

    #[derive(PersonalData, gdpr::Category)]
    #[pgorm(
        label = "Credit score",
        activity = Orders,
        retain = until_erasure,
        erase = null,
        source = third_party("Credit Bureau"),
    )]
    pub struct ThirdPartyScore;

    #[derive(PersonalData, gdpr::Category)]
    #[pgorm(
        label = "Device fingerprint",
        activity = (Orders, FraudMonitoring),
        retain = until_erasure,
        erase = null,
    )]
    pub struct DeviceFingerprint;

    #[derive(PersonalData, gdpr::Category)]
    #[pgorm(
        label = "Tenant message body",
        activity = TenantMail,
        retain = until_erasure,
        erase = null,
    )]
    pub struct TenantMessage;
}

mod customer_table {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, Entity)]
    #[pgorm(table_name = "customer")]
    pub struct Model {
        #[pgorm(primary_key, auto_increment = false)]
        pub id: super::domain::CustomerId,
        #[pgorm(personal = super::domain::Email)]
        pub email: Option<String>,
        #[pgorm(personal = super::domain::BillingAddress)]
        pub billing_address: Option<String>,
        #[pgorm(personal = super::domain::MedicalNotes)]
        pub medical_notes: Option<String>,
        #[pgorm(personal = super::domain::CriminalCheck)]
        pub dbs_result: Option<String>,
        #[pgorm(personal = super::domain::DerivedSegment)]
        pub segment: Option<String>,
        #[pgorm(personal = super::domain::ThirdPartyScore)]
        pub credit_score: Option<String>,
        #[pgorm(personal = super::domain::DeviceFingerprint)]
        pub device_id: Option<String>,
        pub created_at: jiff::Timestamp,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

mod tenant_message_table {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, Entity)]
    #[pgorm(table_name = "tenant_message")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        #[pgorm(scope)]
        pub tenant_id: super::domain::TenantId,
        pub customer_id: super::domain::CustomerId,
        #[pgorm(personal = super::domain::TenantMessage)]
        pub body: Option<String>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

mod fraud_only_table {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, Entity)]
    #[pgorm(table_name = "fraud_log")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        pub customer_id: super::domain::CustomerId,
        #[pgorm(personal = super::domain::DeviceFingerprint)]
        pub fingerprint: Option<String>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

// [spec:pgorm:def:gdpr.regime/test]
#[test]
fn regimes_names_inheritance_and_uk_isolation() -> Result<(), String> {
    struct Observed {
        gdpr_name: &'static str,
        uk_name: &'static str,
        orders_eu: String,
        orders_uk: String,
        jp_eu: String,
        jp_uk: String,
        hold_eu: String,
        hold_uk: String,
        mailer_eu: String,
        mailer_uk: String,
        fraud_eu: String,
        fraud_uk: String,
        email_eu: String,
        email_uk: String,
        uk_host: String,
        both_eu: Option<String>,
        both_uk: Option<String>,
    }
    fn observed() -> Observed {
        let both = <domain::FraudMonitoring as UnderAll<(Gdpr, UkGdpr)>>::facts();
        Observed {
            gdpr_name: Gdpr::NAME,
            uk_name: UkGdpr::NAME,
            orders_eu: <domain::Orders as Under<Gdpr>>::facts(),
            orders_uk: <domain::Orders as Under<UkGdpr>>::facts(),
            jp_eu: <domain::JpAnalytics as Under<Gdpr>>::facts(),
            jp_uk: <domain::JpAnalytics as Under<UkGdpr>>::facts(),
            hold_eu: <domain::TaxHold as Under<Gdpr>>::facts(),
            hold_uk: <domain::TaxHold as Under<UkGdpr>>::facts(),
            mailer_eu: <domain::UsMailer as Under<Gdpr>>::facts(),
            mailer_uk: <domain::UsMailer as Under<UkGdpr>>::facts(),
            fraud_eu: <domain::FraudMonitoring as Under<Gdpr>>::facts(),
            fraud_uk: <domain::FraudMonitoring as Under<UkGdpr>>::facts(),
            email_eu: <domain::Email as Under<Gdpr>>::facts(),
            email_uk: <domain::Email as Under<UkGdpr>>::facts(),
            uk_host: <domain::UkOnlyHosting as Under<UkGdpr>>::facts(),
            both_eu: both.get("gdpr").map(str::to_owned),
            both_uk: both.get("uk_gdpr").map(str::to_owned),
        }
    }
    fn verify(
        Observed {
            gdpr_name,
            uk_name,
            orders_eu,
            orders_uk,
            jp_eu,
            jp_uk,
            hold_eu,
            hold_uk,
            mailer_eu,
            mailer_uk,
            fraud_eu,
            fraud_uk,
            email_eu,
            email_uk,
            uk_host,
            both_eu,
            both_uk,
        }: Observed,
    ) -> Result<(), String> {
        same("Gdpr::NAME", gdpr_name, "gdpr")?;
        same("UkGdpr::NAME", uk_name, "uk_gdpr")?;
        same("shared activity facts", orders_eu, orders_uk)?;
        same("shared recipient facts", jp_eu, jp_uk)?;
        same("shared hold facts", hold_eu, hold_uk)?;
        ensure("mailer EU SCCs", mailer_eu.contains("StandardClauses"))?;
        ensure("mailer UK Addendum", mailer_uk.contains("Addendum"))?;
        ensure("fraud EU LI", fraud_eu.contains("LegitimateInterests"))?;
        ensure(
            "fraud UK RLI",
            fraud_uk.contains("RecognisedLegitimateInterest"),
        )?;
        same("ordinary category EU", email_eu, r#"{"criminal":false}"#)?;
        same("ordinary category UK", email_uk, r#"{"criminal":false}"#)?;
        same("UK-only recipient", uk_host, r#"{"transfers":[]}"#)?;
        ensure(
            "UnderAll EU",
            both_eu.is_some_and(|s| s.contains("LegitimateInterests")),
        )?;
        ensure(
            "UnderAll UK",
            both_uk.is_some_and(|s| s.contains("RecognisedLegitimateInterest")),
        )
    }
    verify(observed())
}

// [spec:pgorm:def:gdpr.recipient/test]
#[test]
fn eea_country_list_and_all_safeguards() -> Result<(), String> {
    mod all_safeguards {
        use pgorm::personal::*;
        use pgorm_gdpr as gdpr;

        #[derive(Recipient, gdpr::Recipient)]
        #[pgorm(kind = Processor, countries = ["US", "JP", "AU", "CA", "BR", "IN", "SG"])]
        #[gdpr(
            transfers = [
                ("US", Adequacy),
                ("JP", BindingCorporateRules),
                ("AU", StandardClauses),
                ("CA", CodeOfConduct),
                ("BR", Certification),
                ("IN", AuthorisedClauses),
                ("SG", Derogation),
            ],
            organisation = Adequacy,
        )]
        #[uk_gdpr(
            transfers = [
                ("US", Adequacy),
                ("JP", BindingCorporateRules),
                ("AU", Idta),
                ("CA", Addendum),
                ("BR", Derogation),
                ("IN", Idta),
                ("SG", Addendum),
            ],
            organisation = Derogation,
        )]
        pub struct EverySafeguard;
    }

    struct Observed {
        eea: Vec<&'static str>,
        all_valid_iso: bool,
        all_eu_home: bool,
        all_uk_third: bool,
        uk_country: &'static str,
        third_checks: Vec<(&'static str, bool, bool)>,
        eu_json: String,
        uk_json: String,
    }
    fn observed() -> Observed {
        Observed {
            eea: EEA_COUNTRIES.to_vec(),
            all_valid_iso: EEA_COUNTRIES
                .iter()
                .all(|c| pgorm::personal::check::is_country(c)),
            all_eu_home: EEA_COUNTRIES
                .iter()
                .all(|c| !check::is_third_country(RegimeKind::Gdpr, c)),
            all_uk_third: EEA_COUNTRIES
                .iter()
                .all(|c| check::is_third_country(RegimeKind::UkGdpr, c)),
            uk_country: UK_COUNTRY,
            third_checks: ["IS", "LI", "NO", "GB", "CH", "US"]
                .into_iter()
                .map(|c| {
                    (
                        c,
                        check::is_third_country(RegimeKind::Gdpr, c),
                        check::is_third_country(RegimeKind::UkGdpr, c),
                    )
                })
                .collect(),
            eu_json: <all_safeguards::EverySafeguard as Under<Gdpr>>::facts(),
            uk_json: <all_safeguards::EverySafeguard as Under<UkGdpr>>::facts(),
        }
    }
    fn verify(
        Observed {
            eea,
            all_valid_iso,
            all_eu_home,
            all_uk_third,
            uk_country,
            third_checks,
            eu_json,
            uk_json,
        }: Observed,
    ) -> Result<(), String> {
        same("EEA count", eea.len(), 30)?;
        ensure("EEA sorted unique", eea.windows(2).all(|w| w[0] < w[1]))?;
        ensure("all EEA codes valid ISO 3166-1", all_valid_iso)?;
        ensure("no EEA state is third country under Gdpr", all_eu_home)?;
        ensure(
            "every EEA state is third country under UkGdpr",
            all_uk_third,
        )?;
        same("UK_COUNTRY", uk_country, "GB")?;
        same(
            "third-country matrix",
            third_checks,
            vec![
                ("IS", false, true),
                ("LI", false, true),
                ("NO", false, true),
                ("GB", true, false),
                ("CH", true, true),
                ("US", true, true),
            ],
        )?;
        for sg in [
            "Adequacy",
            "BindingCorporateRules",
            "StandardClauses",
            "CodeOfConduct",
            "Certification",
            "AuthorisedClauses",
            "Derogation",
        ] {
            ensure(sg, eu_json.contains(sg))?;
        }
        for sg in [
            "Adequacy",
            "BindingCorporateRules",
            "Idta",
            "Addendum",
            "Derogation",
        ] {
            ensure(sg, uk_json.contains(sg))?;
        }
        Ok(())
    }
    verify(observed())
}

// [spec:pgorm:def:gdpr.activity/test]
// [spec:pgorm:def:gdpr.category/test]
// [spec:pgorm:def:gdpr.hold/test]
#[test]
fn all_activity_category_and_hold_variants_derive_cleanly() -> Result<(), String> {
    mod variants {
        use pgorm::personal::*;
        use pgorm_gdpr as gdpr;

        macro_rules! act {
            ($name:ident, $gate:ident, $wr:ident, #[$attr:ident($($k:tt)*)]) => {
                #[derive(Activity, gdpr::Activity)]
                #[pgorm(
                    purposes = ["testing"],
                    gate = $gate,
                    automated_decisions = [],
                    when_restricted = $wr,
                )]
                #[$attr($($k)*)]
                pub struct $name;
            };
        }

        act!(A1, opt_in, stop, #[gdpr(basis = Consent, special = ExplicitConsent, direct_marketing = true)]);
        #[derive(Activity, gdpr::Activity)]
        #[pgorm(
            purposes = ["testing"],
            gate = none,
            automated_decisions = ["auto"],
            when_restricted = continue,
        )]
        #[gdpr(
            basis = Contract,
            special = Employment,
            direct_marketing = false,
            automated = Contract,
            restricted = LegalClaims,
        )]
        pub struct A2;
        act!(A3, none, continue, #[gdpr(basis = LegalObligation, special = VitalInterests, criminal = OfficialAuthority, direct_marketing = false, restricted = OthersRights)]);
        act!(A4, none, continue, #[gdpr(basis = VitalInterests, special = NotForProfit, direct_marketing = false, restricted = PublicInterest)]);
        act!(A5, opt_in, continue, #[gdpr(basis = PublicTask, special = MadePublic, direct_marketing = false, restricted = Consent)]);
        #[derive(Activity, gdpr::Activity)]
        #[pgorm(
            purposes = ["testing"],
            gate = opt_out,
            automated_decisions = ["auto"],
            when_restricted = stop,
        )]
        #[gdpr(
            basis = LegitimateInterests,
            special = SubstantialPublicInterest,
            criminal = AuthorisedByLaw("Act"),
            direct_marketing = true,
            automated = AuthorisedByLaw("Act"),
        )]
        pub struct A6;
        act!(A7, none, stop, #[uk_gdpr(basis = RecognisedLegitimateInterest, special = LegalClaims, direct_marketing = false)]);
        act!(A8, none, stop, #[gdpr(basis = PublicTask, special = HealthOrSocialCare, direct_marketing = false)]);
        act!(A9, none, stop, #[gdpr(basis = PublicTask, special = PublicHealth, direct_marketing = false)]);
        act!(A10, none, stop, #[gdpr(basis = PublicTask, special = ArchivingOrResearch, direct_marketing = false)]);

        macro_rules! cat {
            ($name:ident, $act:ident, $special:ident) => {
                #[derive(PersonalData, gdpr::Category)]
                #[pgorm(activity = $act, retain = until_erasure, erase = null)]
                #[gdpr(special = $special)]
                pub struct $name;
            };
        }
        cat!(C1, A1, RacialOrEthnicOrigin);
        cat!(C2, A1, PoliticalOpinions);
        cat!(C3, A1, ReligiousOrPhilosophicalBeliefs);
        cat!(C4, A1, TradeUnionMembership);
        cat!(C5, A1, Genetic);
        cat!(C6, A1, Biometric);
        cat!(C7, A6, Health);
        cat!(C8, A1, SexLifeOrOrientation);

        #[derive(PersonalData, gdpr::Category)]
        #[pgorm(activity = A3, retain = until_erasure, erase = null)]
        #[gdpr(criminal)]
        pub struct CCrim;

        #[derive(PersonalData, gdpr::Category)]
        #[pgorm(activity = A2, retain = until_erasure, erase = null)]
        pub struct COrd;

        #[derive(Hold, gdpr::Hold)]
        #[gdpr(ground = Expression)]
        pub struct H1;
        #[derive(Hold, gdpr::Hold)]
        #[gdpr(ground = LegalObligation)]
        pub struct H2;
        #[derive(Hold, gdpr::Hold)]
        #[gdpr(ground = PublicHealth)]
        pub struct H3;
        #[derive(Hold, gdpr::Hold)]
        #[gdpr(ground = ArchivingOrResearch)]
        pub struct H4;
        #[derive(Hold, gdpr::Hold)]
        #[gdpr(ground = LegalClaims)]
        pub struct H5;
    }

    struct Observed {
        a7_uk: String,
        c7: String,
        c_crim: String,
        c_ord: String,
        holds: Vec<String>,
        runtime_checks_clean: bool,
    }
    fn observed() -> Observed {
        let a7_uk = <variants::A7 as Under<UkGdpr>>::facts();
        let c7 = <variants::C7 as Under<Gdpr>>::facts();
        let c_crim = <variants::CCrim as Under<Gdpr>>::facts();
        let c_ord = <variants::COrd as Under<Gdpr>>::facts();
        let holds = vec![
            <variants::H1 as Under<Gdpr>>::facts(),
            <variants::H2 as Under<Gdpr>>::facts(),
            <variants::H3 as Under<Gdpr>>::facts(),
            <variants::H4 as Under<Gdpr>>::facts(),
            <variants::H5 as Under<Gdpr>>::facts(),
        ];
        let a7_ok = check::activity_basis(
            RegimeKind::UkGdpr,
            "a7",
            &<variants::A7 as pgorm_gdpr::ActivityOf<UkGdpr>>::FACTS,
        )
        .is_empty();
        let c7_ok =
            check::category_kind("c7", &<variants::C7 as pgorm_gdpr::CategoryOf<Gdpr>>::FACTS)
                .is_empty();
        let h1_ok =
            check::hold_ground("h1", &<variants::H1 as pgorm_gdpr::HoldOf<Gdpr>>::FACTS).is_empty();
        Observed {
            a7_uk,
            c7,
            c_crim,
            c_ord,
            holds,
            runtime_checks_clean: a7_ok && c7_ok && h1_ok,
        }
    }
    fn verify(
        Observed {
            a7_uk,
            c7,
            c_crim,
            c_ord,
            holds,
            runtime_checks_clean,
        }: Observed,
    ) -> Result<(), String> {
        ensure("A7 RLI", a7_uk.contains("RecognisedLegitimateInterest"))?;
        ensure("C7 Health", c7.contains("Health"))?;
        same("criminal category", c_crim, r#"{"criminal":true}"#)?;
        same("ordinary category", c_ord, r#"{"criminal":false}"#)?;
        ensure("derived facts pass check fns", runtime_checks_clean)?;
        same(
            "hold grounds",
            holds,
            vec![
                r#"{"ground":"Expression"}"#.to_owned(),
                r#"{"ground":"LegalObligation"}"#.to_owned(),
                r#"{"ground":"PublicHealth"}"#.to_owned(),
                r#"{"ground":"ArchivingOrResearch"}"#.to_owned(),
                r#"{"ground":"LegalClaims"}"#.to_owned(),
            ],
        )
    }
    verify(observed())
}

fn snapshot_messages() -> String {
    let mut text = String::new();
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/gdpr-fail");
    for entry in std::fs::read_dir(dir).expect("gdpr-fail directory") {
        let path = entry.expect("snapshot entry").path();
        if path.extension().is_some_and(|ext| ext == "stderr") {
            text.push_str(&std::fs::read_to_string(&path).expect("read snapshot"));
        }
    }
    text
}

// [spec:pgorm:req:gdpr.checks/test]
#[test]
fn runtime_refusals_match_snapshots() -> Result<(), String> {
    struct Observed {
        snapshots: String,
        single_refusals: Vec<Vec<String>>,
        cat_hold_refusals: Vec<Vec<String>>,
        bad_json: Vec<String>,
        gdpr_shape_refusal: Vec<String>,
        uk_shape_ok: bool,
    }
    fn observed() -> Observed {
        let de_rec = RecipientDef::new("unlisted_country", RecipientKind::Processor, ["DE"]);
        let us_rec = RecipientDef::new("missing_eu_transfer", RecipientKind::Processor, ["US"]);
        let gb_rec = RecipientDef::new("uk_not_third_country", RecipientKind::Processor, ["GB"]);
        let fr_rec = RecipientDef::new("invalid_org_safeguard", RecipientKind::ThirdParty, ["FR"]);
        let act = |name: &str, gate: Gate, auto: &[&str], wr: WhenRestricted| {
            ActivityDef::new(name, ["p"], gate, auto.iter().copied()).with_when_restricted(wr)
        };
        let single_refusals = vec![
            Gdpr::refusals(
                Declaration::Recipient(&de_rec),
                r#"{"transfers":[{"country":"US","safeguard":"StandardClauses"}]}"#,
            ),
            Gdpr::refusals(
                Declaration::Recipient(&RecipientDef::new(
                    "eea_not_third_country",
                    RecipientKind::Processor,
                    ["DE"],
                )),
                r#"{"transfers":[{"country":"DE","safeguard":"Adequacy"}]}"#,
            ),
            UkGdpr::refusals(
                Declaration::Recipient(&gb_rec),
                r#"{"transfers":[{"country":"GB","safeguard":"Adequacy"}]}"#,
            ),
            Gdpr::refusals(Declaration::Recipient(&us_rec), r#"{"transfers":[]}"#),
            UkGdpr::refusals(
                Declaration::Recipient(&RecipientDef::new(
                    "missing_uk_transfer",
                    RecipientKind::Processor,
                    ["DE"],
                )),
                r#"{"transfers":[]}"#,
            ),
            Gdpr::refusals(
                Declaration::Recipient(&RecipientDef::new(
                    "uk_safeguard_in_eu",
                    RecipientKind::Processor,
                    ["US"],
                )),
                r#"{"transfers":[{"country":"US","safeguard":"Idta"}]}"#,
            ),
            UkGdpr::refusals(
                Declaration::Recipient(&RecipientDef::new(
                    "eu_safeguard_in_uk",
                    RecipientKind::Processor,
                    ["US"],
                )),
                r#"{"transfers":[{"country":"US","safeguard":"StandardClauses"}]}"#,
            ),
            Gdpr::refusals(
                Declaration::Recipient(&fr_rec),
                r#"{"transfers":[],"organisation":"Idta"}"#,
            ),
            Gdpr::refusals(
                Declaration::Recipient(&RecipientDef::new(
                    "duplicate_transfer",
                    RecipientKind::Processor,
                    ["US"],
                )),
                r#"{"transfers":[{"country":"US","safeguard":"Adequacy"},{"country":"US","safeguard":"Derogation"}]}"#,
            ),
            Gdpr::refusals(
                Declaration::Activity(&act("missing_basis", Gate::None, &[], WhenRestricted::Stop)),
                r#"{"direct_marketing":false}"#,
            ),
            Gdpr::refusals(
                Declaration::Activity(&act(
                    "missing_direct_marketing",
                    Gate::None,
                    &[],
                    WhenRestricted::Stop,
                )),
                r#"{"basis":"Contract"}"#,
            ),
            Gdpr::refusals(
                Declaration::Activity(&act(
                    "uk_basis_in_eu",
                    Gate::None,
                    &[],
                    WhenRestricted::Stop,
                )),
                r#"{"basis":"RecognisedLegitimateInterest","direct_marketing":false}"#,
            ),
            Gdpr::refusals(
                Declaration::Activity(&act(
                    "consent_ungated",
                    Gate::None,
                    &[],
                    WhenRestricted::Stop,
                )),
                r#"{"basis":"Consent","direct_marketing":false}"#,
            ),
            Gdpr::refusals(
                Declaration::Activity(&act(
                    "direct_marketing_ungated",
                    Gate::None,
                    &[],
                    WhenRestricted::Stop,
                )),
                r#"{"basis":"LegitimateInterests","direct_marketing":true}"#,
            ),
            Gdpr::refusals(
                Declaration::Activity(&act(
                    "automated_missing_ground",
                    Gate::None,
                    &["credit limit"],
                    WhenRestricted::Stop,
                )),
                r#"{"basis":"Contract","direct_marketing":false}"#,
            ),
            Gdpr::refusals(
                Declaration::Activity(&act(
                    "automated_consent_ungated",
                    Gate::None,
                    &["credit limit"],
                    WhenRestricted::Stop,
                )),
                r#"{"basis":"Contract","direct_marketing":false,"automated":"ExplicitConsent"}"#,
            ),
            Gdpr::refusals(
                Declaration::Activity(&act(
                    "automated_without_decisions",
                    Gate::None,
                    &[],
                    WhenRestricted::Stop,
                )),
                r#"{"basis":"Contract","direct_marketing":false,"automated":"Contract"}"#,
            ),
            Gdpr::refusals(
                Declaration::Activity(&act(
                    "restricted_missing_ground",
                    Gate::None,
                    &[],
                    WhenRestricted::Continue,
                )),
                r#"{"basis":"LegalObligation","direct_marketing":false}"#,
            ),
            Gdpr::refusals(
                Declaration::Activity(&act(
                    "restricted_consent_not_opt_in",
                    Gate::OptOut,
                    &[],
                    WhenRestricted::Continue,
                )),
                r#"{"basis":"Contract","direct_marketing":false,"restricted":"Consent"}"#,
            ),
        ];

        let plain_act = act("plain_activity", Gate::None, &[], WhenRestricted::Stop).with_facts(
            RegimeFacts::new().with("gdpr", r#"{"basis":"Contract","direct_marketing":false}"#),
        );
        let auto_hc_act = act(
            "automated_health_care",
            Gate::None,
            &["priority"],
            WhenRestricted::Stop,
        )
        .with_facts(RegimeFacts::new().with(
            "gdpr",
            r#"{"basis":"Contract","special":"HealthOrSocialCare","direct_marketing":false,"automated":"Contract"}"#,
        ));

        let cat_both = CategoryDef::personal(
            "both_special_and_criminal",
            [plain_act.clone()],
            Retain::UntilErasure,
            Erase::Null,
        );
        let cat_special = CategoryDef::personal(
            "special_without_condition",
            [plain_act.clone()],
            Retain::UntilErasure,
            Erase::Null,
        );
        let cat_crim = CategoryDef::personal(
            "criminal_without_authority",
            [plain_act],
            Retain::UntilErasure,
            Erase::Null,
        );
        let cat_auto_spec = CategoryDef::personal(
            "automated_special_disallowed",
            [auto_hc_act],
            Retain::UntilErasure,
            Erase::Null,
        );
        let hold_none = HoldDef::new("hold_without_ground");
        let hold_bad = HoldDef::new("hold_invalid_ground");

        let cat_hold_refusals = vec![
            Gdpr::refusals(
                Declaration::Category(&cat_both),
                r#"{"special":"Health","criminal":true}"#,
            ),
            Gdpr::refusals(
                Declaration::Category(&cat_special),
                r#"{"special":"Health","criminal":false}"#,
            ),
            Gdpr::refusals(Declaration::Category(&cat_crim), r#"{"criminal":true}"#),
            Gdpr::refusals(
                Declaration::Category(&cat_auto_spec),
                r#"{"special":"Health","criminal":false}"#,
            ),
            Gdpr::refusals(Declaration::Hold(&hold_none), r#"{}"#),
            Gdpr::refusals(Declaration::Hold(&hold_bad), r#"{"ground":"Convenience"}"#),
        ];

        let bad_json = Gdpr::refusals(
            Declaration::Hold(&hold_none),
            r#"{"ground":"LegalClaims","unknown":1}"#,
        );

        let make_uk_shape = || {
            let uk_only_act =
                ActivityDef::new("uk_only", ["fraud"], Gate::None, Vec::<String>::new())
                    .with_facts(RegimeFacts::new().with(
                        "uk_gdpr",
                        r#"{"basis":"RecognisedLegitimateInterest","direct_marketing":false}"#,
                    ));
            let uk_only_cat =
                CategoryDef::personal("uk_cat", [uk_only_act], Retain::UntilErasure, Erase::Null)
                    .with_facts(RegimeFacts::new().with("uk_gdpr", r#"{"criminal":false}"#));
            TableShape::new(
                TableName::Table(Name::runtime("uk_only_tbl")),
                vec![
                    TableColumn::new(
                        "id",
                        ColumnType::BigInteger
                            .def()
                            .subject(SubjectDef::new("customer", ColumnType::BigInteger)),
                    ),
                    TableColumn::new(
                        "val",
                        ColumnType::Text
                            .def()
                            .nullable()
                            .personal(uk_only_cat, Link::Row),
                    ),
                ],
            )
            .and_then(|s| s.with_primary_key(&["id"]))
            .expect("valid shape")
        };

        let gdpr_shape_refusal = match Inventory::<(Gdpr,)>::new()
            .functions(FunctionSecurity::Invoker)
            .evidence(Period::Years(3), domain::EvidenceHold)
            .shape(make_uk_shape())
            .build()
        {
            Err(Error::Personal(PersonalError::Declaration(r))) => r,
            other => vec![format!("unexpected: {other:?}")],
        };
        let uk_shape_ok = Inventory::<(UkGdpr,)>::new()
            .functions(FunctionSecurity::Invoker)
            .evidence(Period::Years(3), domain::EvidenceHold)
            .shape(make_uk_shape())
            .build()
            .is_ok();

        Observed {
            snapshots: snapshot_messages(),
            single_refusals,
            cat_hold_refusals,
            bad_json,
            gdpr_shape_refusal,
            uk_shape_ok,
        }
    }
    fn verify(
        Observed {
            snapshots,
            single_refusals,
            cat_hold_refusals,
            bad_json,
            gdpr_shape_refusal,
            uk_shape_ok,
        }: Observed,
    ) -> Result<(), String> {
        for refusals in &single_refusals {
            same("single refusal count", refusals.len(), 1)?;
            ensure(
                &format!("snapshot holds `{}`", refusals[0]),
                snapshots.contains(&refusals[0]),
            )?;
        }
        for refusals in &cat_hold_refusals {
            ensure("non-empty cat/hold refusal", !refusals.is_empty())?;
            ensure(
                &format!("snapshot holds `{}`", refusals[0]),
                snapshots.contains(&refusals[0]),
            )?;
        }
        same("bad JSON refusal count", bad_json.len(), 1)?;
        ensure(
            "bad JSON mentions cannot be read",
            bad_json[0].contains("cannot be read"),
        )?;
        ensure(
            "Gdpr refuses uk_gdpr-only shape",
            gdpr_shape_refusal
                .iter()
                .any(|r| r.contains("declares no facts of the regime `gdpr`")),
        )?;
        ensure("UkGdpr accepts uk_gdpr-only shape", uk_shape_ok)
    }
    verify(observed())
}

// [spec:pgorm:req:gdpr.records/test]
#[test]
fn controller_records_across_regimes() -> Result<(), String> {
    struct Observed {
        eq_report_trait: bool,
        eu_regime_count: usize,
        eu_activity_names: Vec<String>,
        orders_label: String,
        orders_purposes: Vec<String>,
        orders_basis: String,
        orders_dm: bool,
        orders_subjects: Vec<(String, String)>,
        email_kind: CategoryKind,
        email_source: String,
        email_pseudonymised: bool,
        email_note: Option<String>,
        email_columns: Vec<(String, String)>,
        billing_hold: Option<(String, String)>,
        triage_special: Option<String>,
        triage_automated: Option<OwnedGround>,
        triage_cat_kind: CategoryKind,
        org_safeguard: Option<String>,
        org_transfers: Vec<(String, String)>,
        vetting_criminal: Option<OwnedGround>,
        vetting_cat_kind: CategoryKind,
        json_has_controller: bool,
        json_has_security: bool,
        eu_md: String,
        both_regime_count: usize,
        eu_fraud_basis: String,
        uk_fraud_basis: String,
        eu_fraud_transfers: Vec<(String, String)>,
        uk_fraud_transfers: Vec<(String, String)>,
        both_md: String,
    }
    fn observed() -> Observed {
        let eu_inv = Inventory::<(Gdpr,), domain::TenantId>::new()
            .entity::<customer_table::Entity>()
            .entity::<tenant_message_table::Entity>()
            .functions(FunctionSecurity::Definer)
            .evidence(Period::Years(3), domain::EvidenceHold)
            .build()
            .expect("GDPR inventory builds");

        let records = Records::of(&eu_inv);
        let eq_report_trait = records == Records::of_inventory(&eu_inv, &());
        let eu = records.regime("gdpr").expect("gdpr regime present");
        let eu_activity_names = eu.activities.iter().map(|a| a.name.clone()).collect();

        let orders = eu
            .activities
            .iter()
            .find(|a| a.name == "orders")
            .expect("orders");
        let email_cat = orders
            .categories
            .iter()
            .find(|c| c.name == "email")
            .expect("email");
        let billing_cat = orders
            .categories
            .iter()
            .find(|c| c.name == "billing_address")
            .expect("billing_address");
        let triage = eu
            .activities
            .iter()
            .find(|a| a.name == "health_triage")
            .expect("health_triage");
        let global_org = triage
            .recipients
            .iter()
            .find(|r| r.name == "global_org")
            .expect("global_org");
        let vetting = eu
            .activities
            .iter()
            .find(|a| a.name == "vetting")
            .expect("vetting");

        let json = serde_json::to_value(&records).expect("Records serializes");
        let eu_md = records.to_string();

        let both_inv = Inventory::<(Gdpr, UkGdpr), domain::TenantId>::new()
            .entity::<customer_table::Entity>()
            .entity::<tenant_message_table::Entity>()
            .functions(FunctionSecurity::Definer)
            .evidence(Period::Years(3), domain::EvidenceHold)
            .build()
            .expect("dual-regime inventory builds");
        let both_records = Records::of(&both_inv);
        let eu_fraud = both_records
            .regime("gdpr")
            .expect("gdpr")
            .activities
            .iter()
            .find(|a| a.name == "fraud_monitoring")
            .expect("eu fraud");
        let uk_fraud = both_records
            .regime("uk_gdpr")
            .expect("uk_gdpr")
            .activities
            .iter()
            .find(|a| a.name == "fraud_monitoring")
            .expect("uk fraud");

        Observed {
            eq_report_trait,
            eu_regime_count: records.regimes.len(),
            eu_activity_names,
            orders_label: orders.label.clone(),
            orders_purposes: orders.purposes.clone(),
            orders_basis: orders.basis.clone(),
            orders_dm: orders.direct_marketing,
            orders_subjects: orders
                .subjects
                .iter()
                .map(|s| (s.name.clone(), s.label.clone()))
                .collect(),
            email_kind: email_cat.kind.clone(),
            email_source: email_cat.source.clone(),
            email_pseudonymised: email_cat.retention.kept_pseudonymised,
            email_note: email_cat.retention.note.clone(),
            email_columns: email_cat
                .columns
                .iter()
                .map(|c| (c.table.clone(), c.column.clone()))
                .collect(),
            billing_hold: billing_cat
                .retention
                .hold
                .as_ref()
                .map(|h| (h.name.clone(), h.ground.clone())),
            triage_special: triage.special.clone(),
            triage_automated: triage.automated.clone(),
            triage_cat_kind: triage.categories[0].kind.clone(),
            org_safeguard: global_org.organisation.clone(),
            org_transfers: global_org
                .transfers
                .iter()
                .map(|t| (t.country.clone(), t.safeguard.clone()))
                .collect(),
            vetting_criminal: vetting.criminal.clone(),
            vetting_cat_kind: vetting.categories[0].kind.clone(),
            json_has_controller: json.get("controller").is_some(),
            json_has_security: json.get("security_measures").is_some(),
            eu_md,
            both_regime_count: both_records.regimes.len(),
            eu_fraud_basis: eu_fraud.basis.clone(),
            uk_fraud_basis: uk_fraud.basis.clone(),
            eu_fraud_transfers: eu_fraud.recipients[0]
                .transfers
                .iter()
                .map(|t| (t.country.clone(), t.safeguard.clone()))
                .collect(),
            uk_fraud_transfers: uk_fraud.recipients[0]
                .transfers
                .iter()
                .map(|t| (t.country.clone(), t.safeguard.clone()))
                .collect(),
            both_md: both_records.to_string(),
        }
    }
    fn verify(
        Observed {
            eq_report_trait,
            eu_regime_count,
            eu_activity_names,
            orders_label,
            orders_purposes,
            orders_basis,
            orders_dm,
            orders_subjects,
            email_kind,
            email_source,
            email_pseudonymised,
            email_note,
            email_columns,
            billing_hold,
            triage_special,
            triage_automated,
            triage_cat_kind,
            org_safeguard,
            org_transfers,
            vetting_criminal,
            vetting_cat_kind,
            json_has_controller,
            json_has_security,
            eu_md,
            both_regime_count,
            eu_fraud_basis,
            uk_fraud_basis,
            eu_fraud_transfers,
            uk_fraud_transfers,
            both_md,
        }: Observed,
    ) -> Result<(), String> {
        ensure("ReportOfInventory agrees with Records::of", eq_report_trait)?;
        same("EU regime count", eu_regime_count, 1)?;
        same(
            "controller activities (excluding processor tenant_mail)",
            eu_activity_names,
            vec![
                "fraud_monitoring".to_owned(),
                "health_triage".to_owned(),
                "newsletter".to_owned(),
                "orders".to_owned(),
                "vetting".to_owned(),
            ],
        )?;
        same("orders label", orders_label, "Order fulfilment")?;
        same(
            "orders purposes",
            orders_purposes,
            vec!["taking and fulfilling orders".to_owned()],
        )?;
        same("orders basis", orders_basis, "Contract")?;
        ensure("orders not direct marketing", !orders_dm)?;
        same(
            "orders subjects",
            orders_subjects,
            vec![("customer".to_owned(), "Customers".to_owned())],
        )?;
        same("email kind", email_kind, CategoryKind::Ordinary)?;
        same("email source", email_source, "subject")?;
        ensure("email kept pseudonymised", email_pseudonymised)?;
        ensure(
            "email note mentions kept pseudonymised and Art. 4(5)",
            email_note
                .as_deref()
                .is_some_and(|n| n.contains("kept pseudonymised") && n.contains("Art. 4(5)")),
        )?;
        same(
            "email columns",
            email_columns,
            vec![("customer".to_owned(), "email".to_owned())],
        )?;
        same(
            "billing hold",
            billing_hold,
            Some(("tax_hold".to_owned(), "LegalObligation".to_owned())),
        )?;
        same(
            "triage special",
            triage_special.as_deref(),
            Some("ExplicitConsent"),
        )?;
        same(
            "triage automated",
            triage_automated,
            Some(OwnedGround {
                kind: "ExplicitConsent".to_owned(),
                law: None,
            }),
        )?;
        same(
            "triage cat kind",
            triage_cat_kind,
            CategoryKind::Special("Health".to_owned()),
        )?;
        same(
            "org safeguard",
            org_safeguard.as_deref(),
            Some("Derogation"),
        )?;
        same(
            "org transfers",
            org_transfers,
            vec![("CH".to_owned(), "Adequacy".to_owned())],
        )?;
        same(
            "vetting criminal",
            vetting_criminal,
            Some(OwnedGround {
                kind: "AuthorisedByLaw".to_owned(),
                law: Some("Police Act 1997".to_owned()),
            }),
        )?;
        same("vetting cat kind", vetting_cat_kind, CategoryKind::Criminal)?;
        ensure("no controller field", !json_has_controller)?;
        ensure("no security_measures field", !json_has_security)?;
        ensure(
            "md heading",
            eu_md.contains("# Record of processing activities (GDPR)"),
        )?;
        ensure(
            "md orders section",
            eu_md.contains("## Order fulfilment (`orders`)"),
        )?;
        ensure(
            "md pseudonymised note",
            eu_md.contains("kept pseudonymised"),
        )?;
        ensure(
            "md Art. 9(2)",
            eu_md.contains("Art. 9(2) condition: ExplicitConsent"),
        )?;
        ensure(
            "md Art. 10",
            eu_md.contains("Art. 10 authority: AuthorisedByLaw(Police Act 1997)"),
        )?;
        ensure(
            "md Art. 22(2)",
            eu_md.contains("Art. 22(2) ground: ExplicitConsent"),
        )?;
        ensure(
            "md org safeguard",
            eu_md.contains("International organisation safeguard: Derogation"),
        )?;
        ensure(
            "md excludes processor activity",
            !eu_md.contains("tenant_mail"),
        )?;
        ensure(
            "md omits security measures",
            !eu_md.to_lowercase().contains("security measure"),
        )?;
        same("dual regime count", both_regime_count, 2)?;
        same("EU fraud basis", eu_fraud_basis, "LegitimateInterests")?;
        same(
            "UK fraud basis",
            uk_fraud_basis,
            "RecognisedLegitimateInterest",
        )?;
        same("EU fraud transfers (DE in EEA)", eu_fraud_transfers, vec![])?;
        same(
            "UK fraud transfers (DE third country)",
            uk_fraud_transfers,
            vec![("DE".to_owned(), "Adequacy".to_owned())],
        )?;
        ensure("dual md has GDPR", both_md.contains("## GDPR"))?;
        ensure("dual md has UK GDPR", both_md.contains("## UK GDPR"))
    }
    verify(observed())
}

// [spec:pgorm:req:gdpr.processor-records/test]
#[test]
fn processor_records_per_customer() -> Result<(), String> {
    struct Observed {
        eq_report_trait: bool,
        regime_count: usize,
        eu_customer_names: Vec<(String, String, String)>,
        eu_activity_names: Vec<String>,
        eu_purposes: Vec<String>,
        eu_category_names: Vec<String>,
        eu_mailer_transfers: Vec<(String, String)>,
        uk_mailer_transfers: Vec<(String, String)>,
        uk_eu_host_transfers: Vec<(String, String)>,
        json_has_security: bool,
        md: String,
    }
    fn observed() -> Observed {
        let both_inv = Inventory::<(Gdpr, UkGdpr), domain::TenantId>::new()
            .entity::<customer_table::Entity>()
            .entity::<tenant_message_table::Entity>()
            .functions(FunctionSecurity::Definer)
            .evidence(Period::Years(3), domain::EvidenceHold)
            .build()
            .expect("dual-regime inventory builds");

        let customers = [
            Customer::new("Acme Bakery Ltd", "dpo@acme.example", "tenant_id = 1"),
            Customer::new(
                "North Mill Co",
                "privacy@northmill.example",
                "tenant_id = 2",
            ),
        ];

        let proc = ProcessorRecords::of(&both_inv, &customers);
        let eq_report_trait = proc == ProcessorRecords::of_inventory(&both_inv, &customers);
        let eu = proc.regime("gdpr").expect("gdpr");
        let uk = proc.regime("uk_gdpr").expect("uk_gdpr");
        let eu_act = &eu.sections[0].activities[0];
        let uk_act = &uk.sections[0].activities[0];
        let eu_mailer = eu_act
            .recipients
            .iter()
            .find(|r| r.name == "us_mailer")
            .expect("us_mailer");
        let uk_mailer = uk_act
            .recipients
            .iter()
            .find(|r| r.name == "us_mailer")
            .expect("us_mailer");
        let uk_eu_host = uk_act
            .recipients
            .iter()
            .find(|r| r.name == "eu_hosting")
            .expect("eu_hosting");
        let json = serde_json::to_value(&proc).expect("ProcessorRecords serializes");

        Observed {
            eq_report_trait,
            regime_count: proc.regimes.len(),
            eu_customer_names: eu
                .sections
                .iter()
                .map(|s| {
                    (
                        s.customer.name.clone(),
                        s.customer.contact.clone(),
                        s.customer.context.clone(),
                    )
                })
                .collect(),
            eu_activity_names: eu.sections[0]
                .activities
                .iter()
                .map(|a| a.name.clone())
                .collect(),
            eu_purposes: eu_act.purposes.clone(),
            eu_category_names: eu_act.categories.iter().map(|c| c.name.clone()).collect(),
            eu_mailer_transfers: eu_mailer
                .transfers
                .iter()
                .map(|t| (t.country.clone(), t.safeguard.clone()))
                .collect(),
            uk_mailer_transfers: uk_mailer
                .transfers
                .iter()
                .map(|t| (t.country.clone(), t.safeguard.clone()))
                .collect(),
            uk_eu_host_transfers: uk_eu_host
                .transfers
                .iter()
                .map(|t| (t.country.clone(), t.safeguard.clone()))
                .collect(),
            json_has_security: json.get("security_measures").is_some(),
            md: proc.to_string(),
        }
    }
    fn verify(
        Observed {
            eq_report_trait,
            regime_count,
            eu_customer_names,
            eu_activity_names,
            eu_purposes,
            eu_category_names,
            eu_mailer_transfers,
            uk_mailer_transfers,
            uk_eu_host_transfers,
            json_has_security,
            md,
        }: Observed,
    ) -> Result<(), String> {
        ensure(
            "ReportOfInventory agrees with ProcessorRecords::of",
            eq_report_trait,
        )?;
        same("regime count", regime_count, 2)?;
        same(
            "customers",
            eu_customer_names,
            vec![
                (
                    "Acme Bakery Ltd".to_owned(),
                    "dpo@acme.example".to_owned(),
                    "tenant_id = 1".to_owned(),
                ),
                (
                    "North Mill Co".to_owned(),
                    "privacy@northmill.example".to_owned(),
                    "tenant_id = 2".to_owned(),
                ),
            ],
        )?;
        same(
            "only processor activity",
            eu_activity_names,
            vec!["tenant_mail".to_owned()],
        )?;
        same(
            "processor purposes",
            eu_purposes,
            vec!["delivering messages for tenant customers".to_owned()],
        )?;
        same(
            "processor categories",
            eu_category_names,
            vec!["tenant_message".to_owned()],
        )?;
        same(
            "EU mailer transfers",
            eu_mailer_transfers,
            vec![("US".to_owned(), "StandardClauses".to_owned())],
        )?;
        same(
            "UK mailer transfers",
            uk_mailer_transfers,
            vec![("US".to_owned(), "Addendum".to_owned())],
        )?;
        same(
            "UK DE transfers",
            uk_eu_host_transfers,
            vec![("DE".to_owned(), "Adequacy".to_owned())],
        )?;
        ensure("no security_measures field", !json_has_security)?;
        ensure("md customer 1", md.contains("Acme Bakery Ltd"))?;
        ensure("md contact 1", md.contains("dpo@acme.example"))?;
        ensure("md customer 2", md.contains("North Mill Co"))?;
        ensure(
            "md processor activity",
            md.contains("Tenant email delivery (`tenant_mail`)"),
        )?;
        ensure("md EU transfer", md.contains("US: StandardClauses"))?;
        ensure("md UK transfer", md.contains("US: Addendum"))?;
        ensure(
            "md excludes controller activity",
            !md.contains("Order fulfilment"),
        )?;
        ensure(
            "md omits security measures",
            !md.to_lowercase().contains("security measure"),
        )
    }
    verify(observed())
}

// [spec:pgorm:req:gdpr.portable/test]
#[tokio::test]
async fn portable_filters_live_export() -> Result<(), String> {
    struct Observed {
        full_table_count: usize,
        full_choices_count: usize,
        port_tables: Vec<String>,
        port_fields: Vec<String>,
        port_categories: Vec<String>,
        port_choices_count: usize,
        port_disclosures_count: usize,
        debug_text: String,
        json_text: String,
        uk_port_fields: Vec<String>,
    }
    async fn observed() -> Observed {
        dotenvy::from_filename(".env.local").ok();
        dotenvy::from_filename(".env").ok();
        let base_url = std::env::var("DATABASE_URL").expect("DATABASE_URL must be set");
        let db_name = pgorm_test_support::scoped_name("gdpr_portable");
        pgorm_test_support::create_database(&base_url, &db_name)
            .await
            .expect("create scratch db");

        let pool = pgorm::connect(pgorm_test_support::config(&base_url, &db_name));
        let db = pool.get().await.expect("checkout connection");

        db.batch_execute(
            "CREATE TABLE customer (
                id bigint PRIMARY KEY,
                email text,
                billing_address text,
                medical_notes text,
                dbs_result text,
                segment text,
                credit_score text,
                device_id text,
                created_at timestamptz NOT NULL DEFAULT now()
            );
            CREATE TABLE fraud_log (
                id serial PRIMARY KEY,
                customer_id bigint NOT NULL REFERENCES customer(id),
                fingerprint text
            );",
        )
        .await
        .expect("create tables");

        let inventory = Inventory::<(Gdpr,)>::new()
            .entity::<customer_table::Entity>()
            .entity::<fraud_only_table::Entity>()
            .functions(FunctionSecurity::Invoker)
            .evidence(Period::Years(3), domain::EvidenceHold)
            .build()
            .expect("GDPR inventory builds");

        db.batch_execute(inventory.migration_file("m1").text())
            .await
            .expect("install personal-data layer");

        db.batch_execute(
            "INSERT INTO customer
                (id, email, billing_address, medical_notes, dbs_result, segment, credit_score, device_id)
             VALUES
                (42, 'ada@example.com', '10 Downing St', 'peanut allergy', 'clear', 'vip', '780', 'dev-abc');
             INSERT INTO fraud_log (customer_id, fingerprint) VALUES (42, 'fp-999');",
        )
        .await
        .expect("seed customer");

        let subject = domain::CustomerId(42);
        inventory
            .opt_in(&db, &subject, domain::Newsletter)
            .await
            .expect("record choice");

        let full = inventory
            .export(&db, &subject)
            .await
            .expect("export subject");
        let port = portable(&full);

        let mut port_fields: Vec<String> = port.tables[0].rows[0]
            .fields
            .iter()
            .map(|f| f.field.clone())
            .collect();
        port_fields.sort();
        let mut port_categories: Vec<String> = port
            .categories
            .iter()
            .map(|c| c.name().to_owned())
            .collect();
        port_categories.sort();

        let debug_text = format!("{port:?}");
        let json_text = serde_json::to_string(&port).expect("portable export serializes");

        let uk_inv = Inventory::<(UkGdpr,)>::new()
            .entity::<customer_table::Entity>()
            .entity::<fraud_only_table::Entity>()
            .functions(FunctionSecurity::Invoker)
            .evidence(Period::Years(3), domain::EvidenceHold)
            .build()
            .expect("UkGdpr inventory builds");
        db.batch_execute(uk_inv.migration_file("m2").text())
            .await
            .expect("install uk layer");
        let uk_full = uk_inv
            .export(&db, &subject)
            .await
            .expect("uk export subject");
        let uk_port = portable(&uk_full);
        let mut uk_port_fields: Vec<String> = uk_port.tables[0].rows[0]
            .fields
            .iter()
            .map(|f| f.field.clone())
            .collect();
        uk_port_fields.sort();

        let full_table_count = full.tables.len();
        let full_choices_count = full.choices.len();
        let port_tables = port.tables.iter().map(|t| t.table.clone()).collect();
        let port_choices_count = port.choices.len();
        let port_disclosures_count = port.disclosures.len();

        drop(db);
        drop(pool);
        pgorm_test_support::drop_database(&base_url, &db_name)
            .await
            .expect("drop scratch db");

        Observed {
            full_table_count,
            full_choices_count,
            port_tables,
            port_fields,
            port_categories,
            port_choices_count,
            port_disclosures_count,
            debug_text,
            json_text,
            uk_port_fields,
        }
    }
    fn verify(
        Observed {
            full_table_count,
            full_choices_count,
            port_tables,
            port_fields,
            port_categories,
            port_choices_count,
            port_disclosures_count,
            debug_text,
            json_text,
            uk_port_fields,
        }: Observed,
    ) -> Result<(), String> {
        same("full tables", full_table_count, 2)?;
        same("full choices", full_choices_count, 1)?;
        same(
            "portable tables (fraud_log dropped)",
            port_tables,
            vec!["customer".to_owned()],
        )?;
        same(
            "portable fields (Subject + Consent/Contract only)",
            port_fields,
            vec![
                "billing_address".to_owned(),
                "email".to_owned(),
                "medical_notes".to_owned(),
            ],
        )?;
        same(
            "portable categories",
            port_categories,
            vec![
                "billing_address".to_owned(),
                "email".to_owned(),
                "medical_notes".to_owned(),
            ],
        )?;
        same("portable choices cleared", port_choices_count, 0)?;
        same("portable disclosures cleared", port_disclosures_count, 0)?;
        ensure(
            "Debug masks values",
            !debug_text.contains("ada@example.com"),
        )?;
        ensure(
            "Serialize includes portable value",
            json_text.contains("ada@example.com"),
        )?;
        ensure(
            "Serialize excludes fraud_log",
            !json_text.contains("fp-999"),
        )?;
        ensure(
            "Serialize excludes third-party score",
            !json_text.contains("780"),
        )?;
        ensure(
            "Serialize excludes derived segment",
            !json_text.contains("vip"),
        )?;
        ensure(
            "Serialize excludes legal-obligation check",
            !json_text.contains("clear"),
        )?;
        same(
            "UK GDPR portable fields",
            uk_port_fields,
            vec![
                "billing_address".to_owned(),
                "email".to_owned(),
                "medical_notes".to_owned(),
            ],
        )
    }
    verify(observed().await)
}
