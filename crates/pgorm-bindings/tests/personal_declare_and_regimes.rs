//! Unit and parity tests for `pgorm_bindings::personal` declarations,
//! closed choices, immediate refusals, built-in and host-language regimes,
//! byte-for-byte migration parity with registered Rust entities, and masking.

use std::sync::Arc;

use pgorm::personal::{
    ActivityDef, CategoryDef, Declaration, Erase, FunctionSecurity, Gate, Hold, InventoryReport,
    Period, RegimeFacts, Retain, Source, Under, WhenRestricted,
};
use pgorm::pgorm_query::{ColumnType, Mask, Name, TableName, Value};
use pgorm::{ColumnTypeExt, TableColumn, TableShape};
use pgorm_app as app;
use pgorm_bindings::entity::Registry;
use pgorm_bindings::personal::{
    ActivitySpec, AppActivityInput, AppCategoryInput, AppHoldInput, AppRecipientInput,
    BindingInventoryBuilder, BindingRegime, BuiltInRegime, CcpaActivityInput, CcpaCategoryInput,
    CcpaHoldInput, CcpaRecipientInput, ClassifiedCategorySpec, ColumnLink, ColumnPersonalOptions,
    Customer, GdprActivityInput, GdprCategoryInput, GdprGroundInput, GdprHoldInput,
    GdprRecipientInput, HoldSpec, HostRegime, PersonalCategorySpec, RecipientSpec, SubjectSpec,
    app_activity_facts, app_category_facts, app_hold_facts, app_policy_facts, app_recipient_facts,
    apply_column_personal, apply_table_personal, build_activity, build_classification,
    build_classified_category, build_hold, build_personal_category, build_recipient, build_subject,
    ccpa_activity_facts, ccpa_category_facts, ccpa_disclosures, ccpa_hold_facts,
    ccpa_recipient_facts, format_entity_record_text, format_record_text, gdpr_activity_facts,
    gdpr_category_facts, gdpr_hold_facts, gdpr_processor_records, gdpr_recipient_facts,
    gdpr_records, host_regime_facts, masked_columns_of_shape, period, pick_erase,
    pick_function_security, pick_gate, pick_recipient_kind, pick_retain, pick_source,
    pick_when_restricted, pseudonym_key, refuse_pseudonym_key_json, retain_for,
};
use pgorm_bindings::{Class, Dialect, Failure, Redactions, classify};
use pgorm_ccpa as ccpa;
use pgorm_gdpr as gdpr;
use serde_json::{Value as Json, json};

mod rust_domain {
    use pgorm::ValueType;
    use pgorm::personal::*;
    use pgorm_app as app;
    use pgorm_ccpa as ccpa;
    use pgorm_gdpr as gdpr;

    #[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Subject)]
    #[pgorm(subject(name = "customer", label = "Customers"))]
    pub struct CustomerId(pub i64);

    #[derive(Debug, Recipient, gdpr::Recipient, ccpa::Recipient, app::Recipient)]
    #[pgorm(name = "hosting", label = "Cloud Hosting", kind = Processor, countries = ["DE", "US"])]
    #[gdpr(transfers = [("US", StandardClauses)])]
    #[uk_gdpr(transfers = [("DE", Adequacy), ("US", Addendum)])]
    #[ccpa(kind = ServiceProvider)]
    #[app(overseas = [("DE", ReasonableSteps), ("US", ReasonableSteps)])]
    pub struct Hosting;

    #[derive(Debug, Activity, gdpr::Activity, ccpa::Activity, app::Activity)]
    #[pgorm(
        name = "orders",
        label = "Order fulfilment",
        purposes = ["fulfilling orders"],
        recipients = (Hosting,),
        gate = none,
        automated_decisions = [],
    )]
    #[gdpr(basis = Contract, direct_marketing = false)]
    #[ccpa(business_purposes = [PerformingServices], sold = false, shared = false)]
    #[app(purpose = Primary, direct_marketing = false)]
    pub struct Orders;

    #[derive(Debug, Activity, gdpr::Activity, ccpa::Activity, app::Activity)]
    #[pgorm(
        name = "hosting_service",
        label = "Customer hosting",
        purposes = ["hosting customer data"],
        recipients = (Hosting,),
        gate = none,
        automated_decisions = [],
        processor,
    )]
    #[gdpr(basis = Contract, direct_marketing = false)]
    #[ccpa(business_purposes = [PerformingServices], sold = false, shared = false)]
    #[app(purpose = Primary, direct_marketing = false)]
    pub struct HostingService;

    #[derive(Debug, Hold, gdpr::Hold, ccpa::Hold, app::Hold)]
    #[pgorm(name = "consent_records", label = "Consent records")]
    #[gdpr(ground = LegalObligation)]
    #[ccpa(exception = LegalObligation)]
    #[app(reason = RequiredByLaw)]
    pub struct ConsentRecords;

    #[derive(Debug, PersonalData, gdpr::Category, ccpa::Category, app::Category)]
    #[pgorm(
        name = "contact_email",
        label = "Email address",
        activity = Orders,
        retain = until_erasure,
        erase = null,
    )]
    #[ccpa(category = Identifiers, retention_criteria = "while account active")]
    pub struct ContactEmail;

    pub mod customer {
        use pgorm::entity::prelude::*;

        #[derive(Clone, PartialEq, Eq, Entity)]
        #[pgorm(table_name = "customer")]
        pub struct Model {
            #[pgorm(primary_key, auto_increment = false)]
            pub id: super::CustomerId,
            #[pgorm(personal = super::ContactEmail)]
            pub email: Option<String>,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {}
    }
}

