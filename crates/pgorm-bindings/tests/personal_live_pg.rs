//! Live PostgreSQL integration tests for `pgorm_bindings::personal`:
//! - `bindings.personal-inventory`: mixed declared models + registered Rust
//!   entities, frozen migration/anonymizer/access-record files and drift,
//!   `completeness()`, `verify()`, `export`/`erase` (plain & keyed),
//!   `opt_out`/`opt_in`/`restrict`/`unrestrict` + `choice()`, `disclose`/`recipients`,
//!   `sweep` (plain & keyed), `export_scope`/`dispose_scope`, `processor_report`/`report`,
//!   `gdpr_portable`, and scoped plain-call refusals.
//! - `bindings.personal-gates`: `ModelGate` (declared models) and `Registry::gated`
//!   / `Registry::scoped` (registered entities) enforcing activity gates (`opt_out`/
//!   `opt_in`), derived consent, restriction (`stop`/`continue`), `of`/`via`/`any`/`all`
//!   links, scope values (`NULL` for `Every`), and purpose limitation on SELECT,
//!   UPDATE, DELETE, JOIN `ON`, and Pipeline.
//! - `bindings.personal-masking`: PostgreSQL error scrubbing through `ScrubbedSql`
//!   and `Metrics` hooks receiving only scrubbed errors and parameterized SQL.

use std::sync::{Arc, Mutex};

use futures_util::future::BoxFuture;
use pgorm::metric::InstrumentedPool;
use pgorm::personal::{
    Activity, Customer, Erase, FunctionSecurity, Gate, Period, RecipientKind, Retain, Source,
    SubjectValue, WhenRestricted,
};
use pgorm::pgorm_query::{ColumnType, Expr, Expression, Mask, Name, Query, TableName, Value};
use pgorm::pipeline::{ExprOps, Pipeline, col};
use pgorm::redacted::ScrubbedSql;
use pgorm::{
    ColumnTypeExt, Connection, DatabaseConnection, DatabasePool, Schema, TableColumn, TableShape,
    ValueHolder,
};
use pgorm_bindings::entity::Registry;
use pgorm_bindings::personal::{
    ActivitySpec, BindingInventory, BindingInventoryBuilder, BindingRegime, BuiltInRegime,
    ColumnLink, ColumnPersonalOptions, GdprActivityInput, GdprCategoryInput, GdprHoldInput,
    GdprRecipientInput, HoldSpec, ModelGate, PersonalCategorySpec, RecipientSpec, SubjectSpec,
    apply_column_personal, apply_table_personal, build_activity, build_disclosure, build_hold,
    build_personal_category, build_recipient, build_subject, check_statement_sql,
    gdpr_activity_facts, gdpr_category_facts, gdpr_hold_facts, gdpr_portable, gdpr_recipient_facts,
    masked_columns_of_shape, pseudonym_key,
};
use pgorm_bindings::scope::{Context, Holding};
use pgorm_bindings::{
    Class, Database, Dialect, Failure, Hook, Metrics, Redactions, Report, Reporter, classify,
};
use pgorm_gdpr as gdpr;
use pgorm_test_support::{config, create_database, drop_database, scoped_name};

struct ScratchDb {
    base_url: String,
    name: String,
    pool: DatabasePool,
}

impl ScratchDb {
    async fn open(label: &str) -> Result<Self, Box<dyn std::error::Error>> {
        let base_url = std::env::var("DATABASE_URL")
            .unwrap_or_else(|_| "postgres://postgres:postgres@127.0.0.1:54319".to_owned());
        let name = scoped_name(label);
        create_database(&base_url, &name).await?;
        let pool = pgorm::connect(config(&base_url, &name));
        Ok(Self {
            base_url,
            name,
            pool,
        })
    }

    async fn conn(&self) -> Result<DatabaseConnection, Box<dyn std::error::Error>> {
        Ok(self.pool.get().await?)
    }

    async fn finish(self) {
        self.pool.close();
        let _ = drop_database(&self.base_url, &self.name).await;
    }
}

mod live_domain {
    use pgorm::ValueType;
    use pgorm::personal::*;
    use pgorm_gdpr as gdpr;

    #[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, pgorm::Scope)]
    pub struct TenantId(pub i64);

    #[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Subject)]
    #[pgorm(subject(name = "member", label = "Members"))]
    pub struct MemberId(pub i64);

    #[derive(Debug, Recipient, gdpr::Recipient)]
    #[pgorm(name = "mailer", label = "Mailer", kind = Processor, countries = ["DE"])]
    pub struct Mailer;

