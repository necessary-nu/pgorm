#![cfg(feature = "with-json")]
//! Recording and inspecting a subject's choices (`opt_out`, `opt_in`,
//! `choice(statement, by)` and their `_for` forms) and the evidence
//! retention that keeps choices and disclosures append-only past an
//! erasure that ends prior choices.

use pgorm::{
    Connection, DatabaseConnection, Error, Every, Transact,
    personal::{
        ChoiceKind, ChoiceReport, ErasureReport, FunctionSecurity, Inventory, LayerSource, Period,
        PersonalError, PseudonymKey, SubjectExport, SubjectValue,
    },
};
use pgorm_guide_support::privacy::{
    bakery_inventory, create_schema,
    declared::{BakeryId, CustomerId, Newsletter, Orders},
    inventory, seed,
};
use serde_json::{Value, json};

use crate::common::TestContext;
use crate::personal_declare_tests::same;

async fn setup_privacy(ctx: &TestContext, sql: &str) -> Result<DatabaseConnection, Error> {
    let db = ctx.db.get().await?;
    create_schema(&db).await?;
    seed(&db).await?;
    db.batch_execute(sql).await?;
    Ok(db)
}

fn sqlstate(result: Result<Value, Error>) -> String {
    match result {
        Err(Error::Postgres(error)) => error
            .code()
            .map(|code| code.code().to_owned())
            .unwrap_or_else(|| error.to_string()),
        Err(error) => error.to_string(),
        Ok(value) => format!("ok: {value}"),
    }
}

async fn query_json(
    db: &DatabaseConnection,
    sql: &str,
    params: &[&(dyn pgorm_driver::types::ToSql + Sync)],
) -> Result<Value, Error> {
    Ok(db.query_one(sql, params).await?.get(0))
}

async fn choice_count(db: &DatabaseConnection) -> Result<i64, Error> {
    Ok(db
        .query_one("SELECT count(*) FROM pgorm_personal.choices_customer", &[])
        .await?
        .get(0))
}

async fn index_definition(db: &DatabaseConnection, index: &str) -> Result<Option<String>, Error> {
    let row = db
        .query_opt(
            "SELECT indexdef FROM pg_indexes WHERE schemaname = 'pgorm_personal' AND indexname = \
             $1",
            &[&index],
        )
        .await?;
    Ok(row.map(|row| row.get(0)))
}