/// Custom host-language regime verifying `name`, `read_facts`, and `check`.
#[derive(Debug)]
struct LgpdHostRegime {
    forbid_category: Option<String>,
}

impl HostRegime for LgpdHostRegime {
    fn name(&self) -> &str {
        "lgpd"
    }

    fn read_facts(&self, declaration: Declaration<'_>, facts: &Json) -> Result<Json, Failure> {
        let Some(obj) = facts.as_object() else {
            return Err(Failure::Construction(format!(
                "the {} `{}`'s lgpd facts must be an object",
                declaration.kind(),
                declaration.name()
            )));
        };
        if !obj.contains_key("article") {
            return Err(Failure::Construction(format!(
                "the {} `{}` must declare an LGPD `article`",
                declaration.kind(),
                declaration.name()
            )));
        }
        Ok(facts.clone())
    }

    fn check(&self, report: &InventoryReport) -> Result<(), Failure> {
        if let Some(forbidden) = &self.forbid_category
            && report.categories.iter().any(|c| c.name == *forbidden)
        {
            return Err(Failure::Construction(format!(
                "category `{forbidden}` is disallowed by policy"
            )));
        }
        Ok(())
    }
}

fn build_declared_customer_parts(
    dialect: Dialect,
) -> Result<(TableShape, pgorm::personal::HoldDef), Failure> {
    let customer_subject = Arc::new(build_subject(SubjectSpec {
        name: "customer".to_owned(),
        key_type: ColumnType::BigInteger,
        label: Some("Customers".to_owned()),
        layer: None,
    })?);

    let hosting_facts = RegimeFacts::new()
        .with(
            "gdpr",
            gdpr_recipient_facts(
                &GdprRecipientInput {
                    transfers: vec![("US".to_owned(), dialect.option("standard_clauses"))],
                    organisation: None,
                },
                false,
                dialect,
            )?,
        )
        .with(
            "uk_gdpr",
            gdpr_recipient_facts(
                &GdprRecipientInput {
                    transfers: vec![
                        ("DE".to_owned(), dialect.option("adequacy")),
                        ("US".to_owned(), dialect.option("addendum")),
                    ],
                    organisation: None,
                },
                true,
                dialect,
            )?,
        )
        .with(
            "ccpa",
            ccpa_recipient_facts(
                &CcpaRecipientInput {
                    kind: Some(dialect.option("service_provider")),
                },
                dialect,
            )?,
        )
        .with(
            "app",
            app_recipient_facts(
                &AppRecipientInput {
                    overseas: vec![
                        ("DE".to_owned(), dialect.option("reasonable_steps")),
                        ("US".to_owned(), dialect.option("reasonable_steps")),
                    ],
                },
                dialect,
            )?,
        );

    let hosting = build_recipient(RecipientSpec {
        name: "hosting".to_owned(),
        label: Some("Cloud Hosting".to_owned()),
        kind: pick_recipient_kind(Some("processor"), dialect)?,
        countries: vec!["DE".to_owned(), "US".to_owned()],
        facts: hosting_facts,
    })?;

    let orders_facts = RegimeFacts::new()
        .with(
            "gdpr",
            gdpr_activity_facts(
                &GdprActivityInput {
                    basis: Some("contract".to_owned()),
                    direct_marketing: Some(false),
                    ..Default::default()
                },
                false,
                dialect,
            )?,
        )
        .with(
            "uk_gdpr",
            gdpr_activity_facts(
                &GdprActivityInput {
                    basis: Some("contract".to_owned()),
                    direct_marketing: Some(false),
                    ..Default::default()
                },
                true,
                dialect,
            )?,
        )
        .with(
            "ccpa",
            ccpa_activity_facts(
                &CcpaActivityInput {
                    business_purposes: vec![dialect.option("performing_services")],
                    sold: Some(false),
                    shared: Some(false),
                    ..Default::default()
                },
                dialect,
            )?,
        )
        .with(
            "app",
            app_activity_facts(
                &AppActivityInput {
                    purpose: Some("primary".to_owned()),
                    direct_marketing: Some(false),
                    ..Default::default()
                },
                dialect,
            )?,
        );

    let orders = build_activity(ActivitySpec {
        name: "orders".to_owned(),
        label: Some("Order fulfilment".to_owned()),
        purposes: vec!["fulfilling orders".to_owned()],
        recipients: vec![hosting],
        gate: pick_gate(Some("none"), dialect)?,
        automated_decisions: vec![],
        when_restricted: pick_when_restricted(Some("stop"), dialect)?,
        processor: false,
        facts: orders_facts,
    })?;

    let hold_facts = RegimeFacts::new()
        .with(
            "gdpr",
            gdpr_hold_facts(
                &GdprHoldInput {
                    ground: Some(dialect.option("legal_obligation")),
                },
                dialect,
            )?,
        )
        .with(
            "uk_gdpr",
            gdpr_hold_facts(
                &GdprHoldInput {
                    ground: Some(dialect.option("legal_obligation")),
                },
                dialect,
            )?,
        )
        .with(
            "ccpa",
            ccpa_hold_facts(
                &CcpaHoldInput {
                    exception: Some(dialect.option("legal_obligation")),
                },
                dialect,
            )?,
        )
        .with(
            "app",
            app_hold_facts(
                &AppHoldInput {
                    reason: Some(dialect.option("required_by_law")),
                },
                dialect,
            )?,
        );

    let consent_hold = build_hold(HoldSpec {
        name: "consent_records".to_owned(),
        label: Some("Consent records".to_owned()),
        facts: hold_facts,
    })?;

    let cat_facts = RegimeFacts::new()
        .with(
            "gdpr",
            gdpr_category_facts(&GdprCategoryInput::default(), dialect)?,
        )
        .with(
            "uk_gdpr",
            gdpr_category_facts(&GdprCategoryInput::default(), dialect)?,
        )
        .with(
            "ccpa",
            ccpa_category_facts(
                &CcpaCategoryInput {
                    category: Some("identifiers".to_owned()),
                    sensitive: None,
                    retention_criteria: Some("while account active".to_owned()),
                },
                dialect,
            )?,
        )
        .with(
            "app",
            app_category_facts(&AppCategoryInput::default(), dialect)?,
        );

    let contact_email = Arc::new(build_personal_category(PersonalCategorySpec {
        name: "contact_email".to_owned(),
        label: Some("Email address".to_owned()),
        activities: vec![orders],
        retain: pick_retain(Some(&dialect.option("until_erasure")), true, dialect)?,
        erase: pick_erase(Some("null"), dialect)?,
        hold: None,
        level: None,
        source: pick_source(Some("subject"), None, dialect)?,
        anon: None,
        facts: cat_facts,
    })?);

    let id_def = apply_column_personal(
        ColumnType::BigInteger.def(),
        "id",
        ColumnPersonalOptions {
            field: "id".to_owned(),
            subject: Some(customer_subject),
            ..Default::default()
        },
    )?;
    let email_def = apply_column_personal(
        ColumnType::Text.def().nullable(),
        "email",
        ColumnPersonalOptions {
            field: "email".to_owned(),
            personal: Some(contact_email),
            of: Some(ColumnLink::Row),
            ..Default::default()
        },
    )?;

    let shape = TableShape::new(
        TableName::Table(Name::runtime("customer")),
        vec![
            TableColumn::new("id", id_def),
            TableColumn::new("email", email_def),
        ],
    )
    .and_then(|s| s.with_primary_key(&["id"]))
    .map_err(|err| Failure::Construction(err.to_string()))?;
    let shape = apply_table_personal(shape, false, false, &[])?;
    Ok((shape, consent_hold))
}