    #[derive(Debug, Activity, gdpr::Activity)]
    #[pgorm(
        name = "marketing",
        label = "Marketing",
        purposes = ["newsletters"],
        recipients = (Mailer,),
        gate = opt_in,
        automated_decisions = [],
    )]
    #[gdpr(basis = Consent, direct_marketing = true)]
    pub struct Marketing;

    #[derive(Debug, Activity, gdpr::Activity)]
    #[pgorm(
        name = "support",
        label = "Support",
        purposes = ["customer support"],
        recipients = (Mailer,),
        gate = opt_out,
        automated_decisions = [],
        when_restricted = continue,
    )]
    #[gdpr(basis = Contract, direct_marketing = false, restricted = LegalClaims)]
    pub struct Support;

    #[derive(Debug, Activity, gdpr::Activity)]
    #[pgorm(
        name = "hosting_proc",
        label = "Hosting",
        purposes = ["tenant hosting"],
        recipients = (Mailer,),
        gate = none,
        automated_decisions = [],
        processor,
    )]
    #[gdpr(basis = Contract, direct_marketing = false)]
    pub struct HostingProc;

    #[derive(Debug, Hold, gdpr::Hold)]
    #[pgorm(name = "evidence_hold", label = "Evidence hold")]
    #[gdpr(ground = LegalObligation)]
    pub struct EvidenceHold;

    #[derive(Debug, PersonalData, gdpr::Category)]
    #[pgorm(
        name = "member_email",
        label = "Member email",
        activity = (Marketing, Support, HostingProc),
        retain = until_erasure,
        erase = pseudonymise,
    )]
    pub struct MemberEmail;

    #[derive(Debug, PersonalData, gdpr::Category)]
    #[pgorm(
        name = "support_note",
        label = "Support note",
        activity = Support,
        retain(for = days(1), from = created_at),
        erase = null,
    )]
    pub struct SupportNote;

    #[derive(Debug, PersonalData, gdpr::Category)]
    #[pgorm(
        name = "derived_score",
        label = "Derived score",
        activity = (Support, Marketing),
        retain = until_erasure,
        erase = null,
        source = derived,
    )]
    pub struct DerivedScore;

    pub mod member {
        use pgorm::entity::prelude::*;

        #[derive(Clone, PartialEq, Eq, Entity)]
        #[pgorm(table_name = "member")]
        pub struct Model {
            #[pgorm(primary_key, auto_increment = false)]
            pub id: super::MemberId,
            #[pgorm(scope)]
            pub tenant_id: super::TenantId,
            #[pgorm(personal = super::MemberEmail)]
            pub email: String,
            #[pgorm(personal = super::SupportNote)]
            pub note: Option<String>,
            #[pgorm(personal = super::DerivedScore)]
            pub score: Option<String>,
            pub created_at: DateTimeWithTimeZone,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {}
    }
}