// [spec:pgorm:req:personal.choices/test]    `opt_in` and `opt_out` append entries to `choices_<subject>` without updating earlier rows, `choice(statement, by)` records the statement and who made it, `ChoiceReport` holds the recorded entry (with time and sequence) and both declared and disclosed recipients for that activity alone, `Debug` masks personal values while serialization writes them, and the latest-choice index covers `(id, activity, seq)`
#[pgorm_macros::test]
async fn choices_append_entries_and_report_recipients() -> Result<(), String> {
    struct Recorded {
        digest: String,
        view_debug: String,
        consented: ChoiceReport,
        withdrawn: ChoiceReport,
        reopted: ChoiceReport,
        exported: SubjectExport,
        index: Option<String>,
    }
    async fn run(ctx: &TestContext) -> Result<Recorded, String> {
        let produced: Result<Recorded, Error> = async {
            let inv = inventory();
            let db = setup_privacy(ctx, inv.migration_file("m1").text()).await?;
            let kim = CustomerId(1);
            // Two disclosures under `newsletter` to `mailer`, and one under `orders` to `hosting`
            // (which must not appear in a `newsletter` ChoiceReport's disclosed list).
            db.batch_execute(
                "INSERT INTO pgorm_personal.disclosed_customer \
                   (id, recipient, activity, categories, source, authority) VALUES \
                 (1, 'mailer', 'newsletter', ARRAY['email'], 'campaign', 'consent'), \
                 (1, 'mailer', 'newsletter', ARRAY['email', 'contact'], 'digest', 'consent'), \
                 (1, 'hosting', 'orders', ARRAY['email'], 'checkout', 'contract')",
            )
            .await?;
            let view = inv.choice("privacy-2026-12", "kim@example.com");
            let view_debug = format!("{view:?}");
            let consented = view.opt_in(&db, &kim, Newsletter).await?;
            let withdrawn = inv
                .choice(Some("privacy-2027-01"), None)
                .opt_out(&db, &kim, Newsletter)
                .await?;
            // Activity named by string (runtime shape ergonomics).
            let reopted = inv.opt_in(&db, &kim, "newsletter").await?;
            let exported = inv.export(&db, &kim).await?;
            let index = index_definition(&db, "choices_customer_latest").await?;
            Ok(Recorded {
                digest: inv.digest(),
                view_debug,
                consented,
                withdrawn,
                reopted,
                exported,
                index,
            })
        }
        .await;
        produced.map_err(|error| error.to_string())
    }
    fn recorded(produced: Result<Recorded, String>) -> Result<(), String> {
        let Recorded {
            digest,
            view_debug,
            consented,
            withdrawn,
            reopted,
            exported,
            index,
        } = produced?;
        same("the digest", consented.digest.clone(), digest.clone())?;
        same(
            "the subject",
            (
                consented.subject.name.as_str(),
                consented.subject.label.as_str(),
                consented.subject.id.clone(),
            ),
            ("customer", "Customers", json!(1)),
        )?;
        same(
            "the consented entry",
            (
                consented.entry.activity.as_deref(),
                consented.entry.kind,
                consented.entry.statement.as_deref(),
                consented.entry.by.as_deref(),
                consented.entry.scopes.is_empty(),
            ),
            (
                Some("newsletter"),
                ChoiceKind::OptIn,
                Some("privacy-2026-12"),
                Some("kim@example.com"),
                true,
            ),
        )?;
        same(
            "the withdrawn entry",
            (
                withdrawn.entry.seq > consented.entry.seq,
                withdrawn.entry.at >= consented.entry.at,
                withdrawn.entry.activity.as_deref(),
                withdrawn.entry.kind,
                withdrawn.entry.statement.as_deref(),
                withdrawn.entry.by.as_deref(),
            ),
            (
                true,
                true,
                Some("newsletter"),
                ChoiceKind::OptOut,
                Some("privacy-2027-01"),
                None,
            ),
        )?;
        same(
            "the string-named opt_in entry",
            (
                reopted.entry.seq > withdrawn.entry.seq,
                reopted.entry.activity.as_deref(),
                reopted.entry.kind,
                reopted.entry.statement.as_deref(),
                reopted.entry.by.as_deref(),
            ),
            (true, Some("newsletter"), ChoiceKind::OptIn, None, None),
        )?;
        same(
            "declared recipients for newsletter",
            withdrawn
                .recipients
                .declared
                .iter()
                .map(|r| {
                    (
                        r.name(),
                        r.countries().iter().map(String::as_str).collect::<Vec<_>>(),
                    )
                })
                .collect::<Vec<_>>(),
            vec![("hosting", vec!["NO"]), ("mailer", vec!["IE"])],
        )?;
        same(
            "disclosed recipients for newsletter only",
            withdrawn
                .recipients
                .disclosed
                .iter()
                .map(|d| (d.recipient.as_str(), d.times.len(), d.categories.clone()))
                .collect::<Vec<_>>(),
            vec![("mailer", 2, vec!["email".to_owned(), "contact".to_owned()])],
        )?;
        let report_debug = format!("{consented:?}");
        same(
            "Debug masks by and subject id",
            (
                view_debug.contains("kim@example.com"),
                view_debug.contains("<personal>"),
                report_debug.contains("kim@example.com"),
                report_debug.contains("<personal>"),
            ),
            (false, true, false, true),
        )?;
        let serialized = serde_json::to_value(&consented).map_err(|e| e.to_string())?;
        same(
            "Serialize writes personal values",
            (
                serialized["subject"]["id"].clone(),
                serialized["entry"]["by"].clone(),
                serialized["entry"]["statement"].clone(),
            ),
            (json!(1), json!("kim@example.com"), json!("privacy-2026-12")),
        )?;
        same(
            "append-only history kept whole in export",
            exported.choices,
            vec![consented.entry, withdrawn.entry, reopted.entry],
        )?;
        let index = index.unwrap_or_default();
        same(
            "the latest-choice index",
            index.contains("(id, activity, seq)"),
            true,
        )
    }
    let ctx = TestContext::new("personal_choices_record").await;
    let produced = run(&ctx).await;
    ctx.delete().await;
    recorded(produced)
}

