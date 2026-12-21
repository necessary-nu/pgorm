//! Integration tests for `app::PolicyFacts` (APP 1 privacy policy facts,
//! including APPs 1.4, gates, pseudonymisation, and APPs 1.7–1.9).

use std::collections::BTreeMap;

use pgorm::personal::{FunctionSecurity, Inventory, Period, ReportOfInventory, ReportRetention};
use pgorm_app::{
    Apps, CollectedFrom, Disposal, HoldReason, OverseasDisclosure, OverseasGround, PolicyFacts,
    PolicyHold, PolicyTable, SensitiveCollection, SensitiveKind,
};

use crate::fixtures::{billing, declared, local_member, member, same};

// [spec:pgorm:req:app.policy/test]    `PolicyFacts::of(&inventory)` returns kinds of personal information (excluding classified), sources and tables (APP 1.4(a)-(b)), purposes (APP 1.4(c)), overseas likelihood and countries (APP 1.4(f)-(g)), opt-out and consent activities from gates, automated decisions with personal info used (APPs 1.7-1.9), reports pseudonymised categories as kept not de-identified, serializes as JSON and displays as Markdown
#[test]
fn policy_facts_reports_app1_inventory_accurately() -> Result<(), String> {
    struct Reported {
        policy: PolicyFacts,
        via_trait: PolicyFacts,
        json: serde_json::Value,
        markdown: String,
        au_overseas: OverseasDisclosure,
        au_markdown: String,
        empty: PolicyFacts,
    }

    fn produce() -> Reported {
        let inventory = Inventory::<(Apps,)>::new()
            .functions(FunctionSecurity::Invoker)
            .evidence(Period::Years(3), declared::ArchiveHold)
            .entity::<member::Entity>()
            .entity::<billing::Entity>()
            .build()
            .expect("APP inventory builds");
        let policy = PolicyFacts::of(&inventory);
        let via_trait = <PolicyFacts as ReportOfInventory>::of_inventory(&inventory, &());
        let json = serde_json::to_value(&policy).expect("policy serializes");
        let markdown = policy.to_string();

        let au_only = Inventory::<(Apps,)>::new()
            .functions(FunctionSecurity::Invoker)
            .evidence(Period::Years(1), declared::ArchiveHold)
            .entity::<local_member::Entity>()
            .build()
            .expect("AU-only inventory builds");
        let au_policy = PolicyFacts::of(&au_only);
        let au_markdown = au_policy.to_string();

        let no_regime = Inventory::<()>::new()
            .functions(FunctionSecurity::Invoker)
            .evidence(Period::Years(1), declared::ArchiveHold)
            .entity::<local_member::Entity>()
            .build()
            .expect("no-regime inventory builds");
        let empty = PolicyFacts::of(&no_regime);

        Reported {
            policy,
            via_trait,
            json,
            markdown,
            au_overseas: au_policy.overseas,
            au_markdown,
            empty,
        }
    }

    fn verify(
        Reported {
            policy,
            via_trait,
            json,
            markdown,
            au_overseas,
            au_markdown,
            empty,
        }: Reported,
    ) -> Result<(), String> {
        same(
            "PolicyFacts::of matches ReportOfInventory",
            &policy,
            &via_trait,
        )?;

        let cat_names: Vec<&str> = policy.categories.iter().map(|c| c.name.as_str()).collect();
        same(
            "personal categories only (no classified api_key)",
            cat_names,
            vec![
                "contact_details",
                "credit_reference",
                "health_profile",
                "member_handle",
            ],
        )?;

        let contact = &policy.categories[0];
        same("contact source", contact.source.as_str(), "subject")?;
        same(
            "contact tables",
            &contact.tables,
            &vec![
                PolicyTable {
                    schema: "finance".to_owned(),
                    table: "credit_check".to_owned(),
                },
                PolicyTable {
                    schema: "public".to_owned(),
                    table: "member".to_owned(),
                },
            ],
        )?;
        same(
            "contact disposal",
            contact.disposal,
            Disposal::DestroyedOrDeidentified,
        )?;

        let credit = &policy.categories[1];
        same(
            "credit source",
            credit.source.as_str(),
            "third_party: credit reporting body",
        )?;
        same(
            "credit collected_from",
            credit.collected_from,
            Some(CollectedFrom::AuthorisedByLaw),
        )?;
        same(
            "credit retention",
            &credit.retention,
            &ReportRetention::For {
                period: Period::Years(7),
                from: Some("created_at".to_owned()),
            },
        )?;
        same(
            "credit hold",
            &credit.hold,
            &Some(PolicyHold {
                name: "tax_hold".to_owned(),
                label: "Statutory tax retention".to_owned(),
                reason: HoldReason::RequiredByLaw,
            }),
        )?;

        let health = &policy.categories[2];
        same(
            "health sensitive",
            health.sensitive,
            Some(SensitiveKind::Health),
        )?;
        same(
            "health sensitive_collection",
            &health.sensitive_collection,
            &Some(SensitiveCollection::Consent),
        )?;
        same(
            "health collected_from",
            health.collected_from,
            Some(CollectedFrom::Consent),
        )?;

        let handle = &policy.categories[3];
        same("handle erasure", handle.erasure.as_str(), "pseudonymise")?;
        same(
            "handle disposal",
            handle.disposal,
            Disposal::KeptPseudonymised,
        )?;

        same(
            "distinct purposes",
            &policy.purposes,
            &vec![
                "delivering member accounts".to_owned(),
                "improving product features".to_owned(),
                "matching care plans".to_owned(),
                "sending promotional offers".to_owned(),
                "sending the newsletter".to_owned(),
                "statutory tax reporting".to_owned(),
            ],
        )?;

        same("overseas likely", policy.overseas.likely, true)?;
        same(
            "overseas countries",
            &policy.overseas.countries,
            &vec!["GB".to_owned(), "US".to_owned()],
        )?;
        same(
            "overseas recipient count",
            policy.overseas.recipients.len(),
            1,
        )?;
        same(
            "mail service overseas map",
            &policy.overseas.recipients[0].overseas,
            &BTreeMap::from([
                ("GB".to_owned(), OverseasGround::SimilarLaw),
                ("US".to_owned(), OverseasGround::ReasonableSteps),
            ]),
        )?;

        let opt_out_names: Vec<&str> = policy
            .choices
            .stopped_by_opt_out
            .iter()
            .map(|a| a.name.as_str())
            .collect();
        let consent_names: Vec<&str> = policy
            .choices
            .started_by_consent
            .iter()
            .map(|a| a.name.as_str())
            .collect();
        same(
            "stopped by opt-out",
            opt_out_names,
            vec!["product_analytics", "promotions"],
        )?;
        same("started by consent", consent_names, vec!["newsletter"])?;

        same(
            "automated decision names",
            policy
                .automated_decisions
                .iter()
                .map(|d| d.decision.as_str())
                .collect::<Vec<_>>(),
            vec!["care priority", "eligibility scoring"],
        )?;
        let care = &policy.automated_decisions[0];
        same(
            "care priority activities",
            &care.activities,
            &vec!["health_triage".to_owned()],
        )?;
        same(
            "care priority categories",
            care.categories
                .iter()
                .map(|c| (c.name.as_str(), c.sensitive))
                .collect::<Vec<_>>(),
            vec![("health_profile", Some(SensitiveKind::Health))],
        )?;
        let eligibility = &policy.automated_decisions[1];
        same(
            "eligibility scoring activities",
            &eligibility.activities,
            &vec!["account_service".to_owned(), "health_triage".to_owned()],
        )?;
        same(
            "eligibility scoring categories",
            eligibility
                .categories
                .iter()
                .map(|c| (c.name.as_str(), c.sensitive))
                .collect::<Vec<_>>(),
            vec![
                ("contact_details", None),
                ("credit_reference", None),
                ("health_profile", Some(SensitiveKind::Health)),
                ("member_handle", None),
            ],
        )?;

        same(
            "json pseudonymised disposal",
            json["categories"][3]["disposal"].as_str(),
            Some("kept_pseudonymised"),
        )?;
        same(
            "json overseas likely",
            json["overseas"]["likely"].as_bool(),
            Some(true),
        )?;

        for expected in [
            "# Privacy policy facts (Australian Privacy Principles)",
            "## Kinds of personal information collected and held (APP 1.4(a)–(b))",
            "### Member handle (`member_handle`)",
            "- Disposal: kept (pseudonymised; not de-identified)",
            "- Sensitive: Health",
            "- Sensitive collection (APP 3.3–3.4): Consent",
            "- Collected from third party (APP 3.6): AuthorisedByLaw",
            "- Tables: `finance.credit_check`, `public.member`",
            "- Hold (APP 11.2): Statutory tax retention (`tax_hold`, RequiredByLaw)",
            "## Purposes (APP 1.4(c))",
            "## Overseas disclosure (APP 1.4(f)–(g))",
            "- Likely to disclose to overseas recipients: yes",
            "- Countries: GB, US",
            "- **Mail service** (`mail_service`, processor): GB (SimilarLaw), US (ReasonableSteps)",
            "### Activities stopped by opt-out",
            "- **Promotions** (`promotions`, direct marketing): sending promotional offers",
            "### Activities started by consent",
            "- **Newsletter** (`newsletter`, direct marketing): sending the newsletter",
            "## Automated decisions (APPs 1.7–1.9)",
            "### eligibility scoring",
            "- Personal information used: Contact details (`contact_details`), Credit reference (`credit_reference`), Health profile (`health_profile`, sensitive: Health), Member handle (`member_handle`)",
        ] {
            if !markdown.contains(expected) {
                return Err(format!("Markdown missing {expected:?}:\n{markdown}"));
            }
        }

        same(
            "AU-only overseas disclosure",
            au_overseas,
            OverseasDisclosure {
                likely: false,
                countries: Vec::new(),
                recipients: Vec::new(),
            },
        )?;
        if !au_markdown.contains("- Likely to disclose to overseas recipients: no") {
            return Err(format!(
                "AU-only Markdown missing no-overseas line:\n{au_markdown}"
            ));
        }

        same(
            "no-regime categories empty",
            empty.categories.is_empty(),
            true,
        )?;
        same("no-regime purposes empty", empty.purposes.is_empty(), true)?;
        same("no-regime overseas likely", empty.overseas.likely, false)?;
        same(
            "no-regime automated decisions empty",
            empty.automated_decisions.is_empty(),
            true,
        )
    }

    verify(produce())
}
