//! Derive-level tests for `pgorm-ccpa`: verifying typed `FACTS`, JSON
//! serialization via `Under<Ccpa>`, all enum variants, and `CcpaActivities`
//! compile-time cross-declaration constants.

use std::fmt::Debug;

use pgorm::personal::{PersonalData, Under};
use pgorm_ccpa::{
    ActivityFacts, CategoryFacts, Ccpa, CcpaActivities, CcpaActivity, CcpaCategory, CcpaHold,
    CcpaRecipient, HoldFacts, RecipientFacts,
};

mod privacy {
    use pgorm::personal::*;
    use pgorm_ccpa as ccpa;

    #[derive(Recipient, ccpa::Recipient)]
    #[pgorm(kind = Processor, countries = ["US"])]
    #[ccpa(kind = ServiceProvider)]
    pub struct Hosting;

    #[derive(Recipient, ccpa::Recipient)]
    #[pgorm(kind = Processor, countries = ["US"])]
    #[ccpa(kind = Contractor)]
    pub struct Analytics;

    #[derive(Recipient, ccpa::Recipient)]
    #[pgorm(kind = ThirdParty, countries = ["US"])]
    #[ccpa(kind = ThirdParty)]
    pub struct AdNetwork;

    #[derive(Activity, ccpa::Activity)]
    #[pgorm(
        purposes = ["operating customer accounts"],
        recipients = (Hosting,),
        gate = none,
        automated_decisions = ["spam filtering"],
    )]
    #[ccpa(
        business_purposes = [
            PerformingServices,
            Security,
            Debugging,
            Auditing,
            ShortTermTransient,
            AdvertisingAndMarketing,
            InternalResearch,
            QualityAndSafety,
        ],
        sold = false,
        shared = false,
        sensitive_use = Permitted,
        significant_decisions = [("spam filtering", NotSignificant)],
    )]
    pub struct AccountOps;

    #[derive(Activity, ccpa::Activity)]
    #[pgorm(
        purposes = ["hiring evaluation"],
        recipients = (Analytics,),
        gate = none,
        automated_decisions = ["candidate ranking"],
    )]
    #[ccpa(
        commercial_purposes = ["evaluating job applicants"],
        sold = false,
        shared = false,
        sensitive_use = NotInferring,
        significant_decisions = [("candidate ranking", Employment)],
        appeal,
    )]
    pub struct Hiring;

    #[derive(Activity, ccpa::Activity)]
    #[pgorm(
        purposes = ["targeted advertising"],
        recipients = (AdNetwork,),
        gate = opt_out,
        automated_decisions = ["credit offer", "housing offer", "education offer", "health offer"],
    )]
    #[ccpa(
        business_purposes = [AdvertisingAndMarketing],
        commercial_purposes = ["funding free tier through ad partnerships"],
        sold = true,
        shared = true,
        sensitive_use = Beyond,
        significant_decisions = [
            ("credit offer", FinancialOrLending),
            ("housing offer", Housing),
            ("education offer", Education),
            ("health offer", Healthcare),
        ],
    )]
    pub struct Marketing;

    #[derive(Activity, ccpa::Activity)]
    #[pgorm(purposes = ["billing"], gate = none, automated_decisions = [])]
    #[ccpa(business_purposes = PerformingServices, sold = false, shared = false)]
    pub struct Billing;

    #[derive(Hold, ccpa::Hold)]
    #[ccpa(exception = Transaction)]
    pub struct TransactionHold;

    #[derive(Hold, ccpa::Hold)]
    #[ccpa(exception = Security)]
    pub struct SecurityHold;

    #[derive(Hold, ccpa::Hold)]
    #[ccpa(exception = Debugging)]
    pub struct DebuggingHold;

    #[derive(Hold, ccpa::Hold)]
    #[ccpa(exception = FreeSpeech)]
    pub struct FreeSpeechHold;

    #[derive(Hold, ccpa::Hold)]
    #[ccpa(exception = CalEcpa)]
    pub struct CalEcpaHold;

    #[derive(Hold, ccpa::Hold)]
    #[ccpa(exception = Research)]
    pub struct ResearchHold;

    #[derive(Hold, ccpa::Hold)]
    #[ccpa(exception = InternalUses)]
    pub struct InternalUsesHold;

    #[derive(Hold, ccpa::Hold)]
    #[ccpa(exception = LegalObligation)]
    pub struct LegalHold;

    #[derive(PersonalData, ccpa::Category)]
    #[pgorm(
        activity = (AccountOps, Hiring),
        retain(for = years(5), from = created_at),
        erase = null,
        hold = LegalHold,
    )]
    #[ccpa(category = CustomerRecords, sensitive = Health)]
    pub struct HealthRecord;

    #[derive(PersonalData, ccpa::Category)]
    #[pgorm(activity = (AccountOps, Billing), retain = until_erasure, erase = pseudonymise)]
    #[ccpa(category = Identifiers, retention_criteria = "until account deletion")]
    pub struct AccountEmail;
}

fn same<T: PartialEq + Debug>(what: &str, seen: T, expected: T) -> Result<(), String> {
    match seen == expected {
        true => Ok(()),
        false => Err(format!("{what}: {seen:?}, expected {expected:?}")),
    }
}

