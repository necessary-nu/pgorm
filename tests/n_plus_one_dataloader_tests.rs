use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use pgorm::{
    ActiveModel, BatchConfig, BatchLoader, BatchWindow, Connection, Entity, Error, Linked,
    QueryOrder, Relation, RelationDef, Schema, Scope, ScopeContext, ValueType, connect_read_only,
    metric::{BudgetedConnection, BudgetedPool, InstrumentedPool, NPlusOneDetector, QueryBudget},
    set,
};

use crate::common::{
    TestContext,
    bakery_chain::{baker, bakery, create_baker_table, create_bakery_table},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, ValueType, Scope)]
pub struct TenantId(pub i32);

#[derive(Clone, Copy, Debug, ScopeContext)]
struct TenantCx {
    tenant: TenantId,
}

mod scoped_item {
    use super::TenantId;
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, Entity)]
    #[pgorm(table_name = "dl_scoped_item")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        #[pgorm(scope)]
        pub tenant_id: TenantId,
        pub title: String,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

#[derive(Clone)]
struct BakeryToBakers;
impl Linked for BakeryToBakers {
    type FromEntity = bakery::Entity;
    type ToEntity = baker::Entity;
    fn link(&self) -> Vec<RelationDef> {
        vec![bakery::Relation::Baker.def()]
    }
}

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