// [spec:pgorm:req:personal.choices/test]    calling `opt_out` or `opt_in` for an ungated activity (`gate = none`) refuses with `PersonalError::Ungated` before anything is sent, unknown activity or subject refuse before anything is sent, a drifted or missing layer refuses with `PersonalError::Drift`, direct SQL calls reject null/unknown/ungated inputs, and a rolled-back transaction leaves no entry
#[pgorm_macros::test]
async fn choices_refuse_ungated_unknown_and_drifted_before_writing() -> Result<(), String> {
    struct Refusals {
        ungated_out: Result<ChoiceReport, Error>,
        ungated_in: Result<ChoiceReport, Error>,
        ungated_attributed: Result<ChoiceReport, Error>,
        unknown_activity: Result<ChoiceReport, Error>,
        unknown_subject: Result<ChoiceReport, Error>,
        after_local_refusals: i64,
        rolled_back: i64,
        sql_null_id: String,
        sql_null_activity: String,
        sql_unknown_activity: String,
        sql_ungated_activity: String,
        drifted: Result<ChoiceReport, Error>,
        after_drift: i64,
        missing: Result<ChoiceReport, Error>,
        digest: String,
    }
    async fn run(ctx: &TestContext) -> Result<Refusals, String> {
        let produced: Result<Refusals, Error> = async {
            let inv = inventory();
            let mut db = setup_privacy(ctx, inv.migration_file("m1").text()).await?;
            let kim = CustomerId(1);
            let ungated_out = inv.opt_out(&db, &kim, Orders).await;
            let ungated_in = inv.opt_in(&db, &kim, Orders).await;
            let ungated_attributed = inv.choice("v1", "kim").opt_out(&db, &kim, Orders).await;
            let unknown_activity = inv.opt_out(&db, &kim, "nonexistent").await;
            let unknown_subject = inv
                .opt_out(&db, &SubjectValue::new("stranger", 1_i64), Newsletter)
                .await;
            let after_local_refusals = choice_count(&db).await?;

            // A choice inside a rolled-back transaction leaves no entry.
            let _: Result<(), pgorm::TransactionError<Error>> = db
                .transaction(async |tx| {
                    inv.opt_in(&*tx, &kim, Newsletter).await?;
                    Err(Error::Custom("abort".to_owned()))
                })
                .await;
            let rolled_back = choice_count(&db).await?;

            // Direct SQL function checks (psql callers).
            let sql_null_id = sqlstate(
                query_json(
                    &db,
                    "SELECT pgorm_personal.opt_out_customer(NULL::bigint, 'newsletter')",
                    &[],
                )
                .await,
            );
            let sql_null_activity = sqlstate(
                query_json(
                    &db,
                    "SELECT pgorm_personal.opt_out_customer($1, NULL::text)",
                    &[&1_i64],
                )
                .await,
            );
            let sql_unknown_activity = sqlstate(
                query_json(
                    &db,
                    "SELECT pgorm_personal.opt_out_customer($1, 'nonexistent')",
                    &[&1_i64],
                )
                .await,
            );
            let sql_ungated_activity = sqlstate(
                query_json(
                    &db,
                    "SELECT pgorm_personal.opt_out_customer($1, 'orders')",
                    &[&1_i64],
                )
                .await,
            );

            // Drifted digest refuses without inserting.
            db.batch_execute("UPDATE pgorm_personal.layer SET digest = 'stale'")
                .await?;
            let drifted = inv.opt_in(&db, &kim, Newsletter).await;
            let after_drift = choice_count(&db).await?;

            // Missing layer refuses with Drift { frozen: None }.
            db.batch_execute("DROP SCHEMA pgorm_personal CASCADE")
                .await?;
            let missing = inv.opt_out(&db, &kim, Newsletter).await;

            Ok(Refusals {
                ungated_out,
                ungated_in,
                ungated_attributed,
                unknown_activity,
                unknown_subject,
                after_local_refusals,
                rolled_back,
                sql_null_id,
                sql_null_activity,
                sql_unknown_activity,
                sql_ungated_activity,
                drifted,
                after_drift,
                missing,
                digest: inv.digest(),
            })
        }
        .await;
        produced.map_err(|error| error.to_string())
    }
    fn refused(produced: Result<Refusals, String>) -> Result<(), String> {
        let Refusals {
            ungated_out,
            ungated_in,
            ungated_attributed,
            unknown_activity,
            unknown_subject,
            after_local_refusals,
            rolled_back,
            sql_null_id,
            sql_null_activity,
            sql_unknown_activity,
            sql_ungated_activity,
            drifted,
            after_drift,
            missing,
            digest,
        } = produced?;
        let ungated = |res: Result<ChoiceReport, Error>| match res {
            Err(Error::Personal(PersonalError::Ungated { activity })) => Ok(activity),
            other => Err(format!("expected Ungated, got {other:?}")),
        };
        same(
            "opt_out on ungated",
            ungated(ungated_out)?.as_str(),
            "orders",
        )?;
        same("opt_in on ungated", ungated(ungated_in)?.as_str(), "orders")?;
        same(
            "attributed opt_out on ungated",
            ungated(ungated_attributed)?.as_str(),
            "orders",
        )?;
        match unknown_activity {
            Err(Error::Personal(PersonalError::UnknownActivity { activity })) => {
                same("unknown activity", activity.as_str(), "nonexistent")?;
            }
            other => return Err(format!("expected UnknownActivity, got {other:?}")),
        }
        match unknown_subject {
            Err(Error::Personal(PersonalError::UnknownSubject { subject })) => {
                same("unknown subject", subject.as_str(), "stranger")?;
            }
            other => return Err(format!("expected UnknownSubject, got {other:?}")),
        }
        same(
            "nothing inserted on local refusals",
            after_local_refusals,
            0,
        )?;
        same("nothing left after rollback", rolled_back, 0)?;
        same(
            "direct SQL checks",
            (
                sql_null_id.as_str(),
                sql_null_activity.as_str(),
                sql_unknown_activity.as_str(),
                sql_ungated_activity.as_str(),
            ),
            ("22004", "22004", "22023", "22023"),
        )?;
        match drifted {
            Err(Error::Personal(PersonalError::Drift {
                from,
                frozen,
                current,
            })) => {
                same(
                    "drifted digest",
                    (from, frozen, current),
                    (
                        LayerSource::Database,
                        Some("stale".to_owned()),
                        digest.clone(),
                    ),
                )?;
            }
            other => return Err(format!("expected Drift, got {other:?}")),
        }
        same("nothing inserted on drift", after_drift, 0)?;
        match missing {
            Err(Error::Personal(PersonalError::Drift {
                from,
                frozen,
                current,
            })) => same(
                "missing layer",
                (from, frozen, current),
                (LayerSource::Database, None, digest),
            ),
            other => Err(format!("expected Drift for missing layer, got {other:?}")),
        }
    }
    let ctx = TestContext::new("personal_choices_refusals").await;
    let produced = run(&ctx).await;
    ctx.delete().await;
    refused(produced)
}