// [spec:pgorm:def:ccpa.regime/test]    derives write typed CCPA facts and Under<Ccpa> JSON
// [spec:pgorm:def:ccpa.recipient/test] ccpa::Recipient records ServiceProvider, Contractor and ThirdParty
// [spec:pgorm:def:ccpa.activity/test]  ccpa::Activity records business/commercial purposes, sold, shared, sensitive_use, significant_decisions and appeal
// [spec:pgorm:def:ccpa.category/test]  ccpa::Category records category, sensitive and retention_criteria
// [spec:pgorm:def:ccpa.hold/test]      ccpa::Hold records all eight §1798.105(d) deletion exceptions
#[test]
fn derives_emit_typed_facts_and_json() -> Result<(), String> {
    struct Written {
        recipients: Vec<RecipientFacts<'static>>,
        hiring: ActivityFacts<'static>,
        billing_purposes: &'static [&'static str],
        categories: Vec<CategoryFacts<'static>>,
        holds: Vec<HoldFacts<'static>>,
        json: Vec<String>,
        activities: (
            Option<&'static str>,
            Option<&'static str>,
            Option<&'static str>,
        ),
    }
    fn written() -> Written {
        Written {
            recipients: vec![
                <privacy::Hosting as CcpaRecipient>::FACTS,
                <privacy::Analytics as CcpaRecipient>::FACTS,
                <privacy::AdNetwork as CcpaRecipient>::FACTS,
            ],
            hiring: <privacy::Hiring as CcpaActivity>::FACTS,
            billing_purposes: <privacy::Billing as CcpaActivity>::FACTS.business_purposes,
            categories: vec![
                <privacy::HealthRecord as CcpaCategory>::FACTS,
                <privacy::AccountEmail as CcpaCategory>::FACTS,
            ],
            holds: vec![
                <privacy::TransactionHold as CcpaHold>::FACTS,
                <privacy::SecurityHold as CcpaHold>::FACTS,
                <privacy::DebuggingHold as CcpaHold>::FACTS,
                <privacy::FreeSpeechHold as CcpaHold>::FACTS,
                <privacy::CalEcpaHold as CcpaHold>::FACTS,
                <privacy::ResearchHold as CcpaHold>::FACTS,
                <privacy::InternalUsesHold as CcpaHold>::FACTS,
                <privacy::LegalHold as CcpaHold>::FACTS,
            ],
            json: vec![
                <privacy::Hosting as Under<Ccpa>>::facts(),
                <privacy::Billing as Under<Ccpa>>::facts(),
                <privacy::HealthRecord as Under<Ccpa>>::facts(),
                <privacy::AccountEmail as Under<Ccpa>>::facts(),
                <privacy::LegalHold as Under<Ccpa>>::facts(),
            ],
            activities: (
                <<privacy::HealthRecord as PersonalData>::Activities as CcpaActivities>::MISSING_SENSITIVE_USE,
                <<privacy::HealthRecord as PersonalData>::Activities as CcpaActivities>::UNGATED_BEYOND_SENSITIVE_USE,
                <<privacy::AccountEmail as PersonalData>::Activities as CcpaActivities>::MISSING_SENSITIVE_USE,
            ),
        }
    }
    fn as_written(
        Written {
            recipients,
            hiring,
            billing_purposes,
            categories,
            holds,
            json,
            activities,
        }: Written,
    ) -> Result<(), String> {
        same(
            "recipient facts",
            recipients,
            vec![
                RecipientFacts {
                    kind: Some("ServiceProvider"),
                },
                RecipientFacts {
                    kind: Some("Contractor"),
                },
                RecipientFacts {
                    kind: Some("ThirdParty"),
                },
            ],
        )?;
        same(
            "hiring activity facts",
            hiring,
            ActivityFacts {
                business_purposes: &[],
                commercial_purposes: &["evaluating job applicants"],
                sold: Some(false),
                shared: Some(false),
                sensitive_use: Some("NotInferring"),
                significant_decisions: &[("candidate ranking", "Employment")],
                appeal: true,
            },
        )?;
        same(
            "billing activity single-ident business_purposes",
            billing_purposes,
            &["PerformingServices"],
        )?;
        same(
            "category facts",
            categories,
            vec![
                CategoryFacts {
                    category: Some("CustomerRecords"),
                    sensitive: Some("Health"),
                    retention_criteria: None,
                },
                CategoryFacts {
                    category: Some("Identifiers"),
                    sensitive: None,
                    retention_criteria: Some("until account deletion"),
                },
            ],
        )?;
        same(
            "hold exceptions",
            holds,
            vec![
                HoldFacts {
                    exception: Some("Transaction"),
                },
                HoldFacts {
                    exception: Some("Security"),
                },
                HoldFacts {
                    exception: Some("Debugging"),
                },
                HoldFacts {
                    exception: Some("FreeSpeech"),
                },
                HoldFacts {
                    exception: Some("CalEcpa"),
                },
                HoldFacts {
                    exception: Some("Research"),
                },
                HoldFacts {
                    exception: Some("InternalUses"),
                },
                HoldFacts {
                    exception: Some("LegalObligation"),
                },
            ],
        )?;
        same(
            "Under<Ccpa> JSON",
            json,
            vec![
                r#"{"kind":"ServiceProvider"}"#.to_owned(),
                r#"{"business_purposes":["PerformingServices"],"commercial_purposes":[],"sold":false,"shared":false,"significant_decisions":[],"appeal":false}"#.to_owned(),
                r#"{"category":"CustomerRecords","sensitive":"Health"}"#.to_owned(),
                r#"{"category":"Identifiers","retention_criteria":"until account deletion"}"#.to_owned(),
                r#"{"exception":"LegalObligation"}"#.to_owned(),
            ],
        )?;
        same(
            "CcpaActivities constants",
            activities,
            (None, None, Some("billing")),
        )
    }
    as_written(written())
}
