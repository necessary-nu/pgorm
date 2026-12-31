use pgorm::{
    ActiveModel, Column, Entity, Error, Linked, LoadRelated, QueryFilter, QueryOrder, QuerySelect,
    Relation, RelationDef, connect_read_only,
    metric::{BudgetedConnection, QueryBudget},
    set,
};

use crate::common::{
    TestContext,
    bakery_chain::{
        baker, bakery, cake, cakes_bakers, create_baker_table, create_bakery_table,
        create_cake_table, create_cakes_bakers_table,
    },
};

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

// [spec:pgorm:req:n-plus-one.per-parent-limit/test]
// [spec:pgorm:sem:n-plus-one.per-parent-lateral/test]
#[pgorm_macros::test]
async fn per_parent_limit_direct_via_and_linked() -> Result<(), String> {
    struct Observed {
        direct_sliced: Vec<Vec<String>>,
        direct_offset_empty_bucket: Vec<Vec<String>>,
        duplicate_parent_sliced: Vec<Vec<String>>,
        zero_limit_buckets: Vec<Vec<String>>,
        zero_limit_queries: usize,
        conflict_refused: bool,
        conflict_queries: usize,
        via_sliced: Vec<Vec<String>>,
        linked_paired_sliced: Vec<(String, Vec<String>)>,
        ro_sliced: Vec<Vec<String>>,
    }

    async fn produce() -> Result<Observed, String> {
        async {
            let ctx = TestContext::new("n_plus_one_per_parent_limit").await;
            let raw = ctx.db.get().await?;
            create_bakery_table(&raw).await?;
            create_baker_table(&raw).await?;
            create_cake_table(&raw).await?;
            create_cakes_bakers_table(&raw).await?;

            let b1 = bakery::ActiveModel {
                name: set("North"),
                profit_margin: set(1.0),
                ..Default::default()
            }
            .insert(&raw)
            .await?;
            let b2 = bakery::ActiveModel {
                name: set("South"),
                profit_margin: set(2.0),
                ..Default::default()
            }
            .insert(&raw)
            .await?;

            let mut b1_bakers = Vec::new();
            for name in ["A1", "A2", "A3", "A4"] {
                let m = baker::ActiveModel {
                    name: set(name),
                    contact_details: set(serde_json::json!({})),
                    bakery_id: set(Some(b1.id)),
                    ..Default::default()
                }
                .insert(&raw)
                .await?;
                b1_bakers.push(m);
            }
            let b2_baker = baker::ActiveModel {
                name: set("B1"),
                contact_details: set(serde_json::json!({})),
                bakery_id: set(Some(b2.id)),
                ..Default::default()
            }
            .insert(&raw)
            .await?;

            // Create cakes and attach many-to-many rows for `load_many_via`.
            let c1 = cake::ActiveModel {
                name: set("C1"),
                price: set(rust_decimal::Decimal::new(100, 2)),
                gluten_free: set(false),
                serial: set(uuid::Uuid::new_v4()),
                bakery_id: set(Some(b1.id)),
                ..Default::default()
            }
            .insert(&raw)
            .await?;
            let c2 = cake::ActiveModel {
                name: set("C2"),
                price: set(rust_decimal::Decimal::new(200, 2)),
                gluten_free: set(false),
                serial: set(uuid::Uuid::new_v4()),
                bakery_id: set(Some(b1.id)),
                ..Default::default()
            }
            .insert(&raw)
            .await?;
            let c3 = cake::ActiveModel {
                name: set("C3"),
                price: set(rust_decimal::Decimal::new(300, 2)),
                gluten_free: set(false),
                serial: set(uuid::Uuid::new_v4()),
                bakery_id: set(Some(b1.id)),
                ..Default::default()
            }
            .insert(&raw)
            .await?;
            for c in [&c1, &c2, &c3] {
                cakes_bakers::ActiveModel {
                    cake_id: set(c.id),
                    baker_id: set(b1_bakers[0].id),
                }
                .insert(&raw)
                .await?;
            }
            cakes_bakers::ActiveModel {
                cake_id: set(c1.id),
                baker_id: set(b2_baker.id),
            }
            .insert(&raw)
            .await?;

            let budget = QueryBudget::record(Some(20), Some(10));
            let conn = BudgetedConnection::new(raw, budget.clone());

            let parents = vec![b1.clone(), b2.clone()];

            // Direct `load_many` with `ORDER BY` + `limit_per_parent(2)` + `offset_per_parent(1)`.
            let direct_sliced = parents
                .load_many(
                    baker::Entity::find()
                        .filter(baker::Column::Name.ne("EXCLUDED"))
                        .order_by_desc(baker::Column::Name)
                        .limit_per_parent(2)
                        .offset_per_parent(1),
                    &conn,
                )
                .await?
                .into_iter()
                .map(|v| v.into_iter().map(|b| b.name).collect())
                .collect();

            // Parent with fewer than `offset_per_parent` children gets an empty Vec.
            let direct_offset_empty_bucket = parents
                .load_many(
                    baker::Entity::find()
                        .order_by_asc(baker::Column::Name)
                        .limit_per_parent(2)
                        .offset_per_parent(2),
                    &conn,
                )
                .await?
                .into_iter()
                .map(|v| v.into_iter().map(|b| b.name).collect())
                .collect();

            // Duplicate parent keys in caller's slice are deduplicated in `pgorm_loader_src`
            // and receive identical slices without multiplying child rows.
            let dup_parents = vec![b1.clone(), b2.clone(), b1.clone()];
            let duplicate_parent_sliced = dup_parents
                .load_many(
                    baker::Entity::find()
                        .order_by_asc(baker::Column::Name)
                        .limit_per_parent(2),
                    &conn,
                )
                .await?
                .into_iter()
                .map(|v| v.into_iter().map(|b| b.name).collect())
                .collect();

            // `limit_per_parent(0)` must short-circuit with zero DB queries.
            let before_zero = budget.report().total_queries();
            let zero_limit_buckets = parents
                .load_many(baker::Entity::find().limit_per_parent(0), &conn)
                .await?
                .into_iter()
                .map(|v| v.into_iter().map(|b| b.name).collect())
                .collect();
            let zero_limit_queries = budget.report().total_queries() - before_zero;

            // Whole-batch `.limit()` + `.limit_per_parent()` must be refused with zero DB queries.
            let before_conflict = budget.report().total_queries();
            let conflict_refused = parents
                .load_many(baker::Entity::find().limit(5).limit_per_parent(2), &conn)
                .await
                .is_err();
            let conflict_queries = budget.report().total_queries() - before_conflict;

            // `load_many_via` with per-parent `LIMIT` + `OFFSET`.
            let via_parents = vec![b1_bakers[0].clone(), b2_baker.clone()];
            let via_sliced = via_parents
                .load_many_via(
                    cake::Entity::find()
                        .order_by_desc(cake::Column::Name)
                        .limit_per_parent(2),
                    &conn,
                )
                .await?
                .into_iter()
                .map(|v| v.into_iter().map(|c| c.name).collect())
                .collect();

            // `load_linked_with_paired` with per-parent `LIMIT`.
            let linked_paired_sliced = parents
                .clone()
                .load_linked_with_paired(
                    BakeryToBakers,
                    baker::Entity::find()
                        .order_by_asc(baker::Column::Name)
                        .limit_per_parent(2),
                    &conn,
                )
                .await?
                .into_iter()
                .map(|(p, bs)| (p.name, bs.into_iter().map(|b| b.name).collect()))
                .collect();

            // Works on `ReadOnlyConnection`.
            drop(conn);
            let ro_pool = connect_read_only(ctx.config())?;
            let ro_conn = ro_pool.get().await?;
            let ro_sliced = parents
                .load_many(
                    baker::Entity::find()
                        .order_by_desc(baker::Column::Name)
                        .limit_per_parent(1),
                    &ro_conn,
                )
                .await?
                .into_iter()
                .map(|v| v.into_iter().map(|b| b.name).collect())
                .collect();

            Ok::<_, Error>(Observed {
                direct_sliced,
                direct_offset_empty_bucket,
                duplicate_parent_sliced,
                zero_limit_buckets,
                zero_limit_queries,
                conflict_refused,
                conflict_queries,
                via_sliced,
                linked_paired_sliced,
                ro_sliced,
            })
        }
        .await
        .map_err(|err| err.to_string())
    }

    fn verify(res: Result<Observed, String>) -> Result<(), String> {
        let Observed {
            direct_sliced,
            direct_offset_empty_bucket,
            duplicate_parent_sliced,
            zero_limit_buckets,
            zero_limit_queries,
            conflict_refused,
            conflict_queries,
            via_sliced,
            linked_paired_sliced,
            ro_sliced,
        } = res?;

        check_eq(
            "direct sliced desc limit 2 offset 1",
            direct_sliced,
            vec![vec!["A3".to_owned(), "A2".to_owned()], vec![]],
        )?;
        check_eq(
            "offset skips sparse parent",
            direct_offset_empty_bucket,
            vec![vec!["A3".to_owned(), "A4".to_owned()], vec![]],
        )?;
        check_eq(
            "duplicate parent slices",
            duplicate_parent_sliced,
            vec![
                vec!["A1".to_owned(), "A2".to_owned()],
                vec!["B1".to_owned()],
                vec!["A1".to_owned(), "A2".to_owned()],
            ],
        )?;
        check_eq(
            "zero limit buckets",
            zero_limit_buckets,
            vec![Vec::<String>::new(), Vec::<String>::new()],
        )?;
        check_eq("zero limit queries", zero_limit_queries, 0)?;
        check_eq("conflict refused", conflict_refused, true)?;
        check_eq("conflict queries", conflict_queries, 0)?;
        check_eq(
            "via sliced",
            via_sliced,
            vec![
                vec!["C3".to_owned(), "C2".to_owned()],
                vec!["C1".to_owned()],
            ],
        )?;
        check_eq(
            "linked paired sliced",
            linked_paired_sliced,
            vec![
                ("North".to_owned(), vec!["A1".to_owned(), "A2".to_owned()]),
                ("South".to_owned(), vec!["B1".to_owned()]),
            ],
        )?;
        check_eq(
            "read-only sliced",
            ro_sliced,
            vec![vec!["A4".to_owned()], vec!["B1".to_owned()]],
        )?;
        Ok(())
    }

    verify(produce().await)
}

