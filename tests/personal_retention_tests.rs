#![cfg(feature = "with-json")]
//! Retention sweep (`<layer>.sweep`, `Inventory::sweep`, `Inventory::sweep_for`,
//! `Keyed::sweep`, `Keyed::sweep_for`, expired choices/restrictions and
//! disclosures per `personal.evidence`) and the neutral inventory report
//! (`Inventory::report`, `InventoryReport`), offline and against a scratch
//! PostgreSQL 19 database.

use pgorm::{
    ColumnPairs, ColumnTypeExt, Connection, DatabaseConnection, Error, Every, RelationDef,
    TableColumn, TableShape, Transact,
    personal::{
        ActivityDef, CategoryDef, ClassificationDef, Erase, FunctionSecurity, Gate, HoldDef,
        Inventory, InventoryReport, LayerSource, Link, Period, PersonalError, PseudonymKey,
        RecipientDef, RecipientKind, RegimeFacts, ReportOfInventory, ReportRetention, Retain,
        Source, SweepReport, WhenRestricted,
    },
    pgorm_query::{ColumnType, ForeignKeyAction, Name},
    tests_cfg::scoped::{CompanyAdmin, CompanyId, Member, UserId},
};
use pgorm_test_regime::{Ledger, Register};
use serde_json::{Value, json};

use crate::common::TestContext;
use crate::personal_declare_tests::{same, table};
use crate::personal_layer_live_tests::{KEY, migrated, pseudonym};
use crate::personal_layer_tests::{
    educator, platform_inventory, school, school_inventory, student,
};

fn sqlstate<T: std::fmt::Debug>(result: Result<T, Error>) -> String {
    match result {
        Err(Error::Postgres(error)) => error
            .code()
            .map_or_else(|| error.to_string(), |code| code.code().to_owned()),
        other => format!("{other:?}"),
    }
}

/// A retention-test domain covering:
/// - `parent_record` (timestamp without time zone clock, timed `DeleteRow`)
/// - `child_log` referencing `parent_record` (`ON DELETE CASCADE`, `date`
///   clock, timed `DeleteRow`) — verifies erasure order (children before
///   parents) and both `date` and `timestamp` clocks
/// - `invoice` (`timestamptz` clock, timed `Null` WITH a `Hold`) — verifies
///   held categories ARE swept once their period expires, non-expired and
///   `NULL`-clock rows stay untouched
/// - `secret_key` (`retain_from` `timestamptz` clock, timed **classified**
///   `Replace("[expired]")` + untimed classified `UntilDeleted`) — verifies
///   timed classified categories are swept while `until_deleted` is untouched
/// - `profile` (`timestamptz` clock, timed `Pseudonymise` + untimed
///   personal `UntilErasure`) — verifies keyed sweep, idempotency on already
///   pseudonymised rows, and `until_erasure` untouched
fn retention_tables() -> Vec<TableShape> {
    let ops = ActivityDef::new(
        "ops",
        ["operating service"],
        Gate::None,
        Vec::<String>::new(),
    )
    .with_recipient(RecipientDef::new(
        "hosting",
        RecipientKind::Processor,
        ["NO"],
    ));

    let parent_cat = CategoryDef::personal(
        "parent_note",
        [ops.clone()],
        Retain::For {
            period: Period::Days(30),
            from: Some("recorded_at".to_owned()),
        },
        Erase::DeleteRow,
    );
    let child_cat = CategoryDef::personal(
        "child_entry",
        [ops.clone()],
        Retain::For {
            period: Period::Days(30),
            from: Some("logged_on".to_owned()),
        },
        Erase::DeleteRow,
    );
    let invoice_cat = CategoryDef::personal(
        "invoice_amount",
        [ops.clone()],
        Retain::For {
            period: Period::Years(5),
            from: Some("issued_at".to_owned()),
        },
        Erase::Null,
    )
    .with_hold(HoldDef::new("tax_records").with_label("Tax records"));

    let timed_secret = CategoryDef::classified(
        "rotating_secret",
        Retain::For {
            period: Period::Days(90),
            from: None,
        },
        Erase::Replace("[expired]".into()),
    );
    let permanent_secret =
        CategoryDef::classified("root_secret", Retain::UntilDeleted, Erase::Null);

    let timed_email = CategoryDef::personal(
        "timed_email",
        [ops.clone()],
        Retain::For {
            period: Period::Days(60),
            from: Some("created_at".to_owned()),
        },
        Erase::Pseudonymise,
    );
    let untimed_name =
        CategoryDef::personal("profile_name", [ops], Retain::UntilErasure, Erase::Null);

    let parent_record = TableShape::new(
        table("parent_record"),
        vec![
            TableColumn::new("id", ColumnType::Integer.def()),
            TableColumn::new(
                "educator_id",
                ColumnType::BigInteger.def().subject(educator()),
            ),
            TableColumn::new("recorded_at", ColumnType::Timestamp.def().nullable()),
            TableColumn::new(
                "note",
                ColumnType::Text
                    .def()
                    .nullable()
                    .personal(parent_cat, Link::Row),
            ),
        ],
    )
    .and_then(|s| s.with_primary_key(&["id"]))
    .expect("parent_record shape");

    let mut parent_rel = RelationDef::belongs_to(
        table("child_log"),
        table("parent_record"),
        ColumnPairs::new(Name::runtime("parent_id"), Name::runtime("id")),
    );
    parent_rel.on_delete = Some(ForeignKeyAction::Cascade);

    let child_log = TableShape::new(
        table("child_log"),
        vec![
            TableColumn::new("id", ColumnType::Integer.def()),
            TableColumn::new("parent_id", ColumnType::Integer.def()),
            TableColumn::new(
                "educator_id",
                ColumnType::BigInteger.def().subject(educator()),
            ),
            TableColumn::new("logged_on", ColumnType::Date.def().nullable()),
            TableColumn::new(
                "entry",
                ColumnType::Text
                    .def()
                    .nullable()
                    .personal(child_cat, Link::Row),
            ),
        ],
    )
    .and_then(|s| s.with_primary_key(&["id"]))
    .and_then(|s| s.with_relation("Parent", parent_rel))
    .expect("child_log shape");

    let invoice = TableShape::new(
        table("invoice"),
        vec![
            TableColumn::new("id", ColumnType::Integer.def()),
            TableColumn::new(
                "educator_id",
                ColumnType::BigInteger.def().subject(educator()),
            ),
            TableColumn::new(
                "issued_at",
                ColumnType::TimestampWithTimeZone.def().nullable(),
            ),
            TableColumn::new(
                "amount",
                ColumnType::Text
                    .def()
                    .nullable()
                    .personal(invoice_cat, Link::Row),
            ),
        ],
    )
    .and_then(|s| s.with_primary_key(&["id"]))
    .expect("invoice shape");

    let secret_key = TableShape::new(
        table("secret_key"),
        vec![
            TableColumn::new("id", ColumnType::Integer.def()),
            TableColumn::new(
                "rotated_at",
                ColumnType::TimestampWithTimeZone
                    .def()
                    .nullable()
                    .retain_from(),
            ),
            TableColumn::new(
                "rotating",
                ColumnType::Text.def().nullable().classified(timed_secret),
            ),
            TableColumn::new(
                "root",
                ColumnType::Text
                    .def()
                    .nullable()
                    .classified(permanent_secret),
            ),
        ],
    )
    .and_then(|s| s.with_primary_key(&["id"]))
    .expect("secret_key shape");

    let profile = TableShape::new(
        table("profile"),
        vec![
            TableColumn::new("id", ColumnType::BigInteger.def().subject(educator())),
            TableColumn::new(
                "created_at",
                ColumnType::TimestampWithTimeZone.def().nullable(),
            ),
            TableColumn::new(
                "email",
                ColumnType::Text
                    .def()
                    .nullable()
                    .personal(timed_email, Link::Row),
            ),
            TableColumn::new(
                "name",
                ColumnType::Text
                    .def()
                    .nullable()
                    .personal(untimed_name, Link::Row),
            ),
        ],
    )
    .and_then(|s| s.with_primary_key(&["id"]))
    .expect("profile shape");

    vec![parent_record, child_log, invoice, secret_key, profile]
}

