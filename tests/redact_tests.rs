//! Redacted columns (`Redacted<T>`, `Value::Redacted`, and PostgreSQL error
//! scrubbing): unit, live PostgreSQL and compile-fail tests.
//!
//! Run locally:
//! `DATABASE_URL="postgres://postgres:postgres@127.0.0.1:54319" cargo nextest run --test it redact_tests::`

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use pgorm::entity::prelude::*;
use pgorm::metric::{InstrumentedPool, MetricsCollector, QueryContext};
use pgorm::pgorm_query::{
    ColumnDef as QueryColumnDef, ColumnType, CopyBinary, CopyFromStatement, CopyToStatement, Query,
    Table, Values, inject_parameters,
};
use pgorm::{CopyConnection, Schema, SqlError, SqlState, TableColumn, TableShape};
use pretty_assertions::assert_eq;
use serde::{Deserialize, Serialize};

use crate::common::TestContext;

/// A type alias over `Redacted<String>` to verify the derive's probe detects
/// redaction through aliases as well as direct spellings.
pub type ApiSecret = Redacted<String>;

pub mod secret_account {
    use pgorm::entity::prelude::*;
    use serde::Deserialize;

    #[derive(Clone, Debug, PartialEq, Eq, Entity, Deserialize)]
    #[pgorm(
        table_name = "secret_account",
        unique(name = "secret_account_tenant_key_uq", columns = (Column::TenantId, Column::ApiKey))
    )]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        pub tenant_id: i32,
        pub name: String,
        #[pgorm(unique)]
        pub api_key: Redacted<String>,
        pub recovery_code: Option<Redacted<String>>,
        pub webhook_secret: super::ApiSecret,
        pub backup_pin: Option<Redacted<i64>>,
        pub raw_token: Option<Redacted<Vec<u8>>>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

/// A child table referencing `secret_account.api_key` to test FK error
/// scrubbing on redacted keys.
pub mod secret_grant {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, Entity)]
    #[pgorm(table_name = "secret_grant")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        pub api_key: Redacted<String>,
        pub label: String,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {
        #[pgorm(
            belongs_to = super::secret_account::Entity,
            from = Column::ApiKey,
            to = super::secret_account::Column::ApiKey
        )]
        Account,
    }
}

/// An entity whose `Model` derives `Serialize` with `pgorm::redacted::expose`
/// on both `Redacted<T>` and `Option<Redacted<T>>`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct ApiKeyPayload {
    #[serde(serialize_with = "pgorm::redacted::expose")]
    primary: Redacted<String>,
    #[serde(serialize_with = "pgorm::redacted::expose")]
    secondary: Option<Redacted<String>>,
    #[serde(skip_serializing)]
    internal: Redacted<String>,
}

/// An `IntoActiveModel` form carrying `Redacted<T>` and `Option<Redacted<T>>`.
#[derive(Debug, IntoActiveModel)]
#[pgorm(active_model = secret_account::ActiveModel)]
struct NewAccountForm {
    tenant_id: i32,
    name: String,
    api_key: Redacted<String>,
    recovery_code: Option<Redacted<String>>,
    webhook_secret: ApiSecret,
    backup_pin: Option<Redacted<i64>>,
}

#[derive(Clone, Default)]
struct RecordedErrors {
    displayed: Arc<Mutex<Vec<String>>>,
    debugged: Arc<Mutex<Vec<String>>>,
}

