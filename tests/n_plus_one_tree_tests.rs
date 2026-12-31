use pgorm::{
    ActiveModel, Column, Connection, Entity, Error, Every, Include, Linked, QueryFilter,
    QueryOrder, QuerySelect, Relation, RelationDef, Schema, TreeStrategy, connect_read_only,
    metric::{BudgetedConnection, QueryBudget},
    set,
    tests_cfg::scoped::{CompanyAdmin, CompanyId, Member, UserId, company, note},
};

use crate::common::{
    TestContext,
    bakery_chain::{baker, bakery, cake, cakes_bakers, create_tables},
    setup::rust_dec,
};

#[derive(Clone)]
struct BakeryToCakeBakers;
impl Linked for BakeryToCakeBakers {
    type FromEntity = bakery::Entity;
    type ToEntity = baker::Entity;

    fn link(&self) -> Vec<RelationDef> {
        vec![
            bakery::Relation::Cake.def(),
            cakes_bakers::Relation::Cake.def().rev(),
            cakes_bakers::Relation::Baker.def(),
        ]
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

// [spec:pgorm:def:n-plus-one.tree/test]
// [spec:pgorm:sem:n-plus-one.tree.batched/test]
#[tokio::test]
async fn select_tree_batched_multi_branch_and_nested() -> Result<(), String> {
    #[derive(Debug)]
    struct Observed {
        root_names: Vec<String>,
        bakers_per_root: Vec<Vec<String>>,
        cakes_and_via_bakers: Vec<Vec<(String, Vec<String>)>>,
        linked_bakers: Vec<Vec<String>>,
        tree_queries: usize,
        belongs_to_bakery: Option<String>,
        empty_root_queries: usize,
        zero_limit_queries: usize,
        zero_limit_cakes: Vec<usize>,
        duplicate_refused: bool,
        conflict_refused: bool,
        scoped_notes: Vec<(String, Vec<String>)>,
    }

    async fn produce() -> Result<Observed, String> {
        async {
            let ctx = TestContext::new("n_plus_one_tree_batched").await;
            create_tables(&ctx.db).await?;
            let conn = ctx.db.get().await?;

            // Create 3 bakeries so root LIMIT 2 exercises slicing alongside multi-branch eager load.
            let b1 = bakery::ActiveModel {
                name: set("Alpha Bakery"),
                profit_margin: set(1.5),
                ..Default::default()
            }
            .insert(&conn)
            .await?;
            let b2 = bakery::ActiveModel {
                name: set("Beta Bakery"),
                profit_margin: set(2.5),
                ..Default::default()
            }
            .insert(&conn)
            .await?;
            let _b3 = bakery::ActiveModel {
                name: set("Gamma Bakery"),
                profit_margin: set(3.5),
                ..Default::default()
            }
            .insert(&conn)
            .await?;

            let mut b1_bakers = Vec::new();
            for name in ["Alice", "Bob", "Carol"] {
                let row = baker::ActiveModel {
                    name: set(name),
                    contact_details: set(serde_json::json!({})),
                    bakery_id: set(Some(b1.id)),
                    ..Default::default()
                }
                .insert(&conn)
                .await?;
                b1_bakers.push(row);
            }
            let b2_baker = baker::ActiveModel {
                name: set("Dave"),
                contact_details: set(serde_json::json!({})),
                bakery_id: set(Some(b2.id)),
                ..Default::default()
            }
            .insert(&conn)
            .await?;

            let c1 = cake::ActiveModel {
                name: set("Brioche"),
                price: set(rust_dec(5)),
                bakery_id: set(Some(b1.id)),
                gluten_free: set(false),
                ..Default::default()
            }
            .insert(&conn)
            .await?;
            let c2 = cake::ActiveModel {
                name: set("Croissant"),
                price: set(rust_dec(4)),
                bakery_id: set(Some(b1.id)),
                gluten_free: set(false),
                ..Default::default()
            }
            .insert(&conn)
            .await?;
            let c3 = cake::ActiveModel {
                name: set("Danish"),
                price: set(rust_dec(6)),
                bakery_id: set(Some(b2.id)),
                gluten_free: set(true),
                ..Default::default()
            }
            .insert(&conn)
            .await?;

            for (cake_id, baker_id) in [
                (c1.id, b1_bakers[0].id),
                (c1.id, b1_bakers[1].id),
                (c2.id, b1_bakers[2].id),
                (c3.id, b2_baker.id),
            ] {
                cakes_bakers::ActiveModel {
                    cake_id: set(cake_id),
                    baker_id: set(baker_id),
                }
                .insert(&conn)
                .await?;
            }

            // Execute on a read-only connection wrapped in a QueryBudget.
            let ro_pool = connect_read_only(ctx.config())?;
            let ro_conn = ro_pool.get().await?;
            let budget = QueryBudget::record(Some(10), None);
            let bconn = BudgetedConnection::new(ro_conn, budget.clone());

            // 1 root + 4 edges (bakers, cakes, cake->bakers via, linked) = 5 queries max.
            let trees = bakery::Entity::find()
                .order_by_asc(bakery::Column::Id)
                .limit(2)
                .tree()
                .include(
                    Include::<bakery::Entity>::has_many::<baker::Entity>("bakers")
                        .order_by_desc(baker::Column::Id)
                        .limit_per_parent(2),
                )
                .include(
                    Include::<bakery::Entity>::has_many::<cake::Entity>("cakes")
                        .order_by_asc(cake::Column::Id)
                        .include(
                            Include::<cake::Entity>::many_via::<baker::Entity>("makers")
                                .order_by_asc(baker::Column::Id),
                        ),
                )
                .include(
                    Include::<bakery::Entity>::linked("cake_bakers", BakeryToCakeBakers)
                        .order_by_asc(baker::Column::Id),
                )
                .all(&bconn)
                .await?;
            let tree_queries = budget.report().total_queries();

            let root_names: Vec<String> = trees.iter().map(|n| n.model.name.clone()).collect();
            let mut bakers_per_root = Vec::new();
            let mut cakes_and_via_bakers = Vec::new();
            let mut linked_bakers = Vec::new();
            for node in &trees {
                let bakers = node
                    .many::<baker::Entity>("bakers")?
                    .iter()
                    .map(|b| b.model.name.clone())
                    .collect();
                bakers_per_root.push(bakers);

                let mut cakes_out = Vec::new();
                for cake_node in node.many::<cake::Entity>("cakes")? {
                    let makers = cake_node
                        .many::<baker::Entity>("makers")?
                        .iter()
                        .map(|m| m.model.name.clone())
                        .collect();
                    cakes_out.push((cake_node.model.name.clone(), makers));
                }
                cakes_and_via_bakers.push(cakes_out);

                let linked = node
                    .many::<baker::Entity>("cake_bakers")?
                    .iter()
                    .map(|b| b.model.name.clone())
                    .collect();
                linked_bakers.push(linked);
            }

            // To-one belongs_to branch via SelectTree::one.
            let cake_tree = cake::Entity::find()
                .filter(cake::Column::Id.eq(c3.id))
                .tree()
                .include(Include::<cake::Entity>::belongs_to::<bakery::Entity>(
                    "bakery",
                ))
                .one(&bconn)
                .await?;
            let belongs_to_bakery = cake_tree
                .one::<bakery::Entity>("bakery")?
                .map(|b| b.model.name.clone());

            // Empty root short-circuits all descendant edges (1 query total).
            let empty_budget = QueryBudget::record(None, None);
            let empty_conn = BudgetedConnection::new(ro_pool.get().await?, empty_budget.clone());
            let _ = bakery::Entity::find()
                .filter(bakery::Column::Id.eq(-999))
                .tree()
                .include(
                    Include::<bakery::Entity>::has_many::<cake::Entity>("cakes")
                        .include(Include::<cake::Entity>::many_via::<baker::Entity>("makers")),
                )
                .all(&empty_conn)
                .await?;
            let empty_root_queries = empty_budget.report().total_queries();

            // limit_per_parent(0) short-circuits the branch AND its nested children (1 query total).
            let zero_budget = QueryBudget::record(None, None);
            let zero_conn = BudgetedConnection::new(ro_pool.get().await?, zero_budget.clone());
            let zero_trees = bakery::Entity::find()
                .order_by_asc(bakery::Column::Id)
                .limit(2)
                .tree()
                .include(
                    Include::<bakery::Entity>::has_many::<cake::Entity>("cakes")
                        .limit_per_parent(0)
                        .include(Include::<cake::Entity>::many_via::<baker::Entity>("makers")),
                )
                .all(&zero_conn)
                .await?;
            let zero_limit_queries = zero_budget.report().total_queries();
            let mut zero_limit_cakes = Vec::new();
            for node in &zero_trees {
                zero_limit_cakes.push(node.many::<cake::Entity>("cakes")?.len());
            }

            // Duplicate branch names and conflicting limits refused before any SQL.
            let dup_err = bakery::Entity::find()
                .tree()
                .include(Include::<bakery::Entity>::has_many::<baker::Entity>("dup"))
                .include(Include::<bakery::Entity>::has_many::<cake::Entity>("dup"))
                .all(&zero_conn)
                .await;
            let conflict_err = bakery::Entity::find()
                .tree()
                .include(Include::<bakery::Entity>::has_many_with::<cake::Entity, _>(
                    "cakes",
                    cake::Entity::find().limit(1).limit_per_parent(1),
                ))
                .all(&zero_conn)
                .await;

            // Scoped entities enforce scopes across root and child branches.
            let schema = Schema::new();
            conn.batch_execute(
                &schema
                    .create_table_from_entity(company::Entity)?
                    .to_string(),
            )
            .await?;
            conn.batch_execute(&schema.create_table_from_entity(note::Entity)?.to_string())
                .await?;
            let admin1 = CompanyAdmin {
                company: CompanyId(10),
                users: Every::default(),
            };
            let admin2 = CompanyAdmin {
                company: CompanyId(20),
                users: Every::default(),
            };
            let m1 = Member {
                company: CompanyId(10),
                user: UserId(1),
            };
            let m2 = Member {
                company: CompanyId(20),
                user: UserId(2),
            };
            company::ActiveModel {
                id: set(CompanyId(10)),
                name: set("Co10"),
            }
            .insert_for(&admin1, &conn)
            .await?;
            company::ActiveModel {
                id: set(CompanyId(20)),
                name: set("Co20"),
            }
            .insert_for(&admin2, &conn)
            .await?;
            note::ActiveModel {
                body: set("c10-note"),
                ..Default::default()
            }
            .insert_for(&m1, &conn)
            .await?;
            note::ActiveModel {
                body: set("c20-note"),
                ..Default::default()
            }
            .insert_for(&m2, &conn)
            .await?;

            let scoped_trees = company::Entity::find_for(&admin1)
                .tree()
                .include(
                    Include::<company::Entity>::has_many_with::<note::Entity, _>(
                        "notes",
                        note::Entity::find_for(&admin1),
                    ),
                )
                .all(&conn)
                .await?;
            let mut scoped_notes = Vec::new();
            for node in &scoped_trees {
                let bodies = node
                    .many::<note::Entity>("notes")?
                    .iter()
                    .map(|n| n.model.body.clone())
                    .collect();
                scoped_notes.push((node.model.name.clone(), bodies));
            }

            Ok::<_, Error>(Observed {
                root_names,
                bakers_per_root,
                cakes_and_via_bakers,
                linked_bakers,
                tree_queries,
                belongs_to_bakery,
                empty_root_queries,
                zero_limit_queries,
                zero_limit_cakes,
                duplicate_refused: dup_err.is_err(),
                conflict_refused: conflict_err.is_err(),
                scoped_notes,
            })
        }
        .await
        .map_err(|err| err.to_string())
    }

    fn verify(res: Result<Observed, String>) -> Result<(), String> {
        let Observed {
            root_names,
            bakers_per_root,
            cakes_and_via_bakers,
            linked_bakers,
            tree_queries,
            belongs_to_bakery,
            empty_root_queries,
            zero_limit_queries,
            zero_limit_cakes,
            duplicate_refused,
            conflict_refused,
            scoped_notes,
        } = res?;

        check_eq(
            "root names with LIMIT 2",
            root_names,
            vec!["Alpha Bakery".to_owned(), "Beta Bakery".to_owned()],
        )?;
        check_eq(
            "top-2 bakers descending per bakery",
            bakers_per_root,
            vec![
                vec!["Carol".to_owned(), "Bob".to_owned()],
                vec!["Dave".to_owned()],
            ],
        )?;
        check_eq(
            "nested cakes -> via makers without Cartesian duplication",
            cakes_and_via_bakers,
            vec![
                vec![
                    (
                        "Brioche".to_owned(),
                        vec!["Alice".to_owned(), "Bob".to_owned()],
                    ),
                    ("Croissant".to_owned(), vec!["Carol".to_owned()]),
                ],
                vec![("Danish".to_owned(), vec!["Dave".to_owned()])],
            ],
        )?;
        check_eq(
            "linked bakery -> cake -> bakers",
            linked_bakers,
            vec![
                vec!["Alice".to_owned(), "Bob".to_owned(), "Carol".to_owned()],
                vec!["Dave".to_owned()],
            ],
        )?;
        check_eq("total tree queries <= 1 + 4 edges", tree_queries, 5)?;
        check_eq(
            "belongs_to branch",
            belongs_to_bakery,
            Some("Beta Bakery".to_owned()),
        )?;
        check_eq("empty root issues only root query", empty_root_queries, 1)?;
        check_eq(
            "limit_per_parent(0) short-circuits branch and descendants",
            zero_limit_queries,
            1,
        )?;
        check_eq("zero-limit buckets are empty", zero_limit_cakes, vec![0, 0])?;
        check_eq("duplicate branch name refused", duplicate_refused, true)?;
        check_eq(
            "limit + limit_per_parent conflict refused",
            conflict_refused,
            true,
        )?;
        check_eq(
            "scoped tree loads only admin1 company and notes",
            scoped_notes,
            vec![("Co10".to_owned(), vec!["c10-note".to_owned()])],
        )?;
        Ok(())
    }

    verify(produce().await)
}

mod blob_parent {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, Entity)]
    #[pgorm(table_name = "lj_blob_parent")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        pub title: String,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {
        #[pgorm(has_many = super::blob_child::Entity)]
        BlobChild,
        #[pgorm(has_many = super::secret_child::Entity)]
        SecretChild,
    }
}