fn retention_inventory(security: FunctionSecurity) -> Inventory {
    let mut builder = Inventory::new();
    for shape in retention_tables() {
        builder = builder.shape(shape);
    }
    builder
        .functions(security)
        .evidence(Period::Years(3), HoldDef::new("consent_records"))
        .build()
        .expect("retention inventory builds")
}

/// A multi-tenant scoped retention domain under `CompanyId` with:
/// - `global_event`: unscoped table with timed `DeleteRow` (`days(30)`)
/// - `tenant_msg`: scoped by `CompanyId` with timed `Null` (`days(30)`)
fn scoped_retention_tables() -> Vec<TableShape> {
    let newsletter = ActivityDef::new(
        "newsletter",
        ["sending updates"],
        Gate::OptIn,
        Vec::<String>::new(),
    )
    .with_recipient(RecipientDef::new(
        "hosting",
        RecipientKind::Processor,
        ["NO"],
    ));
    let analytics = ActivityDef::new(
        "analytics",
        ["measuring usage"],
        Gate::OptOut,
        Vec::<String>::new(),
    );

    let event_cat = CategoryDef::personal(
        "global_event",
        [newsletter.clone()],
        Retain::For {
            period: Period::Days(30),
            from: Some("created_at".to_owned()),
        },
        Erase::DeleteRow,
    );
    let msg_cat = CategoryDef::personal(
        "tenant_msg",
        [newsletter, analytics],
        Retain::For {
            period: Period::Days(30),
            from: Some("created_at".to_owned()),
        },
        Erase::Null,
    );

    let global_event = TableShape::new(
        table("global_event"),
        vec![
            TableColumn::new("id", ColumnType::Integer.def()),
            TableColumn::new(
                "educator_id",
                ColumnType::BigInteger.def().subject(educator()),
            ),
            TableColumn::new(
                "created_at",
                ColumnType::TimestampWithTimeZone.def().nullable(),
            ),
            TableColumn::new(
                "payload",
                ColumnType::Text
                    .def()
                    .nullable()
                    .personal(event_cat, Link::Row),
            ),
        ],
    )
    .and_then(|s| s.with_primary_key(&["id"]))
    .expect("global_event shape");

    let tenant_msg = TableShape::new(
        table("tenant_msg"),
        vec![
            TableColumn::new("id", ColumnType::Integer.def()),
            TableColumn::new("company_id", ColumnType::BigInteger.def()),
            TableColumn::new(
                "educator_id",
                ColumnType::BigInteger.def().subject(educator()),
            ),
            TableColumn::new(
                "created_at",
                ColumnType::TimestampWithTimeZone.def().nullable(),
            ),
            TableColumn::new(
                "body",
                ColumnType::Text
                    .def()
                    .nullable()
                    .personal(msg_cat, Link::Row),
            ),
        ],
    )
    .and_then(|s| s.with_primary_key(&["id"]))
    .and_then(|s| s.with_scope::<CompanyId>("company_id"))
    .expect("tenant_msg shape");

    vec![global_event, tenant_msg]
}

fn scoped_retention_inventory() -> Inventory<(), CompanyId> {
    let mut builder = Inventory::<(), CompanyId>::new();
    for shape in scoped_retention_tables() {
        builder = builder.shape(shape);
    }
    builder
        .functions(FunctionSecurity::Definer)
        .evidence(Period::Years(3), HoldDef::new("consent_records"))
        .build()
        .expect("scoped retention inventory builds")
}

// [spec:pgorm:sem:personal.sweep/test]    the layer emits `<layer>.sweep` (`VOLATILE`) for unscoped and scoped inventories with the chosen security and `search_path`, revoked from `PUBLIC` and kept by `drop_undeclared`, passing PostgreSQL 19 grammar checks; a key check is emitted only when a timed category pseudonymises (not when only untimed categories pseudonymise)
#[test]
fn sweep_sql_emitted_with_scopes_and_security() -> Result<(), String> {
    struct Checked {
        unscoped_sig: bool,
        scoped_sig: bool,
        invoker_security: bool,
        revoked: Vec<bool>,
        declared: Vec<bool>,
        retention_key_check: bool,
        school_key_check: bool,
        parses: Vec<Result<(), String>>,
    }
    fn generate() -> Checked {
        let retention_definer = retention_inventory(FunctionSecurity::Definer)
            .migration_file("m1")
            .text()
            .to_owned();
        let retention_invoker = retention_inventory(FunctionSecurity::Invoker)
            .migration_file("m2")
            .text()
            .to_owned();
        // `school()` has an untimed pseudonymised category (`contact_email`)
        // and a timed nulled category (`invoice`), so `sweep` must NOT ask
        // for a key.
        let school_text = school_inventory(school(), FunctionSecurity::Invoker)
            .migration_file("m3")
            .text()
            .to_owned();
        let platform_text = platform_inventory().migration_file("m4").text().to_owned();
        let drop_pos = retention_definer
            .rfind("DO $pgorm$")
            .unwrap_or(retention_definer.len());
        let drop_block = &retention_definer[drop_pos..];
        let platform_drop_pos = platform_text
            .rfind("DO $pgorm$")
            .unwrap_or(platform_text.len());
        let platform_drop = &platform_text[platform_drop_pos..];
        let unscoped_sig_str = "\"pgorm_personal\".\"sweep\"(integer, bytea)";
        let scoped_sig_str = "\"pgorm_personal\".\"sweep\"(integer, bigint, bigint, text[], bytea)";
        Checked {
            unscoped_sig: retention_definer.contains(
                "CREATE OR REPLACE FUNCTION \"pgorm_personal\".\"sweep\"(\"batch\" integer, \
                 \"key\" bytea DEFAULT NULL)\nRETURNS jsonb\nLANGUAGE plpgsql\nVOLATILE\nSECURITY \
                 DEFINER\nSET search_path = pg_catalog, pg_temp\n",
            ),
            scoped_sig: platform_text.contains(
                "CREATE OR REPLACE FUNCTION \"pgorm_personal\".\"sweep\"(\"batch\" integer, \
                 \"company_id\" bigint, \"user_id\" bigint, \"every\" text[] DEFAULT '{}', \
                 \"key\" bytea DEFAULT NULL)\nRETURNS jsonb\nLANGUAGE plpgsql\nVOLATILE\nSECURITY \
                 DEFINER\nSET search_path = pg_catalog, pg_temp\n",
            ),
            invoker_security: retention_invoker.contains(
                "CREATE OR REPLACE FUNCTION \"pgorm_personal\".\"sweep\"(\"batch\" integer, \
                 \"key\" bytea DEFAULT NULL)\nRETURNS jsonb\nLANGUAGE plpgsql\nVOLATILE\nSECURITY \
                 INVOKER\nSET search_path = pg_catalog, pg_temp\n",
            ),
            revoked: vec![
                retention_definer.contains(&format!(
                    "REVOKE ALL ON FUNCTION {unscoped_sig_str} FROM PUBLIC;"
                )),
                platform_text.contains(&format!(
                    "REVOKE ALL ON FUNCTION {scoped_sig_str} FROM PUBLIC;"
                )),
            ],
            declared: vec![
                drop_block.contains(&format!("'{unscoped_sig_str}'")),
                platform_drop.contains(&format!("'{scoped_sig_str}'")),
            ],
            retention_key_check: retention_definer
                .contains("pgorm: sweep pseudonymises timed_email and was given no key"),
            school_key_check: school_text.contains("pgorm: sweep pseudonymises"),
            parses: [
                &retention_definer,
                &retention_invoker,
                &school_text,
                &platform_text,
            ]
            .iter()
            .map(|text| pgorm::sql_check::check_sql(text).map_err(|e| e.to_string()))
            .collect(),
        }
    }
    fn check(
        Checked {
            unscoped_sig,
            scoped_sig,
            invoker_security,
            revoked,
            declared,
            retention_key_check,
            school_key_check,
            parses,
        }: Checked,
    ) -> Result<(), String> {
        same("unscoped sweep signature", unscoped_sig, true)?;
        same("scoped sweep signature", scoped_sig, true)?;
        same("invoker security", invoker_security, true)?;
        same("revoked from PUBLIC", revoked, vec![true, true])?;
        same("kept by drop_undeclared", declared, vec![true, true])?;
        same(
            "key check emitted when timed category pseudonymises",
            retention_key_check,
            true,
        )?;
        same(
            "no key check when only untimed category pseudonymises",
            school_key_check,
            false,
        )?;
        same(
            "PostgreSQL 19 grammar",
            parses,
            vec![Ok(()), Ok(()), Ok(()), Ok(())],
        )
    }
    check(generate())
}