#[async_trait]
impl MetricsCollector for RecordedErrors {
    async fn record_query_success(&self, _: QueryContext<'_>, _: Duration, _: Option<u64>) {}
    async fn record_query_error(&self, _: QueryContext<'_>, _: Duration, error: &Error) {
        self.displayed
            .lock()
            .expect("lock displayed")
            .push(error.to_string());
        self.debugged
            .lock()
            .expect("lock debugged")
            .push(format!("{error:?}"));
    }
    async fn record_connection_acquired(&self, _: Duration) {}
    async fn record_connection_error(&self, _: Duration, _: &Error) {}
    async fn record_transaction_begin(&self, _: Duration) {}
    async fn record_transaction_commit(&self, _: Duration) {}
    async fn record_transaction_rollback(&self, _: Duration) {}
}

#[test]
fn redacted_compile_fail_tests() {
    let cases = trybuild::TestCases::new();
    cases.compile_fail("tests/redact-fail/*.rs");
}

#[test]
fn redacted_value_size_traits_and_serde() {
    assert_eq!(std::mem::size_of::<Value>(), 24);

    let secret = "sk_live_alpha_999";
    let a = Redacted::new(secret.to_owned());
    let b = a.clone();
    assert_eq!(a, b);
    assert_eq!(format!("{a:?}"), "<redacted>");
    assert_eq!(a.expose(), secret);
    assert_eq!(b.into_inner(), secret);

    let mut set_of = HashSet::new();
    set_of.insert(a.clone());
    assert!(set_of.contains(&Redacted::new(secret.to_owned())));

    // Deserialize directly into Redacted<T> and Option<Redacted<T>>.
    let decoded: ApiKeyPayload =
        serde_json::from_str(r#"{"primary":"sk_one","secondary":"sk_two","internal":"sk_hidden"}"#)
            .expect("deserializes");
    assert_eq!(decoded.primary.expose(), "sk_one");
    assert_eq!(
        decoded
            .secondary
            .as_ref()
            .map(Redacted::expose)
            .map(String::as_str),
        Some("sk_two")
    );
    assert_eq!(decoded.internal.expose(), "sk_hidden");
    assert!(!format!("{decoded:?}").contains("sk_one"));
    assert!(!format!("{decoded:?}").contains("sk_two"));
    assert!(!format!("{decoded:?}").contains("sk_hidden"));

    // Opt-in serialization through `pgorm::redacted::expose` for both plain and Option.
    let json = serde_json::to_value(&decoded).expect("serializes");
    assert_eq!(
        json,
        serde_json::json!({"primary": "sk_one", "secondary": "sk_two"})
    );

    let without_secondary = ApiKeyPayload {
        primary: Redacted::new("sk_only".to_owned()),
        secondary: None,
        internal: Redacted::new("sk_skip".to_owned()),
    };
    assert_eq!(
        serde_json::to_value(&without_secondary).expect("serializes"),
        serde_json::json!({"primary": "sk_only", "secondary": null})
    );
}

#[test]
fn entity_derive_masks_models_and_predicates() {
    use secret_account::{ActiveModel, Column, Entity, Model};

    // ColumnDef::is_redacted() is set automatically for Redacted<T>,
    // Option<Redacted<T>>, and type aliases over Redacted<T>.
    assert!(!Column::Id.def().is_redacted());
    assert!(!Column::TenantId.def().is_redacted());
    assert!(!Column::Name.def().is_redacted());
    assert!(Column::ApiKey.def().is_redacted());
    assert!(Column::RecoveryCode.def().is_redacted());
    assert!(Column::WebhookSecret.def().is_redacted());
    assert!(Column::BackupPin.def().is_redacted());
    assert!(Column::RawToken.def().is_redacted());

    // Model and ActiveModel Debug mask automatically with no attribute.
    let api = "sk_live_model_debug_111";
    let rec = "rc_live_recovery_222";
    let wh = "whsec_webhook_333";
    let model = Model {
        id: 1,
        tenant_id: 7,
        name: "Acme".to_owned(),
        api_key: Redacted::new(api.to_owned()),
        recovery_code: Some(Redacted::new(rec.to_owned())),
        webhook_secret: Redacted::new(wh.to_owned()),
        backup_pin: Some(Redacted::new(987654)),
        raw_token: Some(Redacted::new(vec![0xde, 0xad, 0xbe, 0xef])),
    };
    let model_dbg = format!("{model:?}");
    for secret in [api, rec, wh, "987654", "222"] {
        assert!(
            !model_dbg.contains(secret),
            "leaked {secret} in {model_dbg}"
        );
    }
    assert!(model_dbg.contains("api_key: <redacted>"), "{model_dbg}");
    assert!(
        model_dbg.contains("recovery_code: Some(<redacted>)"),
        "{model_dbg}"
    );
    assert!(model_dbg.contains("name: \"Acme\""), "{model_dbg}");

    let am: ActiveModel = model.into_active();
    let am_dbg = format!("{am:?}");
    for secret in [api, rec, wh, "987654"] {
        assert!(!am_dbg.contains(secret), "leaked {secret} in {am_dbg}");
    }
    assert!(am_dbg.contains("Unchanged(<redacted>)"), "{am_dbg}");

    // Plain values bound through a redacted column's predicates are wrapped in Value::Redacted.
    let plain = "sk_plain_predicate_444";
    let queries = [
        Entity::find().filter(Column::ApiKey.eq(plain)),
        Entity::find().filter(Column::ApiKey.ne(plain)),
        Entity::find().filter(Column::ApiKey.is_in([plain, "sk_second_555"])),
        Entity::find().filter(Column::ApiKey.eq_any([plain, "sk_second_555"])),
        Entity::find().filter(Column::ApiKey.between(plain, "sk_upper_666")),
        Entity::find().filter(Column::ApiKey.is_distinct_from(plain)),
        Entity::find().filter(Column::ApiKey.like(plain)),
        Entity::find().filter(Column::ApiKey.starts_with(plain)),
        Entity::find().filter(Column::ApiKey.ends_with(plain)),
        Entity::find().filter(Column::ApiKey.contains(plain)),
    ];
    for query in queries {
        let rendered = query.as_query().to_string();
        let dbg = format!("{query:?}");
        let (sql, values) = query.build();
        let values_dbg = format!("{values:?}");
        assert!(!rendered.contains(plain), "inline leaked: {rendered}");
        assert!(!dbg.contains(plain), "Debug leaked: {dbg}");
        assert!(!sql.contains(plain), "build SQL leaked: {sql}");
        assert!(
            !values_dbg.contains(plain),
            "Values Debug leaked: {values_dbg}"
        );
        assert!(
            rendered.contains("<redacted>"),
            "expected mask in {rendered}"
        );
        assert!(
            values_dbg.contains("<redacted>"),
            "expected mask in {values_dbg}"
        );
        let injected = inject_parameters(&sql, values.0).expect("injects");
        assert!(!injected.contains(plain), "inject leaked: {injected}");
        assert!(injected.contains("<redacted>"), "{injected}");
    }

    // UpdateMany::col_expr with a plain Expr::val on a redacted column masks too.
    let update = Update::many(Entity)
        .col_expr(Column::ApiKey, Expr::val(plain).into())
        .filter(Column::Id.eq(1));
    let rendered = update.as_query().to_string();
    let (_, values) = update.build();
    assert!(!rendered.contains(plain), "{rendered}");
    assert!(rendered.contains("<redacted>"), "{rendered}");
    assert!(!format!("{values:?}").contains(plain), "{values:?}");
}

#[test]
fn schema_and_ddl_refuse_redacted_defaults() -> Result<(), Error> {
    let shape = TableShape::new(
        pgorm::pgorm_query::TableName::Table(Name::runtime("bad_secret")),
        vec![
            TableColumn::new("id", ColumnType::Integer.def()),
            TableColumn::new(
                "api_key",
                ColumnType::Text
                    .def()
                    .default_value(Redacted::new("sk_hardcoded_default".to_owned())),
            ),
        ],
    )?;

    let err = Schema::new()
        .create_table_from_shape(&shape)
        .expect_err("DDL must refuse a redacted default");
    assert!(
        matches!(
            err,
            Error::QueryBuilder(pgorm::pgorm_query::error::Error::RedactedInDdl)
        ),
        "unexpected error: {err:?}"
    );
    assert!(!err.to_string().contains("sk_hardcoded_default"));

    let alter = Table::alter(Name::runtime("bad_secret"))
        .add_column(
            QueryColumnDef::new(Name::runtime("api_key"))
                .text()
                .default(Redacted::new("sk_alter_default".to_owned())),
        )
        .to_owned();
    assert_eq!(
        alter.try_to_string(),
        Err(pgorm::pgorm_query::error::Error::RedactedInDdl)
    );
    Ok(())
}

async fn setup_secret_tables<C: ConnectionMut>(db: &C) -> Result<(), Error> {
    let schema = Schema::new();
    db.execute(
        &schema
            .create_table_from_entity(secret_account::Entity)?
            .to_string(),
        &[],
    )
    .await?;
    db.execute(
        &schema
            .create_table_from_entity(secret_grant::Entity)?
            .to_string(),
        &[],
    )
    .await?;
    db.batch_execute(
        r#"ALTER TABLE "secret_account" ADD CONSTRAINT "secret_account_tenant_positive" CHECK ("tenant_id" > 0);"#,
    )
    .await?;
    Ok(())
}

#[pgorm_macros::test]
async fn redacted_crud_predicates_and_copy_live() -> Result<(), Error> {
    let ctx = TestContext::new("redact_crud_live").await;
    let mut db = ctx.db.get().await?;
    setup_secret_tables(&db).await?;

    // Insert via IntoActiveModel form and ActiveModel directly.
    let form = NewAccountForm {
        tenant_id: 7,
        name: "Acme".to_owned(),
        api_key: Redacted::new("sk_live_acme_001".to_owned()),
        recovery_code: Some(Redacted::new("rc_acme_111".to_owned())),
        webhook_secret: Redacted::new("whsec_acme_222".to_owned()),
        backup_pin: Some(Redacted::new(424242)),
    };
    let inserted = Insert::one(form).exec_returning_model(&db).await?;
    assert_eq!(inserted.api_key.expose(), "sk_live_acme_001");
    assert_eq!(
        inserted
            .recovery_code
            .as_ref()
            .map(Redacted::expose)
            .map(String::as_str),
        Some("rc_acme_111")
    );
    assert_eq!(inserted.webhook_secret.expose(), "whsec_acme_222");
    assert_eq!(
        inserted.backup_pin.as_ref().map(|p| *p.expose()),
        Some(424242)
    );
    assert_eq!(inserted.raw_token, None);

    // Insert with None in Option<Redacted<T>> and Some bytes.
    let second = secret_account::ActiveModel {
        tenant_id: set(7),
        name: set("Beta"),
        api_key: "sk_live_beta_002".into(),
        recovery_code: set(None),
        webhook_secret: "whsec_beta_333".into(),
        backup_pin: set(None),
        raw_token: set(Some(Redacted::new(vec![1_u8, 2, 3, 4]))),
        ..Default::default()
    }
    .insert(&db)
    .await?;
    assert_eq!(second.recovery_code, None);
    assert_eq!(
        second.raw_token.as_ref().map(|b| b.expose().as_slice()),
        Some([1_u8, 2, 3, 4].as_slice())
    );

    // Predicates with plain strings match the real stored values on PostgreSQL.
    let found = secret_account::Entity::find()
        .filter(secret_account::Column::ApiKey.eq("sk_live_acme_001"))
        .one(&db)
        .await?;
    assert_eq!(found, inserted);

    let by_prefix = secret_account::Entity::find()
        .filter(secret_account::Column::ApiKey.starts_with("sk_live_beta"))
        .all(&db)
        .await?;
    assert_eq!(by_prefix, vec![second.clone()]);

    let by_any = secret_account::Entity::find()
        .filter(secret_account::Column::ApiKey.eq_any(["sk_live_acme_001", "sk_live_beta_002"]))
        .order_by_asc(secret_account::Column::Id)
        .all(&db)
        .await?;
    assert_eq!(by_any, vec![inserted.clone(), second.clone()]);

    // Update a redacted column.
    let mut active = inserted.into_active();
    active.api_key = set(Redacted::new("sk_live_acme_rotated".to_owned()));
    let rotated = active.update(&db).await?;
    assert_eq!(rotated.api_key.expose(), "sk_live_acme_rotated");

    // Binary COPY round-trip with Value::Redacted.
    let copy_from = CopyFromStatement::new(Name::runtime("secret_account"), CopyBinary)
        .columns([
            Name::runtime("tenant_id"),
            Name::runtime("name"),
            Name::runtime("api_key"),
            Name::runtime("webhook_secret"),
        ])
        .to_owned();
    let mut sink = db.copy_in_rows(&copy_from).await?;
    sink.send([
        Value::from(9_i32),
        Value::from("Gamma"),
        Value::from(Redacted::new("sk_live_gamma_copy".to_owned())),
        Value::from(Redacted::new("whsec_gamma_copy".to_owned())),
    ])
    .await?;
    assert_eq!(sink.finish().await?, 1);

    let copy_to = CopyToStatement::new(
        Query::select()
            .column(secret_account::Column::ApiKey)
            .from(secret_account::Entity)
            .and_where(secret_account::Column::Name.eq("Gamma"))
            .to_owned(),
        CopyBinary,
    );
    let mut stream = db.copy_out_rows(&copy_to).await?;
    use futures::StreamExt;
    let copied_row = stream.next().await.expect("one row")?;
    assert_eq!(copied_row, vec![Value::from("sk_live_gamma_copy")]);
    drop(stream);

    drop(db);
    ctx.delete().await;
    Ok(())
}

#[pgorm_macros::test]
async fn postgres_errors_scrub_redacted_values() -> Result<(), Error> {
    let ctx = TestContext::new("redact_error_scrub").await;
    let recorded = RecordedErrors::default();
    let pool = InstrumentedPool::new(ctx.db.clone(), recorded.clone());
    let db = pool.get().await?;
    setup_secret_tables(&db).await?;

    let secret_key = "sk_live_unique_secret_xyz987";
    let secret_wh = "whsec_row_echo_secret_abc654";
    let secret_rec = "rc_row_echo_recovery_mno321";

    let row1 = secret_account::ActiveModel {
        tenant_id: set(10),
        name: set("First"),
        api_key: set(Redacted::new(secret_key.to_owned())),
        recovery_code: set(Some(Redacted::new(secret_rec.to_owned()))),
        webhook_secret: set(Redacted::new(secret_wh.to_owned())),
        backup_pin: set(Some(Redacted::new(778899))),
        raw_token: set(None),
        ..Default::default()
    }
    .insert(&db)
    .await?;

    let assert_no_secrets = |label: &str, err: &Error, secrets: &[&str]| {
        let disp = err.to_string();
        let dbg = format!("{err:?}");
        for s in secrets {
            assert!(!disp.contains(s), "{label}: Display leaked `{s}`: {disp}");
            assert!(!dbg.contains(s), "{label}: Debug leaked `{s}`: {dbg}");
        }
        let mut cur: Option<&(dyn std::error::Error + 'static)> = std::error::Error::source(err);
        while let Some(src) = cur {
            let src_disp = src.to_string();
            let src_dbg = format!("{src:?}");
            for s in secrets {
                assert!(
                    !src_disp.contains(s),
                    "{label}: source Display leaked `{s}`: {src_disp}"
                );
                assert!(
                    !src_dbg.contains(s),
                    "{label}: source Debug leaked `{s}`: {src_dbg}"
                );
            }
            cur = src.source();
        }
    };

    // 1. Unique violation (23505) on single redacted column.
    let dup_err = secret_account::ActiveModel {
        tenant_id: set(20),
        name: set("Second"),
        api_key: set(Redacted::new(secret_key.to_owned())),
        webhook_secret: set(Redacted::new("whsec_other_999".to_owned())),
        ..Default::default()
    }
    .insert(&db)
    .await
    .expect_err("duplicate api_key");
    assert!(matches!(
        dup_err.sql_error(),
        Some(SqlError::UniqueConstraintViolation(_))
    ));
    assert_no_secrets("unique", &dup_err, &[secret_key, "whsec_other_999"]);
    assert!(dup_err.to_string().contains("<redacted>"), "{dup_err}");
    // Explicit raw route still sees PostgreSQL's raw DbError.
    let raw_db = dup_err.as_db_error().expect("raw DbError");
    assert!(
        raw_db.detail().unwrap_or_default().contains(secret_key),
        "as_db_error() stays raw: {:?}",
        raw_db.detail()
    );

    // 2. FOREIGN KEY violation (23503) on redacted child column (tested before
    // dropping the unique constraint that the FK references).
    let missing_key = "sk_live_missing_fk_target_555";
    let fk_err = secret_grant::ActiveModel {
        api_key: set(Redacted::new(missing_key.to_owned())),
        label: set("orphan"),
        ..Default::default()
    }
    .insert(&db)
    .await
    .expect_err("fk violation");
    assert!(matches!(
        fk_err.sql_error(),
        Some(SqlError::ForeignKeyConstraintViolation(_))
    ));
    assert_no_secrets("fk", &fk_err, &[missing_key]);
    assert!(
        fk_err.to_string().contains("Key (api_key)=(<redacted>)"),
        "{fk_err}"
    );

    // 3. Composite unique violation triggered by an UPDATE that does NOT bind the secret!
    let secret_key_2 = "sk_live_second_secret_pqr456";
    let row2 = secret_account::ActiveModel {
        tenant_id: set(11),
        name: set("Second"),
        api_key: set(Redacted::new(secret_key_2.to_owned())),
        webhook_secret: set(Redacted::new("whsec_second_111".to_owned())),
        ..Default::default()
    }
    .insert(&db)
    .await?;

    // Drop FK + single-column unique so we hit the composite (tenant_id, api_key)
    // constraint via a plain UPDATE of tenant_id alone (zero redacted params!).
    db.batch_execute(
        r#"DROP TABLE "secret_grant";
           ALTER TABLE "secret_account" DROP CONSTRAINT "secret_account_api_key_key";"#,
    )
    .await?;
    // Insert a row with tenant 99 and secret_key, then update its tenant to 10 (colliding with row1).
    let row3 = secret_account::ActiveModel {
        tenant_id: set(99),
        name: set("Collision"),
        api_key: set(Redacted::new(secret_key.to_owned())),
        webhook_secret: set(Redacted::new("whsec_collision_888".to_owned())),
        ..Default::default()
    }
    .insert(&db)
    .await?;
    let comp_err = Update::many(secret_account::Entity)
        .col_expr(secret_account::Column::TenantId, Expr::val(10_i32).into())
        .filter(secret_account::Column::Id.eq(row3.id))
        .exec(&db)
        .await
        .expect_err("composite unique collision");
    assert_no_secrets(
        "composite unique (no redacted param)",
        &comp_err,
        &[secret_key],
    );
    assert!(
        comp_err
            .to_string()
            .contains("Key (tenant_id, api_key)=(10, <redacted>)"),
        "{comp_err}"
    );
    assert!(
        comp_err
            .as_db_error()
            .and_then(|d| d.detail())
            .unwrap_or_default()
            .contains(secret_key)
    );

    // 4. CHECK violation (23514) via plain UPDATE (zero redacted params) —
    // PostgreSQL's `DETAIL: Failing row contains (...)` echoes every column of
    // the existing row, including api_key / recovery_code / webhook_secret!
    let check_err = Update::many(secret_account::Entity)
        .col_expr(secret_account::Column::TenantId, Expr::val(-5_i32).into())
        .filter(secret_account::Column::Id.eq(row1.id))
        .exec(&db)
        .await
        .expect_err("check violation");
    assert!(matches!(
        check_err.sql_error(),
        Some(SqlError::CheckConstraintViolation(_))
    ));
    assert_no_secrets("check", &check_err, &[secret_key, secret_wh, secret_rec]);
    assert!(
        !check_err.to_string().contains("Failing row contains"),
        "{check_err}"
    );
    assert!(
        check_err
            .as_db_error()
            .and_then(|d| d.detail())
            .unwrap_or_default()
            .contains("Failing row contains")
    );

    // 5. NOT NULL violation (23502) via plain UPDATE on `name` (zero redacted params) —
    // drops `Failing row contains`.
    let not_null_err = Update::many(secret_account::Entity)
        .col_expr(
            secret_account::Column::Name,
            Expr::val(Option::<String>::None).into(),
        )
        .filter(secret_account::Column::Id.eq(row1.id))
        .exec(&db)
        .await
        .expect_err("not-null violation");
    assert!(matches!(
        not_null_err.sql_error(),
        Some(SqlError::NotNullConstraintViolation(_))
    ));
    assert_no_secrets(
        "not-null",
        &not_null_err,
        &[secret_key, secret_wh, secret_rec],
    );
    assert!(!not_null_err.to_string().contains("Failing row contains"));

    // 6. Data exception (22P02) echoing a redacted parameter in primary `message`.
    let bad_uuid = "not-a-uuid-secret-token-777";
    let data_err = (
        "SELECT $1::text::uuid::text::int",
        Values(vec![Value::from(Redacted::new(bad_uuid.to_owned()))]),
    )
        .into_tuple::<i32>()
        .one(&db)
        .await
        .expect_err("invalid uuid syntax");
    assert!(
        matches!(&data_err, Error::Postgres(e) if e.code() == Some(&SqlState::INVALID_TEXT_REPRESENTATION))
    );
    assert_no_secrets("data exception", &data_err, &[bad_uuid]);
    assert!(data_err.to_string().contains("<redacted>"), "{data_err}");

    // 7. Client-side BindRefusal on out-of-range Redacted<u64>.
    let huge_secret = u64::MAX;
    let bind_err = (
        "SELECT $1::int4",
        Values(vec![Value::from(Redacted::new(huge_secret))]),
    )
        .into_tuple::<i32>()
        .one(&db)
        .await
        .expect_err("bind out of range");
    let huge_str = huge_secret.to_string();
    assert_no_secrets("bind refusal", &bind_err, &[&huge_str]);
    let refusal = bind_err.bind_refusal().expect("BindRefusal");
    assert!(!refusal.to_string().contains(&huge_str), "{refusal}");
    assert!(refusal.to_string().contains("<redacted>"), "{refusal}");

    // 8. Verify InstrumentedPool's MetricsCollector received ONLY scrubbed errors!
    let all_secrets = [
        secret_key,
        secret_wh,
        secret_rec,
        secret_key_2,
        missing_key,
        bad_uuid,
        &huge_str,
    ];
    let displayed = recorded.displayed.lock().expect("lock displayed").clone();
    let debugged = recorded.debugged.lock().expect("lock debugged").clone();
    assert!(
        displayed.len() >= 6,
        "expected recorded errors, got {}",
        displayed.len()
    );
    for entry in displayed.iter().chain(debugged.iter()) {
        for s in all_secrets {
            assert!(
                !entry.contains(s),
                "metrics collector saw secret `{s}` in: {entry}"
            );
        }
    }

    let _ = row2;
    drop(db);
    ctx.delete().await;
    Ok(())
}
