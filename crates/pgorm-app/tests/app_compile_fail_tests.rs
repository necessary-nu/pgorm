//! Compile-fail snapshots for `pgorm-app`'s derives (`app.checks`), plus
//! parity checks asserting every runtime refusal message in `Apps::refusals`
//! matches the compile-time snapshots' exact words.

use pgorm::personal::{
    ActivityDef, CategoryDef, Declaration, Erase, Gate, HoldDef, RecipientDef, RecipientKind,
    Regime, RegimeFacts, Retain, Source,
};
use pgorm_app::Apps;

fn snapshot_messages() -> String {
    let mut text = String::new();
    for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app-fail"))
        .expect("app-fail fixtures directory")
    {
        let path = entry.expect("fixture entry").path();
        if path.extension().is_some_and(|ext| ext == "stderr") {
            text.push_str(&std::fs::read_to_string(&path).expect("snapshot text"));
        }
    }
    text
}

fn app(json: &str) -> RegimeFacts {
    RegimeFacts::new().with("app", json)
}

// [spec:pgorm:req:app.checks/test]    every refusal of `app.checks` fails to compile in `pgorm-app`'s words, held by compile-fail snapshots under `crates/pgorm-app/tests/app-fail/`, and `Apps::refusals` produces the exact same wording for runtime declarations
#[test]
fn app_compile_fail_tests() -> Result<(), String> {
    struct Compiled {
        snapshots: String,
        runtime_refusals: Vec<String>,
    }

    fn compiled() -> Compiled {
        trybuild::TestCases::new().compile_fail("tests/app-fail/*.rs");

        let snapshots = snapshot_messages();
        let au = RecipientDef::new("au", RecipientKind::Processor, ["AU"])
            .with_facts(app(r#"{"overseas":{}}"#));

        let mut runtime_refusals = Vec::new();
        let bare = ActivityDef::new("bare", ["work"], Gate::None, Vec::<String>::new())
            .with_recipient(au.clone());
        runtime_refusals.extend(Apps::refusals(Declaration::Activity(&bare), "{}"));

        let consent_none =
            ActivityDef::new("consent_none", ["work"], Gate::None, Vec::<String>::new())
                .with_recipient(au.clone());
        runtime_refusals.extend(Apps::refusals(
            Declaration::Activity(&consent_none),
            r#"{"purpose":"Consent","direct_marketing":false}"#,
        ));

        let dm_none = ActivityDef::new("dm_none", ["promo"], Gate::None, Vec::<String>::new())
            .with_recipient(au.clone());
        runtime_refusals.extend(Apps::refusals(
            Declaration::Activity(&dm_none),
            r#"{"purpose":"Primary","direct_marketing":true}"#,
        ));

        let r_unlisted = RecipientDef::new("unlisted", RecipientKind::Processor, ["AU"]);
        runtime_refusals.extend(Apps::refusals(
            Declaration::Recipient(&r_unlisted),
            r#"{"overseas":{"US":"ReasonableSteps"}}"#,
        ));
        let r_au = RecipientDef::new("australia_listed", RecipientKind::Processor, ["AU"]);
        runtime_refusals.extend(Apps::refusals(
            Declaration::Recipient(&r_au),
            r#"{"overseas":{"AU":"ReasonableSteps"}}"#,
        ));
        let r_missing = RecipientDef::new("missing_ground", RecipientKind::Processor, ["AU", "US"]);
        runtime_refusals.extend(Apps::refusals(
            Declaration::Recipient(&r_missing),
            r#"{"overseas":{}}"#,
        ));

        let ok_act = ActivityDef::new("primary_act", ["work"], Gate::None, Vec::<String>::new())
            .with_facts(app(r#"{"purpose":"Primary","direct_marketing":false}"#));
        let c_sens_no_coll = CategoryDef::personal(
            "no_collection",
            [ok_act.clone()],
            Retain::UntilErasure,
            Erase::Null,
        );
        runtime_refusals.extend(Apps::refusals(
            Declaration::Category(&c_sens_no_coll),
            r#"{"sensitive":"Health"}"#,
        ));
        let c_non_sens_coll = CategoryDef::personal(
            "not_sensitive",
            [ok_act.clone()],
            Retain::UntilErasure,
            Erase::Null,
        );
        runtime_refusals.extend(Apps::refusals(
            Declaration::Category(&c_non_sens_coll),
            r#"{"sensitive_collection":"Consent"}"#,
        ));
        let c_empty_exc = CategoryDef::personal(
            "empty_exception",
            [ok_act.clone()],
            Retain::UntilErasure,
            Erase::Null,
        );
        runtime_refusals.extend(Apps::refusals(
            Declaration::Category(&c_empty_exc),
            r#"{"sensitive":"Health","sensitive_collection":{"Exception":"  "}}"#,
        ));
        let c_third_party = CategoryDef::personal(
            "third_party_cat",
            [ok_act],
            Retain::UntilErasure,
            Erase::Null,
        )
        .with_source(Source::ThirdParty("broker".to_owned()));
        runtime_refusals.extend(Apps::refusals(Declaration::Category(&c_third_party), "{}"));

        let act_related =
            ActivityDef::new("related_act", ["aux"], Gate::None, Vec::<String>::new()).with_facts(
                app(r#"{"purpose":{"Expected":"Related"},"direct_marketing":false}"#),
            );
        let c_sens_related = CategoryDef::personal(
            "sensitive_related",
            [act_related],
            Retain::UntilErasure,
            Erase::Null,
        );
        runtime_refusals.extend(Apps::refusals(
            Declaration::Category(&c_sens_related),
            r#"{"sensitive":"Health","sensitive_collection":"Consent"}"#,
        ));

        let act_dm_opt_out = ActivityDef::new(
            "promo_opt_out",
            ["promo"],
            Gate::OptOut,
            Vec::<String>::new(),
        )
        .with_facts(app(r#"{"purpose":"Primary","direct_marketing":true}"#));
        let c_sens_dm = CategoryDef::personal(
            "sensitive_marketing",
            [act_dm_opt_out],
            Retain::UntilErasure,
            Erase::Null,
        );
        runtime_refusals.extend(Apps::refusals(
            Declaration::Category(&c_sens_dm),
            r#"{"sensitive":"Health","sensitive_collection":"Consent"}"#,
        ));

        let bare_hold = HoldDef::new("reasonless");
        runtime_refusals.extend(Apps::refusals(Declaration::Hold(&bare_hold), "{}"));

        Compiled {
            snapshots,
            runtime_refusals,
        }
    }

    fn in_the_snapshots_words(
        Compiled {
            snapshots,
            runtime_refusals,
        }: Compiled,
    ) -> Result<(), String> {
        if runtime_refusals.len() != 14 {
            return Err(format!(
                "expected 14 runtime refusals, got {}",
                runtime_refusals.len()
            ));
        }
        for refusal in runtime_refusals {
            let needle = format!("evaluation panicked: {refusal}\n");
            if !snapshots.contains(&needle) {
                return Err(format!(
                    "runtime refusal not found in compile-fail snapshots: {refusal:?}"
                ));
            }
        }
        Ok(())
    }

    in_the_snapshots_words(compiled())
}