async fn retention_snapshot(db: &DatabaseConnection) -> Result<Value, Error> {
    Ok(db
        .query_one(
            "SELECT jsonb_build_array(
                (SELECT COALESCE(jsonb_agg(jsonb_build_array(id, note) ORDER BY id), '[]') FROM parent_record),
                (SELECT COALESCE(jsonb_agg(jsonb_build_array(id, entry) ORDER BY id), '[]') FROM child_log),
                (SELECT COALESCE(jsonb_agg(jsonb_build_array(id, amount) ORDER BY id), '[]') FROM invoice),
                (SELECT COALESCE(jsonb_agg(jsonb_build_array(id, rotating, root) ORDER BY id), '[]') FROM secret_key),
                (SELECT COALESCE(jsonb_agg(jsonb_build_array(id, email, name) ORDER BY id), '[]') FROM profile)
            )",
            &[],
        )
        .await?
        .get(0))
}

// [spec:pgorm:sem:personal.sweep/test]    `sweep` erases timed personal and classified categories (including held categories) across `date`, `timestamp` and `timestamptz` clocks using `null`, `replace`, `pseudonymise` and `delete_row`, leaves `NULL` clocks, non-expired rows, `until_erasure`, `until_deleted` and already-erased rows untouched, processes tables in erasure order (children before parents) at most `batch` rows per table and category reporting `more` accurately across exact and non-exact multiples, refuses `batch == 0` and unkeyed timed pseudonymisation before sending, rolls back inside a transaction, refuses drifted layers, and SQL raises `22004`/`22023` on invalid arguments
#[pgorm_macros::test]
async fn sweep_erases_timed_personal_classified_held_in_batches() -> Result<(), String> {
    struct Swept {
        unkeyed_err: String,
        zero_batch_err: String,
        rolled_back: bool,
        batch1: SweepReport,
        batch2: SweepReport,
        batch3: SweepReport,
        batch4: SweepReport,
        after: Value,
        null_batch_state: String,
        zero_sql_state: String,
        neg_sql_state: String,
        null_key_state: String,
        drift_err: String,
        digest: String,
    }
    async fn run(ctx: &TestContext) -> Result<Swept, String> {
        let produced: Result<Swept, Error> = async {
            let inventory = retention_inventory(FunctionSecurity::Definer);
            let db = migrated(ctx, &retention_tables(), &inventory.migration_file("m1")).await?;
            let existing_pseudo = pseudonym("already@example.com", &KEY);
            db.batch_execute(&format!(
                "INSERT INTO parent_record VALUES
                    (1, 1, LOCALTIMESTAMP - interval '40 days', 'old parent 1'),
                    (2, 1, LOCALTIMESTAMP - interval '40 days', 'old parent 2'),
                    (3, 1, LOCALTIMESTAMP - interval '40 days', 'old parent 3'),
                    (4, 1, LOCALTIMESTAMP - interval '5 days', 'fresh parent'),
                    (5, 1, NULL, 'null clock parent');
                INSERT INTO child_log VALUES
                    (10, 1, 1, CURRENT_DATE - 45, 'old child 1'),
                    (11, 2, 1, CURRENT_DATE - 45, 'old child 2'),
                    (12, 4, 1, CURRENT_DATE - 45, 'old child 3'),
                    (13, 4, 1, CURRENT_DATE - 45, 'old child 4'),
                    (14, 4, 1, CURRENT_DATE - 45, 'old child 5'),
                    (15, 4, 1, CURRENT_DATE - 5, 'fresh child'),
                    (16, 4, 1, NULL, 'null clock child');
                INSERT INTO invoice VALUES
                    (1, 1, now() - interval '6 years', '100'),
                    (2, 1, now() - interval '6 years', '200'),
                    (3, 1, now() - interval '6 years', '300'),
                    (4, 1, now() - interval '6 years', '400'),
                    (5, 1, now() - interval '6 years', NULL),
                    (6, 1, now() - interval '1 year', 'active hold'),
                    (7, 1, NULL, 'unissued');
                INSERT INTO secret_key VALUES
                    (1, now() - interval '100 days', 'tok_old_1', 'root_1'),
                    (2, now() - interval '100 days', '[expired]', 'root_2'),
                    (3, now() - interval '10 days', 'tok_fresh', 'root_3'),
                    (4, NULL, 'tok_null_clock', 'root_4');
                INSERT INTO profile VALUES
                    (1, now() - interval '70 days', 'old1@example.com', 'Ada'),
                    (2, now() - interval '70 days', '{existing_pseudo}', 'Bo'),
                    (3, now() - interval '10 days', 'fresh@example.com', 'Cy'),
                    (4, NULL, 'nullclock@example.com', 'Di');"
            ))
            .await?;

            let before = retention_snapshot(&db).await?;

            let unkeyed_err = match inventory.sweep(&db, 2).await {
                Err(Error::Personal(err)) => err.to_string(),
                other => format!("{other:?}"),
            };
            let key = PseudonymKey::new(KEY)?;
            let zero_batch_err = match inventory.key(&key).sweep(&db, 0).await {
                Err(Error::Personal(err)) => err.to_string(),
                other => format!("{other:?}"),
            };

            let mut conn = ctx.db.get().await?;
            let rolled = conn
                .transaction(async |tx| {
                    inventory.key(&key).sweep(&*tx, 2).await?;
                    Err::<(), Error>(Error::Custom("abort sweep".to_owned()))
                })
                .await;
            drop(conn);
            let rolled_back = rolled.is_err() && retention_snapshot(&db).await? == before;

            // Drain with batch = 2:
            // - child_log has 5 expired rows -> 2, 2, 1 (3 batches)
            // - parent_record has 3 expired rows -> 2, 1 (2 batches)
            // - invoice has 4 expired non-null rows -> 2, 2 (exact multiple: 2 batches)
            // - secret_key has 1 expired non-replaced row -> 1 (1 batch)
            // - profile has 1 expired non-pseudonymised row -> 1 (1 batch)
            let batch1 = inventory.key(&key).sweep(&db, 2).await?;
            let batch2 = inventory.key(&key).sweep(&db, 2).await?;
            let batch3 = inventory.key(&key).sweep(&db, 2).await?;
            let batch4 = inventory.key(&key).sweep(&db, 2).await?;
            let after = retention_snapshot(&db).await?;

            let null_batch_state = sqlstate(
                db.query_one(
                    "SELECT pgorm_personal.sweep(NULL::integer, $1)",
                    &[&KEY.to_vec()],
                )
                .await,
            );
            let zero_sql_state = sqlstate(
                db.query_one("SELECT pgorm_personal.sweep(0, $1)", &[&KEY.to_vec()])
                    .await,
            );
            let neg_sql_state = sqlstate(
                db.query_one("SELECT pgorm_personal.sweep(-5, $1)", &[&KEY.to_vec()])
                    .await,
            );
            let null_key_state = sqlstate(
                db.query_one("SELECT pgorm_personal.sweep(10, NULL::bytea)", &[])
                    .await,
            );

            let drifted = retention_inventory(FunctionSecurity::Invoker);
            let drift_err = match drifted.key(&key).sweep(&db, 10).await {
                Err(Error::Personal(PersonalError::Drift {
                    from: LayerSource::Database,
                    frozen: Some(f),
                    current: c,
                })) if f == inventory.digest() && c == drifted.digest() => "drift".to_owned(),
                other => format!("{other:?}"),
            };

            Ok(Swept {
                unkeyed_err,
                zero_batch_err,
                rolled_back,
                batch1,
                batch2,
                batch3,
                batch4,
                after,
                null_batch_state,
                zero_sql_state,
                neg_sql_state,
                null_key_state,
                drift_err,
                digest: inventory.digest(),
            })
        }
        .await;
        produced.map_err(|e| e.to_string())
    }
    fn check(produced: Result<Swept, String>) -> Result<(), String> {
        let s = produced?;
        same(
            "unkeyed sweep refused naming timed_email",
            s.unkeyed_err,
            "sweeping expired data pseudonymises `timed_email`, so it is given the key: \
             `inventory.key(&key).sweep(..)`"
                .to_owned(),
        )?;
        same(
            "zero batch refused before sending",
            s.zero_batch_err,
            "a sweep batch size must be between 1 and 2147483647, and this one is 0".to_owned(),
        )?;
        same(
            "transaction rollback restores all rows",
            s.rolled_back,
            true,
        )?;
        same("digest on report", s.batch1.digest.clone(), s.digest)?;

        let summary = |report: &SweepReport| -> Vec<(String, String, String, u64)> {
            report
                .tables
                .iter()
                .flat_map(|t| {
                    t.categories.iter().map(move |c| {
                        (
                            t.table.clone(),
                            c.category.clone(),
                            c.erasure.clone(),
                            c.rows,
                        )
                    })
                })
                .collect()
        };
        same(
            "batch 1: erasure order (child_log before parent_record), at most 2 per category, more=true",
            (summary(&s.batch1), s.batch1.more),
            (
                vec![
                    (
                        "child_log".into(),
                        "child_entry".into(),
                        "delete_row".into(),
                        2,
                    ),
                    ("invoice".into(), "invoice_amount".into(), "null".into(), 2),
                    (
                        "parent_record".into(),
                        "parent_note".into(),
                        "delete_row".into(),
                        2,
                    ),
                    (
                        "profile".into(),
                        "timed_email".into(),
                        "pseudonymise".into(),
                        1,
                    ),
                    (
                        "secret_key".into(),
                        "rotating_secret".into(),
                        "replace".into(),
                        1,
                    ),
                ],
                true,
            ),
        )?;
        same(
            "batch 2: drains parent_record (1) and invoice (2 exact), leaves 1 in child_log, more=true",
            (summary(&s.batch2), s.batch2.more),
            (
                vec![
                    (
                        "child_log".into(),
                        "child_entry".into(),
                        "delete_row".into(),
                        2,
                    ),
                    ("invoice".into(), "invoice_amount".into(), "null".into(), 2),
                    (
                        "parent_record".into(),
                        "parent_note".into(),
                        "delete_row".into(),
                        1,
                    ),
                ],
                true,
            ),
        )?;
        same(
            "batch 3: drains final child_log row, more=false",
            (summary(&s.batch3), s.batch3.more),
            (
                vec![(
                    "child_log".into(),
                    "child_entry".into(),
                    "delete_row".into(),
                    1,
                )],
                false,
            ),
        )?;
        same(
            "batch 4: idempotent no-op, more=false",
            (summary(&s.batch4), s.batch4.more),
            (vec![], false),
        )?;

        let p1 = pseudonym("old1@example.com", &KEY);
        let p2 = pseudonym("already@example.com", &KEY);
        same(
            "database state after drain: expired erased, active/null-clock/untimed/already-pseudonymised preserved",
            s.after,
            json!([
                [[4, "fresh parent"], [5, "null clock parent"]],
                [[15, "fresh child"], [16, "null clock child"]],
                [
                    [1, null],
                    [2, null],
                    [3, null],
                    [4, null],
                    [5, null],
                    [6, "active hold"],
                    [7, "unissued"]
                ],
                [
                    [1, "[expired]", "root_1"],
                    [2, "[expired]", "root_2"],
                    [3, "tok_fresh", "root_3"],
                    [4, "tok_null_clock", "root_4"]
                ],
                [
                    [1, p1, "Ada"],
                    [2, p2, "Bo"],
                    [3, "fresh@example.com", "Cy"],
                    [4, "nullclock@example.com", "Di"]
                ]
            ]),
        )?;
        same(
            "SQL NULL batch -> 22004",
            s.null_batch_state,
            "22004".to_owned(),
        )?;
        same("SQL 0 batch -> 22023", s.zero_sql_state, "22023".to_owned())?;
        same(
            "SQL negative batch -> 22023",
            s.neg_sql_state,
            "22023".to_owned(),
        )?;
        same(
            "SQL NULL key -> 22004",
            s.null_key_state,
            "22004".to_owned(),
        )?;
        same("drift refused", s.drift_err, "drift".to_owned())
    }
    let ctx = TestContext::new("personal_retention_sweep_batches").await;
    let produced = run(&ctx).await;
    ctx.delete().await;
    check(produced)
}