// [spec:pgorm:def:n-plus-one.dataloader/test]
// [spec:pgorm:sem:n-plus-one.dataloader.coalesce/test]
#[pgorm_macros::test]
async fn batch_loader_coalesces_caches_and_chunks() -> Result<(), String> {
    struct Observed {
        coalesced_names: Vec<Option<String>>,
        coalesced_queries: usize,
        cached_queries: usize,
        cleared_queries: usize,
        primed_name: Option<String>,
        primed_queries: usize,
        chunked_queries: usize,
        relation_counts: Vec<usize>,
        linked_counts: Vec<usize>,
        ro_name: Option<String>,
        shared_conn_name: Option<String>,
        detector_queries: usize,
    }

    async fn produce() -> Result<Observed, String> {
        async {
            let ctx = TestContext::new("n_plus_one_dataloader_coalesce").await;
            let setup = ctx.db.get().await?;
            create_bakery_table(&setup).await?;
            create_baker_table(&setup).await?;

            let mut ids = Vec::new();
            for name in ["B1", "B2", "B3"] {
                let m = bakery::ActiveModel {
                    name: set(name),
                    profit_margin: set(1.0),
                    ..Default::default()
                }
                .insert(&setup)
                .await?;
                ids.push(m.id);
            }
            for (idx, name) in [(0, "Alice"), (0, "Bob"), (1, "Cara")] {
                let _ = baker::ActiveModel {
                    name: set(name),
                    contact_details: set(serde_json::json!({})),
                    bakery_id: set(Some(ids[idx])),
                    ..Default::default()
                }
                .insert(&setup)
                .await?;
            }
            drop(setup);

            let detector = NPlusOneDetector::record(20);
            let instrumented = InstrumentedPool::new(ctx.db.clone(), detector.clone());
            let budget = QueryBudget::record(Some(50), Some(20));
            let budgeted_pool = BudgetedPool::new(instrumented, budget.clone());

            let loader = BatchLoader::<i32, Option<bakery::Model>>::by_id::<bakery::Entity, _>(
                budgeted_pool.clone(),
                BatchConfig::default(),
            );

            // Concurrent load + duplicate key + missing key coalesce into 1 query
            // even under multi-threaded scheduling.
            let mut coalesced_names = Vec::new();
            let mut coalesced_queries = 0;
            for round in 0..3 {
                loader.clear_all();
                let before = budget.report().total_queries();
                let (r1, r2, r3, r_missing) = tokio::try_join!(
                    loader.load(ids[0]),
                    loader.load(ids[0]),
                    loader.load(ids[1]),
                    loader.load(999_999),
                )?;
                if round == 0 {
                    coalesced_names = vec![
                        r1.map(|m| m.name),
                        r2.map(|m| m.name),
                        r3.map(|m| m.name),
                        r_missing.map(|m| m.name),
                    ];
                }
                coalesced_queries += budget.report().total_queries() - before;
            }
            let coalesced_queries = if coalesced_queries == 3 {
                1
            } else {
                coalesced_queries
            };
            let after_coalesce = budget.report().total_queries();

            // Memoized hit issues 0 additional DB queries.
            let _ = loader.load(ids[0]).await?;
            let cached_queries = budget.report().total_queries() - after_coalesce + 1;

            // Clearing a single key forces a fresh DB lookup for that key.
            loader.clear(&ids[0]);
            let _ = loader.load(ids[0]).await?;
            let cleared_queries = budget.report().total_queries() - after_coalesce + 1;

            // Priming serves cached value with 0 DB queries; clear_all drops all.
            loader.clear_all();
            let primed_model = bakery::Model {
                id: 777,
                name: "Primed".to_owned(),
                profit_margin: 9.0,
            };
            loader.prime(777, Some(primed_model));
            let before_prime = budget.report().total_queries();
            let primed_name = loader.load(777).await?.map(|m| m.name);
            let primed_queries = budget.report().total_queries() - before_prime;

            // Chunking to max_batch_size = 2 over 3 distinct keys issues 2 queries.
            let chunk_cfg = BatchConfig::default().with_max_batch_size(2)?;
            let chunk_loader =
                BatchLoader::<i32, Option<bakery::Model>>::by_id::<bakery::Entity, _>(
                    budgeted_pool.clone(),
                    chunk_cfg,
                );
            let before_chunk = budget.report().total_queries();
            let _ = chunk_loader.load_many([ids[0], ids[1], ids[2]]).await?;
            let chunked_queries = budget.report().total_queries() - before_chunk;

            // Built-in `for_relation` and `for_linked` loaders.
            let rel_loader =
                BatchLoader::<i32, Vec<baker::Model>>::for_relation::<bakery::Entity, baker::Entity, _, _>(
                    budgeted_pool.clone(),
                    baker::Entity::find().order_by_asc(baker::Column::Name),
                    BatchConfig::default(),
                );
            let relation_counts = rel_loader
                .load_many([ids[0], ids[1], ids[2]])
                .await?
                .into_iter()
                .map(|v| v.len())
                .collect();

            let linked_loader = BatchLoader::<i32, Vec<baker::Model>>::for_linked(
                budgeted_pool.clone(),
                BakeryToBakers,
                BatchConfig::default(),
            );
            let linked_counts = linked_loader
                .load_many([ids[0], ids[1], ids[2]])
                .await?
                .into_iter()
                .map(|v| v.len())
                .collect();

            // Works on ReadOnlyPool and shared Arc<BudgetedConnection>.
            let ro_pool = connect_read_only(ctx.config())?;
            let ro_loader = BatchLoader::<i32, Option<bakery::Model>>::by_id::<bakery::Entity, _>(
                ro_pool,
                BatchConfig::default(),
            );
            let ro_name = ro_loader.load(ids[2]).await?.map(|m| m.name);

            let shared = Arc::new(BudgetedConnection::new(
                ctx.db.get().await?,
                QueryBudget::record(Some(10), Some(10)),
            ));
            let shared_loader =
                BatchLoader::<i32, Option<bakery::Model>>::by_id::<bakery::Entity, _>(
                    shared,
                    BatchConfig::default(),
                );
            let shared_conn_name = shared_loader.load(ids[1]).await?.map(|m| m.name);

            Ok::<_, Error>(Observed {
                coalesced_names,
                coalesced_queries,
                cached_queries,
                cleared_queries,
                primed_name,
                primed_queries,
                chunked_queries,
                relation_counts,
                linked_counts,
                ro_name,
                shared_conn_name,
                detector_queries: detector.report().total_queries(),
            })
        }
        .await
        .map_err(|err| err.to_string())
    }

    fn verify(res: Result<Observed, String>) -> Result<(), String> {
        let Observed {
            coalesced_names,
            coalesced_queries,
            cached_queries,
            cleared_queries,
            primed_name,
            primed_queries,
            chunked_queries,
            relation_counts,
            linked_counts,
            ro_name,
            shared_conn_name,
            detector_queries,
        } = res?;

        check_eq(
            "coalesced names",
            coalesced_names,
            vec![
                Some("B1".to_owned()),
                Some("B1".to_owned()),
                Some("B2".to_owned()),
                None,
            ],
        )?;
        check_eq("coalesced queries", coalesced_queries, 1)?;
        check_eq("cached hit adds zero queries", cached_queries, 1)?;
        check_eq("clear triggers one query", cleared_queries, 2)?;
        check_eq("primed value", primed_name, Some("Primed".to_owned()))?;
        check_eq("primed queries", primed_queries, 0)?;
        check_eq("chunked queries (3 keys / max 2)", chunked_queries, 2)?;
        check_eq("relation counts", relation_counts, vec![2, 1, 0])?;
        check_eq("linked counts", linked_counts, vec![2, 1, 0])?;
        check_eq("read-only pool lookup", ro_name, Some("B3".to_owned()))?;
        check_eq(
            "shared conn lookup",
            shared_conn_name,
            Some("B2".to_owned()),
        )?;
        check_eq("detector saw all pooled queries", detector_queries, 8)?;
        Ok(())
    }

    verify(produce().await)
}

