//! Personal and classified data masking (`personal-data.masking`):
//! plain types and serde untouched (`personal.not-secret`), `Model` and
//! `ActiveModel` `Debug` masking (`personal.mask-debug`), `Value`/`Values`/SQL/
//! `PseudonymKey` masking (`personal.mask-values`), PostgreSQL error scrubbing
//! (`personal.mask-errors`), and log/metrics hygiene (`personal.mask-logs`).
//!
//! Run locally:
//! `DATABASE_URL="postgres://postgres:postgres@127.0.0.1:54319" cargo nextest run --test it personal_masking_tests::`

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use pgorm::entity::prelude::*;
use pgorm::metric::{InstrumentedPool, LoggingMetrics, MetricsCollector, QueryContext};
use pgorm::personal::{
    ActivityDef, CategoryDef, Erase, FunctionSecurity, Gate, HoldDef, Inventory, Link, Period,
    PseudonymKey, Retain,
};
use pgorm::pgorm_query::{ColumnType, Values, inject_parameters};
use pgorm::{FromQueryResult, Mask, PartialModel, Schema, SqlError, SqlState, TableColumn};
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::util::SubscriberInitExt;

use crate::common::TestContext;

/// Type alias over `Redacted<String>` to verify composition works through
/// aliases too.
pub type SecretIdentity = Redacted<String>;

mod privacy {
    use pgorm::ValueType;
    use pgorm::personal::*;
    use serde::{Deserialize, Serialize};

    #[derive(
        Clone, Copy, Debug, PartialEq, Eq, Hash, ValueType, Subject, Serialize, Deserialize,
    )]
    #[pgorm(subject(name = "member", label = "Members"))]
    pub struct MemberId(pub i64);

    #[derive(Recipient)]
    #[pgorm(kind = Processor, countries = ["NO"])]
    pub struct Hosting;

    #[derive(Activity)]
    #[pgorm(
        purposes = ["member accounts"],
        recipients = (Hosting,),
        gate = opt_out,
        automated_decisions = [],
    )]
    pub struct Accounts;

    #[derive(PersonalData)]
    #[pgorm(
        label = "Contact",
        activity = Accounts,
        retain = until_erasure,
        erase = null,
    )]
    pub struct Contact;

    #[derive(PersonalData)]
    #[pgorm(
        label = "Email",
        activity = Accounts,
        retain = until_erasure,
        erase = pseudonymise,
    )]
    pub struct Email;

    #[derive(PersonalData)]
    #[pgorm(
        label = "Identity",
        activity = Accounts,
        retain = until_erasure,
        erase = null,
    )]
    pub struct Identity;

    #[derive(ClassifiedData)]
    #[pgorm(
        label = "Api token",
        retain = until_deleted,
        erase = null,
    )]
    pub struct ApiToken;
}

mod member {
    use super::SecretIdentity;
    use super::privacy::{ApiToken, Contact, Email, Identity, MemberId};
    use pgorm::entity::prelude::*;
    use serde::{Deserialize, Serialize};