// [spec:pgorm:req:personal.evidence/test]    the sweep deletes disclosure records whose own time plus the evidence period has passed, and deletes a subject's choices for an activity, or their restrictions/erasure entries, only once the latest entry under those scope values is older than the evidence period (keeping active histories whole, deleting oldest `seq` first when batched, and isolating scopes)
// [spec:pgorm:sem:personal.sweep/test]    plain `sweep` runs on a scoped inventory under `every` of each scope, while `sweep_for` narrows both tables and records to the given context's reach
#[pgorm_macros::test]
async fn sweep_deletes_expired_choices_restrictions_and_disclosures() -> Result<(), String> {
    struct EvidenceSwept {
        c7_batch1: SweepReport,
        c7_batch2: SweepReport,
        after_c7_choices: Value,
        after_c7_disclosures: Value,
        all_batch1: SweepReport,
        all_batch2: SweepReport,
        final_choices: Value,
        final_disclosures: Value,
    }
    async fn run(ctx: &TestContext) -> Result<EvidenceSwept, String> {
        let produced: Result<EvidenceSwept, Error> = async {
            let inventory = scoped_retention_inventory();
            let db = migrated(
                ctx,
                &scoped_retention_tables(),
                &inventory.migration_file("m1"),
            )
            .await?;

            // Evidence period is 3 years.
            // Choices in company 7:
            //   (1, 7, 'newsletter'): seq 1 (-5y, opt_in) + seq 2 (-1y, opt_out) -> KEPT WHOLE (latest is -1y)
            //   (1, 7, 'analytics'):  seq 3 (-5y, opt_in) + seq 4 (-4y, opt_out) -> EXPIRED (both deleted, oldest first)
            //   (1, 7, NULL):         seq 5 (-5y, restrict) + seq 6 (-1y, unrestrict) -> KEPT WHOLE
            //   (2, 7, NULL):         seq 7 (-5y, restrict) + seq 8 (-4y, unrestrict) -> EXPIRED (both deleted)
            // Choices in company 8:
            //   (1, 8, 'newsletter'): seq 9 (-5y, opt_in) -> EXPIRED (outside company 7 sweep_for!)
            // Choices under Every (company_id IS NULL):
            //   (3, NULL, NULL):      seq 10 (-4y, erased) -> EXPIRED (outside company 7 sweep_for!)
            //   (4, NULL, NULL):      seq 11 (-1y, erased) -> KEPT
            db.batch_execute(
                "INSERT INTO pgorm_personal.choices_educator (id, company_id, at, activity, kind) VALUES
                    (1, 7, now() - interval '5 years', 'newsletter', 'opt_in'),
                    (1, 7, now() - interval '1 year',  'newsletter', 'opt_out'),
                    (1, 7, now() - interval '5 years', 'analytics',  'opt_in'),
                    (1, 7, now() - interval '4 years', 'analytics',  'opt_out'),
                    (1, 7, now() - interval '5 years', NULL,         'restrict'),
                    (1, 7, now() - interval '1 year',  NULL,         'unrestrict'),
                    (2, 7, now() - interval '5 years', NULL,         'restrict'),
                    (2, 7, now() - interval '4 years', NULL,         'unrestrict'),
                    (1, 8, now() - interval '5 years', 'newsletter', 'opt_in'),
                    (3, NULL, now() - interval '4 years', NULL,      'erased'),
                    (4, NULL, now() - interval '1 year',  NULL,      'erased');
                INSERT INTO pgorm_personal.disclosed_educator (id, company_id, at, recipient, activity, categories) VALUES
                    (1, 7, now() - interval '5 years', 'hosting', 'newsletter', '{tenant_msg}'),
                    (1, 7, now() - interval '4 years', 'hosting', 'newsletter', '{tenant_msg}'),
                    (1, 7, now() - interval '1 year',  'hosting', 'newsletter', '{tenant_msg}'),
                    (1, 8, now() - interval '5 years', 'hosting', 'newsletter', '{tenant_msg}'),
                    (1, NULL, now() - interval '4 years', 'hosting', 'newsletter', '{global_event}');"
            )
            .await?;

            // Sweep only company 7 with batch = 3:
            //   4 expired choices in company 7 (seqs 3, 4, 7, 8) -> batch 1 deletes 3 (seqs 3, 4, 7), more = true;
            //   2 expired disclosures in company 7 -> batch 1 deletes both (2 < 3).
            let c7_batch1 = inventory.sweep_for(&db, &CompanyId(7), 3).await?;
            let c7_batch2 = inventory.sweep_for(&db, &CompanyId(7), 3).await?;

            let read_choices = "SELECT COALESCE(jsonb_agg(jsonb_build_array(id, company_id, activity, kind) ORDER BY seq), '[]') FROM pgorm_personal.choices_educator";
            let read_disclosures = "SELECT COALESCE(jsonb_agg(jsonb_build_array(id, company_id, recipient) ORDER BY seq), '[]') FROM pgorm_personal.disclosed_educator";
            let after_c7_choices: Value = db.query_one(read_choices, &[]).await?.get(0);
            let after_c7_disclosures: Value = db.query_one(read_disclosures, &[]).await?.get(0);

            let all_batch1 = inventory.sweep(&db, 1).await?;
            let all_batch2 = inventory.sweep(&db, 10).await?;
            let final_choices: Value = db.query_one(read_choices, &[]).await?.get(0);
            let final_disclosures: Value = db.query_one(read_disclosures, &[]).await?.get(0);

            Ok(EvidenceSwept {
                c7_batch1,
                c7_batch2,
                after_c7_choices,
                after_c7_disclosures,
                all_batch1,
                all_batch2,
                final_choices,
                final_disclosures,
            })
        }
        .await;
        produced.map_err(|e| e.to_string())
    }
    fn check(produced: Result<EvidenceSwept, String>) -> Result<(), String> {
        let e = produced?;
        same(
            "company 7 batch 1 (3 of 4 choices, 2 disclosures, more=true)",
            (
                e.c7_batch1.records.choices,
                e.c7_batch1.records.disclosures,
                e.c7_batch1.more,
            ),
            (3, 2, true),
        )?;
        same(
            "company 7 batch 2 (final 1 choice, 0 disclosures, more=false)",
            (
                e.c7_batch2.records.choices,
                e.c7_batch2.records.disclosures,
                e.c7_batch2.more,
            ),
            (1, 0, false),
        )?;
        same(
            "after company 7 sweep: active histories kept whole, company 8 and NULL untouched",
            e.after_c7_choices,
            json!([
                [1, 7, "newsletter", "opt_in"],
                [1, 7, "newsletter", "opt_out"],
                [1, 7, null, "restrict"],
                [1, 7, null, "unrestrict"],
                [1, 8, "newsletter", "opt_in"],
                [3, null, null, "erased"],
                [4, null, null, "erased"]
            ]),
        )?;
        same(
            "after company 7 sweep: recent c7 disclosure and c8/NULL disclosures kept",
            e.after_c7_disclosures,
            json!([[1, 7, "hosting"], [1, 8, "hosting"], [1, null, "hosting"]]),
        )?;
        same(
            "plain sweep batch 1 (batch=1 deletes 1 choice & 1 disclosure, more=true)",
            (
                e.all_batch1.records.choices,
                e.all_batch1.records.disclosures,
                e.all_batch1.more,
            ),
            (1, 1, true),
        )?;
        same(
            "plain sweep batch 2 drains remaining expired c8 and NULL records, more=false",
            (
                e.all_batch2.records.choices,
                e.all_batch2.records.disclosures,
                e.all_batch2.more,
            ),
            (1, 1, false),
        )?;
        same(
            "final choices: only active histories and recent erased entry remain",
            e.final_choices,
            json!([
                [1, 7, "newsletter", "opt_in"],
                [1, 7, "newsletter", "opt_out"],
                [1, 7, null, "restrict"],
                [1, 7, null, "unrestrict"],
                [4, null, null, "erased"]
            ]),
        )?;
        same(
            "final disclosures: only recent disclosure remains",
            e.final_disclosures,
            json!([[1, 7, "hosting"]]),
        )
    }
    let ctx = TestContext::new("personal_retention_evidence_sweep").await;
    let produced = run(&ctx).await;
    ctx.delete().await;
    check(produced)
}

