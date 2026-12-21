//! Regime declaration serialization, multi-regime coexistence, constant checks,
//! and run-time refusal tests for `pgorm-app`.

use pgorm::personal::check::Refusal;
use pgorm::personal::{
    ActivityDef, CategoryDef, Declaration, Erase, FunctionSecurity, Gate, HoldDef, Inventory,
    InventoryBuilder, Link, Period, PersonalError, RecipientDef, RecipientKind, Regime,
    RegimeFacts, Regimes, Retain, Source, SubjectDef, Under, UnderAll,
};
use pgorm::pgorm_query::{ColumnType, Name, TableName};
use pgorm::{ColumnTypeExt, Error, TableColumn, TableShape};
use pgorm_app::{
    ActivityFacts, AppHold, AppRecipient, Apps, CategoryCheckFacts, CategoryFacts, HoldFacts,
    HoldReason, OverseasGround, Purpose, RecipientFacts, Relation, SensitiveKind, check,
};
use pgorm_test_regime::Ledger;

use crate::fixtures::{declared, local_member, same};

fn app_facts(json: &str) -> RegimeFacts {
    RegimeFacts::new().with("app", json)
}

fn table(name: &str) -> TableName {
    TableName::Table(Name::runtime(name))
}

fn refused<R: Regimes>(builder: InventoryBuilder<R>) -> Vec<String> {
    match builder.build() {
        Ok(_) => Vec::new(),
        Err(Error::Personal(PersonalError::Declaration(refusals))) => refusals,
        Err(other) => vec![other.to_string()],
    }
}