// [spec:pgorm:req:n-plus-one.per-parent-turso/test]
#[cfg(feature = "turso")]
#[tokio::test]
async fn per_parent_limit_refuses_explicitly_on_turso() -> Result<(), String> {
    struct Observed {
        error_msg: String,
    }

    async fn produce() -> Result<Observed, String> {
        async {
            let config: pgorm::Config = ":memory:".parse().expect("valid native config");
            let pool = pgorm::connect(config);
            let conn = pool.get().await?;
            let parents = vec![bakery::Model {
                id: 1,
                name: "One".to_owned(),
                profit_margin: 1.0,
            }];
            let err = parents
                .load_many(baker::Entity::find().limit_per_parent(2), &conn)
                .await
                .expect_err("native Turso must refuse unsupported per-parent LATERAL");
            Ok::<_, Error>(Observed {
                error_msg: err.to_string(),
            })
        }
        .await
        .map_err(|err| err.to_string())
    }

    fn verify(res: Result<Observed, String>) -> Result<(), String> {
        let Observed { error_msg } = res?;
        if !error_msg.contains("per-parent") && !error_msg.contains("LATERAL") {
            return Err(format!(
                "expected actionable Turso refusal, got: {error_msg}"
            ));
        }
        Ok(())
    }

    verify(produce().await)
}