// [spec:pgorm:sem:personal.sweep/test]    on a scoped inventory, `sweep_for` under one scope value reaches only scoped tables for that value (leaving other scope values and unscoped tables untouched), whereas plain `sweep` (and `sweep_for` under `Every`) reaches every scope and every unscoped table; SQL raises `22004`/`22023` on missing scope or unknown `every`
#[pgorm_macros::test]
async fn scoped_sweep_vs_sweep_for() -> Result<(), String> {
    struct Scoped {
        for_c7: SweepReport,
        after_c7: Value,
        plain_all: SweepReport,
        after_all: Value,
        null_scope_state: String,
        bad_every_state: String,
    }
    async fn run(ctx: &TestContext) -> Result<Scoped, String> {
        let produced: Result<Scoped, Error> = async {
            let inventory = scoped_retention_inventory();
            let db = migrated(
                ctx,
                &scoped_retention_tables(),
                &inventory.migration_file("m1"),
            )
            .await?;
            db.batch_execute(
                "INSERT INTO global_event VALUES
                    (1, 1, now() - interval '60 days', 'old global'),
                    (2, 1, now() - interval '5 days', 'fresh global');
                INSERT INTO tenant_msg VALUES
                    (10, 7, 1, now() - interval '60 days', 'old c7'),
                    (11, 7, 1, now() - interval '5 days', 'fresh c7'),
                    (12, 8, 1, now() - interval '60 days', 'old c8');",
            )
            .await?;

            let read = "SELECT jsonb_build_array(
                (SELECT COALESCE(jsonb_agg(jsonb_build_array(id, payload) ORDER BY id), '[]') FROM global_event),
                (SELECT COALESCE(jsonb_agg(jsonb_build_array(id, company_id, body) ORDER BY id), '[]') FROM tenant_msg)
            )";

            let for_c7 = inventory.sweep_for(&db, &CompanyId(7), 50).await?;
            let after_c7: Value = db.query_one(read, &[]).await?.get(0);

            // Plain `sweep` works on `Inventory<(), CompanyId>` without a context!
            let plain_all = inventory.sweep(&db, 50).await?;
            let after_all: Value = db.query_one(read, &[]).await?.get(0);

            let null_scope_state = sqlstate(
                db.query_one("SELECT pgorm_personal.sweep(10, NULL::bigint)", &[])
                    .await,
            );
            let bad_every_state = sqlstate(
                db.query_one(
                    "SELECT pgorm_personal.sweep(10, NULL::bigint, ARRAY['bogus']::text[])",
                    &[],
                )
                .await,
            );

            Ok(Scoped {
                for_c7,
                after_c7,
                plain_all,
                after_all,
                null_scope_state,
                bad_every_state,
            })
        }
        .await;
        produced.map_err(|e| e.to_string())
    }
    fn check(produced: Result<Scoped, String>) -> Result<(), String> {
        let s = produced?;
        same(
            "sweep_for(CompanyId(7)) sweeps only tenant_msg",
            s.for_c7
                .tables
                .iter()
                .map(|t| (t.table.as_str(), t.categories[0].rows))
                .collect::<Vec<_>>(),
            vec![("tenant_msg", 1)],
        )?;
        same(
            "after sweep_for(7): global_event and company 8 untouched",
            s.after_c7,
            json!([
                [[1, "old global"], [2, "fresh global"]],
                [[10, 7, null], [11, 7, "fresh c7"], [12, 8, "old c8"]]
            ]),
        )?;
        same(
            "plain sweep reaches both unscoped global_event and company 8 tenant_msg",
            s.plain_all
                .tables
                .iter()
                .map(|t| (t.table.as_str(), t.categories[0].rows))
                .collect::<Vec<_>>(),
            vec![("global_event", 1), ("tenant_msg", 1)],
        )?;
        same(
            "after plain sweep: only fresh rows remain",
            s.after_all,
            json!([
                [[2, "fresh global"]],
                [[10, 7, null], [11, 7, "fresh c7"], [12, 8, null]]
            ]),
        )?;
        same(
            "SQL NULL scope without every -> 22004",
            s.null_scope_state,
            "22004".to_owned(),
        )?;
        same(
            "SQL unknown every -> 22023",
            s.bad_every_state,
            "22023".to_owned(),
        )
    }
    let ctx = TestContext::new("personal_retention_scoped_sweep").await;
    let produced = run(&ctx).await;
    ctx.delete().await;
    check(produced)
}

