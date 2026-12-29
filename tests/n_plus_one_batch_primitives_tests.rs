use crate::common;

use common::{TestContext, bakery_chain::*};
use pgorm::metric::{InstrumentedConnection, MetricsCollector, QueryContext};
use pgorm::tests_cfg::scoped::{CompanyAdmin, CompanyId, Member, UserId, company, note};
use pgorm::{
    ActiveModel, Connection, ConnectionMut, Entity, Error, Every, Linked, LoadRelated, QueryOrder,
    Relation, RelationDef, Schema, Statement, set,
};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;

#[derive(Clone, Default)]
struct CountingMetrics {
    queries: Arc<AtomicUsize>,
}

impl CountingMetrics {
    fn count(&self) -> usize {
        self.queries.load(Ordering::SeqCst)
    }

    fn reset(&self) {
        self.queries.store(0, Ordering::SeqCst);
    }
}

#[async_trait::async_trait]
impl MetricsCollector for CountingMetrics {
    async fn record_query_success(
        &self,
        _query: QueryContext<'_>,
        _duration: Duration,
        _rows: Option<u64>,
    ) {
        self.queries.fetch_add(1, Ordering::SeqCst);
    }

    async fn record_query_error(
        &self,
        _query: QueryContext<'_>,
        _duration: Duration,
        _error: &Error,
    ) {
        self.queries.fetch_add(1, Ordering::SeqCst);
    }

    async fn record_connection_acquired(&self, _duration: Duration) {}
    async fn record_connection_error(&self, _duration: Duration, _error: &Error) {}
    async fn record_transaction_begin(&self, _duration: Duration) {}
    async fn record_transaction_commit(&self, _duration: Duration) {}
    async fn record_transaction_rollback(&self, _duration: Duration) {}
}

async fn insert_bakery(db: &impl ConnectionMut, name: &str) -> Result<bakery::Model, Error> {
    bakery::ActiveModel {
        name: set(name),
        profit_margin: set(1.0),
        ..Default::default()
    }
    .insert(db)
    .await
}

async fn insert_baker(
    db: &impl ConnectionMut,
    name: &str,
    bakery_id: i32,
) -> Result<baker::Model, Error> {
    baker::ActiveModel {
        name: set(name),
        contact_details: set(serde_json::json!({})),
        bakery_id: set(Some(bakery_id)),
        ..Default::default()
    }
    .insert(db)
    .await
}

async fn insert_cake(
    db: &impl ConnectionMut,
    name: &str,
    bakery_id: i32,
) -> Result<cake::Model, Error> {
    cake::ActiveModel {
        name: set(name),
        price: set(rust_decimal::Decimal::ONE),
        gluten_free: set(false),
        bakery_id: set(Some(bakery_id)),
        ..Default::default()
    }
    .insert(db)
    .await
}