// [spec:pgorm:def:app.regime/test]    `Apps` is named `app`, its derives read `#[app(..)]` and implement `Under<Apps>`, and declarations coexist under `(Apps, Ledger)` as well as `(Apps,)` and `()`
// [spec:pgorm:def:app.recipient/test]    AU-only recipients take no key and overseas recipients serialize all 7 APP 8 grounds in deterministic country order
// [spec:pgorm:def:app.activity/test]    all 8 APP 6 purpose forms and `direct_marketing` serialize deterministically via `Under<Apps>`
// [spec:pgorm:def:app.category/test]    ordinary categories, all 13 s 6(1) sensitive kinds, `Consent` and `Exception("..")` sensitive collection, and all 3 APP 3.6 `collected_from` grounds serialize cleanly
// [spec:pgorm:def:app.hold/test]    `RequiredByLaw` and `CommonwealthRecord` serialize cleanly via `Under<Apps>`
#[test]
fn under_apps_serializes_and_coexists() -> Result<(), String> {
    struct Serialized {
        regime_name: &'static str,
        recipients: Vec<String>,
        recipient_overseas: Vec<(&'static str, OverseasGround)>,
        parsed_recipient: Option<RecipientFacts>,
        activities: Vec<String>,
        categories: Vec<String>,
        sensitive_kinds: Vec<Option<SensitiveKind>>,
        holds: Vec<String>,
        hold_fact: HoldFacts,
        parsed_hold: Option<HoldFacts>,
        both_regimes: Vec<(String, String)>,
        applied_regimes: Vec<&'static str>,
    }

    fn produce() -> Serialized {
        let mail_json = <declared::MailService as Under<Apps>>::facts();
        let parsed_recipient = serde_json::from_str::<RecipientFacts>(&mail_json).ok();
        let tax_hold_json = <declared::TaxHold as Under<Apps>>::facts();
        let parsed_hold = serde_json::from_str::<HoldFacts>(&tax_hold_json).ok();
        let sensitive_json = [
            <declared::S1 as Under<Apps>>::facts(),
            <declared::S2 as Under<Apps>>::facts(),
            <declared::S3 as Under<Apps>>::facts(),
            <declared::S4 as Under<Apps>>::facts(),
            <declared::S5 as Under<Apps>>::facts(),
            <declared::S6 as Under<Apps>>::facts(),
            <declared::S7 as Under<Apps>>::facts(),
            <declared::S8 as Under<Apps>>::facts(),
            <declared::CriminalCheck as Under<Apps>>::facts(),
            <declared::HealthProfile as Under<Apps>>::facts(),
            <declared::S9 as Under<Apps>>::facts(),
            <declared::S10 as Under<Apps>>::facts(),
            <declared::S11 as Under<Apps>>::facts(),
        ];
        let sensitive_kinds = sensitive_json
            .iter()
            .map(|json| {
                serde_json::from_str::<CategoryFacts>(json)
                    .ok()
                    .and_then(|facts| facts.sensitive)
            })
            .collect();
        let both = <declared::AccountService as UnderAll<(Apps, Ledger)>>::facts();
        let multi_inv = Inventory::<(Apps, Ledger)>::new()
            .functions(FunctionSecurity::Invoker)
            .evidence(Period::Years(3), declared::ArchiveHold)
            .entity::<local_member::Entity>()
            .build()
            .expect("multi-regime inventory builds");
        Serialized {
            regime_name: Apps::NAME,
            recipients: vec![
                <declared::AuHosting as Under<Apps>>::facts(),
                mail_json,
                <declared::GlobalPartner as Under<Apps>>::facts(),
            ],
            recipient_overseas: <declared::MailService as AppRecipient>::OVERSEAS.to_vec(),
            parsed_recipient,
            activities: vec![
                <declared::AccountService as Under<Apps>>::facts(),
                <declared::Newsletter as Under<Apps>>::facts(),
                <declared::Promotions as Under<Apps>>::facts(),
                <declared::HealthTriage as Under<Apps>>::facts(),
                <declared::TaxReporting as Under<Apps>>::facts(),
                <declared::EmergencyResponse as Under<Apps>>::facts(),
                <declared::MedicalResearch as Under<Apps>>::facts(),
                <declared::FraudReferral as Under<Apps>>::facts(),
            ],
            categories: vec![
                <declared::ContactDetails as Under<Apps>>::facts(),
                <declared::CreditReference as Under<Apps>>::facts(),
                <declared::HealthProfile as Under<Apps>>::facts(),
                <declared::CriminalCheck as Under<Apps>>::facts(),
            ],
            sensitive_kinds,
            holds: vec![
                tax_hold_json,
                <declared::ArchiveHold as Under<Apps>>::facts(),
            ],
            hold_fact: <declared::TaxHold as AppHold>::FACTS,
            parsed_hold,
            both_regimes: both
                .iter()
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect(),
            applied_regimes: multi_inv.regimes().to_vec(),
        }
    }

    fn verify(
        Serialized {
            regime_name,
            recipients,
            recipient_overseas,
            parsed_recipient,
            activities,
            categories,
            sensitive_kinds,
            holds,
            hold_fact,
            parsed_hold,
            both_regimes,
            applied_regimes,
        }: Serialized,
    ) -> Result<(), String> {
        same("regime name", regime_name, "app")?;
        same(
            "recipient facts",
            recipients,
            vec![
                r#"{"overseas":{}}"#.to_owned(),
                r#"{"overseas":{"GB":"SimilarLaw","US":"ReasonableSteps"}}"#.to_owned(),
                r#"{"overseas":{"CA":"InternationalAgreement","DE":"Enforcement","JP":"Consent","NZ":"PermittedGeneralSituation","SG":"AuthorisedByLaw"}}"#
                    .to_owned(),
            ],
        )?;
        same(
            "recipient OVERSEAS const",
            recipient_overseas,
            vec![
                ("US", OverseasGround::ReasonableSteps),
                ("GB", OverseasGround::SimilarLaw),
            ],
        )?;
        same(
            "parsed recipient overseas count",
            parsed_recipient.map(|r| r.overseas.len()),
            Some(2),
        )?;
        same(
            "activity facts",
            activities,
            vec![
                r#"{"purpose":"Primary","direct_marketing":false}"#.to_owned(),
                r#"{"purpose":"Consent","direct_marketing":true}"#.to_owned(),
                r#"{"purpose":{"Expected":"Related"},"direct_marketing":true}"#.to_owned(),
                r#"{"purpose":{"Expected":"DirectlyRelated"},"direct_marketing":false}"#.to_owned(),
                r#"{"purpose":"AuthorisedByLaw","direct_marketing":false}"#.to_owned(),
                r#"{"purpose":"PermittedGeneralSituation","direct_marketing":false}"#.to_owned(),
                r#"{"purpose":"PermittedHealthSituation","direct_marketing":false}"#.to_owned(),
                r#"{"purpose":"Enforcement","direct_marketing":false}"#.to_owned(),
            ],
        )?;
        same(
            "category facts",
            categories,
            vec![
                "{}".to_owned(),
                r#"{"collected_from":"AuthorisedByLaw"}"#.to_owned(),
                r#"{"sensitive":"Health","sensitive_collection":"Consent","collected_from":"Consent"}"#
                    .to_owned(),
                r#"{"sensitive":"CriminalRecord","sensitive_collection":{"Exception":"APP 3.4(a) authorised by Australian law"},"collected_from":"Impracticable"}"#
                    .to_owned(),
            ],
        )?;
        same(
            "all 13 s 6(1) sensitive kinds",
            sensitive_kinds,
            vec![
                Some(SensitiveKind::RacialOrEthnicOrigin),
                Some(SensitiveKind::PoliticalOpinions),
                Some(SensitiveKind::PoliticalAssociation),
                Some(SensitiveKind::ReligiousBeliefs),
                Some(SensitiveKind::PhilosophicalBeliefs),
                Some(SensitiveKind::ProfessionalOrTradeAssociation),
                Some(SensitiveKind::TradeUnion),
                Some(SensitiveKind::SexualOrientationOrPractices),
                Some(SensitiveKind::CriminalRecord),
                Some(SensitiveKind::Health),
                Some(SensitiveKind::Genetic),
                Some(SensitiveKind::BiometricForVerification),
                Some(SensitiveKind::BiometricTemplate),
            ],
        )?;
        same(
            "hold facts",
            holds,
            vec![
                r#"{"reason":"RequiredByLaw"}"#.to_owned(),
                r#"{"reason":"CommonwealthRecord"}"#.to_owned(),
            ],
        )?;
        same(
            "hold FACTS const",
            hold_fact.reason,
            Some(HoldReason::RequiredByLaw),
        )?;
        same(
            "parsed hold reason",
            parsed_hold.and_then(|h| h.reason),
            Some(HoldReason::RequiredByLaw),
        )?;
        same(
            "both regimes on AccountService",
            both_regimes,
            vec![
                (
                    "app".to_owned(),
                    r#"{"purpose":"Primary","direct_marketing":false}"#.to_owned(),
                ),
                (
                    "ledger".to_owned(),
                    r#"{"basis":"Contract","entry":1,"reviewed":true}"#.to_owned(),
                ),
            ],
        )?;
        same("applied regimes", applied_regimes, vec!["app", "ledger"])
    }

    verify(produce())
}

// [spec:pgorm:req:app.checks/test]    every check evaluates as a `const` and `Apps::refusals` / `Inventory::<(Apps,)>::build()` refuses every invalid runtime declaration in the regime's words
#[test]
fn checks_const_and_runtime_refusals() -> Result<(), String> {
    struct Checked {
        const_refused: Vec<(&'static str, bool)>,
        bad_json_count: usize,
        bare_activity: Vec<String>,
        sensitive_category: Vec<String>,
        overseas_recipient: Vec<String>,
        bare_hold: Vec<String>,
    }

    fn produce() -> Checked {
        const NO_PURPOSE: Refusal<'static> = check::purpose(
            "a",
            &ActivityFacts {
                purpose: None,
                direct_marketing: Some(false),
            },
        );
        const NO_DM: Refusal<'static> = check::direct_marketing(
            "a",
            &ActivityFacts {
                purpose: Some(Purpose::Primary),
                direct_marketing: None,
            },
        );
        const CONSENT_UNGATED: Refusal<'static> = check::consent_gate(
            "a",
            Gate::OptOut,
            &ActivityFacts {
                purpose: Some(Purpose::Consent),
                direct_marketing: Some(false),
            },
        );
        const DM_UNGATED: Refusal<'static> = check::direct_marketing_gate(
            "a",
            Gate::None,
            &ActivityFacts {
                purpose: Some(Purpose::Primary),
                direct_marketing: Some(true),
            },
        );
        const OVERSEAS_AU: Refusal<'static> = check::overseas_entry("r", &["AU"], &["AU"], 0);
        const OVERSEAS_UNLISTED: Refusal<'static> = check::overseas_entry("r", &["AU"], &["US"], 0);
        const OVERSEAS_MISSING: Refusal<'static> = check::overseas_missing("r", &["AU", "US"], &[]);
        const SENSITIVE_NO_COLL: Refusal<'static> = check::sensitive_collection(
            "c",
            &CategoryCheckFacts {
                sensitive: Some(SensitiveKind::Health),
                has_sensitive_collection: false,
                empty_sensitive_exception: false,
                collected_from: None,
            },
        );
        const THIRD_PARTY_NO_CF: Refusal<'static> = check::collected_from(
            "c",
            true,
            &CategoryCheckFacts {
                sensitive: None,
                has_sensitive_collection: false,
                empty_sensitive_exception: false,
                collected_from: None,
            },
        );
        const SENSITIVE_RELATED: Refusal<'static> = check::sensitive_expected_related(
            "c",
            &CategoryCheckFacts {
                sensitive: Some(SensitiveKind::Health),
                has_sensitive_collection: true,
                empty_sensitive_exception: false,
                collected_from: None,
            },
            Some("act"),
        );
        const SENSITIVE_DM: Refusal<'static> = check::sensitive_direct_marketing(
            "c",
            &CategoryCheckFacts {
                sensitive: Some(SensitiveKind::Health),
                has_sensitive_collection: true,
                empty_sensitive_exception: false,
                collected_from: None,
            },
            Some("promo"),
        );
        const HOLD_NO_REASON: Refusal<'static> =
            check::hold_reason("h", &HoldFacts { reason: None });

        let evidence =
            || HoldDef::new("evidence_hold").with_facts(app_facts(r#"{"reason":"RequiredByLaw"}"#));
        let au = || {
            RecipientDef::new("au", RecipientKind::Processor, ["AU"])
                .with_facts(app_facts(r#"{"overseas":{}}"#))
        };
        let build = |category: CategoryDef| {
            let shape = TableShape::new(
                table("person"),
                vec![
                    TableColumn::new(
                        "id",
                        ColumnType::BigInteger
                            .def()
                            .subject(SubjectDef::new("person", ColumnType::BigInteger)),
                    ),
                    TableColumn::new(
                        "field",
                        ColumnType::Text
                            .def()
                            .nullable()
                            .personal(category, Link::Row),
                    ),
                ],
            )
            .and_then(|s| s.with_primary_key(&["id"]))
            .expect("valid shape");
            refused(
                Inventory::<(Apps,)>::new()
                    .functions(FunctionSecurity::Invoker)
                    .evidence(Period::Years(3), evidence())
                    .shape(shape),
            )
        };

        let bad_json_count = Apps::refusals(
            Declaration::Recipient(&au()),
            r#"{"overseas":{"US":"NotAGround"}}"#,
        )
        .len();

        let act_missing = ActivityDef::new("bare", ["work"], Gate::None, Vec::<String>::new())
            .with_recipient(au())
            .with_facts(app_facts("{}"));
        let bare_activity = build(
            CategoryDef::personal("plain", [act_missing], Retain::UntilErasure, Erase::Null)
                .with_facts(app_facts("{}")),
        );

        let act_related_dm =
            ActivityDef::new("promo", ["promo"], Gate::OptOut, Vec::<String>::new())
                .with_recipient(au())
                .with_facts(app_facts(
                    r#"{"purpose":{"Expected":"Related"},"direct_marketing":true}"#,
                ));
        let sensitive_category = build(
            CategoryDef::personal(
                "health",
                [act_related_dm],
                Retain::UntilErasure,
                Erase::Null,
            )
            .with_source(Source::ThirdParty("broker".to_owned()))
            .with_facts(app_facts(r#"{"sensitive":"Health"}"#)),
        );

        let bad_recipient =
            RecipientDef::new("overseas_bad", RecipientKind::Processor, ["AU", "US"]).with_facts(
                app_facts(r#"{"overseas":{"AU":"ReasonableSteps","GB":"SimilarLaw"}}"#),
            );
        let overseas_recipient = Apps::refusals(
            Declaration::Recipient(&bad_recipient),
            r#"{"overseas":{"AU":"ReasonableSteps","GB":"SimilarLaw"}}"#,
        );

        let bare_hold = refused(
            Inventory::<(Apps,)>::new()
                .functions(FunctionSecurity::Invoker)
                .evidence(
                    Period::Years(1),
                    HoldDef::new("bare_hold").with_facts(app_facts("{}")),
                ),
        );

        Checked {
            const_refused: vec![
                ("no purpose", NO_PURPOSE.is_refused()),
                ("no direct_marketing", NO_DM.is_refused()),
                ("consent gate", CONSENT_UNGATED.is_refused()),
                ("direct_marketing gate", DM_UNGATED.is_refused()),
                ("overseas AU", OVERSEAS_AU.is_refused()),
                ("overseas unlisted", OVERSEAS_UNLISTED.is_refused()),
                ("overseas missing", OVERSEAS_MISSING.is_refused()),
                ("sensitive no collection", SENSITIVE_NO_COLL.is_refused()),
                (
                    "third party no collected_from",
                    THIRD_PARTY_NO_CF.is_refused(),
                ),
                (
                    "sensitive Expected(Related)",
                    SENSITIVE_RELATED.is_refused(),
                ),
                ("sensitive direct_marketing", SENSITIVE_DM.is_refused()),
                ("hold no reason", HOLD_NO_REASON.is_refused()),
            ],
            bad_json_count,
            bare_activity,
            sensitive_category,
            overseas_recipient,
            bare_hold,
        }
    }

    fn verify(
        Checked {
            const_refused,
            bad_json_count,
            bare_activity,
            sensitive_category,
            overseas_recipient,
            bare_hold,
        }: Checked,
    ) -> Result<(), String> {
        for (what, is_refused) in const_refused {
            same(what, is_refused, true)?;
        }
        same("bad JSON produces 1 refusal", bad_json_count, 1)?;
        same(
            "missing purpose and direct_marketing",
            bare_activity,
            vec![
                "under the regime `app`: the activity `bare` names no `purpose`: APP 6 asks \
                 `purpose = Primary`, `Consent`, `Expected(Related)`, \
                 `Expected(DirectlyRelated)`, `AuthorisedByLaw`, `PermittedGeneralSituation`, \
                 `PermittedHealthSituation` or `Enforcement`"
                    .to_owned(),
                "under the regime `app`: the activity `bare` does not say whether it is \
                 `direct_marketing`: APP 7 asks `direct_marketing = true` or `false`"
                    .to_owned(),
            ],
        )?;
        same(
            "sensitive category refusals",
            sensitive_category,
            vec![
                "under the regime `app`: the sensitive category `health` names no \
                 `sensitive_collection`: APP 3.3 and 3.4 ask `sensitive_collection = Consent` or \
                 `Exception(\"..\")`"
                    .to_owned(),
                "under the regime `app`: the category `health` is collected from a third party \
                 and names no `collected_from`: APP 3.6 asks `collected_from = Consent`, \
                 `AuthorisedByLaw` or `Impracticable`"
                    .to_owned(),
                "under the regime `app`: the sensitive category `health` is processed by the \
                 activity `promo`, which rests on `Expected(Related)`: APP 6.2(a) requires a \
                 secondary purpose for sensitive information to be `Expected(DirectlyRelated)`"
                    .to_owned(),
                "under the regime `app`: the sensitive category `health` is processed by the \
                 `direct_marketing` activity `promo`, whose gate is not `opt_in`: APP 7.4 allows \
                 sensitive information to be used for direct marketing only with the \
                 individual's consent"
                    .to_owned(),
            ],
        )?;
        same(
            "recipient overseas refusals",
            overseas_recipient,
            vec![
                "the recipient `overseas_bad` names `AU` in `overseas`: APP 8 applies only to \
                 overseas recipients, not Australia"
                    .to_owned(),
                "the recipient `overseas_bad` names `GB` in `overseas`, which its `countries` \
                 does not list"
                    .to_owned(),
                "the recipient `overseas_bad` discloses to `US`, outside Australia, with no APP \
                 8 ground in `overseas`"
                    .to_owned(),
            ],
        )?;
        same(
            "hold without reason",
            bare_hold,
            vec![
                "under the regime `app`: the hold `bare_hold` names no `reason`: APP 11.2 asks \
                 `reason = RequiredByLaw` or `CommonwealthRecord`"
                    .to_owned(),
            ],
        )
    }

    verify(produce())
}

#[test]
fn recipient_facts_from_pairs_is_sorted() -> Result<(), String> {
    let a = RecipientFacts::from_pairs(&[
        ("US", OverseasGround::ReasonableSteps),
        ("GB", OverseasGround::SimilarLaw),
    ]);
    let b = RecipientFacts::from_pairs(&[
        ("GB", OverseasGround::SimilarLaw),
        ("US", OverseasGround::ReasonableSteps),
    ]);
    same("equal facts", &a, &b)?;
    same(
        "identical JSON",
        serde_json::to_string(&a).map_err(|e| e.to_string())?,
        serde_json::to_string(&b).map_err(|e| e.to_string())?,
    )?;
    same(
        "Relation Display",
        Relation::DirectlyRelated.to_string(),
        "DirectlyRelated".to_owned(),
    )
}