fn same<T: PartialEq + std::fmt::Debug>(what: &str, got: T, want: T) -> Result<(), String> {
    if got == want {
        Ok(())
    } else {
        Err(format!("{what}: got {got:?}, want {want:?}"))
    }
}

fn ensure(what: &str, cond: bool) -> Result<(), String> {
    if cond {
        Ok(())
    } else {
        Err(format!("assertion failed: {what}"))
    }
}

// [spec:pgorm:req:bindings.personal-data/test]    all declarations validate immediately in Rust's words, closed choices follow each binding's dialect, and declared models lower into the exact TableShape a registered entity produces
#[test]
fn declarations_and_table_shape_parity_across_dialects() -> Result<(), String> {
    struct Snapshot {
        choices_ok: bool,
        wrong_dialect_err: bool,
        period_errors: (bool, bool),
        scheme_ranks: (usize, Option<usize>, Option<usize>, bool, bool),
        api_token_personal: bool,
        refusals: (bool, bool, bool),
        mismatch_msg: String,
        sql_py: String,
        sql_js: String,
        sql_reg: String,
        sql_rust: String,
        digests: (String, String, String),
    }
    fn produce() -> Result<Snapshot, String> {
        let choices_ok = pick_recipient_kind(Some("third_party"), Dialect::Python)
            .map_err(|e| e.to_string())?
            == pgorm::personal::RecipientKind::ThirdParty
            && pick_recipient_kind(Some("thirdParty"), Dialect::JavaScript)
                .map_err(|e| e.to_string())?
                == pgorm::personal::RecipientKind::ThirdParty
            && pick_gate(Some("optIn"), Dialect::JavaScript).map_err(|e| e.to_string())?
                == Gate::OptIn
            && pick_gate(Some("opt_out"), Dialect::Python).map_err(|e| e.to_string())?
                == Gate::OptOut
            && pick_when_restricted(Some("continue"), Dialect::Python)
                .map_err(|e| e.to_string())?
                == WhenRestricted::Continue
            && pick_function_security(Some("definer"), Dialect::JavaScript)
                .map_err(|e| e.to_string())?
                == FunctionSecurity::Definer
            && pick_erase(Some("deleteRow"), Dialect::JavaScript).map_err(|e| e.to_string())?
                == Erase::DeleteRow
            && pick_retain(Some("untilDeleted"), false, Dialect::JavaScript)
                .map_err(|e| e.to_string())?
                == Retain::UntilDeleted
            && retain_for(
                None,
                None,
                Some(6),
                Some("created_at".to_owned()),
                Dialect::Python,
            )
            .map_err(|e| e.to_string())?
                == Retain::For {
                    period: Period::Years(6),
                    from: Some("created_at".to_owned()),
                }
            && pick_source(None, Some("CreditBureau".to_owned()), Dialect::Python)
                .map_err(|e| e.to_string())?
                == Source::ThirdParty("CreditBureau".to_owned());
        let wrong_dialect_err =
            pick_recipient_kind(Some("third_party"), Dialect::JavaScript).is_err();
        let period_errors = (
            period(Some(1), Some(2), None, Dialect::Python).is_err(),
            period(Some(0), None, None, Dialect::JavaScript).is_err(),
        );

        let scheme = build_classification(
            "sensitivity",
            vec![
                ("public".to_owned(), Some("Public".to_owned())),
                ("internal".to_owned(), None),
                ("restricted".to_owned(), Some("Restricted".to_owned())),
            ],
        )
        .map_err(|e| e.to_string())?;
        let scheme_ranks = (
            scheme.levels().len(),
            scheme.level("public").map(|l| l.rank()),
            scheme.level("restricted").map(|l| l.rank()),
            build_classification("empty", vec![]).is_err(),
            build_classification(
                "dup",
                vec![("low".to_owned(), None), ("low".to_owned(), None)],
            )
            .is_err(),
        );
        let api_token = build_classified_category(ClassifiedCategorySpec {
            name: "api_token".to_owned(),
            label: Some("API token".to_owned()),
            retain: Retain::UntilDeleted,
            erase: Erase::Replace(Value::from("[erased]")),
            level: scheme.level("restricted"),
            anon: None,
        })
        .map_err(|e| e.to_string())?;

        let refusals = (
            build_subject(SubjectSpec {
                name: "BadName".to_owned(),
                key_type: ColumnType::BigInteger,
                label: None,
                layer: None,
            })
            .is_err(),
            build_recipient(RecipientSpec {
                name: "vendor".to_owned(),
                label: None,
                kind: pgorm::personal::RecipientKind::Processor,
                countries: vec!["ZZ".to_owned()],
                facts: RegimeFacts::new(),
            })
            .is_err(),
            build_activity(ActivitySpec {
                name: "empty_act".to_owned(),
                label: None,
                purposes: vec![],
                recipients: vec![],
                gate: Gate::None,
                automated_decisions: vec![],
                when_restricted: WhenRestricted::Stop,
                processor: false,
                facts: RegimeFacts::new(),
            })
            .is_err(),
        );

        let subj = Arc::new(
            build_subject(SubjectSpec {
                name: "educator".to_owned(),
                key_type: ColumnType::Uuid,
                label: None,
                layer: None,
            })
            .map_err(|e| e.to_string())?,
        );
        let mismatch_msg = match apply_column_personal(
            ColumnType::BigInteger.def(),
            "educator_id",
            ColumnPersonalOptions {
                field: "educator_id".to_owned(),
                subject: Some(subj),
                ..Default::default()
            },
        ) {
            Err(Failure::Construction(msg)) => msg,
            other => return Err(format!("expected mismatch refusal, got {other:?}")),
        };

        let (py_shape, py_hold) =
            build_declared_customer_parts(Dialect::Python).map_err(|e| e.to_string())?;
        let (js_shape, js_hold) =
            build_declared_customer_parts(Dialect::JavaScript).map_err(|e| e.to_string())?;
        let mut registry = Registry::new(Dialect::Python);
        registry
            .entity::<rust_domain::customer::Entity>("app.Customer")
            .map_err(|e| e.to_string())?;
        registry
            .under::<rust_domain::customer::Entity, (gdpr::Gdpr, gdpr::UkGdpr, ccpa::Ccpa, app::Apps)>()
            .map_err(|e| e.to_string())?;
        let reg_entity = registry.entities()["app.Customer"].clone();

        let all_regimes = [
            BindingRegime::BuiltIn(BuiltInRegime::Gdpr),
            BindingRegime::BuiltIn(BuiltInRegime::UkGdpr),
            BindingRegime::BuiltIn(BuiltInRegime::Ccpa),
            BindingRegime::BuiltIn(BuiltInRegime::App),
        ];
        let inv_py = BindingInventoryBuilder::new(Dialect::Python)
            .shape(py_shape)
            .regimes(all_regimes.clone())
            .functions(FunctionSecurity::Invoker)
            .evidence(Period::Years(3), py_hold)
            .build()
            .map_err(|e| e.to_string())?;
        let inv_js = BindingInventoryBuilder::new(Dialect::JavaScript)
            .shape(js_shape)
            .regimes(all_regimes.clone())
            .functions(FunctionSecurity::Invoker)
            .evidence(Period::Years(3), js_hold)
            .build()
            .map_err(|e| e.to_string())?;
        let rust_hold = rust_domain::ConsentRecords::def().with_facts(
            RegimeFacts::new()
                .with(
                    "gdpr",
                    <rust_domain::ConsentRecords as Under<gdpr::Gdpr>>::facts(),
                )
                .with(
                    "uk_gdpr",
                    <rust_domain::ConsentRecords as Under<gdpr::UkGdpr>>::facts(),
                )
                .with(
                    "ccpa",
                    <rust_domain::ConsentRecords as Under<ccpa::Ccpa>>::facts(),
                )
                .with(
                    "app",
                    <rust_domain::ConsentRecords as Under<app::Apps>>::facts(),
                ),
        );
        let inv_reg = BindingInventoryBuilder::new(Dialect::Python)
            .entity(&reg_entity)
            .regimes(all_regimes)
            .functions(FunctionSecurity::Invoker)
            .evidence(Period::Years(3), rust_hold)
            .build()
            .map_err(|e| e.to_string())?;
        let inv_pure_rust =
            pgorm::personal::Inventory::<(gdpr::Gdpr, gdpr::UkGdpr, ccpa::Ccpa, app::Apps)>::new()
                .entity::<rust_domain::customer::Entity>()
                .functions(FunctionSecurity::Invoker)
                .evidence(Period::Years(3), rust_domain::ConsentRecords)
                .build()
                .map_err(|e| e.to_string())?;

        Ok(Snapshot {
            choices_ok,
            wrong_dialect_err,
            period_errors,
            scheme_ranks,
            api_token_personal: api_token.is_personal(),
            refusals,
            mismatch_msg,
            sql_py: inv_py.migration_file("0001_privacy").text().to_owned(),
            sql_js: inv_js.migration_file("0001_privacy").text().to_owned(),
            sql_reg: inv_reg.migration_file("0001_privacy").text().to_owned(),
            sql_rust: inv_pure_rust
                .migration_file("0001_privacy")
                .text()
                .to_owned(),
            digests: (inv_py.digest(), inv_reg.digest(), inv_pure_rust.digest()),
        })
    }
    fn check(produced: Result<Snapshot, String>) -> Result<(), String> {
        let Snapshot {
            choices_ok,
            wrong_dialect_err,
            period_errors,
            scheme_ranks,
            api_token_personal,
            refusals,
            mismatch_msg,
            sql_py,
            sql_js,
            sql_reg,
            sql_rust,
            digests,
        } = produced?;
        ensure("dialect choices", choices_ok)?;
        ensure("wrong dialect refused", wrong_dialect_err)?;
        same("period refusals", period_errors, (true, true))?;
        same(
            "classification ranks and checks",
            scheme_ranks,
            (3, Some(0), Some(2), true, true),
        )?;
        same(
            "classified category personal flag",
            api_token_personal,
            false,
        )?;
        same(
            "immediate declaration refusals",
            refusals,
            (true, true, true),
        )?;
        ensure(
            "subject mismatch mentions uuid",
            mismatch_msg.contains("uuid"),
        )?;
        same("Python migration matches Rust", sql_py, sql_rust.clone())?;
        same(
            "JavaScript migration matches Rust",
            sql_js,
            sql_rust.clone(),
        )?;
        same(
            "Registered entity migration matches Rust",
            sql_reg,
            sql_rust,
        )?;
        same("Python digest matches Rust", digests.0, digests.2.clone())?;
        same("Registered digest matches Rust", digests.1, digests.2)
    }
    check(produce())
}