// [spec:pgorm:req:personal.choices/test]    scoped `opt_in_for` and `opt_out_for` (and `choice(..)`'s `_for` forms) record the context's scope values (`NULL` for `Every`), isolate disclosures to the call's scope values, refuse a `NULL` scope not in `every` with `22004` and an unknown scope in `every` with `22023`, and build the latest-choice index over `(id, <scopes>, activity, seq)`
// [spec:pgorm:req:personal.calls-for/test]    `opt_in_for` and `opt_out_for` pass the context's scope values and `Every<S>` under `every`
#[pgorm_macros::test]
async fn scoped_choices_record_scope_values_and_isolate_disclosures() -> Result<(), String> {
    struct Scoped {
        sunrise: ChoiceReport,
        moonlight: ChoiceReport,
        every: ChoiceReport,
        sunrise_export: SubjectExport,
        moonlight_export: SubjectExport,
        every_export: SubjectExport,
        null_scope_sql: String,
        bad_every_sql: String,
        index: Option<String>,
    }
    async fn run(ctx: &TestContext) -> Result<Scoped, String> {
        let produced: Result<Scoped, Error> = async {
            let inv = bakery_inventory();
            let db = setup_privacy(ctx, inv.migration_file("m1").text()).await?;
            let kim = CustomerId(1);
            db.batch_execute(
                "INSERT INTO pgorm_personal.disclosed_customer \
                   (id, bakery_id, recipient, activity, categories, source, authority) VALUES \
                 (1, 1, 'mailer', 'newsletter', ARRAY['email'], 'sunrise-send', 'consent'), \
                 (1, 2, 'hosting', 'newsletter', ARRAY['email'], 'moonlight-send', 'consent')",
            )
            .await?;
            let sunrise = inv
                .choice("v2-sunrise", "kim")
                .opt_in_for(&db, &BakeryId(1), &kim, Newsletter)
                .await?;
            let moonlight = inv
                .opt_out_for(&db, &BakeryId(2), &kim, Newsletter)
                .await?;
            let every = inv
                .choice("v2-platform", "admin")
                .opt_out_for(&db, &Every::<BakeryId>::new(), &kim, Newsletter)
                .await?;
            let sunrise_export = inv.export_for(&db, &BakeryId(1), &kim).await?;
            let moonlight_export = inv.export_for(&db, &BakeryId(2), &kim).await?;
            let every_export = inv.export_for(&db, &Every::<BakeryId>::new(), &kim).await?;
            let null_scope_sql = sqlstate(
                query_json(
                    &db,
                    "SELECT pgorm_personal.opt_out_customer(1, 'newsletter', NULL::bigint, '{}'::text[])",
                    &[],
                )
                .await,
            );
            let bad_every_sql = sqlstate(
                query_json(
                    &db,
                    "SELECT pgorm_personal.opt_out_customer(1, 'newsletter', NULL::bigint, ARRAY['nope'])",
                    &[],
                )
                .await,
            );
            let index = index_definition(&db, "choices_customer_latest").await?;
            Ok(Scoped {
                sunrise,
                moonlight,
                every,
                sunrise_export,
                moonlight_export,
                every_export,
                null_scope_sql,
                bad_every_sql,
                index,
            })
        }
        .await;
        produced.map_err(|error| error.to_string())
    }
    fn verified(produced: Result<Scoped, String>) -> Result<(), String> {
        let Scoped {
            sunrise,
            moonlight,
            every,
            sunrise_export,
            moonlight_export,
            every_export,
            null_scope_sql,
            bad_every_sql,
            index,
        } = produced?;
        same(
            "recorded scope values",
            (
                sunrise.entry.scopes.get("bakery_id").cloned(),
                moonlight.entry.scopes.get("bakery_id").cloned(),
                every.entry.scopes.get("bakery_id").cloned(),
            ),
            (Some(json!(1)), Some(json!(2)), Some(Value::Null)),
        )?;
        let disclosed_names = |report: &ChoiceReport| {
            report
                .recipients
                .disclosed
                .iter()
                .map(|d| d.recipient.clone())
                .collect::<Vec<_>>()
        };
        same(
            "disclosures scoped per bakery",
            (
                disclosed_names(&sunrise),
                disclosed_names(&moonlight),
                disclosed_names(&every),
            ),
            (
                vec!["mailer".to_owned()],
                vec!["hosting".to_owned()],
                vec!["mailer".to_owned(), "hosting".to_owned()],
            ),
        )?;
        same(
            "exports see only their own scope's choices",
            (
                sunrise_export.choices,
                moonlight_export.choices,
                every_export.choices.len(),
            ),
            (vec![sunrise.entry], vec![moonlight.entry], 3),
        )?;
        same(
            "direct SQL scope checks",
            (null_scope_sql.as_str(), bad_every_sql.as_str()),
            ("22004", "22023"),
        )?;
        let index = index.unwrap_or_default();
        same(
            "scoped latest-choice index",
            index.contains("(id, bakery_id, activity, seq)"),
            true,
        )
    }
    let ctx = TestContext::new("personal_choices_scoped").await;
    let produced = run(&ctx).await;
    ctx.delete().await;
    verified(produced)
}