mod blob_child {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, Entity)]
    #[pgorm(table_name = "lj_blob_child")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        pub parent_id: i32,
        pub payload: Vec<u8>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {
        #[pgorm(
            belongs_to = super::blob_parent::Entity,
            from = Column::ParentId,
            to = super::blob_parent::Column::Id
        )]
        Parent,
    }
}

mod secret_child {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, Entity)]
    #[pgorm(table_name = "lj_secret_child")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        pub parent_id: i32,
        pub token: pgorm::Redacted<String>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {
        #[pgorm(
            belongs_to = super::blob_parent::Entity,
            from = Column::ParentId,
            to = super::blob_parent::Column::Id
        )]
        Parent,
    }
}

// [spec:pgorm:sem:n-plus-one.tree.lateral-json/test]
#[tokio::test]
async fn tree_lateral_json_matches_batched_output() -> Result<(), String> {
    #[derive(Debug, PartialEq)]
    struct Snapshot {
        roots: Vec<String>,
        bakers: Vec<Vec<String>>,
        cakes_makers: Vec<Vec<(String, Vec<String>)>>,
        linked_bakers: Vec<Vec<String>>,
    }

    #[derive(Debug)]
    struct Observed {
        batched: Snapshot,
        lateral: Snapshot,
        lateral_queries: usize,
        belongs_to_bakery: Option<String>,
        bytea_refused_before_sql: bool,
        redacted_refused_before_sql: bool,
        refused_queries: usize,
        turso_refused: bool,
    }

    fn build_tree(strategy: TreeStrategy) -> pgorm::SelectTree<bakery::Entity> {
        bakery::Entity::find()
            .order_by_asc(bakery::Column::Id)
            .limit(2)
            .tree()
            .strategy(strategy)
            .include(
                Include::<bakery::Entity>::has_many::<baker::Entity>("bakers")
                    .order_by_desc(baker::Column::Id)
                    .limit_per_parent(2),
            )
            .include(
                Include::<bakery::Entity>::has_many::<cake::Entity>("cakes")
                    .order_by_asc(cake::Column::Id)
                    .include(
                        Include::<cake::Entity>::many_via::<baker::Entity>("makers")
                            .order_by_asc(baker::Column::Id),
                    ),
            )
            .include(
                Include::<bakery::Entity>::linked("cake_bakers", BakeryToCakeBakers)
                    .order_by_asc(baker::Column::Id),
            )
    }

    fn snapshot(nodes: &[pgorm::TreeNode<bakery::Model>]) -> Result<Snapshot, Error> {
        let roots = nodes.iter().map(|n| n.model.name.clone()).collect();
        let mut bakers = Vec::new();
        let mut cakes_makers = Vec::new();
        let mut linked_bakers = Vec::new();
        for node in nodes {
            bakers.push(
                node.many::<baker::Entity>("bakers")?
                    .iter()
                    .map(|b| b.model.name.clone())
                    .collect(),
            );
            let mut cm = Vec::new();
            for c in node.many::<cake::Entity>("cakes")? {
                let makers = c
                    .many::<baker::Entity>("makers")?
                    .iter()
                    .map(|m| m.model.name.clone())
                    .collect();
                cm.push((c.model.name.clone(), makers));
            }
            cakes_makers.push(cm);
            linked_bakers.push(
                node.many::<baker::Entity>("cake_bakers")?
                    .iter()
                    .map(|b| b.model.name.clone())
                    .collect(),
            );
        }
        Ok(Snapshot {
            roots,
            bakers,
            cakes_makers,
            linked_bakers,
        })
    }

    async fn produce() -> Result<Observed, String> {
        async {
            let ctx = TestContext::new("n_plus_one_tree_lateral_json").await;
            create_tables(&ctx.db).await?;
            let conn = ctx.db.get().await?;

            let b1 = bakery::ActiveModel {
                name: set("North Bakery"),
                profit_margin: set(2.0),
                ..Default::default()
            }
            .insert(&conn)
            .await?;
            let b2 = bakery::ActiveModel {
                name: set("South Bakery"),
                profit_margin: set(3.0),
                ..Default::default()
            }
            .insert(&conn)
            .await?;
            let _b3 = bakery::ActiveModel {
                name: set("West Bakery"),
                profit_margin: set(4.0),
                ..Default::default()
            }
            .insert(&conn)
            .await?;

            let mut b1_bakers = Vec::new();
            for name in ["Ann", "Ben", "Cid"] {
                b1_bakers.push(
                    baker::ActiveModel {
                        name: set(name),
                        contact_details: set(serde_json::json!({"role": name})),
                        bakery_id: set(Some(b1.id)),
                        ..Default::default()
                    }
                    .insert(&conn)
                    .await?,
                );
            }
            let b2_baker = baker::ActiveModel {
                name: set("Dan"),
                contact_details: set(serde_json::json!({"role": "Dan"})),
                bakery_id: set(Some(b2.id)),
                ..Default::default()
            }
            .insert(&conn)
            .await?;

            let c1 = cake::ActiveModel {
                name: set("Babka"),
                price: set(rust_dec(9)),
                bakery_id: set(Some(b1.id)),
                gluten_free: set(false),
                ..Default::default()
            }
            .insert(&conn)
            .await?;
            let c2 = cake::ActiveModel {
                name: set("Challah"),
                price: set(rust_dec(7)),
                bakery_id: set(Some(b1.id)),
                gluten_free: set(false),
                ..Default::default()
            }
            .insert(&conn)
            .await?;
            let c3 = cake::ActiveModel {
                name: set("Eclair"),
                price: set(rust_dec(5)),
                bakery_id: set(Some(b2.id)),
                gluten_free: set(true),
                ..Default::default()
            }
            .insert(&conn)
            .await?;

            for (cake_id, baker_id) in [
                (c1.id, b1_bakers[0].id),
                (c1.id, b1_bakers[1].id),
                (c2.id, b1_bakers[2].id),
                (c3.id, b2_baker.id),
            ] {
                cakes_bakers::ActiveModel {
                    cake_id: set(cake_id),
                    baker_id: set(baker_id),
                }
                .insert(&conn)
                .await?;
            }

            let batched_nodes = build_tree(TreeStrategy::Batched).all(&conn).await?;
            let batched = snapshot(&batched_nodes)?;

            let ro_pool = connect_read_only(ctx.config())?;
            let ro_conn = ro_pool.get().await?;
            let budget = QueryBudget::record(Some(1), None);
            let bconn = BudgetedConnection::new(ro_conn, budget.clone());

            let lateral_nodes = build_tree(TreeStrategy::LateralJson).all(&bconn).await?;
            let lateral_queries = budget.report().total_queries();
            let lateral = snapshot(&lateral_nodes)?;

            // To-one belongs_to branch under LateralJson uses to_jsonb.
            let cake_node = cake::Entity::find()
                .filter(cake::Column::Id.eq(c3.id))
                .tree()
                .strategy(TreeStrategy::LateralJson)
                .include(Include::<cake::Entity>::belongs_to::<bakery::Entity>(
                    "bakery",
                ))
                .one(&conn)
                .await?;
            let belongs_to_bakery = cake_node
                .one::<bakery::Entity>("bakery")?
                .map(|b| b.model.name.clone());

            // Lossy BYTEA and masked Redacted columns refused before any SQL runs.
            let refuse_budget = QueryBudget::record(Some(0), None);
            let refuse_conn = BudgetedConnection::new(ro_pool.get().await?, refuse_budget.clone());
            let bytea_err = blob_parent::Entity::find()
                .tree()
                .strategy(TreeStrategy::LateralJson)
                .include(Include::<blob_parent::Entity>::has_many::<blob_child::Entity>("blobs"))
                .all(&refuse_conn)
                .await;
            let redacted_err = blob_parent::Entity::find()
                .tree()
                .strategy(TreeStrategy::LateralJson)
                .include(Include::<blob_parent::Entity>::has_many::<
                    secret_child::Entity,
                >("secrets"))
                .all(&refuse_conn)
                .await;
            let refused_queries = refuse_budget.report().total_queries();

            #[cfg(feature = "turso")]
            let turso_refused = {
                let pool = pgorm::connect(":memory:".parse()?);
                let tconn = pool.get().await?;
                let err = bakery::Entity::find()
                    .tree()
                    .strategy(TreeStrategy::LateralJson)
                    .include(Include::<bakery::Entity>::has_many::<baker::Entity>(
                        "bakers",
                    ))
                    .all(&tconn)
                    .await;
                err.is_err()
            };
            #[cfg(not(feature = "turso"))]
            let turso_refused = true;

            Ok::<_, Error>(Observed {
                batched,
                lateral,
                lateral_queries,
                belongs_to_bakery,
                bytea_refused_before_sql: bytea_err
                    .err()
                    .is_some_and(|e| e.to_string().contains("Bytea")),
                redacted_refused_before_sql: redacted_err
                    .err()
                    .is_some_and(|e| e.to_string().contains("masked or personal-data")),
                refused_queries,
                turso_refused,
            })
        }
        .await
        .map_err(|err| err.to_string())
    }

    fn verify(res: Result<Observed, String>) -> Result<(), String> {
        let Observed {
            batched,
            lateral,
            lateral_queries,
            belongs_to_bakery,
            bytea_refused_before_sql,
            redacted_refused_before_sql,
            refused_queries,
            turso_refused,
        } = res?;

        check_eq(
            "LateralJson output matches Batched exactly",
            lateral,
            batched,
        )?;
        check_eq("LateralJson runs in 1 single query", lateral_queries, 1)?;
        check_eq(
            "LateralJson belongs_to branch",
            belongs_to_bakery,
            Some("South Bakery".to_owned()),
        )?;
        check_eq(
            "BYTEA column refused before SQL",
            bytea_refused_before_sql,
            true,
        )?;
        check_eq(
            "Redacted column refused before SQL",
            redacted_refused_before_sql,
            true,
        )?;
        check_eq("refused LateralJson sends 0 queries", refused_queries, 0)?;
        check_eq(
            "native Turso refuses LateralJson explicitly",
            turso_refused,
            true,
        )?;
        Ok(())
    }

    verify(produce().await)
}