// [spec:pgorm:req:personal.report/test]    `Inventory::report()` returns `InventoryReport` holding the classification scheme and its levels in rank order, each subject with label and home table, each recipient with kind and countries, each activity with purposes, recipients, gate, automated decisions, `when_restricted`, `processor`, subjects and categories, each personal and classified category with label, level, source, retention, erasure, hold, columns and carried gates (including derived consent gates), each hold with kept categories and evidence flag, evidence retention and hold, function security, scopes, and applied-regime facts (excluding unreachable declarations and unapplied regimes' facts); it serializes to JSON and displays as Markdown with one section per classification level in rank order then per activity
#[test]
fn inventory_report_covers_declarations_regimes_and_markdown() -> Result<(), String> {
    struct Reported {
        report: InventoryReport,
        json: Value,
        markdown: String,
        register: Register,
    }
    fn build() -> Reported {
        let scheme = ClassificationDef::new("sensitivity")
            .with_level("public", "Public")
            .with_level("confidential", "Confidential")
            .with_level("restricted", "Restricted");
        let confidential = scheme.level("confidential").expect("confidential level");
        let restricted = scheme.level("restricted").expect("restricted level");

        // Facts carry both `ledger` (applied) and `other` (unapplied -> stripped).
        let hosting = RecipientDef::new("hosting", RecipientKind::Processor, ["NO", "DE"])
            .with_label("Cloud hosting")
            .with_facts(
                RegimeFacts::new()
                    .with("ledger", r#"{"vetted":true}"#)
                    .with("other", r#"{"ignored":1}"#),
            );
        let analytics_vendor =
            RecipientDef::new("analytics_vendor", RecipientKind::ThirdParty, ["US"])
                .with_label("Analytics vendor")
                .with_facts(RegimeFacts::new().with("ledger", r#"{"vetted":false}"#));

        let core_ops = ActivityDef::new(
            "core_ops",
            ["delivering the service"],
            Gate::None,
            Vec::<String>::new(),
        )
        .with_label("Core operations")
        .with_recipient(hosting.clone())
        .with_when_restricted(WhenRestricted::Continue)
        .as_processor()
        .with_facts(RegimeFacts::new().with(
            "ledger",
            r#"{"basis":"Contract","entry":1,"reviewed":false}"#,
        ));

        let profiling = ActivityDef::new(
            "profiling",
            ["personalising recommendations"],
            Gate::OptIn,
            ["ranking suggestions"],
        )
        .with_label("Profiling")
        .with_recipient(hosting.clone())
        .with_recipient(analytics_vendor)
        .with_facts(
            RegimeFacts::new().with("ledger", r#"{"basis":"Consent","entry":2,"reviewed":true}"#),
        );

        let marketing = ActivityDef::new(
            "marketing",
            ["product announcements"],
            Gate::OptOut,
            Vec::<String>::new(),
        )
        .with_label("Marketing")
        .with_recipient(hosting)
        .with_facts(
            RegimeFacts::new().with("ledger", r#"{"basis":"Duty","entry":3,"reviewed":false}"#),
        );

        // Unreachable activity — never attached to any column in the inventory.
        let _unreachable = ActivityDef::new(
            "ghost_activity",
            ["never used"],
            Gate::None,
            Vec::<String>::new(),
        )
        .with_facts(
            RegimeFacts::new().with("ledger", r#"{"basis":"Duty","entry":99,"reviewed":false}"#),
        );

        let tax_hold = HoldDef::new("tax_records")
            .with_label("Tax records")
            .with_facts(RegimeFacts::new().with("ledger", r#"{"ground":"Law"}"#));
        let evidence_hold = HoldDef::new("consent_records")
            .with_label("Consent records")
            .with_facts(RegimeFacts::new().with("ledger", r#"{"ground":"Claims"}"#));

        let contact = CategoryDef::personal(
            "contact",
            [core_ops.clone()],
            Retain::UntilErasure,
            Erase::Null,
        )
        .with_label("Contact details")
        .with_level(confidential.clone())
        .with_facts(RegimeFacts::new().with("ledger", r#"{"sensitive":false}"#));

        let invoice = CategoryDef::personal(
            "invoice",
            [core_ops.clone()],
            Retain::For {
                period: Period::Years(6),
                from: Some("issued_at".to_owned()),
            },
            Erase::Replace("[erased]".into()),
        )
        .with_label("Invoice")
        .with_hold(tax_hold)
        .with_level(confidential.clone())
        .with_facts(RegimeFacts::new().with("ledger", r#"{"sensitive":false}"#));

        // Derived category served by `core_ops` (none), `profiling` (opt_in), and `marketing` (opt_out):
        // must carry `profiling` with `derived: true` and `marketing` with `derived: false`.
        let score = CategoryDef::personal(
            "engagement_score",
            [core_ops, profiling, marketing],
            Retain::For {
                period: Period::Days(180),
                from: Some("scored_at".to_owned()),
            },
            Erase::Null,
        )
        .with_label("Engagement score")
        .with_source(Source::Derived)
        .with_level(confidential)
        .with_facts(RegimeFacts::new().with("ledger", r#"{"sensitive":false}"#));

        let api_key = CategoryDef::classified("api_key", Retain::UntilDeleted, Erase::Null)
            .with_label("API key")
            .with_level(restricted);

        // Educator has a home table; student appears only on a non-home table (no home table).
        let educator_tbl = TableShape::new(
            table("educator"),
            vec![
                TableColumn::new("id", ColumnType::BigInteger.def().subject(educator())),
                TableColumn::new("company_id", ColumnType::BigInteger.def()),
                TableColumn::new("user_id", ColumnType::BigInteger.def()),
                TableColumn::new(
                    "name",
                    ColumnType::Text
                        .def()
                        .nullable()
                        .personal(contact, Link::Row),
                ),
                TableColumn::new(
                    "issued_at",
                    ColumnType::TimestampWithTimeZone.def().nullable(),
                ),
                TableColumn::new(
                    "invoice_ref",
                    ColumnType::Text
                        .def()
                        .nullable()
                        .personal(invoice, Link::Row),
                ),
            ],
        )
        .and_then(|s| s.with_primary_key(&["id"]))
        .and_then(|s| s.with_scope::<CompanyId>("company_id"))
        .and_then(|s| s.with_scope::<UserId>("user_id"))
        .expect("educator shape");

        let score_tbl = TableShape::new(
            table("student_score"),
            vec![
                TableColumn::new("id", ColumnType::Integer.def()),
                TableColumn::new("company_id", ColumnType::BigInteger.def()),
                TableColumn::new(
                    "student_id",
                    ColumnType::BigInteger.def().subject(student()),
                ),
                TableColumn::new(
                    "scored_at",
                    ColumnType::TimestampWithTimeZone.def().nullable(),
                ),
                TableColumn::new(
                    "score",
                    ColumnType::Text.def().nullable().personal(score, Link::Row),
                ),
                TableColumn::new(
                    "key_hash",
                    ColumnType::Text.def().nullable().classified(api_key),
                ),
            ],
        )
        .and_then(|s| s.with_primary_key(&["id"]))
        .and_then(|s| s.with_scope::<CompanyId>("company_id"))
        .expect("score shape");

        let inventory = Inventory::<(Ledger,), Member>::new()
            .shape(educator_tbl)
            .shape(score_tbl)
            .functions(FunctionSecurity::Definer)
            .evidence(Period::Years(3), evidence_hold)
            .build()
            .expect("report inventory builds");

        // Confirm `CompanyAdmin` covers `Member` (smoke check that `sweep_for` compiles too).
        let _ = CompanyAdmin {
            company: CompanyId(1),
            users: Every::new(),
        };

        let report = inventory.report();
        let json = serde_json::to_value(&report).expect("InventoryReport serializes");
        let markdown = report.to_string();
        let register = Register::of_inventory(&inventory, "Privacy Officer");
        Reported {
            report,
            json,
            markdown,
            register,
        }
    }
    fn check(
        Reported {
            report,
            json,
            markdown,
            register,
        }: Reported,
    ) -> Result<(), String> {
        let scheme = report
            .classification
            .as_ref()
            .ok_or("expected classification scheme")?;
        same(
            "classification scheme and rank order",
            (
                scheme.name.as_str(),
                scheme
                    .levels
                    .iter()
                    .map(|l| (l.name.as_str(), l.label.as_str(), l.rank))
                    .collect::<Vec<_>>(),
            ),
            (
                "sensitivity",
                vec![
                    ("public", "Public", 0),
                    ("confidential", "Confidential", 1),
                    ("restricted", "Restricted", 2),
                ],
            ),
        )?;

        same(
            "subjects",
            report
                .subjects
                .iter()
                .map(|s| {
                    (
                        s.name.as_str(),
                        s.label.as_str(),
                        s.home_table
                            .as_ref()
                            .map(|t| (t.schema.as_str(), t.table.as_str())),
                    )
                })
                .collect::<Vec<_>>(),
            vec![
                ("educator", "Educators", Some(("public", "educator"))),
                ("student", "student", None),
            ],
        )?;

        same(
            "recipients and stripped unapplied facts",
            report
                .recipients
                .iter()
                .map(|r| {
                    (
                        r.name(),
                        r.kind().as_str(),
                        r.countries().to_vec(),
                        r.facts().get("ledger").map(str::to_owned),
                        r.facts().get("other").map(str::to_owned),
                    )
                })
                .collect::<Vec<_>>(),
            vec![
                (
                    "analytics_vendor",
                    "third_party",
                    vec!["US".to_owned()],
                    Some(r#"{"vetted":false}"#.to_owned()),
                    None,
                ),
                (
                    "hosting",
                    "processor",
                    vec!["NO".to_owned(), "DE".to_owned()],
                    Some(r#"{"vetted":true}"#.to_owned()),
                    None,
                ),
            ],
        )?;

        same(
            "activities names (ghost_activity excluded)",
            report
                .activities
                .iter()
                .map(|a| a.name.as_str())
                .collect::<Vec<_>>(),
            vec!["core_ops", "marketing", "profiling"],
        )?;
        let core_ops = &report.activities[0];
        same(
            "core_ops details",
            (
                core_ops.gate,
                core_ops.when_restricted,
                core_ops.processor,
                core_ops.subjects.clone(),
                core_ops.categories.clone(),
            ),
            (
                Gate::None,
                WhenRestricted::Continue,
                true,
                vec!["educator".to_owned(), "student".to_owned()],
                vec![
                    "contact".to_owned(),
                    "engagement_score".to_owned(),
                    "invoice".to_owned(),
                ],
            ),
        )?;
        let profiling = &report.activities[2];
        same(
            "profiling details",
            (
                profiling.gate,
                profiling.automated_decisions.clone(),
                profiling.subjects.clone(),
                profiling.categories.clone(),
                profiling.recipients.clone(),
            ),
            (
                Gate::OptIn,
                vec!["ranking suggestions".to_owned()],
                vec!["student".to_owned()],
                vec!["engagement_score".to_owned()],
                vec!["analytics_vendor".to_owned(), "hosting".to_owned()],
            ),
        )?;

        let score = report
            .categories
            .iter()
            .find(|c| c.name == "engagement_score")
            .ok_or("missing engagement_score")?;
        same(
            "derived category carries opt_in as derived gate and opt_out as non-derived",
            (
                score.source.as_str(),
                score
                    .gates
                    .iter()
                    .map(|g| (g.activity.as_str(), g.gate, g.derived))
                    .collect::<Vec<_>>(),
                score
                    .columns
                    .iter()
                    .map(|c| (c.table.as_str(), c.column.as_str()))
                    .collect::<Vec<_>>(),
            ),
            (
                "derived",
                vec![
                    ("marketing", Gate::OptOut, false),
                    ("profiling", Gate::OptIn, true),
                ],
                vec![("student_score", "score")],
            ),
        )?;
        let api_key = report
            .categories
            .iter()
            .find(|c| c.name == "api_key")
            .ok_or("missing api_key")?;
        same(
            "classified category details",
            (
                api_key.personal,
                api_key.level.as_deref(),
                api_key.retain.clone(),
                api_key.gates.is_empty(),
                api_key.facts.is_empty(),
            ),
            (
                false,
                Some("restricted"),
                ReportRetention::UntilDeleted,
                true,
                true,
            ),
        )?;
        let inv = report
            .categories
            .iter()
            .find(|c| c.name == "invoice")
            .ok_or("missing invoice")?;
        same(
            "invoice retention, replacement and hold",
            (
                inv.retain.clone(),
                inv.erasure.as_str(),
                inv.replacement.as_deref(),
                inv.hold.as_deref(),
            ),
            (
                ReportRetention::For {
                    period: Period::Years(6),
                    from: Some("issued_at".to_owned()),
                },
                "replace",
                Some("'[erased]'"),
                Some("tax_records"),
            ),
        )?;

        same(
            "holds with kept categories and evidence flag",
            report
                .holds
                .iter()
                .map(|h| (h.name.as_str(), h.categories.clone(), h.evidence))
                .collect::<Vec<_>>(),
            vec![
                ("consent_records", vec![], true),
                ("tax_records", vec!["invoice".to_owned()], false),
            ],
        )?;
        same(
            "evidence, security, regimes",
            (
                report.evidence.retain,
                report.evidence.hold.as_str(),
                report.function_security,
                report.regimes.clone(),
            ),
            (
                Period::Years(3),
                "consent_records",
                FunctionSecurity::Definer,
                vec!["ledger".to_owned()],
            ),
        )?;
        same(
            "scopes in name order with scoped tables",
            report
                .scopes
                .iter()
                .map(|s| {
                    (
                        s.name.as_str(),
                        s.parameter.as_str(),
                        s.tables
                            .iter()
                            .map(|t| (t.table.as_str(), t.column.as_str()))
                            .collect::<Vec<_>>(),
                    )
                })
                .collect::<Vec<_>>(),
            vec![
                (
                    "CompanyId",
                    "company_id",
                    vec![("educator", "company_id"), ("student_score", "company_id")],
                ),
                ("UserId", "user_id", vec![("educator", "user_id")]),
            ],
        )?;

        same(
            "JSON fields",
            (
                json["function_security"].clone(),
                json["evidence"]["retain"].clone(),
                json["classification"]["levels"][2]["name"].clone(),
                json["regimes"].clone(),
                json["recipients"][1]["facts"]["ledger"]["vetted"].clone(),
            ),
            (
                json!("definer"),
                json!("3 years"),
                json!("restricted"),
                json!(["ledger"]),
                json!(true),
            ),
        )?;

        let pos_public = markdown.find("### Public (`public`, rank 0)");
        let pos_conf = markdown.find("### Confidential (`confidential`, rank 1)");
        let pos_rest = markdown.find("### Restricted (`restricted`, rank 2)");
        let pos_acts = markdown.find("## Activities");
        let pos_core = markdown.find("### Core operations (`core_ops`)");
        let pos_prof = markdown.find("### Profiling (`profiling`)");
        same(
            "Markdown section ordering: Public < Confidential < Restricted < Activities < Core < Profiling",
            matches!(
                (pos_public, pos_conf, pos_rest, pos_acts, pos_core, pos_prof),
                (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f))
                    if a < b && b < c && c < d && d < e && e < f
            ),
            true,
        )?;
        same(
            "Markdown includes empty level note, derived gate marker, and regime facts",
            (
                markdown.contains("No categories at this level."),
                markdown.contains("`profiling` (opt_in, derived)"),
                markdown
                    .contains("`ledger`: `{\"basis\":\"Consent\",\"entry\":2,\"reviewed\":true}`"),
                markdown.contains("ghost_activity"),
            ),
            (true, true, true, false),
        )?;
        same(
            "regime Register matches activity count",
            register.entries.len(),
            3,
        )
    }
    check(build())
}