// [spec:pgorm:req:personal.evidence/test]    an inventory naming no evidence retention is refused by `build()`, and one naming it exposes the period and hold; erasing a subject never deletes their choices or disclosure records, appends an `erased` entry that ends every prior choice under those scope values while keeping the full history and disclosures in the export, reports the kept records, hold and period end in `ErasureReport::records`, and lets a later choice start fresh after the erasure without affecting another scope's choices
#[pgorm_macros::test]
async fn evidence_keeps_history_and_ends_prior_choices() -> Result<(), String> {
    struct EvidenceOutcome {
        missing_evidence_refused: bool,
        evidence_period: Period,
        evidence_hold: String,
        erasure: ErasureReport,
        after_erase_export: SubjectExport,
        effective_after_erase: Option<String>,
        effective_after_reopt: Option<String>,
        final_export: SubjectExport,
        scoped_bakery1_after_erase: Option<String>,
        scoped_bakery2_after_erase: Option<String>,
        scoped_every_choices: Vec<(Option<i64>, ChoiceKind)>,
    }
    async fn effective_choice(
        db: &DatabaseConnection,
        id: i64,
        activity: &str,
        bakery_id: Option<i64>,
    ) -> Result<Option<String>, Error> {
        let row = match bakery_id {
            None => {
                db.query_opt(
                    "WITH erased AS ( \
                       SELECT COALESCE(max(seq), 0) AS seq \
                         FROM pgorm_personal.choices_customer \
                        WHERE id = $1 AND kind = 'erased' \
                     ) \
                     SELECT c.kind FROM pgorm_personal.choices_customer AS c, erased \
                      WHERE c.id = $1 AND c.activity = $2 AND c.seq > erased.seq \
                      ORDER BY c.seq DESC LIMIT 1",
                    &[&id, &activity],
                )
                .await?
            }
            Some(bakery) => {
                db.query_opt(
                    "WITH erased AS ( \
                       SELECT COALESCE(max(seq), 0) AS seq \
                         FROM pgorm_personal.choices_customer \
                        WHERE id = $1 AND bakery_id = $3 AND kind = 'erased' \
                     ) \
                     SELECT c.kind FROM pgorm_personal.choices_customer AS c, erased \
                      WHERE c.id = $1 AND c.bakery_id = $3 AND c.activity = $2 AND c.seq > erased.seq \
                      ORDER BY c.seq DESC LIMIT 1",
                    &[&id, &activity, &bakery],
                )
                .await?
            }
        };
        Ok(row.map(|row| row.get(0)))
    }
    async fn run(ctx: &TestContext) -> Result<EvidenceOutcome, String> {
        let missing_evidence_refused = matches!(
            Inventory::<()>::new()
                .functions(FunctionSecurity::Invoker)
                .build(),
            Err(Error::Personal(PersonalError::Declaration(ref refusals)))
                if refusals.iter().any(|r| r.contains("evidence retention"))
        );
        let produced: Result<EvidenceOutcome, Error> = async {
            let inv = inventory();
            let db = setup_privacy(ctx, inv.migration_file("m1").text()).await?;
            let kim = CustomerId(1);
            inv.choice("v1", "kim@example.com")
                .opt_in(&db, &kim, Newsletter)
                .await?;
            inv.opt_out(&db, &kim, Newsletter).await?;
            inv.choice("v2", "kim@example.com")
                .opt_in(&db, &kim, Newsletter)
                .await?;
            db.batch_execute(
                "INSERT INTO pgorm_personal.disclosed_customer \
                   (id, recipient, activity, categories, source, authority) VALUES \
                 (1, 'mailer', 'newsletter', ARRAY['email'], 'campaign', 'consent')",
            )
            .await?;

            let key = PseudonymKey::new([9; 32])?;
            let erasure = inv.key(&key).erase(&db, &kim).await?;
            let after_erase_export = inv.export(&db, &kim).await?;
            let effective_after_erase = effective_choice(&db, 1, "newsletter", None).await?;

            // A later choice starts fresh after the `erased` entry.
            inv.choice("v3", "kim-again")
                .opt_in(&db, &kim, Newsletter)
                .await?;
            let effective_after_reopt = effective_choice(&db, 1, "newsletter", None).await?;
            let final_export = inv.export(&db, &kim).await?;

            // Scoped erasure under Bakery 1 ends Bakery 1's choices but not Bakery 2's.
            db.batch_execute("DROP SCHEMA pgorm_personal CASCADE")
                .await?;
            let scoped = bakery_inventory();
            db.batch_execute(scoped.migration_file("m2").text()).await?;
            scoped
                .opt_in_for(&db, &BakeryId(1), &CustomerId(2), Newsletter)
                .await?;
            scoped
                .opt_in_for(&db, &BakeryId(2), &CustomerId(2), Newsletter)
                .await?;
            scoped
                .key(&key)
                .erase_for(&db, &BakeryId(1), &CustomerId(2))
                .await?;
            let scoped_bakery1_after_erase =
                effective_choice(&db, 2, "newsletter", Some(1)).await?;
            let scoped_bakery2_after_erase =
                effective_choice(&db, 2, "newsletter", Some(2)).await?;
            let scoped_every = scoped
                .export_for(&db, &Every::<BakeryId>::new(), &CustomerId(2))
                .await?;
            let scoped_every_choices = scoped_every
                .choices
                .iter()
                .map(|c| (c.scopes.get("bakery_id").and_then(Value::as_i64), c.kind))
                .collect();

            Ok(EvidenceOutcome {
                missing_evidence_refused,
                evidence_period: inv.evidence().retain(),
                evidence_hold: inv.evidence().hold().name().to_owned(),
                erasure,
                after_erase_export,
                effective_after_erase,
                effective_after_reopt,
                final_export,
                scoped_bakery1_after_erase,
                scoped_bakery2_after_erase,
                scoped_every_choices,
            })
        }
        .await;
        produced.map_err(|error| error.to_string())
    }
    fn verified(produced: Result<EvidenceOutcome, String>) -> Result<(), String> {
        let EvidenceOutcome {
            missing_evidence_refused,
            evidence_period,
            evidence_hold,
            erasure,
            after_erase_export,
            effective_after_erase,
            effective_after_reopt,
            final_export,
            scoped_bakery1_after_erase,
            scoped_bakery2_after_erase,
            scoped_every_choices,
        } = produced?;
        same("missing evidence refused", missing_evidence_refused, true)?;
        same(
            "declared evidence",
            (evidence_period, evidence_hold.as_str()),
            (Period::Years(3), "consent_records"),
        )?;
        same(
            "erasure reports kept records and hold",
            (
                erasure.records.hold.as_str(),
                erasure.records.choices,
                erasure.records.disclosures,
            ),
            ("consent_records", 4, 1),
        )?;
        let erased_entry = after_erase_export
            .choices
            .last()
            .ok_or_else(|| "missing erased entry".to_owned())?;
        let duration_secs = (erasure.records.until - erased_entry.at).as_secs();
        // 3 calendar years is ~94,608,000 to 94,694,400 seconds.
        same(
            "evidence until is ~3 years past erasure",
            (94_500_000..=94_800_000).contains(&duration_secs),
            true,
        )?;
        same(
            "pre-erasure choices and erased entry preserved in export",
            after_erase_export
                .choices
                .iter()
                .map(|c| (c.kind, c.statement.as_deref()))
                .collect::<Vec<_>>(),
            vec![
                (ChoiceKind::OptIn, Some("v1")),
                (ChoiceKind::OptOut, None),
                (ChoiceKind::OptIn, Some("v2")),
                (ChoiceKind::Erased, None),
            ],
        )?;
        same(
            "disclosures preserved past erasure",
            after_erase_export.disclosures.len(),
            1,
        )?;
        same("erasure ends prior consent", effective_after_erase, None)?;
        same(
            "later consent starts fresh after erasure",
            effective_after_reopt.as_deref(),
            Some("opt_in"),
        )?;
        same(
            "full history across erasure kept intact",
            final_export
                .choices
                .iter()
                .map(|c| c.kind)
                .collect::<Vec<_>>(),
            vec![
                ChoiceKind::OptIn,
                ChoiceKind::OptOut,
                ChoiceKind::OptIn,
                ChoiceKind::Erased,
                ChoiceKind::OptIn,
            ],
        )?;
        same(
            "scoped erasure ends only bakery 1's consent",
            (
                scoped_bakery1_after_erase.as_deref(),
                scoped_bakery2_after_erase.as_deref(),
            ),
            (None, Some("opt_in")),
        )?;
        same(
            "scoped history keeps both bakeries' records",
            scoped_every_choices,
            vec![
                (Some(1), ChoiceKind::OptIn),
                (Some(2), ChoiceKind::OptIn),
                (Some(1), ChoiceKind::Erased),
            ],
        )
    }
    let ctx = TestContext::new("personal_choices_evidence").await;
    let produced = run(&ctx).await;
    ctx.delete().await;
    verified(produced)
}