async fn insert_cake_baker(
    db: &impl ConnectionMut,
    cake_id: i32,
    baker_id: i32,
) -> Result<cakes_bakers::Model, Error> {
    cakes_bakers::ActiveModel {
        cake_id: set(cake_id),
        baker_id: set(baker_id),
    }
    .insert(db)
    .await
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

// [spec:pgorm:req:n-plus-one.find-by-ids/test]
#[pgorm_macros::test]
async fn find_by_ids_unary_composite_aligned() -> Result<(), String> {
    struct Observed {
        empty_all_len: usize,
        empty_aligned_len: usize,
        empty_queries: usize,
        unary_sql: String,
        unary_param_count: usize,
        unary_queries: usize,
        unary_rows: Vec<bakery::Model>,
        aligned_queries: usize,
        aligned_rows: Vec<Option<bakery::Model>>,
        composite_sql: String,
        composite_param_count: usize,
        composite_queries: usize,
        composite_aligned: Vec<Option<(i32, i32)>>,
        b1: bakery::Model,
        b2: bakery::Model,
        b3: bakery::Model,
        c1_id: i32,
        c2_id: i32,
        baker1_id: i32,
        baker2_id: i32,
    }

    async fn produce() -> Result<Observed, String> {
        async {
            let ctx = TestContext::new("n_plus_one_find_by_ids_unary_composite").await;
            create_tables(&ctx.db).await?;
            let conn = ctx.db.get().await?;
            let metrics = CountingMetrics::default();
            let db = InstrumentedConnection::new(conn, metrics.clone());

            let b1 = insert_bakery(&db, "Alpha Bakery").await?;
            let b2 = insert_bakery(&db, "Beta Bakery").await?;
            let b3 = insert_bakery(&db, "Gamma Bakery").await?;

            let c1 = insert_cake(&db, "Cheesecake", b1.id).await?;
            let c2 = insert_cake(&db, "Mud Cake", b1.id).await?;
            let baker1 = insert_baker(&db, "Alice", b1.id).await?;
            let baker2 = insert_baker(&db, "Bob", b2.id).await?;

            insert_cake_baker(&db, c1.id, baker1.id).await?;
            insert_cake_baker(&db, c2.id, baker1.id).await?;
            insert_cake_baker(&db, c2.id, baker2.id).await?;

            metrics.reset();
            let empty_all = bakery::Entity::find_by_ids(Vec::<i32>::new())
                .all(&db)
                .await?;
            let empty_aligned = bakery::Entity::find_by_ids(Vec::<i32>::new())
                .all_aligned(&db)
                .await?;
            let empty_queries = metrics.count();

            let ro = db.read_only();
            let query = bakery::Entity::find_by_ids([b3.id, b1.id, b3.id, 9999])
                .order_by_asc(bakery::Column::Id);
            let (unary_sql, unary_vals) = query.build();
            metrics.reset();
            let unary_rows = query.all(&ro).await?;
            let unary_queries = metrics.count();

            metrics.reset();
            let aligned_rows = bakery::Entity::find_by_ids([b3.id, 9999, b1.id, b3.id, b2.id])
                .all_aligned(&ro)
                .await?;
            let aligned_queries = metrics.count();

            let cb_query = cakes_bakers::Entity::find_by_ids([
                (c2.id, baker2.id),
                (c1.id, baker2.id),
                (c1.id, baker1.id),
                (c2.id, baker2.id),
            ]);
            let (composite_sql, cb_vals) = cb_query.build();
            metrics.reset();
            let cb_rows = cb_query.all_aligned(&ro).await?;
            let composite_queries = metrics.count();

            drop(db);
            ctx.delete().await;

            Ok::<_, Error>(Observed {
                empty_all_len: empty_all.len(),
                empty_aligned_len: empty_aligned.len(),
                empty_queries,
                unary_sql,
                unary_param_count: unary_vals.0.len(),
                unary_queries,
                unary_rows,
                aligned_queries,
                aligned_rows,
                composite_sql,
                composite_param_count: cb_vals.0.len(),
                composite_queries,
                composite_aligned: cb_rows
                    .into_iter()
                    .map(|m| m.map(|row| (row.cake_id, row.baker_id)))
                    .collect(),
                b1,
                b2,
                b3,
                c1_id: c1.id,
                c2_id: c2.id,
                baker1_id: baker1.id,
                baker2_id: baker2.id,
            })
        }
        .await
        .map_err(|err| err.to_string())
    }

    fn verify(res: Result<Observed, String>) -> Result<(), String> {
        let Observed {
            empty_all_len,
            empty_aligned_len,
            empty_queries,
            unary_sql,
            unary_param_count,
            unary_queries,
            unary_rows,
            aligned_queries,
            aligned_rows,
            composite_sql,
            composite_param_count,
            composite_queries,
            composite_aligned,
            b1,
            b2,
            b3,
            c1_id,
            c2_id,
            baker1_id,
            baker2_id,
        } = res?;

        check_eq("empty all len", empty_all_len, 0)?;
        check_eq("empty aligned len", empty_aligned_len, 0)?;
        check_eq("empty query count", empty_queries, 0)?;
        if !unary_sql.contains(r#""bakery"."id" = ANY($1)"#) {
            return Err(format!("unary SQL missing = ANY($1): {unary_sql}"));
        }
        check_eq("unary param count", unary_param_count, 1)?;
        check_eq("unary query count", unary_queries, 1)?;
        check_eq("unary rows", unary_rows, vec![b1.clone(), b3.clone()])?;
        check_eq("aligned query count", aligned_queries, 1)?;
        check_eq(
            "aligned rows",
            aligned_rows,
            vec![Some(b3.clone()), None, Some(b1), Some(b3), Some(b2)],
        )?;
        if !composite_sql.contains("UNNEST(") {
            return Err(format!("composite SQL missing UNNEST: {composite_sql}"));
        }
        check_eq("composite param count", composite_param_count, 2)?;
        check_eq("composite query count", composite_queries, 1)?;
        check_eq(
            "composite aligned",
            composite_aligned,
            vec![
                Some((c2_id, baker2_id)),
                None,
                Some((c1_id, baker1_id)),
                Some((c2_id, baker2_id)),
            ],
        )?;
        Ok(())
    }

    verify(produce().await)
}

// [spec:pgorm:req:n-plus-one.find-by-ids/test]
#[pgorm_macros::test]
async fn find_by_ids_for_enforces_scopes() -> Result<(), String> {
    struct Observed {
        aligned: Vec<Option<note::Model>>,
        all: Vec<note::Model>,
        n1: note::Model,
    }

    async fn produce() -> Result<Observed, String> {
        async {
            let ctx = TestContext::new("n_plus_one_find_by_ids_scoped").await;
            let conn = ctx.db.get().await?;

            let schema = Schema::new();
            conn.execute(
                &schema
                    .create_table_from_entity(company::Entity)?
                    .to_string(),
                &[],
            )
            .await?;
            conn.execute(
                &schema.create_table_from_entity(note::Entity)?.to_string(),
                &[],
            )
            .await?;

            let m1 = Member {
                company: CompanyId(1),
                user: UserId(10),
            };
            let m2 = Member {
                company: CompanyId(2),
                user: UserId(20),
            };
            company::ActiveModel {
                id: set(CompanyId(1)),
                name: set("Acme"),
            }
            .insert_for(&m1, &conn)
            .await?;
            company::ActiveModel {
                id: set(CompanyId(2)),
                name: set("Globex"),
            }
            .insert_for(&m2, &conn)
            .await?;

            let n1 = note::ActiveModel {
                body: set("tenant-1-note"),
                ..Default::default()
            }
            .insert_for(&m1, &conn)
            .await?;
            let n2 = note::ActiveModel {
                body: set("tenant-2-note"),
                ..Default::default()
            }
            .insert_for(&m2, &conn)
            .await?;

            let aligned = note::Entity::find_by_ids_for(&m1, [n1.id, n2.id])
                .all_aligned(&conn)
                .await?;
            let all = note::Entity::find_by_ids_for(&m1, [n1.id, n2.id])
                .all(&conn)
                .await?;

            drop(conn);
            ctx.delete().await;
            Ok::<_, Error>(Observed { aligned, all, n1 })
        }
        .await
        .map_err(|err| err.to_string())
    }

    fn verify(res: Result<Observed, String>) -> Result<(), String> {
        let Observed { aligned, all, n1 } = res?;
        check_eq("scoped aligned", aligned, vec![Some(n1.clone()), None])?;
        check_eq("scoped all", all, vec![n1])?;
        Ok(())
    }

    verify(produce().await)
}

struct BakeryToBakersThroughCakes;

impl Linked for BakeryToBakersThroughCakes {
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

// [spec:pgorm:sem:n-plus-one.load-linked/test]
// [spec:pgorm:req:n-plus-one.paired-loaders/test]
#[pgorm_macros::test]
async fn load_linked_and_paired_batch() -> Result<(), String> {
    struct Observed {
        empty_len: usize,
        empty_queries: usize,
        linked_queries: usize,
        linked: Vec<Vec<baker::Model>>,
        paired_many_queries: usize,
        paired_many: Vec<(bakery::Model, Vec<baker::Model>)>,
        paired_one: Vec<(baker::Model, Option<bakery::Model>)>,
        paired_via: Vec<(cake::Model, Vec<baker::Model>)>,
        paired_linked: Vec<(bakery::Model, Vec<baker::Model>)>,
        b1: bakery::Model,
        b2: bakery::Model,
        b3: bakery::Model,
        baker1: baker::Model,
        baker2: baker::Model,
        baker3: baker::Model,
        cake1: cake::Model,
        cake2: cake::Model,
    }

    async fn produce() -> Result<Observed, String> {
        async {
            let ctx = TestContext::new("n_plus_one_load_linked_and_paired").await;
            create_tables(&ctx.db).await?;
            let conn = ctx.db.get().await?;
            let metrics = CountingMetrics::default();
            let db = InstrumentedConnection::new(conn, metrics.clone());

            let b1 = insert_bakery(&db, "SeaSide").await?;
            let b2 = insert_bakery(&db, "Offshore").await?;
            let b3 = insert_bakery(&db, "Empty Bakery").await?;

            let baker1 = insert_baker(&db, "Alice", b1.id).await?;
            let baker2 = insert_baker(&db, "Bob", b1.id).await?;
            let baker3 = insert_baker(&db, "Cara", b2.id).await?;

            let cake1 = insert_cake(&db, "Tart", b1.id).await?;
            let cake2 = insert_cake(&db, "Pie", b2.id).await?;

            insert_cake_baker(&db, cake1.id, baker1.id).await?;
            insert_cake_baker(&db, cake1.id, baker2.id).await?;
            insert_cake_baker(&db, cake2.id, baker3.id).await?;

            metrics.reset();
            let empty: Vec<bakery::Model> = Vec::new();
            let empty_len = empty
                .load_linked(BakeryToBakersThroughCakes, &db)
                .await?
                .len();
            let empty_queries = metrics.count();

            let parents = vec![b1.clone(), b3.clone(), b2.clone(), b1.clone()];
            metrics.reset();
            let linked = parents
                .load_linked_with(
                    BakeryToBakersThroughCakes,
                    baker::Entity::find().order_by_asc(baker::Column::Id),
                    &db.read_only(),
                )
                .await?;
            let linked_queries = metrics.count();

            metrics.reset();
            let paired_many = vec![b1.clone(), b2.clone(), b3.clone()]
                .load_many_paired(baker::Entity::find().order_by_asc(baker::Column::Id), &db)
                .await?;
            let paired_many_queries = metrics.count();

            let paired_one = [baker1.clone(), baker3.clone()]
                .as_slice()
                .load_one_paired(bakery::Entity, &db)
                .await?;

            let paired_via = vec![cake1.clone(), cake2.clone()]
                .load_many_via_paired(baker::Entity::find().order_by_asc(baker::Column::Id), &db)
                .await?;

            let paired_linked = vec![b2.clone(), b3.clone()]
                .load_linked_with_paired(
                    BakeryToBakersThroughCakes,
                    baker::Entity::find().order_by_asc(baker::Column::Id),
                    &db,
                )
                .await?;

            drop(db);
            ctx.delete().await;
            Ok::<_, Error>(Observed {
                empty_len,
                empty_queries,
                linked_queries,
                linked,
                paired_many_queries,
                paired_many,
                paired_one,
                paired_via,
                paired_linked,
                b1,
                b2,
                b3,
                baker1,
                baker2,
                baker3,
                cake1,
                cake2,
            })
        }
        .await
        .map_err(|err| err.to_string())
    }

    fn verify(res: Result<Observed, String>) -> Result<(), String> {
        let Observed {
            empty_len,
            empty_queries,
            linked_queries,
            linked,
            paired_many_queries,
            paired_many,
            paired_one,
            paired_via,
            paired_linked,
            b1,
            b2,
            b3,
            baker1,
            baker2,
            baker3,
            cake1,
            cake2,
        } = res?;

        check_eq("empty len", empty_len, 0)?;
        check_eq("empty queries", empty_queries, 0)?;
        check_eq("linked queries", linked_queries, 1)?;
        check_eq(
            "linked buckets",
            linked,
            vec![
                vec![baker1.clone(), baker2.clone()],
                vec![],
                vec![baker3.clone()],
                vec![baker1.clone(), baker2.clone()],
            ],
        )?;
        check_eq("paired_many queries", paired_many_queries, 1)?;
        check_eq(
            "paired_many",
            paired_many,
            vec![
                (b1.clone(), vec![baker1.clone(), baker2.clone()]),
                (b2.clone(), vec![baker3.clone()]),
                (b3.clone(), vec![]),
            ],
        )?;
        check_eq(
            "paired_one",
            paired_one,
            vec![
                (baker1.clone(), Some(b1)),
                (baker3.clone(), Some(b2.clone())),
            ],
        )?;
        check_eq(
            "paired_via",
            paired_via,
            vec![(cake1, vec![baker1, baker2]), (cake2, vec![baker3.clone()])],
        )?;
        check_eq(
            "paired_linked",
            paired_linked,
            vec![(b2, vec![baker3]), (b3, vec![])],
        )?;
        Ok(())
    }

    verify(produce().await)
}

struct CompanyToNotes;

impl Linked for CompanyToNotes {
    type FromEntity = company::Entity;
    type ToEntity = note::Entity;

    fn link(&self) -> Vec<RelationDef> {
        vec![company::Relation::Note.def()]
    }
}

// [spec:pgorm:sem:n-plus-one.load-linked/test]
#[pgorm_macros::test]
async fn load_linked_for_enforces_target_scopes() -> Result<(), String> {
    struct Observed {
        member_loaded: Vec<(company::Model, Vec<note::Model>)>,
        admin_counts: Vec<usize>,
        c1: company::Model,
        c2: company::Model,
        n1: note::Model,
    }

    async fn produce() -> Result<Observed, String> {
        async {
            let ctx = TestContext::new("n_plus_one_load_linked_scoped").await;
            let conn = ctx.db.get().await?;

            let schema = Schema::new();
            conn.execute(
                &schema
                    .create_table_from_entity(company::Entity)?
                    .to_string(),
                &[],
            )
            .await?;
            conn.execute(
                &schema.create_table_from_entity(note::Entity)?.to_string(),
                &[],
            )
            .await?;

            let m1 = Member {
                company: CompanyId(1),
                user: UserId(10),
            };
            let m1_other_user = Member {
                company: CompanyId(1),
                user: UserId(11),
            };
            let m2 = Member {
                company: CompanyId(2),
                user: UserId(20),
            };

            let c1 = company::ActiveModel {
                id: set(CompanyId(1)),
                name: set("Acme"),
            }
            .insert_for(&m1, &conn)
            .await?;
            let c2 = company::ActiveModel {
                id: set(CompanyId(2)),
                name: set("Globex"),
            }
            .insert_for(&m2, &conn)
            .await?;

            let n1 = note::ActiveModel {
                body: set("visible-to-m1"),
                ..Default::default()
            }
            .insert_for(&m1, &conn)
            .await?;
            let _n1_hidden = note::ActiveModel {
                body: set("hidden-user"),
                ..Default::default()
            }
            .insert_for(&m1_other_user, &conn)
            .await?;
            let _n2_hidden = note::ActiveModel {
                body: set("hidden-company"),
                ..Default::default()
            }
            .insert_for(&m2, &conn)
            .await?;

            let member_loaded = vec![c1.clone(), c2.clone()]
                .load_linked_for_paired(&m1, CompanyToNotes, &conn)
                .await?;

            let admin = CompanyAdmin {
                company: c1.id,
                users: Every::new(),
            };
            let admin_loaded = [c1.clone(), c2.clone()]
                .as_slice()
                .load_linked_for(&admin, CompanyToNotes, &conn)
                .await?;

            drop(conn);
            ctx.delete().await;
            Ok::<_, Error>(Observed {
                member_loaded,
                admin_counts: admin_loaded.iter().map(Vec::len).collect(),
                c1,
                c2,
                n1,
            })
        }
        .await
        .map_err(|err| err.to_string())
    }

    fn verify(res: Result<Observed, String>) -> Result<(), String> {
        let Observed {
            member_loaded,
            admin_counts,
            c1,
            c2,
            n1,
        } = res?;
        check_eq(
            "member scoped linked",
            member_loaded,
            vec![(c1, vec![n1]), (c2, vec![])],
        )?;
        check_eq("admin scoped linked counts", admin_counts, vec![2, 0])?;
        Ok(())
    }

    verify(produce().await)
}

// [spec:pgorm:req:n-plus-one.find-by-ids/test]
#[cfg(feature = "turso")]
#[tokio::test]
async fn find_by_ids_works_on_native_turso() -> Result<(), String> {
    struct Observed {
        aligned_ids: Vec<Option<i32>>,
    }

    async fn produce() -> Result<Observed, String> {
        async {
            let config: pgorm::Config = ":memory:".parse().expect("valid native config");
            let pool = pgorm::connect(config);
            let conn = pool.get().await?;
            conn.batch_execute(
                "CREATE TABLE bakery (id INTEGER PRIMARY KEY, name TEXT NOT NULL, profit_margin DOUBLE PRECISION NOT NULL)",
            )
            .await?;
            conn.batch_execute(
                "INSERT INTO bakery (id, name, profit_margin) VALUES (1, 'One', 1.0), (2, 'Two', 2.0)",
            )
            .await?;

            let aligned = bakery::Entity::find_by_ids([2, 99, 1, 2])
                .all_aligned(&conn)
                .await?;
            Ok::<_, Error>(Observed {
                aligned_ids: aligned.into_iter().map(|m| m.map(|b| b.id)).collect(),
            })
        }
        .await
        .map_err(|err| err.to_string())
    }

    fn verify(res: Result<Observed, String>) -> Result<(), String> {
        let Observed { aligned_ids } = res?;
        check_eq(
            "turso aligned ids",
            aligned_ids,
            vec![Some(2), None, Some(1), Some(2)],
        )
    }

    verify(produce().await)
}