// [spec:pgorm:req:bindings.personal-regimes/test]    built-in regimes produce Rust's canonical JSON, refuse invalid facts in Rust's words, compute all first-party reports, and host-language regimes validate facts and inventory reports without writing SQL
#[test]
fn builtin_and_host_regimes_facts_refusals_and_reports() -> Result<(), String> {
    struct Snapshot {
        canonical_pairs: Vec<(String, String)>,
        auto_json: String,
        bad_consent_msg: String,
        uk_only_basis: (bool, bool),
        gdpr_regimes_len: usize,
        gdpr_text_has_fulfilment: bool,
        gdpr_direct_marketing: Json,
        proc_regimes_len: usize,
        proc_is_array: bool,
        ccpa_nonempty: bool,
        ccpa_kept_pseudo: Json,
        app_nonempty: bool,
        app_arrays: (bool, bool),
        missing_facts_msg: String,
        bad_host_msg: String,
        host_regimes: Vec<String>,
        host_sql_has_article: bool,
        host_report_regimes: Vec<String>,
        host_check_refusal: String,
    }
    fn produce() -> Result<Snapshot, String> {
        let canonical_pairs = vec![
            (
                gdpr_recipient_facts(
                    &GdprRecipientInput {
                        transfers: vec![("US".to_owned(), "standardClauses".to_owned())],
                        organisation: None,
                    },
                    false,
                    Dialect::JavaScript,
                )
                .map_err(|e| e.to_string())?,
                <rust_domain::Hosting as Under<gdpr::Gdpr>>::facts().to_owned(),
            ),
            (
                gdpr_recipient_facts(
                    &GdprRecipientInput {
                        transfers: vec![
                            ("DE".to_owned(), "adequacy".to_owned()),
                            ("US".to_owned(), "addendum".to_owned()),
                        ],
                        organisation: None,
                    },
                    true,
                    Dialect::Python,
                )
                .map_err(|e| e.to_string())?,
                <rust_domain::Hosting as Under<gdpr::UkGdpr>>::facts().to_owned(),
            ),
            (
                ccpa_recipient_facts(
                    &CcpaRecipientInput {
                        kind: Some("serviceProvider".to_owned()),
                    },
                    Dialect::JavaScript,
                )
                .map_err(|e| e.to_string())?,
                <rust_domain::Hosting as Under<ccpa::Ccpa>>::facts().to_owned(),
            ),
            (
                app_recipient_facts(
                    &AppRecipientInput {
                        overseas: vec![
                            ("DE".to_owned(), "reasonableSteps".to_owned()),
                            ("US".to_owned(), "reasonableSteps".to_owned()),
                        ],
                    },
                    Dialect::JavaScript,
                )
                .map_err(|e| e.to_string())?,
                <rust_domain::Hosting as Under<app::Apps>>::facts().to_owned(),
            ),
        ];

        let auto_json = gdpr_activity_facts(
            &GdprActivityInput {
                basis: Some("legal_obligation".to_owned()),
                direct_marketing: Some(false),
                automated: Some(GdprGroundInput::AuthorisedByLaw(
                    "Credit Act 2024".to_owned(),
                )),
                ..Default::default()
            },
            false,
            Dialect::Python,
        )
        .map_err(|e| e.to_string())?;

        let bad_consent_msg = match build_activity(ActivitySpec {
            name: "bad_consent".to_owned(),
            label: None,
            purposes: vec!["ads".to_owned()],
            recipients: vec![],
            gate: Gate::None,
            automated_decisions: vec![],
            when_restricted: WhenRestricted::Stop,
            processor: false,
            facts: RegimeFacts::new().with(
                "gdpr",
                gdpr_activity_facts(
                    &GdprActivityInput {
                        basis: Some("consent".to_owned()),
                        direct_marketing: Some(false),
                        ..Default::default()
                    },
                    false,
                    Dialect::Python,
                )
                .map_err(|e| e.to_string())?,
            ),
        }) {
            Err(Failure::Construction(msg)) => msg,
            other => return Err(format!("expected consent refusal, got {other:?}")),
        };

        let uk_only_basis = (
            gdpr_activity_facts(
                &GdprActivityInput {
                    basis: Some("recognised_legitimate_interest".to_owned()),
                    direct_marketing: Some(false),
                    ..Default::default()
                },
                false,
                Dialect::Python,
            )
            .is_err(),
            gdpr_activity_facts(
                &GdprActivityInput {
                    basis: Some("recognised_legitimate_interest".to_owned()),
                    direct_marketing: Some(false),
                    ..Default::default()
                },
                true,
                Dialect::Python,
            )
            .is_ok(),
        );

        let (shape, hold) =
            build_declared_customer_parts(Dialect::Python).map_err(|e| e.to_string())?;
        let inventory = BindingInventoryBuilder::new(Dialect::Python)
            .shape(shape)
            .regimes([
                BindingRegime::BuiltIn(BuiltInRegime::Gdpr),
                BindingRegime::BuiltIn(BuiltInRegime::UkGdpr),
                BindingRegime::BuiltIn(BuiltInRegime::Ccpa),
                BindingRegime::BuiltIn(BuiltInRegime::App),
            ])
            .functions(FunctionSecurity::Invoker)
            .evidence(Period::Years(3), hold)
            .build()
            .map_err(|e| e.to_string())?;

        let records_out =
            gdpr_records(&inventory, Dialect::JavaScript).map_err(|e| e.to_string())?;
        let (records, records_js) = (records_out.report, records_out.json);
        let customers = vec![Customer::new("Acme", "dpo@acme.example", "tenant = 1")];
        let proc_out = gdpr_processor_records(&inventory, &customers, Dialect::JavaScript)
            .map_err(|e| e.to_string())?;
        let (proc, proc_js) = (proc_out.report, proc_out.json);
        let disc_out =
            ccpa_disclosures(&inventory, Dialect::JavaScript).map_err(|e| e.to_string())?;
        let (disclosures, disclosures_js) = (disc_out.report, disc_out.json);
        let policy_out =
            app_policy_facts(&inventory, Dialect::JavaScript).map_err(|e| e.to_string())?;
        let (policy, policy_js) = (policy_out.report, policy_out.json);

        let (shape_missing, hold_missing) =
            build_declared_customer_parts(Dialect::Python).map_err(|e| e.to_string())?;
        let lgpd_ok = Arc::new(LgpdHostRegime {
            forbid_category: None,
        });
        let missing_facts_msg = match BindingInventoryBuilder::new(Dialect::Python)
            .shape(shape_missing)
            .regime(BindingRegime::Host(lgpd_ok.clone()))
            .functions(FunctionSecurity::Invoker)
            .evidence(Period::Years(3), hold_missing)
            .build()
        {
            Err(Failure::Construction(msg)) => msg,
            other => return Err(format!("expected missing facts refusal, got {other:?}")),
        };

        let lgpd_act = ActivityDef::new("billing", ["invoicing"], Gate::None, Vec::<String>::new());
        let bad_host_msg = match host_regime_facts(
            lgpd_ok.as_ref(),
            Declaration::Activity(&lgpd_act),
            &json!({}),
        ) {
            Err(Failure::Construction(msg)) => msg,
            other => return Err(format!("expected host facts refusal, got {other:?}")),
        };

        let good_lgpd = host_regime_facts(
            lgpd_ok.as_ref(),
            Declaration::Activity(&lgpd_act),
            &json!({"article": "Art. 7(V)"}),
        )
        .map_err(|e| e.to_string())?;
        let build_lgpd_shape = |facts: &str| -> Result<TableShape, String> {
            let act = ActivityDef::new("billing", ["invoicing"], Gate::None, Vec::<String>::new())
                .with_facts(RegimeFacts::new().with("lgpd", facts));
            let cat =
                CategoryDef::personal("invoice_email", [act], Retain::UntilErasure, Erase::Null)
                    .with_facts(RegimeFacts::new().with("lgpd", r#"{"article":"Art. 5(I)"}"#));
            let subj = Arc::new(
                build_subject(SubjectSpec {
                    name: "buyer".to_owned(),
                    key_type: ColumnType::BigInteger,
                    label: None,
                    layer: None,
                })
                .map_err(|e| e.to_string())?,
            );
            TableShape::new(
                TableName::Table(Name::runtime("invoice")),
                vec![
                    TableColumn::new("id", ColumnType::BigInteger.def().subject(subj)),
                    TableColumn::new(
                        "email",
                        ColumnType::Text
                            .def()
                            .nullable()
                            .personal(cat, pgorm::personal::Link::Row),
                    ),
                ],
            )
            .and_then(|s| s.with_primary_key(&["id"]))
            .map_err(|e| e.to_string())
        };
        let lgpd_hold = build_hold(HoldSpec {
            name: "audit_hold".to_owned(),
            label: None,
            facts: RegimeFacts::new().with("lgpd", r#"{"article":"Art. 16(I)"}"#),
        })
        .map_err(|e| e.to_string())?;

        let inv_host = BindingInventoryBuilder::new(Dialect::Python)
            .shape(build_lgpd_shape(&good_lgpd)?)
            .regime(BindingRegime::Host(lgpd_ok))
            .functions(FunctionSecurity::Invoker)
            .evidence(Period::Years(2), lgpd_hold.clone())
            .build()
            .map_err(|e| e.to_string())?;

        let lgpd_strict = Arc::new(LgpdHostRegime {
            forbid_category: Some("invoice_email".to_owned()),
        });
        let host_check_refusal = match BindingInventoryBuilder::new(Dialect::Python)
            .shape(build_lgpd_shape(&good_lgpd)?)
            .regime(BindingRegime::Host(lgpd_strict))
            .functions(FunctionSecurity::Invoker)
            .evidence(Period::Years(2), lgpd_hold)
            .build()
        {
            Err(Failure::Construction(msg)) => msg,
            other => return Err(format!("expected host check refusal, got {other:?}")),
        };

        Ok(Snapshot {
            canonical_pairs,
            auto_json,
            bad_consent_msg,
            uk_only_basis,
            gdpr_regimes_len: records.regimes.len(),
            gdpr_text_has_fulfilment: records.to_string().contains("Order fulfilment"),
            gdpr_direct_marketing: records_js["regimes"][0]["activities"][0]["directMarketing"]
                .clone(),
            proc_regimes_len: proc.regimes.len(),
            proc_is_array: proc_js["regimes"].is_array(),
            ccpa_nonempty: !disclosures.categories.is_empty(),
            ccpa_kept_pseudo: disclosures_js["categories"][0]["keptPseudonymised"].clone(),
            app_nonempty: !policy.categories.is_empty(),
            app_arrays: (
                policy_js["overseas"]["recipients"].is_array(),
                policy_js["automatedDecisions"].is_array(),
            ),
            missing_facts_msg,
            bad_host_msg,
            host_regimes: inv_host.regimes().into_iter().map(str::to_owned).collect(),
            host_sql_has_article: inv_host
                .migration_file("0001_lgpd")
                .text()
                .contains("Art. 7(V)"),
            host_report_regimes: inv_host.report().regimes,
            host_check_refusal,
        })
    }
    fn check(produced: Result<Snapshot, String>) -> Result<(), String> {
        let Snapshot {
            canonical_pairs,
            auto_json,
            bad_consent_msg,
            uk_only_basis,
            gdpr_regimes_len,
            gdpr_text_has_fulfilment,
            gdpr_direct_marketing,
            proc_regimes_len,
            proc_is_array,
            ccpa_nonempty,
            ccpa_kept_pseudo,
            app_nonempty,
            app_arrays,
            missing_facts_msg,
            bad_host_msg,
            host_regimes,
            host_sql_has_article,
            host_report_regimes,
            host_check_refusal,
        } = produced?;
        for (i, (got, want)) in canonical_pairs.into_iter().enumerate() {
            same(&format!("canonical facts pair {i}"), got, want)?;
        }
        ensure(
            "automated AuthorisedByLaw JSON",
            auto_json.contains(r#"{"AuthorisedByLaw":"Credit Act 2024"}"#),
        )?;
        ensure(
            "consent requires opt_in",
            bad_consent_msg.contains("opt_in"),
        )?;
        same(
            "UK-only basis rejected by GDPR and accepted by UK GDPR",
            uk_only_basis,
            (true, true),
        )?;
        same("GDPR records regimes len", gdpr_regimes_len, 2)?;
        ensure(
            "GDPR display has Order fulfilment",
            gdpr_text_has_fulfilment,
        )?;
        same(
            "GDPR directMarketing JSON",
            gdpr_direct_marketing,
            json!(false),
        )?;
        same("processor records regimes len", proc_regimes_len, 2)?;
        ensure("processor JSON regimes is array", proc_is_array)?;
        ensure("CCPA disclosures non-empty", ccpa_nonempty)?;
        same(
            "CCPA keptPseudonymised JSON",
            ccpa_kept_pseudo,
            json!(false),
        )?;
        ensure("APP policy facts non-empty", app_nonempty)?;
        same("APP JSON arrays", app_arrays, (true, true))?;
        ensure(
            "missing host regime facts refusal",
            missing_facts_msg.contains("declares no facts of the regime `lgpd`"),
        )?;
        ensure("bad host facts refusal", bad_host_msg.contains("article"))?;
        same(
            "host inventory regimes",
            host_regimes,
            vec!["lgpd".to_owned()],
        )?;
        ensure("host facts flow into catalog SQL", host_sql_has_article)?;
        same(
            "host report regimes",
            host_report_regimes,
            vec!["lgpd".to_owned()],
        )?;
        ensure(
            "host check refusal worded under regime",
            host_check_refusal.contains(
                "under the regime `lgpd`: category `invoice_email` is disallowed by policy",
            ),
        )
    }
    check(produce())
}

// [spec:pgorm:req:bindings.personal-masking/test]    record text masks personal, classified and redacted fields while leaving plain fields untouched; PseudonymKey validates >= 32 bytes, masks Debug, and refuses JSON serialization; PersonalError classifies as ConstructionError
#[test]
fn record_masking_pseudonym_key_and_error_classification() -> Result<(), String> {
    struct Snapshot {
        labels: (&'static str, &'static str, &'static str),
        py_text: String,
        js_text: String,
        entity_text: String,
        shape_masked: Vec<(String, Mask)>,
        short_key_err: bool,
        key_debug: String,
        key_json_class: Class,
        personal_err_class: Class,
        personal_err_msg: String,
    }
    fn produce() -> Result<Snapshot, String> {
        let labels = (
            Mask::Personal.label(),
            Mask::Classified.label(),
            Mask::Redacted.label(),
        );
        let py_text = format_record_text(
            "Customer",
            &[
                ("id", None, "42"),
                ("email", Some(Mask::Personal), "'alice@example.com'"),
                ("api_key", Some(Mask::Classified), "'tok_123'"),
                ("secret", Some(Mask::Redacted), "'pw_999'"),
            ],
            Dialect::Python,
        );
        let js_text = format_record_text(
            "Customer",
            &[
                ("id", None, "42n"),
                ("email", Some(Mask::Personal), "\"alice@example.com\""),
            ],
            Dialect::JavaScript,
        );
        let mut registry = Registry::new(Dialect::Python);
        registry
            .entity::<rust_domain::customer::Entity>("app.Customer")
            .map_err(|e| e.to_string())?;
        let info = registry.entities()["app.Customer"].info().clone();
        let entity_text = format_entity_record_text(
            &info,
            &[("id", "7"), ("email", "'secret@example.com'")],
            Dialect::Python,
        );
        let (shape, _) =
            build_declared_customer_parts(Dialect::Python).map_err(|e| e.to_string())?;
        let shape_masked = masked_columns_of_shape(&shape);
        let short_key_err = pseudonym_key(vec![0u8; 31]).is_err();
        let key = pseudonym_key(vec![7u8; 32]).map_err(|e| e.to_string())?;
        let key_debug = format!("{key:?}");
        let key_json_class = refuse_pseudonym_key_json().class();
        let err = pgorm::Error::Personal(pgorm::personal::PersonalError::KeyTooShort { length: 8 });
        let classified = classify(&err, &Redactions::default(), Dialect::Python);

        Ok(Snapshot {
            labels,
            py_text,
            js_text,
            entity_text,
            shape_masked,
            short_key_err,
            key_debug,
            key_json_class,
            personal_err_class: classified.class(),
            personal_err_msg: classified.message().to_owned(),
        })
    }
    fn check(produced: Result<Snapshot, String>) -> Result<(), String> {
        let Snapshot {
            labels,
            py_text,
            js_text,
            entity_text,
            shape_masked,
            short_key_err,
            key_debug,
            key_json_class,
            personal_err_class,
            personal_err_msg,
        } = produced?;
        same(
            "mask labels",
            labels,
            ("<personal>", "<classified>", "<redacted>"),
        )?;
        same(
            "Python record text",
            py_text.as_str(),
            "Customer(id=42, email=<personal>, api_key=<classified>, secret=<redacted>)",
        )?;
        ensure("no email leak", !py_text.contains("alice@example.com"))?;
        ensure("no classified leak", !py_text.contains("tok_123"))?;
        ensure("no secret leak", !py_text.contains("pw_999"))?;
        same(
            "JavaScript record text",
            js_text.as_str(),
            "Customer { id: 42n, email: <personal> }",
        )?;
        same(
            "registered entity text",
            entity_text.as_str(),
            "app.Customer(id=7, email=<personal>)",
        )?;
        same(
            "shape masked columns",
            shape_masked,
            vec![("email".to_owned(), Mask::Personal)],
        )?;
        ensure("short key rejected", short_key_err)?;
        same("key Debug masked", key_debug.as_str(), "<redacted>")?;
        same(
            "key JSON refused as Construction",
            key_json_class,
            Class::Construction,
        )?;
        same(
            "PersonalError classified as Construction",
            personal_err_class,
            Class::Construction,
        )?;
        ensure(
            "PersonalError message mentions 32",
            personal_err_msg.contains("32"),
        )
    }
    check(produce())
}
