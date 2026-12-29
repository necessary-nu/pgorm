use std::time::Duration;

use pgorm::{
    ActiveModel, Connection, Entity, Error, QueryOrder, ReadBatch, Relation, SqlState, Transact,
    connect_read_only, connect_with_builder,
    metric::{BudgetedConnection, InstrumentedConnection, NPlusOneDetector, QueryBudget},
    set, sql,
};

use crate::common::{
    TestContext,
    bakery_chain::{baker, bakery, create_baker_table, create_bakery_table},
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

// [spec:pgorm:def:n-plus-one.wire-pipeline/test]
// [spec:pgorm:sem:n-plus-one.wire-pipeline.execution/test]
#[pgorm_macros::test]
async fn read_batch_pipelines_reads_metrics_and_budget() -> Result<(), String> {
    struct Observed {
        empty_len: usize,
        empty_queries: usize,
        bakery_count: u64,
        aligned_names: Vec<Option<String>>,
        loaded_baker_counts: Vec<usize>,
        graph_len: usize,
        raw_scalar: i32,
        budget_total: usize,
        detector_total: usize,
        ro_scalar: i32,
        ro_tx_scalar: i32,
    }

    async fn produce() -> Result<Observed, String> {
        async {
            let ctx = TestContext::new("n_plus_one_wire_pipeline_reads").await;
            let setup_conn = ctx.db.get().await?;
            create_bakery_table(&setup_conn).await?;
            create_baker_table(&setup_conn).await?;

            let b1 = bakery::ActiveModel {
                name: set("Sunrise"),
                profit_margin: set(1.0),
                ..Default::default()
            }
            .insert(&setup_conn)
            .await?;
            let b2 = bakery::ActiveModel {
                name: set("Moonlight"),
                profit_margin: set(2.0),
                ..Default::default()
            }
            .insert(&setup_conn)
            .await?;

            let _ = baker::ActiveModel {
                name: set("Ada"),
                contact_details: set(serde_json::json!({})),
                bakery_id: set(Some(b1.id)),
                ..Default::default()
            }
            .insert(&setup_conn)
            .await?;
            let _ = baker::ActiveModel {
                name: set("Grace"),
                contact_details: set(serde_json::json!({})),
                bakery_id: set(Some(b1.id)),
                ..Default::default()
            }
            .insert(&setup_conn)
            .await?;
            let _ = baker::ActiveModel {
                name: set("Linus"),
                contact_details: set(serde_json::json!({})),
                bakery_id: set(Some(b2.id)),
                ..Default::default()
            }
            .insert(&setup_conn)
            .await?;

            let parents = vec![b1.clone(), b2.clone()];
            drop(setup_conn);

            // Use a 1-connection pool to prove ReadBatch never checks out extra connections.
            let single_pool = connect_with_builder(ctx.config(), |builder| builder.max_size(1))?;
            let raw = single_pool.get().await?;

            let detector = NPlusOneDetector::record(10);
            let instrumented = InstrumentedConnection::new(raw, detector.clone());
            let budget = QueryBudget::record(Some(20), Some(10));
            let conn = BudgetedConnection::new(instrumented, budget.clone());

            let empty_res = ReadBatch::new().execute(&conn).await?;
            let empty_len = empty_res.len();
            let empty_queries = budget.report().total_queries();

            let (mut res, (h_count, h_aligned, h_bakers, h_graph, h_raw)) = conn
                .pipeline_reads(|b| {
                    (
                        b.select_count(bakery::Entity::find()),
                        b.by_ids_aligned(bakery::Entity::find_by_ids([b2.id, 99999, b1.id])),
                        b.load_many(
                            &parents,
                            baker::Entity::find().order_by_asc(baker::Column::Id),
                        ),
                        b.graph_all(
                            bakery::Entity::graph()
                                .join_maybe::<baker::Entity>(bakery::Relation::Baker.def()),
                        ),
                        b.query_one(sql!("SELECT 7::int4"), &[]),
                    )
                })
                .await?;

            let bakery_count = res.take(h_count)?;
            let aligned_names = res
                .take(h_aligned)?
                .into_iter()
                .map(|opt| opt.map(|m| m.name))
                .collect();
            let loaded_baker_counts = res.take(h_bakers)?.into_iter().map(|v| v.len()).collect();
            let graph_len = res.take(h_graph)?.len();
            let raw_scalar: i32 = res.take(h_raw)?.get(0);
            let budget_total = budget.report().total_queries();
            let detector_total = detector.report().total_queries();

            drop(conn);
            let ro_pool = connect_read_only(ctx.config())?;
            let mut ro_conn = ro_pool.get().await?;
            let (mut ro_res, h_ro) = ro_conn
                .pipeline_reads(|b| b.query_one(sql!("SELECT 11::int4"), &[]))
                .await?;
            let ro_scalar: i32 = ro_res.take(h_ro)?.get(0);

            let ro_tx_scalar = ro_conn
                .transaction::<_, Error, _>(async |tx| {
                    let (mut tx_res, h) = tx
                        .pipeline_reads(|b| b.query_one(sql!("SELECT 13::int4"), &[]))
                        .await?;
                    Ok(tx_res.take(h)?.get(0))
                })
                .await
                .map_err(|e| Error::Custom(e.to_string()))?;

            Ok::<_, Error>(Observed {
                empty_len,
                empty_queries,
                bakery_count,
                aligned_names,
                loaded_baker_counts,
                graph_len,
                raw_scalar,
                budget_total,
                detector_total,
                ro_scalar,
                ro_tx_scalar,
            })
        }
        .await
        .map_err(|err| err.to_string())
    }

    fn verify(res: Result<Observed, String>) -> Result<(), String> {
        let Observed {
            empty_len,
            empty_queries,
            bakery_count,
            aligned_names,
            loaded_baker_counts,
            graph_len,
            raw_scalar,
            budget_total,
            detector_total,
            ro_scalar,
            ro_tx_scalar,
        } = res?;

        check_eq("empty len", empty_len, 0)?;
        check_eq("empty queries", empty_queries, 0)?;
        check_eq("bakery count", bakery_count, 2)?;
        check_eq(
            "aligned names",
            aligned_names,
            vec![
                Some("Moonlight".to_owned()),
                None,
                Some("Sunrise".to_owned()),
            ],
        )?;
        check_eq("loaded baker counts", loaded_baker_counts, vec![2, 1])?;
        check_eq("graph rows", graph_len, 3)?;
        check_eq("raw scalar", raw_scalar, 7)?;
        check_eq("budget counted each query", budget_total, 5)?;
        check_eq("detector counted each query", detector_total, 5)?;
        check_eq("read-only scalar", ro_scalar, 11)?;
        check_eq("read-only tx scalar", ro_tx_scalar, 13)?;
        Ok(())
    }

    verify(produce().await)
}

// [spec:pgorm:sem:n-plus-one.wire-pipeline.errors/test]
#[pgorm_macros::test]
async fn read_batch_preserves_primary_error_and_connection() -> Result<(), String> {
    struct Observed {
        outside_tx_code: Option<String>,
        after_outside_err_scalar: i32,
        inside_tx_code: Option<String>,
        cancelled_timed_out: bool,
        after_cancel_scalar: i32,
    }

    async fn produce() -> Result<Observed, String> {
        async {
            let ctx = TestContext::new("n_plus_one_wire_pipeline_errors").await;
            let mut conn = ctx.db.get().await?;

            // Outside a transaction: failing statement i drains all pipelined
            // responses so the next query on the same connection succeeds cleanly.
            let outside_err = conn
                .pipeline_reads(|b| {
                    (
                        b.query_one(sql!("SELECT 1::int4"), &[]),
                        b.query_one(sql!("SELECT (1 / 0)::int4"), &[]),
                        b.query_one(sql!("SELECT 3::int4"), &[]),
                    )
                })
                .await
                .expect_err("division by zero must fail batch");
            let outside_tx_code = outside_err
                .as_db_error()
                .map(|db| db.code().code().to_owned());

            let after_outside_err_scalar: i32 =
                conn.query_one(sql!("SELECT 42::int4"), &[]).await?.get(0);

            // Inside an explicit transaction: statement 1 fails with 22012 while
            // statement 2 hits 25P02; the batch must surface primary 22012.
            let tx_outcome = conn
                .transaction::<(), Error, _>(async |tx| {
                    let _ = tx
                        .pipeline_reads(|b| {
                            (
                                b.query_one(sql!("SELECT 1::int4"), &[]),
                                b.query_one(sql!("SELECT (1 / 0)::int4"), &[]),
                                b.query_one(sql!("SELECT 3::int4"), &[]),
                                b.query_one(sql!("SELECT 4::int4"), &[]),
                            )
                        })
                        .await?;
                    Ok(())
                })
                .await;
            let inside_tx_code = match tx_outcome {
                Err(pgorm::TransactionError::Transaction(err)) => {
                    err.as_db_error().map(|db| db.code().code().to_owned())
                }
                other => {
                    return Err(Error::Custom(format!(
                        "expected Transaction error with 22012, got {other:?}"
                    )));
                }
            };

            // Dropping an in-flight pipelined batch leaves no stale pipelined
            // responses for the next query on a fresh/cleaned connection.
            let slow = conn.pipeline_reads(|b| {
                (
                    b.query_one(sql!("SELECT pg_sleep(0.25)::text"), &[]),
                    b.query_one(sql!("SELECT 999::int4"), &[]),
                )
            });
            let cancelled_timed_out = tokio::time::timeout(Duration::from_millis(30), slow)
                .await
                .is_err();
            let after_cancel_scalar: i32 =
                conn.query_one(sql!("SELECT 77::int4"), &[]).await?.get(0);

            Ok::<_, Error>(Observed {
                outside_tx_code,
                after_outside_err_scalar,
                inside_tx_code,
                cancelled_timed_out,
                after_cancel_scalar,
            })
        }
        .await
        .map_err(|err| err.to_string())
    }

    fn verify(res: Result<Observed, String>) -> Result<(), String> {
        let Observed {
            outside_tx_code,
            after_outside_err_scalar,
            inside_tx_code,
            cancelled_timed_out,
            after_cancel_scalar,
        } = res?;

        let div_zero = Some(SqlState::DIVISION_BY_ZERO.code().to_owned());
        check_eq("outside tx error code", outside_tx_code, div_zero.clone())?;
        check_eq("post-error query scalar", after_outside_err_scalar, 42)?;
        check_eq("inside tx primary code", inside_tx_code, div_zero)?;
        check_eq("in-flight batch timed out", cancelled_timed_out, true)?;
        check_eq("post-cancel query scalar", after_cancel_scalar, 77)?;
        Ok(())
    }

    verify(produce().await)
}

// [spec:pgorm:sem:n-plus-one.wire-pipeline.execution/test]
#[cfg(feature = "turso")]
#[tokio::test]
async fn read_batch_runs_sequentially_on_turso() -> Result<(), String> {
    struct Observed {
        empty_len: usize,
        vals: Vec<i32>,
    }

    async fn produce() -> Result<Observed, String> {
        async {
            let config: pgorm::Config = ":memory:".parse().expect("valid native config");
            let pool = pgorm::connect(config);
            let conn = pool.get().await?;
            let empty_len = ReadBatch::new().execute(&conn).await?.len();
            let (mut res, (h1, h2, h3)) = conn
                .pipeline_reads(|b| {
                    (
                        b.query_one(sql!("SELECT 1::int4"), &[]),
                        b.query_one(sql!("SELECT 2::int4"), &[]),
                        b.query_one(sql!("SELECT 3::int4"), &[]),
                    )
                })
                .await?;
            let vals = vec![
                res.take(h1)?.get(0),
                res.take(h2)?.get(0),
                res.take(h3)?.get(0),
            ];
            Ok::<_, Error>(Observed { empty_len, vals })
        }
        .await
        .map_err(|err| err.to_string())
    }

    fn verify(res: Result<Observed, String>) -> Result<(), String> {
        let Observed { empty_len, vals } = res?;
        check_eq("empty len", empty_len, 0)?;
        check_eq("turso sequential values", vals, vec![1, 2, 3])
    }

    verify(produce().await)
}
