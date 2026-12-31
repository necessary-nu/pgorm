use std::sync::{Arc, Mutex};

use pgorm::{
    ActiveModel, Column, Connection, Entity, Error, QueryFilter, Transact, connect_read_only,
    metric::{
        BudgetViolationKind, BudgetedConnection, BudgetedPool, InstrumentedPool, NPlusOneDetector,
        QueryBudget,
    },
    set, sql,
};
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

use crate::common::{
    TestContext,
    bakery_chain::{bakery, create_bakery_table},
};

fn check_eq<T: PartialEq + std::fmt::Debug>(
    label: &str,
    actual: T,
    expected: T,
) -> Result<(), String> {
    if actual != expected {
        return Err(format!("{label}: expected {expected:?}, got {actual:?}"));
    }
    Ok(())
}

// [spec:pgorm:def:n-plus-one.budget/test]
// [spec:pgorm:sem:n-plus-one.budget.enforcement/test]
#[pgorm_macros::test]
async fn budget_error_refuses_before_server_preserves_tx() -> Result<(), String> {
    struct Observed {
        repeated_kind: BudgetViolationKind,
        repeated_observed: usize,
        repeated_limit: usize,
        repeated_has_fp: bool,
        repeated_leaked_secret: bool,
        post_refusal_count: u64,
        total_kind: BudgetViolationKind,
        total_observed: usize,
        total_limit: usize,
        report_total: usize,
        report_violations: usize,
    }

    async fn produce() -> Result<Observed, String> {
        async {
            let ctx = TestContext::new("n_plus_one_budget_error_tx").await;
            let raw_conn = ctx.db.get().await?;
            create_bakery_table(&raw_conn).await?;

            for name in ["Alpha", "Beta", "Gamma"] {
                bakery::ActiveModel {
                    name: set(name),
                    profit_margin: set(1.5),
                    ..Default::default()
                }
                .insert(&raw_conn)
                .await?;
            }

            let budget = QueryBudget::error(Some(4), Some(2));
            let mut conn = BudgetedConnection::new(raw_conn, budget.clone());

            let (
                repeated_kind,
                repeated_observed,
                repeated_limit,
                repeated_has_fp,
                repeated_leaked_secret,
                post_refusal_count,
            ) = conn
                .transaction::<_, Error, _>(async |txn| {
                    let _ = bakery::Entity::find()
                        .filter(bakery::Column::Name.eq("Alpha"))
                        .all(&*txn)
                        .await?;
                    let _ = bakery::Entity::find()
                        .filter(bakery::Column::Name.eq("Beta"))
                        .all(&*txn)
                        .await?;

                    let refused = bakery::Entity::find()
                        .filter(bakery::Column::Name.eq("SUPER_SECRET_PERSONAL_NAME"))
                        .all(&*txn)
                        .await;
                    let violation = match refused {
                        Err(Error::QueryBudgetExceeded(v)) => *v,
                        other => {
                            return Err(Error::Custom(format!(
                                "expected QueryBudgetExceeded, got {other:?}"
                            )));
                        }
                    };
                    let diag = violation.to_string();
                    let leaked = diag.contains("SUPER_SECRET_PERSONAL_NAME");

                    // Transaction must remain healthy because the refused query
                    // was rejected before reaching PostgreSQL.
                    let row = txn
                        .query_one(sql!(r#"SELECT COUNT(*)::int8 FROM "bakery""#), &[])
                        .await?;
                    let count: i64 = row.get(0);

                    Ok((
                        violation.kind,
                        violation.observed,
                        violation.limit,
                        violation.fingerprint.is_some(),
                        leaked,
                        count as u64,
                    ))
                })
                .await
                .map_err(|e| Error::Custom(e.to_string()))?;

            conn.batch_execute("SELECT 1").await?;

            let total_err = conn.query_one(sql!("SELECT 2::int4"), &[]).await;
            let total_violation = match total_err {
                Err(Error::QueryBudgetExceeded(v)) => *v,
                other => {
                    return Err(Error::Custom(format!(
                        "expected TotalQueries violation, got {other:?}"
                    )));
                }
            };

            let report = budget.report();
            Ok::<_, Error>(Observed {
                repeated_kind,
                repeated_observed,
                repeated_limit,
                repeated_has_fp,
                repeated_leaked_secret,
                post_refusal_count,
                total_kind: total_violation.kind,
                total_observed: total_violation.observed,
                total_limit: total_violation.limit,
                report_total: report.total_queries(),
                report_violations: report.violations().len(),
            })
        }
        .await
        .map_err(|err| err.to_string())
    }

    fn verify(res: Result<Observed, String>) -> Result<(), String> {
        let Observed {
            repeated_kind,
            repeated_observed,
            repeated_limit,
            repeated_has_fp,
            repeated_leaked_secret,
            post_refusal_count,
            total_kind,
            total_observed,
            total_limit,
            report_total,
            report_violations,
        } = res?;

        check_eq(
            "repeated kind",
            repeated_kind,
            BudgetViolationKind::RepeatedFingerprint,
        )?;
        check_eq("repeated observed", repeated_observed, 3)?;
        check_eq("repeated limit", repeated_limit, 2)?;
        check_eq("repeated has fingerprint", repeated_has_fp, true)?;
        check_eq("no secret leak", repeated_leaked_secret, false)?;
        check_eq("post refusal tx count", post_refusal_count, 3)?;
        check_eq("total kind", total_kind, BudgetViolationKind::TotalQueries)?;
        check_eq("total observed", total_observed, 5)?;
        check_eq("total limit", total_limit, 4)?;
        check_eq("report total executed", report_total, 4)?;
        check_eq("report violations", report_violations, 2)?;
        Ok(())
    }

    verify(produce().await)
}

struct CaptureWarnings(Arc<Mutex<Vec<String>>>);

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for CaptureWarnings {
    fn on_event(
        &self,
        event: &tracing::Event<'_>,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        if *event.metadata().level() <= tracing::Level::WARN {
            struct Msg(String);
            impl tracing::field::Visit for Msg {
                fn record_debug(
                    &mut self,
                    field: &tracing::field::Field,
                    value: &dyn std::fmt::Debug,
                ) {
                    if !self.0.is_empty() {
                        self.0.push(' ');
                    }
                    self.0.push_str(&format!("{}={value:?}", field.name()));
                }
            }
            let mut visitor = Msg(String::new());
            event.record(&mut visitor);
            self.0.lock().expect("capture lock").push(visitor.0);
        }
    }
}

// [spec:pgorm:def:n-plus-one.budget/test]
// [spec:pgorm:sem:n-plus-one.budget.enforcement/test]
#[pgorm_macros::test]
async fn budget_warn_record_and_exemptions_behave_cleanly() -> Result<(), String> {
    struct Observed {
        warn_executed_count: usize,
        warn_logged_budget_event: bool,
        warn_leaked_literal: bool,
        record_assert_msg: String,
        record_leaked_literal: bool,
        exemption_allowed_loop: usize,
        exemption_kept_total_cap: bool,
        restored_after_error: bool,
    }

    async fn produce() -> Result<Observed, String> {
        async {
            let ctx = TestContext::new("n_plus_one_budget_warn_record").await;
            let raw_conn = ctx.db.get().await?;
            create_bakery_table(&raw_conn).await?;

            let captured = Arc::new(Mutex::new(Vec::new()));
            let _dispatch_guard = tracing_subscriber::registry()
                .with(CaptureWarnings(Arc::clone(&captured)))
                .set_default();

            let warn_budget = QueryBudget::warn(Some(10), Some(1));
            let warn_conn = BudgetedConnection::new(raw_conn, warn_budget.clone());
            for _ in 0..2 {
                let _ = warn_conn
                    .query_one(
                        sql!(r#"SELECT 'PRIVATE_LITERAL_99'::text AS v"#),
                        &[],
                    )
                    .await?;
            }
            drop(_dispatch_guard);
            let logs = captured.lock().expect("capture lock").clone();
            let warn_logged_budget_event = logs.iter().any(|l| l.contains("query budget exceeded"));
            let warn_leaked_literal = logs.iter().any(|l| l.contains("PRIVATE_LITERAL_99"));
            let warn_executed_count = warn_budget.report().total_queries();

            let record_budget = QueryBudget::record(Some(10), Some(1));
            let record_conn = BudgetedConnection::new(warn_conn.into_inner(), record_budget.clone());
            for _ in 0..2 {
                let _ = record_conn
                    .query_one(
                        sql!(r#"SELECT 'SENSITIVE_EMAIL_VALUE'::text AS v"#),
                        &[],
                    )
                    .await?;
            }
            let assert_err = record_budget
                .report()
                .assert_within(Some(1), Some(1))
                .expect_err("record report should fail assertion");
            let record_assert_msg = assert_err.to_string();
            let record_leaked_literal = record_assert_msg.contains("SENSITIVE_EMAIL_VALUE");

            let strict_budget = QueryBudget::error(Some(4), Some(1));
            let strict_conn =
                BudgetedConnection::new(record_conn.into_inner(), strict_budget.clone());
            let _ = strict_conn.query_one(sql!("SELECT 1::int4"), &[]).await?;

            let mut exemption_allowed_loop = 0usize;
            let exemption_kept_total_cap: bool = {
                let _guard = strict_budget.allow_repeated(None);
                for _ in 0..3 {
                    let _ = strict_conn.query_one(sql!("SELECT 1::int4"), &[]).await?;
                    exemption_allowed_loop += 1;
                }
                matches!(
                    strict_conn.query_one(sql!("SELECT 1::int4"), &[]).await,
                    Err(Error::QueryBudgetExceeded(v)) if v.kind == BudgetViolationKind::TotalQueries
                )
            };

            let early_err_budget = QueryBudget::error(Some(10), Some(1));
            let early_conn =
                BudgetedConnection::new(strict_conn.into_inner(), early_err_budget.clone());
            let _ = early_conn.query_one(sql!("SELECT 1::int4"), &[]).await?;
            let _: Result<(), Error> = async {
                let _higher = early_err_budget.with_higher_budget(None, Some(3));
                let _ = early_conn.query_one(sql!("SELECT 1::int4"), &[]).await?;
                Err(Error::Custom("early abort".to_owned()))
            }
            .await;
            let restored_after_error = matches!(
                early_conn.query_one(sql!("SELECT 1::int4"), &[]).await,
                Err(Error::QueryBudgetExceeded(v)) if v.kind == BudgetViolationKind::RepeatedFingerprint
            );

            Ok::<_, Error>(Observed {
                warn_executed_count,
                warn_logged_budget_event,
                warn_leaked_literal,
                record_assert_msg,
                record_leaked_literal,
                exemption_allowed_loop,
                exemption_kept_total_cap,
                restored_after_error,
            })
        }
        .await
        .map_err(|err| err.to_string())
    }

    fn verify(res: Result<Observed, String>) -> Result<(), String> {
        let Observed {
            warn_executed_count,
            warn_logged_budget_event,
            warn_leaked_literal,
            record_assert_msg,
            record_leaked_literal,
            exemption_allowed_loop,
            exemption_kept_total_cap,
            restored_after_error,
        } = res?;

        check_eq("warn executed count", warn_executed_count, 2)?;
        check_eq("warn logged event", warn_logged_budget_event, true)?;
        check_eq("warn scrubbed literal", warn_leaked_literal, false)?;
        if !record_assert_msg.contains("count=2") {
            return Err(format!("assertion missing count=2: {record_assert_msg}"));
        }
        check_eq("record scrubbed literal", record_leaked_literal, false)?;
        check_eq("exemption loop count", exemption_allowed_loop, 3)?;
        check_eq("exemption kept total cap", exemption_kept_total_cap, true)?;
        check_eq("restored after error", restored_after_error, true)?;
        Ok(())
    }

    verify(produce().await)
}

// [spec:pgorm:def:n-plus-one.budget/test]
// [spec:pgorm:sem:n-plus-one.budget.enforcement/test]
#[pgorm_macros::test]
async fn budget_isolation_read_only_and_detector() -> Result<(), String> {
    struct Observed {
        req_a_total: usize,
        req_b_total: usize,
        ro_total: usize,
        detector_total: usize,
        detector_violations: usize,
        composed_total: usize,
    }

    async fn produce() -> Result<Observed, String> {
        async {
            let ctx = TestContext::new("n_plus_one_budget_isolation").await;
            let raw = ctx.db.get().await?;
            create_bakery_table(&raw).await?;
            drop(raw);

            let pool_a = BudgetedPool::new(ctx.db.clone(), QueryBudget::record(Some(10), Some(5)));
            let pool_b = BudgetedPool::new(ctx.db.clone(), QueryBudget::record(Some(10), Some(5)));

            let ((), ()) = tokio::try_join!(
                async {
                    let conn = pool_a.get().await?;
                    for _ in 0..3 {
                        let _ = conn.query_one(sql!("SELECT 1::int4"), &[]).await?;
                    }
                    Ok::<_, Error>(())
                },
                async {
                    let conn = pool_b.get().await?;
                    let _ = conn.query_one(sql!("SELECT 2::int4"), &[]).await?;
                    Ok::<_, Error>(())
                },
            )?;

            let ro_pool = connect_read_only(ctx.config())?;
            let budgeted_ro = BudgetedPool::new(ro_pool, QueryBudget::record(Some(5), Some(5)));
            {
                let conn = budgeted_ro.get().await?;
                fn assert_read_only<C: Connection>(_: &C) {}
                assert_read_only(&conn);
                let _ = bakery::Entity::find().all(&conn).await?;
            }

            let detector = NPlusOneDetector::record(1);
            let instrumented = InstrumentedPool::new(ctx.db.clone(), detector.clone());
            let composed_budget = QueryBudget::record(Some(10), Some(2));
            let composed_pool = BudgetedPool::new(instrumented, composed_budget.clone());
            {
                let conn = composed_pool.get().await?;
                let _ = bakery::Entity::find()
                    .filter(bakery::Column::Name.eq("One"))
                    .all(&conn)
                    .await?;
                let _ = bakery::Entity::find()
                    .filter(bakery::Column::Name.eq("Two"))
                    .all(&conn)
                    .await?;
            }

            Ok::<_, Error>(Observed {
                req_a_total: pool_a.budget().report().total_queries(),
                req_b_total: pool_b.budget().report().total_queries(),
                ro_total: budgeted_ro.budget().report().total_queries(),
                detector_total: detector.report().total_queries(),
                detector_violations: detector.report().violations().len(),
                composed_total: composed_budget.report().total_queries(),
            })
        }
        .await
        .map_err(|err| err.to_string())
    }

    fn verify(res: Result<Observed, String>) -> Result<(), String> {
        let Observed {
            req_a_total,
            req_b_total,
            ro_total,
            detector_total,
            detector_violations,
            composed_total,
        } = res?;

        check_eq("request A total", req_a_total, 3)?;
        check_eq("request B total", req_b_total, 1)?;
        check_eq("read-only total", ro_total, 1)?;
        check_eq("detector total", detector_total, 2)?;
        check_eq("detector violations", detector_violations, 1)?;
        check_eq("composed total", composed_total, 2)?;
        Ok(())
    }

    verify(produce().await)
}