fn build_declared_profile_shape() -> Result<(TableShape, pgorm::personal::HoldDef), Failure> {
    let member_subject = Arc::new(build_subject(SubjectSpec {
        name: "member".to_owned(),
        key_type: ColumnType::BigInteger,
        label: Some("Members".to_owned()),
        layer: None,
    })?);
    let mailer = build_recipient(RecipientSpec {
        name: "mailer".to_owned(),
        label: Some("Mailer".to_owned()),
        kind: RecipientKind::Processor,
        countries: vec!["DE".to_owned()],
        facts: pgorm::personal::RegimeFacts::new().with(
            "gdpr",
            gdpr_recipient_facts(&GdprRecipientInput::default(), false, Dialect::Python)?,
        ),
    })?;
    let marketing = build_activity(ActivitySpec {
        name: "marketing".to_owned(),
        label: Some("Marketing".to_owned()),
        purposes: vec!["newsletters".to_owned()],
        recipients: vec![mailer.clone()],
        gate: Gate::OptIn,
        automated_decisions: vec![],
        when_restricted: WhenRestricted::Stop,
        processor: false,
        facts: pgorm::personal::RegimeFacts::new().with(
            "gdpr",
            gdpr_activity_facts(
                &GdprActivityInput {
                    basis: Some("consent".to_owned()),
                    direct_marketing: Some(true),
                    ..Default::default()
                },
                false,
                Dialect::Python,
            )?,
        ),
    })?;
    let bio_cat = Arc::new(build_personal_category(PersonalCategorySpec {
        name: "member_bio".to_owned(),
        label: Some("Member bio".to_owned()),
        activities: vec![marketing],
        retain: Retain::UntilErasure,
        erase: Erase::Null,
        hold: None,
        level: None,
        source: Source::Subject,
        anon: None,
        facts: pgorm::personal::RegimeFacts::new().with(
            "gdpr",
            gdpr_category_facts(&GdprCategoryInput::default(), Dialect::Python)?,
        ),
    })?);
    let evidence_hold = build_hold(HoldSpec {
        name: "evidence_hold".to_owned(),
        label: Some("Evidence hold".to_owned()),
        facts: pgorm::personal::RegimeFacts::new().with(
            "gdpr",
            gdpr_hold_facts(
                &GdprHoldInput {
                    ground: Some("legal_obligation".to_owned()),
                },
                Dialect::Python,
            )?,
        ),
    })?;

    let member_id_col = apply_column_personal(
        ColumnType::BigInteger.def(),
        "member_id",
        ColumnPersonalOptions {
            field: "member_id".to_owned(),
            subject: Some(member_subject),
            ..Default::default()
        },
    )?;
    let bio_col = apply_column_personal(
        ColumnType::Text.def().nullable(),
        "bio",
        ColumnPersonalOptions {
            field: "bio".to_owned(),
            personal: Some(bio_cat),
            of: Some(ColumnLink::Row),
            ..Default::default()
        },
    )?;
    let shape = TableShape::new(
        TableName::Table(Name::runtime("profile")),
        vec![
            TableColumn::new("id", ColumnType::BigInteger.def()),
            TableColumn::new("tenant_id", ColumnType::BigInteger.def()),
            TableColumn::new("member_id", member_id_col),
            TableColumn::new("bio", bio_col),
        ],
    )
    .and_then(|s| s.with_primary_key(&["id"]))
    .map_err(|err| Failure::Construction(err.to_string()))?;
    let shape = apply_table_personal(
        shape,
        false,
        false,
        &[("TenantId".to_owned(), "tenant_id".to_owned())],
    )?;
    Ok((shape, evidence_hold))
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

struct LiveSetup {
    scratch: ScratchDb,
    conn: DatabaseConnection,
    member_reg: Arc<dyn pgorm_bindings::entity::EntityBackend>,
    profile_gate: ModelGate,
    inventory: BindingInventory,
    mig_text: String,
    tmp_mig: tempfile::TempDir,
    tmp_anon: tempfile::TempDir,
    tmp_audit: tempfile::TempDir,
}

async fn setup_live(prefix: &str) -> Result<LiveSetup, String> {
    let scratch = ScratchDb::open(prefix).await.map_err(|e| e.to_string())?;
    let conn = scratch.conn().await.map_err(|e| e.to_string())?;
    let mut registry = Registry::new(Dialect::Python);
    registry
        .scope::<live_domain::TenantId>()
        .map_err(|e| e.to_string())?;
    registry
        .gated::<live_domain::member::Entity>("app.Member")
        .map_err(|e| e.to_string())?;
    registry
        .under::<live_domain::member::Entity, (gdpr::Gdpr,)>()
        .map_err(|e| e.to_string())?;
    let member_reg = registry.entities()["app.Member"].clone();
    let (profile_shape, evidence_hold) =
        build_declared_profile_shape().map_err(|e| e.to_string())?;
    let profile_gate = ModelGate::new(&profile_shape, &[])
        .ok_or_else(|| "profile must have a ModelGate".to_owned())?;

    let schema = Schema::new();
    let create_member = schema
        .create_table_from_entity(live_domain::member::Entity)
        .map_err(|e| e.to_string())?;
    let create_profile = schema
        .create_table_from_shape(&profile_shape)
        .map_err(|e| e.to_string())?;
    conn.batch_execute(&format!("{create_member}; {create_profile};"))
        .await
        .map_err(|e| e.to_string())?;

    let role_name = scoped_name("pd_audit_role");
    conn.batch_execute(&format!(r#"CREATE ROLE "{role_name}" NOLOGIN"#))
        .await
        .map_err(|e| e.to_string())?;

    let inventory = BindingInventoryBuilder::new(Dialect::Python)
        .entity(&member_reg)
        .shape(profile_shape)
        .regime(BindingRegime::BuiltIn(BuiltInRegime::Gdpr))
        .context("Tenant", vec!["TenantId".to_owned()])
        .functions(FunctionSecurity::Invoker)
        .evidence(Period::Years(3), evidence_hold)
        .restrictable()
        .access_record(&role_name)
        .build()
        .map_err(|e| e.to_string())?;

    let tmp_mig = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mig = inventory.migration_file("0001_personal_layer");
    let mig_text = mig.text().to_owned();
    mig.freeze(tmp_mig.path()).map_err(|e| e.to_string())?;
    let tmp_anon = tempfile::tempdir().map_err(|e| e.to_string())?;
    inventory
        .anonymizer_file("0001_anon")
        .freeze(tmp_anon.path())
        .map_err(|e| e.to_string())?;
    let tmp_audit = tempfile::tempdir().map_err(|e| e.to_string())?;
    inventory
        .access_record_file("0001_audit")
        .map_err(|e| e.to_string())?
        .freeze(tmp_audit.path())
        .map_err(|e| e.to_string())?;

    Ok(LiveSetup {
        scratch,
        conn,
        member_reg,
        profile_gate,
        inventory,
        mig_text,
        tmp_mig,
        tmp_anon,
        tmp_audit,
    })
}

async fn seed_rows(conn: &DatabaseConnection) -> Result<(), String> {
    conn.batch_execute(
        r#"
        INSERT INTO "member" ("id", "tenant_id", "email", "note", "score", "created_at") VALUES
            (101, 1, 'alice@t1.example', 'old note', 'high', NOW() - INTERVAL '5 days'),
            (102, 1, 'bob@t1.example', 'fresh note', 'low', NOW()),
            (103, 2, 'carol@t2.example', 't2 note', 'med', NOW());
        INSERT INTO "profile" ("id", "tenant_id", "member_id", "bio") VALUES
            (1, 1, 101, 'Alice bio T1'),
            (2, 1, 102, 'Bob bio T1'),
            (3, 2, 103, 'Carol bio T2');
        "#,
    )
    .await
    .map_err(|e| e.to_string())
}

// [spec:pgorm:req:bindings.personal-inventory/test]    mixed declared models and registered Rust entities run full inventory lifecycle live on PostgreSQL: frozen migrations & drift, verify, export/_for, choices/restrict + choice(), disclose/recipients, erase (plain & keyed), sweep (plain & keyed), export_scope/dispose_scope, gdpr_portable, processor_report & report
#[tokio::test]
async fn live_inventory_lifecycle_models_and_entities() -> Result<(), String> {
    struct Snapshot {
        completeness_empty: bool,
        frozen_checks_ok: bool,
        drift_msg: String,
        structural_gaps: usize,
        plain_refusal: String,
        choice_statement: Option<String>,
        choice_debug_masked: bool,
        disc_recipient: String,
        declared_nonempty: bool,
        disclosed_len: usize,
        export_tables: usize,
        portable_excludes_derived: bool,
        sweep_nonempty: bool,
        unkeyed_msg: String,
        erased_nonempty: bool,
        every_scope_err: bool,
        scope_export_tables: usize,
        disposed_nonempty: bool,
        proc_activity: String,
        report_scopes: usize,
    }
    async fn produce() -> Result<Snapshot, String> {
        let setup = setup_live("pd_bind_inv").await?;
        let secrets = Redactions::default();
        let tenant1 = Context::new(
            "Tenant",
            vec![("TenantId".to_owned(), Holding::One(Value::from(1i64)))],
        )
        .map_err(|e| e.to_string())?;
        let subj1 = SubjectValue::new("member", 101i64);

        let completeness_empty = setup.inventory.completeness().is_empty();
        let frozen_checks_ok = setup.inventory.check_frozen(setup.tmp_mig.path()).is_ok()
            && setup
                .inventory
                .check_frozen_anonymizer(setup.tmp_anon.path())
                .is_ok()
            && setup
                .inventory
                .check_frozen_access_record(setup.tmp_audit.path())
                .is_ok();

        let drift_msg = match setup
            .inventory
            .export_for(
                Database::Connection(&setup.conn),
                &tenant1,
                &subj1,
                &secrets,
            )
            .await
        {
            Err(Failure::Construction(msg)) => msg,
            other => return Err(format!("expected drift error, got {other:?}")),
        };

        setup
            .conn
            .batch_execute(&setup.mig_text)
            .await
            .map_err(|e| e.to_string())?;
        let gaps = setup
            .inventory
            .verify(Database::Connection(&setup.conn), &secrets)
            .await
            .map_err(|e| e.to_string())?;
        let structural_gaps = gaps
            .iter()
            .filter(|g| !format!("{g:?}").contains("Pgaudit"))
            .count();

        let plain_refusal = match setup
            .inventory
            .export(Database::Connection(&setup.conn), &subj1, &secrets)
            .await
        {
            Err(Failure::Construction(msg)) => msg,
            other => return Err(format!("expected plain refusal, got {other:?}")),
        };

        seed_rows(&setup.conn).await?;

        let choice_view = setup.inventory.choice(Some("v2.0"), Some("alice-self"));
        let choice_debug_masked = format!("{choice_view:?}").contains("<personal>");
        let choice_rep = choice_view
            .opt_in_for(
                Database::Connection(&setup.conn),
                &tenant1,
                &subj1,
                "marketing",
                &secrets,
            )
            .await
            .map_err(|e| e.to_string())?;

        let disc = build_disclosure(
            "marketing",
            "mailer",
            vec!["member_email".to_owned()],
            Some("campaign-1".to_owned()),
            None,
        )
        .map_err(|e| e.to_string())?;
        let disc_rec = setup
            .inventory
            .disclose_for(
                Database::Connection(&setup.conn),
                &tenant1,
                &subj1,
                &disc,
                &secrets,
            )
            .await
            .map_err(|e| e.to_string())?;
        let recs = setup
            .inventory
            .recipients_for(
                Database::Connection(&setup.conn),
                &tenant1,
                &subj1,
                &secrets,
            )
            .await
            .map_err(|e| e.to_string())?;

        let export = setup
            .inventory
            .export_for(
                Database::Connection(&setup.conn),
                &tenant1,
                &subj1,
                &secrets,
            )
            .await
            .map_err(|e| e.to_string())?;
        let portable = gdpr_portable(&export);
        let portable_excludes_derived = portable
            .categories
            .iter()
            .all(|c| c.name() != "derived_score");

        let sweep_rep = setup
            .inventory
            .sweep_for(Database::Connection(&setup.conn), &tenant1, 10, &secrets)
            .await
            .map_err(|e| e.to_string())?;

        let unkeyed_msg = match setup
            .inventory
            .erase_for(
                Database::Connection(&setup.conn),
                &tenant1,
                &subj1,
                &secrets,
            )
            .await
        {
            Err(Failure::Construction(msg)) => msg,
            other => return Err(format!("expected KeyRequired, got {other:?}")),
        };
        let key = pseudonym_key([42u8; 32]).map_err(|e| e.to_string())?;
        let erased = setup
            .inventory
            .key(&key)
            .erase_for(
                Database::Connection(&setup.conn),
                &tenant1,
                &subj1,
                &secrets,
            )
            .await
            .map_err(|e| e.to_string())?;

        let every_tenant =
            Context::new("EveryTenant", vec![("TenantId".to_owned(), Holding::Every)])
                .map_err(|e| e.to_string())?;
        let every_scope_err = setup
            .inventory
            .export_scope(Database::Connection(&setup.conn), &every_tenant, &secrets)
            .await
            .is_err();
        let tenant2 = Context::new(
            "Tenant",
            vec![("TenantId".to_owned(), Holding::One(Value::from(2i64)))],
        )
        .map_err(|e| e.to_string())?;
        let scope_exp = setup
            .inventory
            .export_scope(Database::Connection(&setup.conn), &tenant2, &secrets)
            .await
            .map_err(|e| e.to_string())?;
        let disposed = setup
            .inventory
            .dispose_scope(Database::Connection(&setup.conn), &tenant2, &secrets)
            .await
            .map_err(|e| e.to_string())?;

        let proc_rep = setup.inventory.processor_report(&[Customer::new(
            "Tenant 1",
            "dpo@t1.example",
            "tenant_id = 1",
        )]);
        let proc_activity = proc_rep.sections[0].activities[0].name.clone();
        let report_scopes = setup.inventory.report().scopes.len();

        let LiveSetup { scratch, conn, .. } = setup;
        drop(conn);
        scratch.finish().await;

        Ok(Snapshot {
            completeness_empty,
            frozen_checks_ok,
            drift_msg,
            structural_gaps,
            plain_refusal,
            choice_statement: choice_rep.entry.statement,
            choice_debug_masked,
            disc_recipient: disc_rec.recipient,
            declared_nonempty: !recs.declared.is_empty(),
            disclosed_len: recs.disclosed.len(),
            export_tables: export.tables.len(),
            portable_excludes_derived,
            sweep_nonempty: !sweep_rep.tables.is_empty(),
            unkeyed_msg,
            erased_nonempty: !erased.tables.is_empty(),
            every_scope_err,
            scope_export_tables: scope_exp.tables.len(),
            disposed_nonempty: !disposed.tables.is_empty(),
            proc_activity,
            report_scopes,
        })
    }
    fn check(produced: Result<Snapshot, String>) -> Result<(), String> {
        let Snapshot {
            completeness_empty,
            frozen_checks_ok,
            drift_msg,
            structural_gaps,
            plain_refusal,
            choice_statement,
            choice_debug_masked,
            disc_recipient,
            declared_nonempty,
            disclosed_len,
            export_tables,
            portable_excludes_derived,
            sweep_nonempty,
            unkeyed_msg,
            erased_nonempty,
            every_scope_err,
            scope_export_tables,
            disposed_nonempty,
            proc_activity,
            report_scopes,
        } = produced?;
        ensure("inventory completeness empty", completeness_empty)?;
        ensure("frozen checks pass", frozen_checks_ok)?;
        ensure(
            "drift error message",
            drift_msg.contains("personal-data layer"),
        )?;
        same("structural verify gaps", structural_gaps, 0)?;
        ensure(
            "plain call refused with export_for",
            plain_refusal.contains("export_for"),
        )?;
        same(
            "choice statement recorded",
            choice_statement.as_deref(),
            Some("v2.0"),
        )?;
        ensure("ChoiceView Debug masks personal by", choice_debug_masked)?;
        same("disclosure recipient", disc_recipient.as_str(), "mailer")?;
        ensure("declared recipients non-empty", declared_nonempty)?;
        same("disclosed count", disclosed_len, 1)?;
        same("exported tables count", export_tables, 2)?;
        ensure(
            "Art. 20 portable excludes derived",
            portable_excludes_derived,
        )?;
        ensure("sweep affected tables", sweep_nonempty)?;
        ensure(
            "unkeyed erase refused",
            unkeyed_msg.contains("pseudonymises"),
        )?;
        ensure("keyed erase affected tables", erased_nonempty)?;
        ensure("Every rejected by export_scope", every_scope_err)?;
        same("scope export tables", scope_export_tables, 2)?;
        ensure("dispose_scope affected tables", disposed_nonempty)?;
        same(
            "processor report activity",
            proc_activity.as_str(),
            "hosting_proc",
        )?;
        same("report scopes count", report_scopes, 1)
    }
    check(produce().await)
}

// [spec:pgorm:req:bindings.personal-gates/test]    both declared models (ModelGate) and registered gated entities enforce activity gates, derived consent, restriction, scope values, and purpose limitation on SELECT/UPDATE/DELETE/JOIN/Pipeline
#[tokio::test]
async fn live_gates_and_purpose_limitation() -> Result<(), String> {
    struct Snapshot {
        profile_is_gated: bool,
        two_act_msg: String,
        no_activity_refusals: (bool, bool, bool, bool, bool),
        purpose_checks: (bool, bool, bool, bool, bool),
        select_ids: Vec<i64>,
        pipeline_rows: usize,
        support_entity_ids: Vec<Value>,
        restricted_mkt_rows: usize,
        restricted_sup_rows: usize,
        unrestricted_mkt_rows: usize,
        opted_out_sup_rows: usize,
    }
    async fn produce() -> Result<Snapshot, String> {
        let setup = setup_live("pd_bind_gate").await?;
        let secrets = Redactions::default();
        setup
            .conn
            .batch_execute(&setup.mig_text)
            .await
            .map_err(|e| e.to_string())?;
        seed_rows(&setup.conn).await?;

        let tenant1 = Context::new(
            "Tenant",
            vec![("TenantId".to_owned(), Holding::One(Value::from(1i64)))],
        )
        .map_err(|e| e.to_string())?;
        let subj1 = SubjectValue::new("member", 101i64);
        let marketing = live_domain::Marketing::def();
        let support = live_domain::Support::def();

        let two_act_msg = match Context::<Value>::of_activity(marketing.clone())
            .try_with_activity(support.clone())
        {
            Err(Failure::Construction(msg)) => msg,
            other => return Err(format!("expected two-activity refusal, got {other:?}")),
        };
        let t1_support = Context::with_activity(
            "TenantSupport",
            vec![("TenantId".to_owned(), Holding::One(Value::from(1i64)))],
            Some(support),
        )
        .map_err(|e| e.to_string())?;
        let t1_marketing = Context::with_activity(
            "TenantMarketing",
            vec![("TenantId".to_owned(), Holding::One(Value::from(1i64)))],
            Some(marketing),
        )
        .map_err(|e| e.to_string())?;

        let no_activity_refusals = (
            setup
                .member_reg
                .info()
                .scoping(None, Dialect::Python)
                .is_err(),
            setup
                .member_reg
                .info()
                .scoping(Some(&tenant1), Dialect::Python)
                .is_err(),
            setup
                .profile_gate
                .check_context::<Value>(None, Dialect::JavaScript)
                .is_err(),
            setup
                .profile_gate
                .check_context(Some(&tenant1), Dialect::Python)
                .is_err(),
            setup
                .profile_gate
                .gate_condition(Some(&t1_support), Name::runtime("profile"), Dialect::Python)
                .is_err(),
        );

        let member_gate = setup
            .member_reg
            .info()
            .gate
            .as_ref()
            .ok_or_else(|| "member gate missing".to_owned())?;
        let mut pcheck = pgorm::personal::PurposeCheck::new();
        let scoping_mkt = setup
            .member_reg
            .info()
            .scoping(Some(&t1_marketing), Dialect::Python)
            .map_err(|e| e.to_string())?;
        pcheck.record_shape(member_gate, &*scoping_mkt, None);
        let purpose_checks = (
            setup
                .member_reg
                .info()
                .check_whole_model_purpose(Some(&t1_marketing))
                .is_err(),
            setup
                .member_reg
                .info()
                .check_columns_purpose(Some(&t1_marketing), &["note"])
                .is_err(),
            setup
                .member_reg
                .info()
                .check_columns_purpose(Some(&t1_marketing), &["id", "email"])
                .is_ok(),
            check_statement_sql(&pcheck, r#"SELECT "id", "email" FROM "member""#).is_ok(),
            check_statement_sql(&pcheck, r#"SELECT "id", "note" FROM "member""#).is_err(),
        );

        setup
            .inventory
            .opt_in_for(
                Database::Connection(&setup.conn),
                &tenant1,
                &subj1,
                "marketing",
                &secrets,
            )
            .await
            .map_err(|e| e.to_string())?;

        let cond = setup
            .profile_gate
            .gate_condition(
                Some(&t1_marketing),
                Name::runtime("profile"),
                Dialect::Python,
            )
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "expected gate condition".to_owned())?;
        let mut sel = Query::select();
        sel.column((Name::runtime("profile"), Name::runtime("member_id")))
            .from(Name::runtime("profile"))
            .and_where(Expr::col((Name::runtime("profile"), Name::runtime("tenant_id"))).eq(1i64))
            .cond_where(cond);
        let (sql, values) = sel.build();
        let holders: Vec<ValueHolder> = values.into_iter().map(ValueHolder).collect();
        let params: Vec<&(dyn pgorm_driver::types::ToSql + Sync)> = holders
            .iter()
            .map(|h| h as &(dyn pgorm_driver::types::ToSql + Sync))
            .collect();
        let rows = setup
            .conn
            .query_all(&sql, &params)
            .await
            .map_err(|e| e.to_string())?;
        let select_ids: Vec<i64> = rows
            .iter()
            .map(|r| r.try_get(0))
            .collect::<Result<_, _>>()
            .map_err(|e| e.to_string())?;

        let pipe = Pipeline::from(Name::runtime("profile")).filter_with(|b| {
            col(Name::runtime("profile"), Name::runtime("tenant_id")).eq(b.bind(1i64))
        });
        let pipe = setup
            .profile_gate
            .filter_pipeline(pipe, Some(&t1_marketing), "profile", Dialect::Python)
            .map_err(|e| e.to_string())?;
        let (psql, pvals) = pipe.into_sql().map_err(|e| e.to_string())?;
        let pholders: Vec<ValueHolder> = pvals.into_iter().map(ValueHolder).collect();
        let pparams: Vec<&(dyn pgorm_driver::types::ToSql + Sync)> = pholders
            .iter()
            .map(|h| h as &(dyn pgorm_driver::types::ToSql + Sync))
            .collect();
        let pipeline_rows = setup
            .conn
            .query_all(&psql, &pparams)
            .await
            .map_err(|e| e.to_string())?
            .len();

        let scoping_sup = setup
            .member_reg
            .info()
            .scoping(Some(&t1_support), Dialect::Python)
            .map_err(|e| e.to_string())?;
        let models = setup
            .member_reg
            .select(&scoping_sup)
            .run(
                Database::Connection(&setup.conn),
                pgorm_bindings::entity::Read::All,
            )
            .await
            .map_err(|e| e.to_string())?;
        let support_entity_ids: Vec<Value> = models
            .iter()
            .map(|m| m.get("id"))
            .collect::<Result<_, _>>()
            .map_err(|e| e.to_string())?;

        setup
            .inventory
            .restrict_for(
                Database::Connection(&setup.conn),
                &tenant1,
                &subj1,
                &secrets,
            )
            .await
            .map_err(|e| e.to_string())?;
        let restricted_mkt_rows = setup
            .conn
            .query_all(&sql, &params)
            .await
            .map_err(|e| e.to_string())?
            .len();
        let restricted_sup_rows = setup
            .member_reg
            .select(&scoping_sup)
            .run(
                Database::Connection(&setup.conn),
                pgorm_bindings::entity::Read::All,
            )
            .await
            .map_err(|e| e.to_string())?
            .len();

        setup
            .inventory
            .unrestrict_for(
                Database::Connection(&setup.conn),
                &tenant1,
                &subj1,
                &secrets,
            )
            .await
            .map_err(|e| e.to_string())?;
        let unrestricted_mkt_rows = setup
            .conn
            .query_all(&sql, &params)
            .await
            .map_err(|e| e.to_string())?
            .len();

        setup
            .inventory
            .opt_out_for(
                Database::Connection(&setup.conn),
                &tenant1,
                &subj1,
                "support",
                &secrets,
            )
            .await
            .map_err(|e| e.to_string())?;
        let opted_out_sup_rows = setup
            .member_reg
            .select(&scoping_sup)
            .run(
                Database::Connection(&setup.conn),
                pgorm_bindings::entity::Read::All,
            )
            .await
            .map_err(|e| e.to_string())?
            .len();

        let profile_is_gated = setup.profile_gate.is_gated();
        let LiveSetup { scratch, conn, .. } = setup;
        drop(conn);
        scratch.finish().await;

        Ok(Snapshot {
            profile_is_gated,
            two_act_msg,
            no_activity_refusals,
            purpose_checks,
            select_ids,
            pipeline_rows,
            support_entity_ids,
            restricted_mkt_rows,
            restricted_sup_rows,
            unrestricted_mkt_rows,
            opted_out_sup_rows,
        })
    }
    fn check(produced: Result<Snapshot, String>) -> Result<(), String> {
        let Snapshot {
            profile_is_gated,
            two_act_msg,
            no_activity_refusals,
            purpose_checks,
            select_ids,
            pipeline_rows,
            support_entity_ids,
            restricted_mkt_rows,
            restricted_sup_rows,
            unrestricted_mkt_rows,
            opted_out_sup_rows,
        } = produced?;
        ensure("profile is gated", profile_is_gated)?;
        ensure(
            "two activities refused",
            two_act_msg.contains("two processing activities"),
        )?;
        same(
            "missing/unserving activity refusals",
            no_activity_refusals,
            (true, true, true, true, true),
        )?;
        same(
            "purpose limitation checks",
            purpose_checks,
            (true, true, true, true, true),
        )?;
        same("declared model SELECT under gate", select_ids, vec![101])?;
        same("declared model Pipeline under gate", pipeline_rows, 1)?;
        same(
            "registered entity derived consent",
            support_entity_ids,
            vec![Value::from(101i64)],
        )?;
        same("restricted marketing rows", restricted_mkt_rows, 0)?;
        same("restricted support rows (continue)", restricted_sup_rows, 1)?;
        same("unrestricted marketing rows", unrestricted_mkt_rows, 1)?;
        same("opted-out support rows", opted_out_sup_rows, 0)
    }
    check(produce().await)
}

type CapturedEvent = (Hook, Option<String>, Option<String>);

#[derive(Default)]
struct CapturedMetrics {
    events: Mutex<Vec<CapturedEvent>>,
}

struct CapturingReporter(Arc<CapturedMetrics>);

impl Reporter for CapturingReporter {
    fn reports(&self, hook: Hook) -> bool {
        matches!(hook, Hook::QuerySuccess | Hook::QueryError)
    }

    fn report(&self, hook: Hook, report: Report) -> BoxFuture<'static, ()> {
        if let Report::Query { sql, outcome, .. } = report {
            let err_msg = outcome.err().map(|f| f.message().to_owned());
            if let Ok(mut events) = self.0.events.lock() {
                events.push((hook, sql, err_msg));
            }
        }
        Box::pin(async {})
    }
}

// [spec:pgorm:req:bindings.personal-masking/test]    PostgreSQL constraint errors on declared models using ScrubbedSql scrub personal/classified values in both returned Failure diagnostics and Metrics hooks, and hooks never see bound values
#[tokio::test]
async fn live_error_and_metrics_scrubbing_for_declared_models() -> Result<(), String> {
    struct Snapshot {
        masked_cols: Vec<(String, Mask)>,
        failure_class: Class,
        detail: String,
        events: Vec<CapturedEvent>,
    }
    async fn produce() -> Result<Snapshot, String> {
        let scratch = ScratchDb::open("pd_bind_mask")
            .await
            .map_err(|e| e.to_string())?;
        let captured = Arc::new(CapturedMetrics::default());
        let secrets = Redactions::default();
        let metrics = Metrics::new(
            CapturingReporter(Arc::clone(&captured)),
            secrets.clone(),
            Dialect::Python,
        );
        let metered_pool = InstrumentedPool::new(scratch.pool.clone(), metrics);
        let conn = metered_pool.get().await.map_err(|e| e.to_string())?;

        let (shape, _) = build_declared_profile_shape().map_err(|e| e.to_string())?;
        let masked_cols = masked_columns_of_shape(&shape);

        conn.batch_execute(
            r#"CREATE TABLE "profile_unique" (
                "id" bigint PRIMARY KEY,
                "bio" text UNIQUE NOT NULL
            )"#,
        )
        .await
        .map_err(|e| e.to_string())?;

        let secret_bio = "secret-personal-bio-value";
        let sql = r#"INSERT INTO "profile_unique" ("id", "bio") VALUES ($1, $2)"#;

        let h1 = vec![
            ValueHolder(Value::from(1i64)),
            ValueHolder(Value::masked(Mask::Personal, secret_bio.to_owned())),
        ];
        let p1: Vec<&(dyn pgorm_driver::types::ToSql + Sync)> = h1
            .iter()
            .map(|h| h as &(dyn pgorm_driver::types::ToSql + Sync))
            .collect();
        let s1 = ScrubbedSql::new(sql, &h1, &masked_cols);
        conn.execute(&s1, &p1).await.map_err(|e| e.to_string())?;

        let h2 = vec![
            ValueHolder(Value::from(2i64)),
            ValueHolder(Value::masked(Mask::Personal, secret_bio.to_owned())),
        ];
        let p2: Vec<&(dyn pgorm_driver::types::ToSql + Sync)> = h2
            .iter()
            .map(|h| h as &(dyn pgorm_driver::types::ToSql + Sync))
            .collect();
        let s2 = ScrubbedSql::new(sql, &h2, &masked_cols);
        let err = match conn.execute(&s2, &p2).await {
            Ok(_) => return Err("expected unique violation".to_owned()),
            Err(err) => err,
        };

        let failure = classify(&err, &secrets, Dialect::Python);
        let failure_class = failure.class();
        let detail = match &failure {
            Failure::Database(diag) => diag.detail.clone().unwrap_or_default(),
            other => return Err(format!("expected Failure::Database, got {other:?}")),
        };
        let events = captured
            .events
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();

        drop(conn);
        drop(metered_pool);
        scratch.finish().await;

        Ok(Snapshot {
            masked_cols,
            failure_class,
            detail,
            events,
        })
    }
    fn check(produced: Result<Snapshot, String>) -> Result<(), String> {
        let Snapshot {
            masked_cols,
            failure_class,
            detail,
            events,
        } = produced?;
        let secret_bio = "secret-personal-bio-value";
        same(
            "masked columns",
            masked_cols,
            vec![("bio".to_owned(), Mask::Personal)],
        )?;
        same("failure class", failure_class, Class::UniqueViolation)?;
        ensure("detail scrubs secret", !detail.contains(secret_bio))?;
        ensure("detail shows <personal>", detail.contains("<personal>"))?;
        ensure("metrics events captured", !events.is_empty())?;
        for (_, logged_sql, logged_err) in events {
            if let Some(text) = logged_sql {
                ensure("SQL hook scrubs secret", !text.contains(secret_bio))?;
            }
            if let Some(msg) = logged_err {
                ensure("error hook scrubs secret", !msg.contains(secret_bio))?;
            }
        }
        Ok(())
    }
    check(produce().await)
}