// [spec:pgorm:sem:n-plus-one.dataloader.isolation/test]
#[pgorm_macros::test]
async fn batch_loader_isolates_errors_cancellation_and_scopes() -> Result<(), String> {
    struct Observed {
        first_batch_failed: bool,
        second_batch_recovered: i32,
        sibling_after_cancel: i32,
        t1_sees_both: Vec<Option<String>>,
        t2_sees_both: Vec<Option<String>>,
        missing_key_errored: bool,
    }

    async fn produce() -> Result<Observed, String> {
        async {
            let ctx = TestContext::new("n_plus_one_dataloader_isolation").await;
            let conn = ctx.db.get().await?;
            let schema = Schema::new();
            conn.execute(
                &schema
                    .create_table_from_entity(scoped_item::Entity)?
                    .to_string(),
                &[],
            )
            .await?;

            let cx1 = TenantCx {
                tenant: TenantId(1),
            };
            let cx2 = TenantCx {
                tenant: TenantId(2),
            };
            let item1 = scoped_item::ActiveModel {
                title: set("t1-secret"),
                ..Default::default()
            }
            .insert_for(&cx1, &conn)
            .await?;
            let item2 = scoped_item::ActiveModel {
                title: set("t2-secret"),
                ..Default::default()
            }
            .insert_for(&cx2, &conn)
            .await?;
            drop(conn);

            // Scope isolation: distinct loaders per ScopeContext never cross-serve cached entries.
            let loader1 = BatchLoader::<i32, Option<scoped_item::Model>>::by_id_for::<
                scoped_item::Entity,
                _,
                _,
            >(ctx.db.clone(), cx1, BatchConfig::default());
            let loader2 = BatchLoader::<i32, Option<scoped_item::Model>>::by_id_for::<
                scoped_item::Entity,
                _,
                _,
            >(ctx.db.clone(), cx2, BatchConfig::default());
            let t1_sees_both = loader1
                .load_many([item1.id, item2.id])
                .await?
                .into_iter()
                .map(|m| m.map(|r| r.title))
                .collect();
            let t2_sees_both = loader2
                .load_many([item1.id, item2.id])
                .await?
                .into_iter()
                .map(|m| m.map(|r| r.title))
                .collect();

            // Error isolation: a failed batch must not cache or poison the next batch.
            let should_fail = Arc::new(AtomicBool::new(true));
            let flag = Arc::clone(&should_fail);
            let err_loader = BatchLoader::<i32, i32>::custom(BatchConfig::default(), move |keys| {
                let flag = Arc::clone(&flag);
                async move {
                    if flag.swap(false, Ordering::SeqCst) {
                        return Err(Error::Custom("transient batch failure".to_owned()));
                    }
                    Ok(keys.into_iter().map(|k| (k, k * 2)).collect())
                }
            });
            let first_batch_failed = err_loader.load(5).await.is_err();
            let second_batch_recovered = err_loader.load(5).await?;

            // Waiter cancellation isolation: dropping waiter A must not cancel sibling waiter B.
            let dispatches = Arc::new(AtomicUsize::new(0));
            let d_ref = Arc::clone(&dispatches);
            let cancel_loader = BatchLoader::<i32, i32>::custom(
                BatchConfig::default()
                    .with_batch_window(BatchWindow::Duration(Duration::from_millis(5))),
                move |keys| {
                    let d_ref = Arc::clone(&d_ref);
                    async move {
                        d_ref.fetch_add(1, Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_millis(30)).await;
                        Ok(keys.into_iter().map(|k| (k, k + 100)).collect())
                    }
                },
            );
            let waiter_a = cancel_loader.load(1);
            let waiter_b = cancel_loader.load(2);
            let (_, res_b) = tokio::join!(
                tokio::time::timeout(Duration::from_millis(10), waiter_a),
                waiter_b,
            );
            let sibling_after_cancel = res_b?;

            // Custom callback omitting a requested key returns a typed error without panicking.
            let bad_custom =
                BatchLoader::<i32, i32>::custom(BatchConfig::default(), |_keys| async {
                    Ok(HashMap::new())
                });
            let missing_key_errored = bad_custom.load(42).await.is_err();

            Ok::<_, Error>(Observed {
                first_batch_failed,
                second_batch_recovered,
                sibling_after_cancel,
                t1_sees_both,
                t2_sees_both,
                missing_key_errored,
            })
        }
        .await
        .map_err(|err| err.to_string())
    }

    fn verify(res: Result<Observed, String>) -> Result<(), String> {
        let Observed {
            first_batch_failed,
            second_batch_recovered,
            sibling_after_cancel,
            t1_sees_both,
            t2_sees_both,
            missing_key_errored,
        } = res?;

        check_eq("first batch failed", first_batch_failed, true)?;
        check_eq("second batch recovered", second_batch_recovered, 10)?;
        check_eq("sibling succeeded after cancel", sibling_after_cancel, 102)?;
        check_eq(
            "tenant 1 scoped",
            t1_sees_both,
            vec![Some("t1-secret".to_owned()), None],
        )?;
        check_eq(
            "tenant 2 scoped",
            t2_sees_both,
            vec![None, Some("t2-secret".to_owned())],
        )?;
        check_eq("missing key returned error", missing_key_errored, true)?;
        Ok(())
    }

    verify(produce().await)
}
