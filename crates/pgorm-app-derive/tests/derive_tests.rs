//! Direct tests of `pgorm-app-derive`'s four derives (`Recipient`, `Activity`,
//! `Category`, `Hold`), verifying the typed constants, `Under<Apps>` JSON, and
//! `AppActivities` constant list traversal they expand to.

use std::fmt::Debug;

use pgorm::personal::{PersonalData, Under};
use pgorm_app::{
    ActivityFacts, AppActivities, AppActivity, AppCategory, AppHold, AppRecipient, Apps,
    CategoryCheckFacts, CollectedFrom, HoldFacts, HoldReason, OverseasGround, Purpose, Relation,
    SensitiveKind,
};

mod fixtures {
    use pgorm::personal::*;
    use pgorm_app as app;

    #[derive(Recipient, app::Recipient)]
    #[pgorm(kind = Processor, countries = ["AU"])]
    pub struct LocalHost;

    #[derive(Recipient, app::Recipient)]
    #[pgorm(kind = Processor, countries = ["AU", "US", "GB"])]
    #[app(overseas = [("US", ReasonableSteps), ("GB", SimilarLaw)])]
    pub struct OverseasHost;

    #[derive(Activity, app::Activity)]
    #[pgorm(
        purposes = ["service delivery"],
        recipients = (LocalHost,),
        gate = none,
        automated_decisions = [],
    )]
    #[app(purpose = Primary, direct_marketing = false)]
    pub struct Delivery;

    #[derive(Activity, app::Activity)]
    #[pgorm(
        purposes = ["related follow-up"],
        recipients = (OverseasHost,),
        gate = opt_out,
        automated_decisions = [],
    )]
    #[app(purpose = Expected(Related), direct_marketing = true)]
    pub struct Outreach;

    #[derive(Activity, app::Activity)]
    #[pgorm(
        purposes = ["consented newsletter"],
        recipients = (OverseasHost,),
        gate = opt_in,
        automated_decisions = [],
    )]
    #[app(purpose = Consent, direct_marketing = true)]
    pub struct ConsentedMarketing;

    #[derive(Hold, app::Hold)]
    #[app(reason = RequiredByLaw)]
    pub struct StatutoryHold;

    #[derive(Hold, app::Hold)]
    #[app(reason = CommonwealthRecord)]
    pub struct ArchiveHold;

    #[derive(PersonalData, app::Category)]
    #[pgorm(
        activity = (Delivery, Outreach),
        retain = until_erasure,
        erase = null,
    )]
    pub struct GeneralContact;

    #[derive(PersonalData, app::Category)]
    #[pgorm(
        activity = (Delivery, ConsentedMarketing),
        retain(for = years(5), from = created_at),
        erase = null,
        hold = StatutoryHold,
        source = third_party("clinic"),
    )]
    #[app(
        sensitive = Health,
        sensitive_collection = Exception("APP 3.4(a) statutory exception"),
        collected_from = Consent,
    )]
    pub struct ClinicalNote;
}

fn same<T: PartialEq + Debug>(what: &str, seen: T, expected: T) -> Result<(), String> {
    match seen == expected {
        true => Ok(()),
        false => Err(format!("{what}: {seen:?}, expected {expected:?}")),
    }
}

#[test]
fn derives_emit_typed_constants_and_json() -> Result<(), String> {
    same(
        "AU-only recipient OVERSEAS",
        <fixtures::LocalHost as AppRecipient>::OVERSEAS,
        &[],
    )?;
    same(
        "overseas recipient OVERSEAS",
        <fixtures::OverseasHost as AppRecipient>::OVERSEAS,
        &[
            ("US", OverseasGround::ReasonableSteps),
            ("GB", OverseasGround::SimilarLaw),
        ],
    )?;
    same(
        "delivery activity FACTS",
        <fixtures::Delivery as AppActivity>::FACTS,
        ActivityFacts {
            purpose: Some(Purpose::Primary),
            direct_marketing: Some(false),
        },
    )?;
    same(
        "outreach activity FACTS",
        <fixtures::Outreach as AppActivity>::FACTS,
        ActivityFacts {
            purpose: Some(Purpose::Expected(Relation::Related)),
            direct_marketing: Some(true),
        },
    )?;
    same(
        "ordinary category FACTS",
        <fixtures::GeneralContact as AppCategory>::FACTS,
        CategoryCheckFacts {
            sensitive: None,
            has_sensitive_collection: false,
            empty_sensitive_exception: false,
            collected_from: None,
        },
    )?;
    same(
        "sensitive third-party category FACTS",
        <fixtures::ClinicalNote as AppCategory>::FACTS,
        CategoryCheckFacts {
            sensitive: Some(SensitiveKind::Health),
            has_sensitive_collection: true,
            empty_sensitive_exception: false,
            collected_from: Some(CollectedFrom::Consent),
        },
    )?;
    same(
        "statutory hold FACTS",
        <fixtures::StatutoryHold as AppHold>::FACTS,
        HoldFacts {
            reason: Some(HoldReason::RequiredByLaw),
        },
    )?;
    same(
        "archive hold FACTS",
        <fixtures::ArchiveHold as AppHold>::FACTS,
        HoldFacts {
            reason: Some(HoldReason::CommonwealthRecord),
        },
    )?;
    same(
        "Under<Apps> JSON",
        vec![
            <fixtures::LocalHost as Under<Apps>>::facts(),
            <fixtures::OverseasHost as Under<Apps>>::facts(),
            <fixtures::Delivery as Under<Apps>>::facts(),
            <fixtures::Outreach as Under<Apps>>::facts(),
            <fixtures::GeneralContact as Under<Apps>>::facts(),
            <fixtures::ClinicalNote as Under<Apps>>::facts(),
            <fixtures::StatutoryHold as Under<Apps>>::facts(),
            <fixtures::ArchiveHold as Under<Apps>>::facts(),
        ],
        vec![
            r#"{"overseas":{}}"#.to_owned(),
            r#"{"overseas":{"GB":"SimilarLaw","US":"ReasonableSteps"}}"#.to_owned(),
            r#"{"purpose":"Primary","direct_marketing":false}"#.to_owned(),
            r#"{"purpose":{"Expected":"Related"},"direct_marketing":true}"#.to_owned(),
            "{}".to_owned(),
            r#"{"sensitive":"Health","sensitive_collection":{"Exception":"APP 3.4(a) statutory exception"},"collected_from":"Consent"}"#.to_owned(),
            r#"{"reason":"RequiredByLaw"}"#.to_owned(),
            r#"{"reason":"CommonwealthRecord"}"#.to_owned(),
        ],
    )?;
    same(
        "AppActivities detects Expected(Related) on general contact",
        <<fixtures::GeneralContact as PersonalData>::Activities as AppActivities>::EXPECTED_RELATED,
        Some("outreach"),
    )?;
    same(
        "AppActivities detects opt_out direct_marketing on general contact",
        <<fixtures::GeneralContact as PersonalData>::Activities as AppActivities>::UNCONSENTED_DIRECT_MARKETING,
        Some("outreach"),
    )?;
    same(
        "AppActivities clean on consented clinical note",
        (
            <<fixtures::ClinicalNote as PersonalData>::Activities as AppActivities>::EXPECTED_RELATED,
            <<fixtures::ClinicalNote as PersonalData>::Activities as AppActivities>::UNCONSENTED_DIRECT_MARKETING,
        ),
        (None, None),
    )?;
    Ok(())
}