    #[derive(Clone, PartialEq, Eq, Entity, Serialize, Deserialize)]
    #[pgorm(
        table_name = "member",
        unique(name = "member_tenant_email_uq", columns = (Column::TenantId, Column::Email))
    )]
    pub struct Model {
        #[pgorm(primary_key, auto_increment = false)]
        pub id: MemberId,
        pub tenant_id: i32,
        pub label: String,
        #[pgorm(personal = Contact)]
        pub full_name: Option<String>,
        #[pgorm(personal = Email, unique, column_name = "email_address")]
        pub email: Option<String>,
        #[pgorm(classified = ApiToken, unique)]
        pub api_token: Option<String>,
        #[pgorm(personal = Identity, unique)]
        #[serde(serialize_with = "pgorm::redacted::expose")]
        pub national_id: Option<Redacted<String>>,
        #[pgorm(personal = Identity)]
        #[serde(serialize_with = "pgorm::redacted::expose")]
        pub backup_id: Option<SecretIdentity>,
        #[pgorm(ignore)]
        #[serde(skip)]
        pub transient_note: String,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

/// A model with custom `save_as` on a personal column to verify derived
/// `Column::save_as` / `save_array_as` also mask values.
mod custom_cast_member {
    use super::privacy::{Email, MemberId};
    use pgorm::entity::prelude::*;

    #[derive(Clone, PartialEq, Eq, Entity)]
    #[pgorm(table_name = "custom_cast_member")]
    pub struct Model {
        #[pgorm(primary_key, auto_increment = false)]
        pub id: MemberId,
        #[pgorm(personal = Email, save_as = "text")]
        pub email: Option<String>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

/// A model with NO personal or classified fields: keeps its own `#[derive(Debug)]`.
mod plain_link {
    use super::privacy::MemberId;
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, Entity)]
    #[pgorm(table_name = "plain_link", no_personal_data)]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        pub member_id: MemberId,
        pub tag: String,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

/// A `PartialModel` reading a personal column belongs to the program and
/// masks nothing.
#[derive(Debug, PartialEq, Eq, PartialModel)]
#[pgorm(entity = member::Entity)]
struct MemberEmailPartial {
    id: privacy::MemberId,
    #[pgorm(from_col = member::Column::Email)]
    email: Option<String>,
}

/// A `FromQueryResult` struct reading a personal column belongs to the program
/// and masks nothing.
#[derive(Debug, PartialEq, Eq, FromQueryResult)]
struct MemberEmailRaw {
    email_address: Option<String>,
}

#[derive(Clone, Default)]
struct RecordedMetrics {
    sqls: Arc<Mutex<Vec<String>>>,
    errors_display: Arc<Mutex<Vec<String>>>,
    errors_debug: Arc<Mutex<Vec<String>>>,
}

#[async_trait]
impl MetricsCollector for RecordedMetrics {
    async fn record_query_success(&self, query: QueryContext<'_>, _: Duration, _: Option<u64>) {
        if let Some(sql) = query.sql() {
            self.sqls.lock().expect("lock sqls").push(sql.to_owned());
        }
    }

    async fn record_query_error(&self, query: QueryContext<'_>, _: Duration, error: &Error) {
        if let Some(sql) = query.sql() {
            self.sqls.lock().expect("lock sqls").push(sql.to_owned());
        }
        self.errors_display
            .lock()
            .expect("lock errors_display")
            .push(error.to_string());
        self.errors_debug
            .lock()
            .expect("lock errors_debug")
            .push(format!("{error:?}"));
    }

    async fn record_connection_acquired(&self, _: Duration) {}
    async fn record_connection_error(&self, _: Duration, _: &Error) {}
    async fn record_transaction_begin(&self, _: Duration) {}
    async fn record_transaction_commit(&self, _: Duration) {}
    async fn record_transaction_rollback(&self, _: Duration) {}
}

/// Captures `tracing` output written by `LoggingMetrics`.
#[derive(Clone, Default)]
struct SharedLogBuffer(Arc<Mutex<Vec<u8>>>);

struct BufferGuard(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for BufferGuard {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .expect("lock log buffer")
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for SharedLogBuffer {
    type Writer = BufferGuard;

    fn make_writer(&'a self) -> Self::Writer {
        BufferGuard(Arc::clone(&self.0))
    }
}

impl SharedLogBuffer {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().expect("lock log buffer").clone()).expect("utf8 logs")
    }
}

/// Runs both a recording collector and `LoggingMetrics` so one test checks
/// both `MetricsCollector` inputs and `LoggingMetrics` tracing output.
#[derive(Clone)]
struct TeeMetrics {
    recorded: RecordedMetrics,
    logging: LoggingMetrics,
}

#[async_trait]
impl MetricsCollector for TeeMetrics {
    async fn record_query_success(&self, query: QueryContext<'_>, d: Duration, rows: Option<u64>) {
        self.recorded.record_query_success(query, d, rows).await;
        self.logging.record_query_success(query, d, rows).await;
    }

    async fn record_query_error(&self, query: QueryContext<'_>, d: Duration, error: &Error) {
        self.recorded.record_query_error(query, d, error).await;
        self.logging.record_query_error(query, d, error).await;
    }

    async fn record_connection_acquired(&self, d: Duration) {
        self.recorded.record_connection_acquired(d).await;
        self.logging.record_connection_acquired(d).await;
    }

    async fn record_connection_error(&self, d: Duration, error: &Error) {
        self.recorded.record_connection_error(d, error).await;
        self.logging.record_connection_error(d, error).await;
    }

    async fn record_transaction_begin(&self, d: Duration) {
        self.recorded.record_transaction_begin(d).await;
        self.logging.record_transaction_begin(d).await;
    }

    async fn record_transaction_commit(&self, d: Duration) {
        self.recorded.record_transaction_commit(d).await;
        self.logging.record_transaction_commit(d).await;
    }

    async fn record_transaction_rollback(&self, d: Duration) {
        self.recorded.record_transaction_rollback(d).await;
        self.logging.record_transaction_rollback(d).await;
    }
}

fn same<T: PartialEq + std::fmt::Debug>(what: &str, got: T, want: T) -> Result<(), String> {
    if got == want {
        Ok(())
    } else {
        Err(format!("{what}: got {got:?}, want {want:?}"))
    }
}

fn ensure(cond: bool, msg: impl FnOnce() -> String) -> Result<(), String> {
    if cond { Ok(()) } else { Err(msg()) }
}

struct CapturedError {
    label: &'static str,
    display: String,
    debug: String,
    sources: Vec<(String, String)>,
    raw_detail: Option<String>,
    sql_error_tag: Option<&'static str>,
    is_invalid_text_rep: bool,
}

fn capture_error(label: &'static str, err: &Error) -> CapturedError {
    let mut sources = Vec::new();
    let mut cur: Option<&(dyn std::error::Error + 'static)> = std::error::Error::source(err);
    while let Some(src) = cur {
        sources.push((src.to_string(), format!("{src:?}")));
        cur = src.source();
    }
    let sql_error_tag = match err.sql_error() {
        Some(SqlError::UniqueConstraintViolation(_)) => Some("unique"),
        Some(SqlError::CheckConstraintViolation(_)) => Some("check"),
        Some(SqlError::NotNullConstraintViolation(_)) => Some("not_null"),
        _ => None,
    };
    let is_invalid_text_rep = matches!(
        err,
        Error::Postgres(e) if e.code() == Some(&SqlState::INVALID_TEXT_REPRESENTATION)
    );
    CapturedError {
        label,
        display: err.to_string(),
        debug: format!("{err:?}"),
        sources,
        raw_detail: err
            .as_db_error()
            .and_then(|d| d.detail())
            .map(str::to_owned),
        sql_error_tag,
        is_invalid_text_rep,
    }
}

fn check_no_leaks(err: &CapturedError, secrets: &[&str]) -> Result<(), String> {
    for s in secrets {
        ensure(!err.display.contains(s), || {
            format!("{}: Display leaked `{s}`: {}", err.label, err.display)
        })?;
        ensure(!err.debug.contains(s), || {
            format!("{}: Debug leaked `{s}`: {}", err.label, err.debug)
        })?;
        for (src_disp, src_dbg) in &err.sources {
            ensure(!src_disp.contains(s), || {
                format!("{}: source Display leaked `{s}`: {src_disp}", err.label)
            })?;
            ensure(!src_dbg.contains(s), || {
                format!("{}: source Debug leaked `{s}`: {src_dbg}", err.label)
            })?;
        }
    }
    Ok(())
}

// [spec:pgorm:def:personal.not-secret/test]    personal and classified fields keep their plain Rust types (direct access and serde serialization untouched), while composing `#[pgorm(personal = ..)]` with `Redacted<T>` keeps `Redacted<T>` and masks as `<redacted>`
// [spec:pgorm:req:personal.mask-debug/test]    the composite `Entity` derive implements `Debug` for `Model` and `ActiveModel` whenever a model holds a personal or classified field, printing `<personal>`, `<classified>`, or `<redacted>` with active value states preserved, while leaving models without one to the program's own derive and leaving `PartialModel`/`FromQueryResult` unmasked
#[test]
fn debug_masking_plain_types_and_redacted_composition() -> Result<(), String> {
    const FULL_NAME: &str = "Alice Lindqvist";
    const EMAIL: &str = "alice.lindqvist@example.com";
    const TOKEN: &str = "tok_live_classified_9988";
    const NAT_ID: &str = "19900101-1234";
    const BACKUP_ID: &str = "BACKUP-ID-7788";

    struct Observed {
        plain_fields: (
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
        ),
        json: serde_json::Value,
        model_dbg: String,
        model_pretty: String,
        active_dbg: String,
        active_pretty: String,
        link_dbg: String,
        partial_dbg: String,
        raw_dbg: String,
        col_masks: (Option<Mask>, Option<Mask>),
        formatter_views: [String; 4],
    }

    fn observe() -> Observed {
        let model = member::Model {
            id: privacy::MemberId(42),
            tenant_id: 7,
            label: "vip".to_owned(),
            full_name: Some(FULL_NAME.to_owned()),
            email: Some(EMAIL.to_owned()),
            api_token: Some(TOKEN.to_owned()),
            national_id: Some(Redacted::new(NAT_ID.to_owned())),
            backup_id: Some(Redacted::new(BACKUP_ID.to_owned())),
            transient_note: "in-memory".to_owned(),
        };
        let plain_fields = (
            model.full_name.clone(),
            model.email.clone(),
            model.api_token.clone(),
            model.national_id.as_ref().map(|r| r.expose().clone()),
        );
        let json = serde_json::to_value(&model).expect("serializes");
        let model_dbg = format!("{model:?}");
        let model_pretty = format!("{model:#?}");

        let active = member::ActiveModel {
            id: set(privacy::MemberId(42)),
            tenant_id: ActiveValue::Unchanged(7),
            label: set("vip"),
            full_name: set(Some(FULL_NAME.to_owned())),
            email: ActiveValue::Unchanged(Some(EMAIL.to_owned())),
            api_token: set(Some(TOKEN.to_owned())),
            national_id: set(Some(Redacted::new(NAT_ID.to_owned()))),
            backup_id: NotSet,
        };
        let active_dbg = format!("{active:?}");
        let active_pretty = format!("{active:#?}");

        let link = plain_link::Model {
            id: 1,
            member_id: privacy::MemberId(42),
            tag: "ordinary".to_owned(),
        };
        let partial = MemberEmailPartial {
            id: privacy::MemberId(42),
            email: Some(EMAIL.to_owned()),
        };
        let raw = MemberEmailRaw {
            email_address: Some(EMAIL.to_owned()),
        };

        let activity = ActivityDef::new(
            "accounts",
            ["member accounts"],
            Gate::None,
            Vec::<String>::new(),
        );
        let p_def = ColumnType::Text.def().nullable().personal(
            CategoryDef::personal("email", [activity], Retain::UntilErasure, Erase::Null),
            Link::Row,
        );
        let c_def = ColumnType::Text
            .def()
            .nullable()
            .classified(CategoryDef::classified(
                "token",
                Retain::UntilDeleted,
                Erase::Null,
            ));
        let active_sample = ActiveValue::Set(EMAIL.to_owned());
        let formatter_views = [
            format!(
                "{:?}",
                pgorm::redacted::__private::MaskedDebug(Mask::Personal)
            ),
            format!(
                "{:?}",
                pgorm::redacted::__private::MaskedDebug(Mask::Classified)
            ),
            format!(
                "{:?}",
                pgorm::redacted::__private::MaskedActiveValue(&active_sample, Mask::Personal)
            ),
            format!(
                "{:?}",
                pgorm::redacted::__private::MaskedActiveValue(
                    &ActiveValue::<String>::NotSet,
                    Mask::Classified
                )
            ),
        ];

        Observed {
            plain_fields,
            json,
            model_dbg,
            model_pretty,
            active_dbg,
            active_pretty,
            link_dbg: format!("{link:?}"),
            partial_dbg: format!("{partial:?}"),
            raw_dbg: format!("{raw:?}"),
            col_masks: (p_def.mask(), c_def.mask()),
            formatter_views,
        }
    }

    fn verify(
        Observed {
            plain_fields,
            json,
            model_dbg,
            model_pretty,
            active_dbg,
            active_pretty,
            link_dbg,
            partial_dbg,
            raw_dbg,
            col_masks,
            formatter_views,
        }: Observed,
    ) -> Result<(), String> {
        same(
            "plain field values",
            plain_fields,
            (
                Some(FULL_NAME.to_owned()),
                Some(EMAIL.to_owned()),
                Some(TOKEN.to_owned()),
                Some(NAT_ID.to_owned()),
            ),
        )?;
        same(
            "json full_name",
            json["full_name"].as_str(),
            Some(FULL_NAME),
        )?;
        same("json email", json["email"].as_str(), Some(EMAIL))?;
        same("json api_token", json["api_token"].as_str(), Some(TOKEN))?;
        same(
            "json national_id",
            json["national_id"].as_str(),
            Some(NAT_ID),
        )?;
        same(
            "data-declared masks",
            col_masks,
            (Some(Mask::Personal), Some(Mask::Classified)),
        )?;
        same(
            "mask Debug formatters",
            formatter_views.each_ref().map(String::as_str),
            ["<personal>", "<classified>", "Set(<personal>)", "NotSet"],
        )?;

        for sensitive in [FULL_NAME, EMAIL, TOKEN, NAT_ID, BACKUP_ID] {
            ensure(!model_dbg.contains(sensitive), || {
                format!("Model Debug leaked `{sensitive}`: {model_dbg}")
            })?;
            ensure(!model_pretty.contains(sensitive), || {
                format!("Model pretty Debug leaked `{sensitive}`: {model_pretty}")
            })?;
        }
        same(
            "Model Debug",
            model_dbg.as_str(),
            r#"Model { id: MemberId(42), tenant_id: 7, label: "vip", full_name: <personal>, email: <personal>, api_token: <classified>, national_id: <redacted>, backup_id: <redacted>, transient_note: "in-memory" }"#,
        )?;

        for sensitive in [FULL_NAME, EMAIL, TOKEN, NAT_ID] {
            ensure(!active_dbg.contains(sensitive), || {
                format!("ActiveModel Debug leaked `{sensitive}`: {active_dbg}")
            })?;
            ensure(!active_pretty.contains(sensitive), || {
                format!("ActiveModel pretty Debug leaked `{sensitive}`: {active_pretty}")
            })?;
        }
        same(
            "ActiveModel Debug",
            active_dbg.as_str(),
            r#"ActiveModel { id: Set(MemberId(42)), tenant_id: Unchanged(7), label: Set("vip"), full_name: Set(<personal>), email: Unchanged(<personal>), api_token: Set(<classified>), national_id: Set(<redacted>), backup_id: NotSet }"#,
        )?;

        same(
            "unmarked Model Debug",
            link_dbg.as_str(),
            r#"Model { id: 1, member_id: MemberId(42), tag: "ordinary" }"#,
        )?;
        ensure(partial_dbg.contains(EMAIL), || {
            format!("PartialModel Debug should stay unmasked: {partial_dbg}")
        })?;
        ensure(raw_dbg.contains(EMAIL), || {
            format!("FromQueryResult Debug should stay unmasked: {raw_dbg}")
        })?;
        Ok(())
    }

    verify(observe())
}

// [spec:pgorm:req:personal.mask-values/test]    column definitions (derived and data-declared), `Column::save_as`, `TableColumn`, `Insert`/`Update` active models, every `Column` predicate, and `PseudonymKey` produce redacted `Value`s printing `<personal>`, `<classified>`, or `<redacted>` in `Value`/`Values`, statement `Debug`, `build()`, and inline SQL
#[test]
fn values_statements_predicates_and_pseudonym_key_masking() -> Result<(), String> {
    use member::{ActiveModel, Column, Entity};

    const NAME: &str = "Bob Builder";
    const EMAIL: &str = "bob@example.com";
    const TOKEN: &str = "tok_classified_bob";
    const NAT_ID: &str = "19850505-5555";
    const RAW_KEY: [u8; 32] = *b"0123456789abcdef0123456789abcdef";

    struct PredicateView {
        inline: String,
        debug: String,
        sql: String,
        values_debug: String,
        values_display: Vec<String>,
        injected: String,
    }

    struct Observed {
        derived_masks: [Option<Mask>; 7],
        data_masks: [Option<Mask>; 3],
        table_col_exprs: [String; 4],
        save_as_exprs: [String; 4],
        insert_views: [String; 5],
        update_one_views: [String; 2],
        update_many_views: [String; 2],
        personal_predicates: Vec<PredicateView>,
        classified_predicates: Vec<PredicateView>,
        redacted_predicates: Vec<PredicateView>,
        key_mask: Option<Mask>,
        key_debug: String,
        key_display: String,
        key_values_debug: String,
        key_unmasked_bytes: Option<Vec<u8>>,
    }

    fn capture_predicates(queries: Vec<Select<Entity, privacy::Accounts>>) -> Vec<PredicateView> {
        queries
            .into_iter()
            .map(|query| {
                let inline = query.as_query().to_string();
                let debug = format!("{query:?}");
                let (sql, values) = query.build();
                let values_debug = format!("{values:?}");
                let values_display = values.0.iter().map(ToString::to_string).collect();
                let injected = inject_parameters(&sql, values.0).expect("injects");
                PredicateView {
                    inline,
                    debug,
                    sql,
                    values_debug,
                    values_display,
                    injected,
                }
            })
            .collect()
    }

    fn observe() -> Observed {
        let derived_masks = [
            Column::Id.def().mask(),
            Column::Label.def().mask(),
            Column::FullName.def().mask(),
            Column::Email.def().mask(),
            Column::ApiToken.def().mask(),
            Column::NationalId.def().mask(),
            Column::BackupId.def().mask(),
        ];

        let activity = ActivityDef::new(
            "accounts",
            ["member accounts"],
            Gate::None,
            Vec::<String>::new(),
        );
        let personal_cat =
            CategoryDef::personal("email", [activity], Retain::UntilErasure, Erase::Null);
        let classified_cat = CategoryDef::classified("token", Retain::UntilDeleted, Erase::Null);

        let p_col = TableColumn::new(
            "email",
            ColumnType::Text
                .def()
                .nullable()
                .personal(personal_cat.clone(), Link::Row),
        );
        let c_col = TableColumn::new(
            "token",
            ColumnType::Text.def().nullable().classified(classified_cat),
        );
        let pr_col = TableColumn::new(
            "ssn",
            ColumnType::Text
                .def()
                .nullable()
                .redacted()
                .personal(personal_cat, Link::Row),
        );
        let data_masks = [p_col.def().mask(), c_col.def().mask(), pr_col.def().mask()];
        let table_col_exprs = [
            format!("{:?}", p_col.save(Expr::val("alice@example.com"))),
            format!("{:?}", c_col.compared_value(Expr::val("tok_secret"))),
            format!("{:?}", pr_col.save(Expr::val("ssn-999"))),
            format!("{:?}", p_col.save(Expr::val(Option::<String>::None))),
        ];
        let save_as_exprs = [
            format!(
                "{:?}",
                Column::Email.save_as(Expr::val("alice@example.com"))
            ),
            format!("{:?}", Column::ApiToken.save_as(Expr::val("tok_123"))),
            format!("{:?}", Column::NationalId.save_as(Expr::val("123-45"))),
            format!(
                "{:?}",
                custom_cast_member::Column::Email.save_as(Expr::val("cast@example.com"))
            ),
        ];

        let insert = Insert::one_for(
            &privacy::Accounts,
            ActiveModel {
                id: set(privacy::MemberId(1)),
                tenant_id: set(10),
                label: set("regular"),
                full_name: set(Some(NAME.to_owned())),
                email: set(Some(EMAIL.to_owned())),
                api_token: set(Some(TOKEN.to_owned())),
                national_id: set(Some(Redacted::new(NAT_ID.to_owned()))),
                backup_id: set(None),
            },
        );
        let insert_inline = insert.as_query().to_string();
        let insert_dbg = format!("{insert:?}");
        let (insert_sql, insert_values) = insert.build();
        let insert_vals_dbg = format!("{insert_values:?}");
        let insert_injected =
            inject_parameters(&insert_sql, insert_values.0.clone()).expect("injects");

        let update_one = Update::one_for(
            &privacy::Accounts,
            ActiveModel {
                id: set(privacy::MemberId(1)),
                email: set(Some(EMAIL.to_owned())),
                api_token: set(Some(TOKEN.to_owned())),
                ..Default::default()
            },
        )
        .expect("pk is set");
        let u1_inline = update_one.as_query().to_string();
        let (_, u1_values) = update_one.build();

        let update_many = Update::many_for(&privacy::Accounts, Entity)
            .col_expr(Column::Email, Expr::val(EMAIL).into())
            .col_expr(Column::ApiToken, Expr::val(TOKEN).into())
            .filter(Column::FullName.eq(NAME));
        let um_inline = update_many.as_query().to_string();
        let (_, um_values) = update_many.build();

        let personal_predicates = capture_predicates(vec![
            Entity::find_for(&privacy::Accounts).filter(Column::Email.eq(EMAIL)),
            Entity::find_for(&privacy::Accounts).filter(Column::Email.ne(EMAIL)),
            Entity::find_for(&privacy::Accounts)
                .filter(Column::Email.is_in([EMAIL, "other@example.com"])),
            Entity::find_for(&privacy::Accounts).filter(Column::Email.is_not_in([EMAIL])),
            Entity::find_for(&privacy::Accounts)
                .filter(Column::Email.eq_any([EMAIL, "other@example.com"])),
            Entity::find_for(&privacy::Accounts).filter(Column::Email.ne_all([EMAIL])),
            Entity::find_for(&privacy::Accounts)
                .filter(Column::Email.between(EMAIL, "zzz@example.com")),
            Entity::find_for(&privacy::Accounts).filter(Column::Email.is_distinct_from(EMAIL)),
            Entity::find_for(&privacy::Accounts).filter(Column::Email.like(EMAIL)),
            Entity::find_for(&privacy::Accounts).filter(Column::Email.not_like(EMAIL)),
            Entity::find_for(&privacy::Accounts).filter(Column::Email.starts_with(EMAIL)),
            Entity::find_for(&privacy::Accounts).filter(Column::Email.ends_with(EMAIL)),
            Entity::find_for(&privacy::Accounts).filter(Column::Email.contains(EMAIL)),
        ]);
        let classified_predicates = capture_predicates(vec![
            Entity::find_for(&privacy::Accounts).filter(Column::ApiToken.eq(TOKEN)),
            Entity::find_for(&privacy::Accounts).filter(Column::ApiToken.is_in([TOKEN])),
            Entity::find_for(&privacy::Accounts).filter(Column::ApiToken.starts_with(TOKEN)),
        ]);
        let redacted_predicates = capture_predicates(vec![
            Entity::find_for(&privacy::Accounts).filter(Column::NationalId.eq(NAT_ID)),
            Entity::find_for(&privacy::Accounts).filter(Column::NationalId.is_in([NAT_ID])),
            Entity::find_for(&privacy::Accounts).filter(Column::NationalId.starts_with(NAT_ID)),
        ]);

        let key = PseudonymKey::new(RAW_KEY).expect("32 bytes");
        let key_val = Value::from(&key);
        let key_mask = key_val.mask();
        let key_debug = format!("{key_val:?}");
        let key_display = key_val.to_string();
        let key_values_debug = format!("{:?}", Values(vec![key_val]));
        let key_unmasked_bytes = match Value::from(key).into_unmasked() {
            Value::Bytes(Some(bytes)) => Some(*bytes),
            _ => None,
        };

        Observed {
            derived_masks,
            data_masks,
            table_col_exprs,
            save_as_exprs,
            insert_views: [
                insert_inline,
                insert_dbg,
                insert_sql,
                insert_vals_dbg,
                insert_injected,
            ],
            update_one_views: [u1_inline, format!("{u1_values:?}")],
            update_many_views: [um_inline, format!("{um_values:?}")],
            personal_predicates,
            classified_predicates,
            redacted_predicates,
            key_mask,
            key_debug,
            key_display,
            key_values_debug,
            key_unmasked_bytes,
        }
    }

    fn verify_predicates(
        views: Vec<PredicateView>,
        needle: &str,
        expected_label: &str,
    ) -> Result<(), String> {
        for PredicateView {
            inline,
            debug,
            sql,
            values_debug,
            values_display,
            injected,
        } in views
        {
            for (tag, text) in [
                ("inline", &inline),
                ("Debug", &debug),
                ("SQL", &sql),
                ("Values Debug", &values_debug),
                ("inject", &injected),
            ] {
                ensure(!text.contains(needle), || {
                    format!("{tag} leaked `{needle}`: {text}")
                })?;
            }
            ensure(values_display.iter().all(|v| !v.contains(needle)), || {
                format!("Value Display leaked `{needle}`: {values_display:?}")
            })?;
            ensure(values_display.iter().any(|v| v == expected_label), || {
                format!("expected {expected_label} in Value Display: {values_display:?}")
            })?;
            ensure(inline.contains(expected_label), || {
                format!("expected {expected_label} in {inline}")
            })?;
            ensure(values_debug.contains(expected_label), || {
                format!("expected {expected_label} in {values_debug}")
            })?;
            ensure(injected.contains(expected_label), || {
                format!("expected {expected_label} in {injected}")
            })?;
        }
        Ok(())
    }

    fn verify(
        Observed {
            derived_masks,
            data_masks,
            table_col_exprs,
            save_as_exprs,
            insert_views,
            update_one_views,
            update_many_views,
            personal_predicates,
            classified_predicates,
            redacted_predicates,
            key_mask,
            key_debug,
            key_display,
            key_values_debug,
            key_unmasked_bytes,
        }: Observed,
    ) -> Result<(), String> {
        same(
            "derived ColumnDef masks",
            derived_masks,
            [
                None,
                None,
                Some(Mask::Personal),
                Some(Mask::Personal),
                Some(Mask::Classified),
                Some(Mask::Redacted),
                Some(Mask::Redacted),
            ],
        )?;
        same(
            "data ColumnDef masks",
            data_masks,
            [
                Some(Mask::Personal),
                Some(Mask::Classified),
                Some(Mask::Redacted),
            ],
        )?;
        same(
            "TableColumn masked expressions",
            table_col_exprs.each_ref().map(String::as_str),
            [
                "Value(<personal>)",
                "Value(<classified>)",
                "Value(<redacted>)",
                "Value(String(None))",
            ],
        )?;
        same(
            "derived Column::save_as",
            [
                save_as_exprs[0].as_str(),
                save_as_exprs[1].as_str(),
                save_as_exprs[2].as_str(),
            ],
            [
                "Value(<personal>)",
                "Value(<classified>)",
                "Value(<redacted>)",
            ],
        )?;
        ensure(!save_as_exprs[3].contains("cast@example.com"), || {
            format!("custom save_as leaked value: {}", save_as_exprs[3])
        })?;
        ensure(save_as_exprs[3].contains("<personal>"), || {
            format!("custom save_as missing <personal>: {}", save_as_exprs[3])
        })?;

        for view in &insert_views {
            for s in [NAME, EMAIL, TOKEN, NAT_ID] {
                ensure(!view.contains(s), || {
                    format!("insert view leaked `{s}`: {view}")
                })?;
            }
        }
        let [insert_inline, _, _, insert_vals_dbg, _] = &insert_views;
        for marker in ["<personal>", "<classified>", "<redacted>", "NULL"] {
            ensure(insert_inline.contains(marker), || {
                format!("insert inline missing {marker}: {insert_inline}")
            })?;
        }
        for marker in ["<personal>", "<classified>", "<redacted>"] {
            ensure(insert_vals_dbg.contains(marker), || {
                format!("insert Values missing {marker}: {insert_vals_dbg}")
            })?;
        }

        let [u1_inline, u1_vals] = &update_one_views;
        ensure(
            !u1_inline.contains(EMAIL) && u1_inline.contains("<personal>"),
            || format!("update_one email inline: {u1_inline}"),
        )?;
        ensure(
            !u1_inline.contains(TOKEN) && u1_inline.contains("<classified>"),
            || format!("update_one token inline: {u1_inline}"),
        )?;
        ensure(!u1_vals.contains(EMAIL) && !u1_vals.contains(TOKEN), || {
            format!("update_one Values leaked: {u1_vals}")
        })?;

        let [um_inline, um_vals] = &update_many_views;
        for s in [NAME, EMAIL, TOKEN] {
            ensure(!um_inline.contains(s), || {
                format!("update_many inline leaked `{s}`: {um_inline}")
            })?;
            ensure(!um_vals.contains(s), || {
                format!("update_many Values leaked `{s}`: {um_vals}")
            })?;
        }
        ensure(
            um_inline.contains("<personal>") && um_inline.contains("<classified>"),
            || format!("update_many markers missing: {um_inline}"),
        )?;

        verify_predicates(personal_predicates, EMAIL, "<personal>")?;
        verify_predicates(classified_predicates, TOKEN, "<classified>")?;
        verify_predicates(redacted_predicates, NAT_ID, "<redacted>")?;

        same("PseudonymKey mask", key_mask, Some(Mask::Redacted))?;
        same("PseudonymKey Debug", key_debug.as_str(), "<redacted>")?;
        same("PseudonymKey Display", key_display.as_str(), "<redacted>")?;
        same(
            "PseudonymKey Values Debug",
            key_values_debug.as_str(),
            "Values([<redacted>])",
        )?;
        same(
            "PseudonymKey inner bytes",
            key_unmasked_bytes,
            Some(RAW_KEY.to_vec()),
        )?;
        Ok(())
    }

    verify(observe())
}

// [spec:pgorm:req:personal.mask-values/test]    live PostgreSQL binds inner values of personal, classified, composed redacted columns, and PseudonymKey while keeping all pgorm text masked
// [spec:pgorm:req:personal.mask-errors/test]    PostgreSQL errors scrub personal, classified, composed redacted values, row-echoing DETAIL, key details, data exceptions, and PseudonymKey while keeping `as_db_error()` raw
// [spec:pgorm:req:personal.mask-logs/test]    metrics collectors (`QueryContext::sql()` and reported errors) and `LoggingMetrics` `tracing` events never carry personal, classified, or secret values
#[pgorm_macros::test]
async fn live_masking_errors_and_logs() -> Result<(), String> {
    const ALICE_NAME: &str = "Alice Lindqvist";
    const ALICE_EMAIL: &str = "alice.lindqvist@example.com";
    const ALICE_TOKEN: &str = "tok_classified_alice_7788";
    const ALICE_NAT_ID: &str = "19900101-9876";
    const ALICE_BACKUP: &str = "BACKUP-ALICE-5544";
    const BAD_PERSONAL: &str = "not-a-uuid-personal-email-999";
    const BAD_CLASSIFIED: &str = "not-a-uuid-classified-tok-888";
    const AGENT_BY: &str = "support-agent-greta@example.com";

    struct Observed {
        inserted: (Option<String>, Option<String>, Option<String>),
        found_matches_inserted: bool,
        prefix_matches_inserted: bool,
        partial_email: Option<String>,
        partial_debug: String,
        raw_email: Option<String>,
        tuple_email: Option<String>,
        dup_email_err: CapturedError,
        dup_tok_err: CapturedError,
        dup_nat_err: CapturedError,
        comp_err: CapturedError,
        check_err: CapturedError,
        not_null_err: CapturedError,
        data_personal_err: CapturedError,
        data_classified_err: CapturedError,
        key_echo_err: CapturedError,
        key_hex: String,
        choice_by: Option<String>,
        erased_counts: (usize, usize),
        sqls: Vec<String>,
        errs_disp: Vec<String>,
        errs_dbg: Vec<String>,
        log_text: String,
    }

    async fn run_live(ctx: &TestContext) -> Result<Observed, String> {
        let produced: Result<Observed, Error> = async {
            let recorded = RecordedMetrics::default();
            let log_buffer = SharedLogBuffer::default();
            let subscriber = tracing_subscriber::fmt()
                .with_max_level(tracing::Level::DEBUG)
                .with_ansi(false)
                .with_writer(log_buffer.clone())
                .finish();
            let _log_guard = subscriber.set_default();

            let tee = TeeMetrics {
                recorded: recorded.clone(),
                logging: LoggingMetrics,
            };
            let pool = InstrumentedPool::new(ctx.db.clone(), tee);
            let db = pool.get().await?;

            let schema = Schema::new();
            db.execute(
                &schema.create_table_from_entity(member::Entity)?.to_string(),
                &[],
            )
            .await?;
            db.batch_execute(
                r#"ALTER TABLE "member" ADD CONSTRAINT "member_tenant_positive" CHECK ("tenant_id" > 0);"#,
            )
            .await?;

            let inventory: Inventory = Inventory::new()
                .entity::<member::Entity>()
                .functions(FunctionSecurity::Invoker)
                .evidence(Period::Years(3), HoldDef::new("consent_records"))
                .build()?;
            db.batch_execute(inventory.migration_file("m1").text())
                .await?;

            let row1 = member::ActiveModel {
                id: set(privacy::MemberId(1)),
                tenant_id: set(10),
                label: set("founder"),
                full_name: set(Some(ALICE_NAME.to_owned())),
                email: set(Some(ALICE_EMAIL.to_owned())),
                api_token: set(Some(ALICE_TOKEN.to_owned())),
                national_id: set(Some(Redacted::new(ALICE_NAT_ID.to_owned()))),
                backup_id: set(Some(Redacted::new(ALICE_BACKUP.to_owned()))),
            }
            .insert_for(&privacy::Accounts, &db)
            .await?;
            let inserted = (
                row1.email.clone(),
                row1.api_token.clone(),
                row1.national_id.as_ref().map(|r| r.expose().clone()),
            );

            let found = member::Entity::find_for(&privacy::Accounts)
                .filter(member::Column::Email.eq(ALICE_EMAIL))
                .filter(member::Column::ApiToken.eq(ALICE_TOKEN))
                .filter(member::Column::NationalId.eq(ALICE_NAT_ID))
                .one(&db)
                .await?;
            let by_prefix = member::Entity::find_for(&privacy::Accounts)
                .filter(member::Column::Email.starts_with("alice.lind"))
                .all(&db)
                .await?;

            let partial =
                member::Entity::find_by_id_for(&privacy::Accounts, privacy::MemberId(1))
                    .into_partial_model::<MemberEmailPartial>()
                    .one(&db)
                    .await?;
            let partial_debug = format!("{partial:?}");

            let raw_row = MemberEmailRaw::find_by_statement(
                r#"SELECT "email_address" FROM "member" WHERE "id" = $1"#,
                Values(vec![Value::from(1_i64)]),
            )
            .one(&db)
            .await?;

            let tuple_email: (Option<String>,) =
                member::Entity::find_by_id_for(&privacy::Accounts, privacy::MemberId(1))
                    .select_only()
                    .column(member::Column::Email)
                    .into_tuple()
                    .one(&db)
                    .await?;

            let dup_email_err = capture_error(
                "unique personal email",
                &member::ActiveModel {
                    id: set(privacy::MemberId(2)),
                    tenant_id: set(20),
                    label: set("dup-email"),
                    full_name: set(Some("Duplicate Alice".to_owned())),
                    email: set(Some(ALICE_EMAIL.to_owned())),
                    api_token: set(Some("tok_classified_other_1111".to_owned())),
                    national_id: set(None),
                    backup_id: set(None),
                }
                .insert_for(&privacy::Accounts, &db)
                .await
                .expect_err("duplicate personal email"),
            );

            let dup_tok_err = capture_error(
                "unique classified token",
                &member::ActiveModel {
                    id: set(privacy::MemberId(3)),
                    tenant_id: set(30),
                    label: set("dup-tok"),
                    full_name: set(Some("Carol".to_owned())),
                    email: set(Some("carol@example.com".to_owned())),
                    api_token: set(Some(ALICE_TOKEN.to_owned())),
                    national_id: set(None),
                    backup_id: set(None),
                }
                .insert_for(&privacy::Accounts, &db)
                .await
                .expect_err("duplicate classified token"),
            );

            let dup_nat_err = capture_error(
                "unique composed national_id",
                &member::ActiveModel {
                    id: set(privacy::MemberId(4)),
                    tenant_id: set(40),
                    label: set("dup-nat"),
                    full_name: set(Some("Dave".to_owned())),
                    email: set(Some("dave@example.com".to_owned())),
                    api_token: set(Some("tok_dave".to_owned())),
                    national_id: set(Some(Redacted::new(ALICE_NAT_ID.to_owned()))),
                    backup_id: set(None),
                }
                .insert_for(&privacy::Accounts, &db)
                .await
                .expect_err("duplicate composed national_id"),
            );

            db.batch_execute(r#"ALTER TABLE "member" DROP CONSTRAINT "member_email_address_key";"#)
                .await?;
            let row2 = member::ActiveModel {
                id: set(privacy::MemberId(5)),
                tenant_id: set(99),
                label: set("other-tenant"),
                full_name: set(Some("Alice Copy".to_owned())),
                email: set(Some(ALICE_EMAIL.to_owned())),
                api_token: set(Some("tok_other_tenant".to_owned())),
                national_id: set(None),
                backup_id: set(None),
            }
            .insert_for(&privacy::Accounts, &db)
            .await?;
            let comp_err = capture_error(
                "composite unique (no personal param)",
                &Update::many_for(&privacy::Accounts, member::Entity)
                    .col_expr(member::Column::TenantId, Expr::val(10_i32).into())
                    .filter(member::Column::Id.eq(row2.id))
                    .exec(&db)
                    .await
                    .expect_err("composite unique collision"),
            );

            let check_err = capture_error(
                "check violation",
                &Update::many_for(&privacy::Accounts, member::Entity)
                    .col_expr(member::Column::TenantId, Expr::val(-1_i32).into())
                    .filter(member::Column::Id.eq(row1.id))
                    .exec(&db)
                    .await
                    .expect_err("check violation"),
            );

            let not_null_err = capture_error(
                "not-null violation",
                &Update::many_for(&privacy::Accounts, member::Entity)
                    .col_expr(
                        member::Column::Label,
                        Expr::val(Option::<String>::None).into(),
                    )
                    .filter(member::Column::Id.eq(row1.id))
                    .exec(&db)
                    .await
                    .expect_err("not-null violation"),
            );

            let data_personal_err = capture_error(
                "data exception personal",
                &(
                    "SELECT $1::text::uuid::text::int",
                    Values(vec![Value::masked(Mask::Personal, BAD_PERSONAL)]),
                )
                    .into_tuple::<i32>()
                    .one(&db)
                    .await
                    .expect_err("invalid uuid personal"),
            );

            let data_classified_err = capture_error(
                "data exception classified",
                &(
                    "SELECT $1::text::uuid::text::int",
                    Values(vec![Value::masked(Mask::Classified, BAD_CLASSIFIED)]),
                )
                    .into_tuple::<i32>()
                    .one(&db)
                    .await
                    .expect_err("invalid uuid classified"),
            );

            let choice = inventory
                .choice("v2", AGENT_BY)
                .opt_out(&db, &privacy::MemberId(1), privacy::Accounts)
                .await?;

            let key_bytes = [0xab_u8; 32];
            let key_hex = format!("\\x{}", "ab".repeat(32));
            let key = PseudonymKey::new(key_bytes)?;

            let key_echo_err = capture_error(
                "pseudonym key echo",
                &(
                    "SELECT ($1::bytea::text)::uuid::text::int",
                    Values(vec![Value::from(&key)]),
                )
                    .into_tuple::<i32>()
                    .one(&db)
                    .await
                    .expect_err("key hex echo"),
            );

            let erased = inventory
                .key(&key)
                .erase(&db, &privacy::MemberId(1))
                .await?;

            let sqls = recorded.sqls.lock().expect("lock sqls").clone();
            let errs_disp = recorded
                .errors_display
                .lock()
                .expect("lock errors_display")
                .clone();
            let errs_dbg = recorded
                .errors_debug
                .lock()
                .expect("lock errors_debug")
                .clone();
            let log_text = log_buffer.text();

            Ok(Observed {
                inserted,
                found_matches_inserted: found == row1,
                prefix_matches_inserted: by_prefix == vec![row1],
                partial_email: partial.email,
                partial_debug,
                raw_email: raw_row.email_address,
                tuple_email: tuple_email.0,
                dup_email_err,
                dup_tok_err,
                dup_nat_err,
                comp_err,
                check_err,
                not_null_err,
                data_personal_err,
                data_classified_err,
                key_echo_err,
                key_hex,
                choice_by: choice.entry.by,
                erased_counts: (erased.tables.len(), erased.tables[0].pseudonymised.len()),
                sqls,
                errs_disp,
                errs_dbg,
                log_text,
            })
        }
        .await;
        produced.map_err(|error| error.to_string())
    }

    fn verify(produced: Result<Observed, String>) -> Result<(), String> {
        let Observed {
            inserted,
            found_matches_inserted,
            prefix_matches_inserted,
            partial_email,
            partial_debug,
            raw_email,
            tuple_email,
            dup_email_err,
            dup_tok_err,
            dup_nat_err,
            comp_err,
            check_err,
            not_null_err,
            data_personal_err,
            data_classified_err,
            key_echo_err,
            key_hex,
            choice_by,
            erased_counts,
            sqls,
            errs_disp,
            errs_dbg,
            log_text,
        } = produced?;

        same(
            "inserted values",
            inserted,
            (
                Some(ALICE_EMAIL.to_owned()),
                Some(ALICE_TOKEN.to_owned()),
                Some(ALICE_NAT_ID.to_owned()),
            ),
        )?;
        same("exact predicate lookup", found_matches_inserted, true)?;
        same("prefix predicate lookup", prefix_matches_inserted, true)?;
        same(
            "unmasked PartialModel email",
            partial_email.as_deref(),
            Some(ALICE_EMAIL),
        )?;
        ensure(partial_debug.contains(ALICE_EMAIL), || {
            format!("PartialModel Debug should keep email: {partial_debug}")
        })?;
        same(
            "unmasked FromQueryResult email",
            raw_email.as_deref(),
            Some(ALICE_EMAIL),
        )?;
        same(
            "unmasked tuple email",
            tuple_email.as_deref(),
            Some(ALICE_EMAIL),
        )?;

        same(
            "dup_email sql_error",
            dup_email_err.sql_error_tag,
            Some("unique"),
        )?;
        check_no_leaks(
            &dup_email_err,
            &[ALICE_EMAIL, "Duplicate Alice", "tok_classified_other_1111"],
        )?;
        ensure(
            dup_email_err
                .display
                .contains("Key (email_address)=(<personal>)"),
            || format!("expected personal key mask: {}", dup_email_err.display),
        )?;
        ensure(
            dup_email_err
                .raw_detail
                .as_deref()
                .unwrap_or_default()
                .contains(ALICE_EMAIL),
            || "as_db_error() should stay raw".to_owned(),
        )?;

        check_no_leaks(&dup_tok_err, &[ALICE_TOKEN, "Carol", "carol@example.com"])?;
        ensure(
            dup_tok_err
                .display
                .contains("Key (api_token)=(<classified>)"),
            || format!("expected classified key mask: {}", dup_tok_err.display),
        )?;

        check_no_leaks(
            &dup_nat_err,
            &[ALICE_NAT_ID, "Dave", "dave@example.com", "tok_dave"],
        )?;
        ensure(
            dup_nat_err
                .display
                .contains("Key (national_id)=(<redacted>)"),
            || format!("expected redacted key mask: {}", dup_nat_err.display),
        )?;

        check_no_leaks(&comp_err, &[ALICE_EMAIL])?;
        ensure(
            comp_err
                .display
                .contains("Key (tenant_id, email_address)=(10, <personal>)"),
            || format!("expected composite key mask: {}", comp_err.display),
        )?;

        same("check sql_error", check_err.sql_error_tag, Some("check"))?;
        check_no_leaks(
            &check_err,
            &[
                ALICE_NAME,
                ALICE_EMAIL,
                ALICE_TOKEN,
                ALICE_NAT_ID,
                ALICE_BACKUP,
            ],
        )?;
        ensure(!check_err.display.contains("Failing row contains"), || {
            format!(
                "check error kept Failing row contains: {}",
                check_err.display
            )
        })?;
        ensure(
            check_err
                .raw_detail
                .as_deref()
                .unwrap_or_default()
                .contains("Failing row contains"),
            || "as_db_error() should keep raw DETAIL".to_owned(),
        )?;

        same(
            "not-null sql_error",
            not_null_err.sql_error_tag,
            Some("not_null"),
        )?;
        check_no_leaks(
            &not_null_err,
            &[
                ALICE_NAME,
                ALICE_EMAIL,
                ALICE_TOKEN,
                ALICE_NAT_ID,
                ALICE_BACKUP,
            ],
        )?;
        ensure(
            !not_null_err.display.contains("Failing row contains"),
            || {
                format!(
                    "not-null error kept Failing row contains: {}",
                    not_null_err.display
                )
            },
        )?;

        same(
            "data_personal 22P02",
            data_personal_err.is_invalid_text_rep,
            true,
        )?;
        check_no_leaks(&data_personal_err, &[BAD_PERSONAL])?;
        ensure(data_personal_err.display.contains("<personal>"), || {
            format!(
                "data personal missing <personal>: {}",
                data_personal_err.display
            )
        })?;

        check_no_leaks(&data_classified_err, &[BAD_CLASSIFIED])?;
        ensure(data_classified_err.display.contains("<classified>"), || {
            format!(
                "data classified missing <classified>: {}",
                data_classified_err.display
            )
        })?;

        check_no_leaks(&key_echo_err, &[key_hex.as_str()])?;
        ensure(key_echo_err.display.contains("<redacted>"), || {
            format!("key echo missing <redacted>: {}", key_echo_err.display)
        })?;

        same("choice entry by", choice_by.as_deref(), Some(AGENT_BY))?;
        same("keyed erasure counts", erased_counts, (1, 1))?;

        ensure(sqls.len() >= 10, || {
            format!("expected recorded SQLs, got {}", sqls.len())
        })?;
        ensure(errs_disp.len() >= 8, || {
            format!("expected recorded errors, got {}", errs_disp.len())
        })?;
        ensure(!log_text.is_empty(), || {
            "expected tracing events from LoggingMetrics".to_owned()
        })?;
        ensure(
            log_text.contains("<personal>")
                && log_text.contains("<classified>")
                && log_text.contains("<redacted>"),
            || format!("expected masked placeholders in LoggingMetrics output: {log_text}"),
        )?;

        let all_sensitive = [
            ALICE_NAME,
            ALICE_EMAIL,
            ALICE_TOKEN,
            ALICE_NAT_ID,
            ALICE_BACKUP,
            "Duplicate Alice",
            "tok_classified_other_1111",
            "carol@example.com",
            "dave@example.com",
            "tok_dave",
            "Alice Copy",
            "tok_other_tenant",
            BAD_PERSONAL,
            BAD_CLASSIFIED,
            AGENT_BY,
            key_hex.as_str(),
        ];
        for s in all_sensitive {
            for sql in &sqls {
                ensure(!sql.contains(s), || {
                    format!("QueryContext::sql() leaked `{s}`: {sql}")
                })?;
            }
            for e in errs_disp.iter().chain(errs_dbg.iter()) {
                ensure(!e.contains(s), || {
                    format!("MetricsCollector error leaked `{s}`: {e}")
                })?;
            }
            ensure(!log_text.contains(s), || {
                format!("LoggingMetrics tracing output leaked `{s}`:\n{log_text}")
            })?;
        }

        Ok(())
    }

    let ctx = TestContext::new("personal_masking_live").await;
    let produced = run_live(&ctx).await;
    ctx.delete().await;
    verify(produced)
}
