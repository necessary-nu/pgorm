use pgorm::entity::prelude::*;
use pgorm::pipeline::{
    ExprOps, IntoSource, JoinSide, LockStrength, LockWait, Pipeline, PipelineError, alias, by, col,
    count_rows, exists, filter_agg, not_exists, sum, this,
};
use pgorm::tests_cfg::scoped::{CompanyAdmin, CompanyId, Member, UserId, company, message, note};

use crate::common::TestContext;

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

// [spec:pgorm:req:pipeline-ext.join-for/test]
// [spec:pgorm:req:pipeline-ext.eq-any/test]
// [spec:pgorm:req:pipeline-ext.agg-filter/test]
// [spec:pgorm:req:pipeline-ext.distinct-on/test]
#[pgorm_macros::test]
async fn pipeline_core_extensions_live() -> Result<(), String> {
    struct Observed {
        join_for_sql: String,
        member_join_bodies: Vec<String>,
        admin_join_count: usize,
        unpiped_refused: bool,
        eq_any_sql_same: bool,
        eq_any_hits: Vec<String>,
        eq_any_empty_len: usize,
        ne_all_empty_len: usize,
        filtered_agg: (i64, i64),
        filtered_window_totals: Vec<i64>,
        distinct_on_sql: String,
        distinct_on_winners: Vec<(i64, String)>,
    }

    async fn produce() -> Result<Observed, String> {
        async {
            let ctx = TestContext::new("pipeline_core_ext").await;
            let db = ctx.db.get().await?;
            db.batch_execute(
                "CREATE TABLE company (
                     id bigint PRIMARY KEY,
                     name text NOT NULL
                 );
                 CREATE TABLE note (
                     id bigserial PRIMARY KEY,
                     company_id bigint NOT NULL REFERENCES company (id),
                     author_id bigint NOT NULL,
                     body text NOT NULL
                 );
                 INSERT INTO company VALUES (1, 'Acme'), (2, 'Globex');
                 INSERT INTO note (company_id, author_id, body) VALUES
                     (1, 10, 'mine-1'),
                     (1, 10, 'mine-2'),
                     (1, 11, 'colleague'),
                     (2, 20, 'other');",
            )
            .await?;

            let member = Member {
                company: CompanyId(1),
                user: UserId(10),
            };
            let admin = CompanyAdmin {
                company: CompanyId(1),
                users: Every::new(),
            };

            // 1. join_for directly joins scoped RHS without CTE wrapper.
            let joined = Pipeline::from_for(&CompanyId(1), company::Entity)
                .join_for(
                    &member,
                    JoinSide::Inner,
                    note::Entity,
                    company::Column::Id.eq(note::Column::CompanyId),
                )
                .select(note::Column::Body)
                .sort(note::Column::Body);
            let (join_for_sql, _) = joined.clone().into_sql()?;
            let member_join_bodies: Vec<String> = joined
                .into_tuple::<(String,)>()?
                .all(&db)
                .await?
                .into_iter()
                .map(|(b,)| b)
                .collect();

            let n_alias = alias("n");
            let admin_join_rows: Vec<(String,)> =
                Pipeline::from_for(&CompanyId(1), company::Entity)
                    .join_as_for(
                        &admin,
                        JoinSide::Inner,
                        note::Entity,
                        n_alias,
                        company::Column::Id.eq(col(n_alias, note::Column::CompanyId)),
                    )
                    .select(col(n_alias, note::Column::Body))
                    .into_tuple()?
                    .all(&db)
                    .await?;

            let unpiped_refused = matches!(
                Pipeline::from_for(&CompanyId(1), company::Entity)
                    .join_for(
                        &UserId(10),
                        JoinSide::Inner,
                        message::Entity,
                        company::Column::Id.eq(message::Column::SenderId),
                    )
                    .into_sql(),
                Err(PipelineError::Scope(ScopeError::Unpiped { .. }))
            );

            // 2. eq_any / ne_all single array parameter + empty arrays.
            let p_two = Pipeline::from_for(&admin, note::Entity)
                .filter_with(|b| {
                    note::Column::Body
                        .eq_any(b.bind(vec!["mine-1".to_owned(), "colleague".to_owned()]))
                })
                .select(note::Column::Body)
                .sort(note::Column::Body);
            let p_empty = Pipeline::from_for(&admin, note::Entity)
                .filter_with(|b| note::Column::Body.eq_any(b.bind(Vec::<String>::new())))
                .select(note::Column::Body)
                .sort(note::Column::Body);
            let (sql_two, _) = p_two.clone().into_sql()?;
            let (sql_empty, _) = p_empty.clone().into_sql()?;
            let eq_any_sql_same = sql_two == sql_empty;
            let eq_any_hits: Vec<String> = p_two
                .into_tuple::<(String,)>()?
                .all(&db)
                .await?
                .into_iter()
                .map(|(b,)| b)
                .collect();
            let eq_any_empty_len = p_empty.into_tuple::<(String,)>()?.all(&db).await?.len();
            let ne_all_empty_len = Pipeline::from_for(&admin, note::Entity)
                .filter_with(|b| note::Column::Body.ne_all(b.bind(Vec::<String>::new())))
                .select(note::Column::Body)
                .into_tuple::<(String,)>()?
                .all(&db)
                .await?
                .len();

            // 3. FILTER (WHERE ...) in group().aggregate() and window().
            let mine_count = alias("mine_count");
            let mine_id_sum = alias("mine_id_sum");
            let (c_mine, s_mine): (i64, i64) = Pipeline::from_for(&admin, note::Entity)
                .group(note::Column::CompanyId)
                .aggregate_with(|b| {
                    let uid = b.bind(10_i64);
                    [
                        filter_agg(count_rows(), note::Column::AuthorId.eq(uid.clone()))
                            .as_(mine_count),
                        sum(note::Column::Id)
                            .filter(note::Column::AuthorId.eq(uid))
                            .cast(pgorm::pipeline::CastType::BigInt)
                            .as_(mine_id_sum),
                    ]
                })
                .select((mine_count, mine_id_sum))
                .into_tuple()?
                .one(&db)
                .await?;

            let w_cnt = alias("w_cnt");
            let filtered_window_totals: Vec<i64> = Pipeline::from_for(&admin, note::Entity)
                .window_with(by(note::Column::CompanyId), |b| {
                    [
                        filter_agg(count_rows(), note::Column::AuthorId.eq(b.bind(10_i64)))
                            .as_(w_cnt),
                    ]
                })
                .select(w_cnt)
                .into_tuple::<(i64,)>()?
                .all(&db)
                .await?
                .into_iter()
                .map(|(v,)| v)
                .collect();

            // 4. distinct_on with preceding sort and outer sort/take.
            let d_pipe = Pipeline::from_for(&admin, note::Entity)
                .sort(note::Column::Id.desc())
                .distinct_on(note::Column::AuthorId);
            let (distinct_on_sql, _) = d_pipe.clone().into_sql()?;
            let distinct_on_winners: Vec<(i64, String)> = d_pipe
                .sort(note::Column::AuthorId.asc())
                .take(10)
                .select((note::Column::AuthorId, note::Column::Body))
                .into_tuple()?
                .all(&db)
                .await?;

            drop(db);
            ctx.delete().await;

            Ok::<_, Error>(Observed {
                join_for_sql,
                member_join_bodies,
                admin_join_count: admin_join_rows.len(),
                unpiped_refused,
                eq_any_sql_same,
                eq_any_hits,
                eq_any_empty_len,
                ne_all_empty_len,
                filtered_agg: (c_mine, s_mine),
                filtered_window_totals,
                distinct_on_sql,
                distinct_on_winners,
            })
        }
        .await
        .map_err(|err| err.to_string())
    }

    fn verify(res: Result<Observed, String>) -> Result<(), String> {
        let Observed {
            join_for_sql,
            member_join_bodies,
            admin_join_count,
            unpiped_refused,
            eq_any_sql_same,
            eq_any_hits,
            eq_any_empty_len,
            ne_all_empty_len,
            filtered_agg,
            filtered_window_totals,
            distinct_on_sql,
            distinct_on_winners,
        } = res?;

        if !join_for_sql.contains("INNER JOIN note ON") {
            return Err(format!(
                "join_for should join RHS directly without wrapping RHS in CTE: {join_for_sql}"
            ));
        }
        check_eq(
            "member_join_bodies",
            member_join_bodies,
            vec!["mine-1".to_owned(), "mine-2".to_owned()],
        )?;
        check_eq("admin_join_count", admin_join_count, 3)?;
        check_eq("unpiped_refused", unpiped_refused, true)?;
        check_eq("eq_any_sql_same", eq_any_sql_same, true)?;
        check_eq(
            "eq_any_hits",
            eq_any_hits,
            vec!["colleague".to_owned(), "mine-1".to_owned()],
        )?;
        check_eq("eq_any_empty_len", eq_any_empty_len, 0)?;
        check_eq("ne_all_empty_len", ne_all_empty_len, 3)?;
        check_eq("filtered_agg", filtered_agg, (2, 3))?;
        check_eq(
            "filtered_window_totals",
            filtered_window_totals,
            vec![2, 2, 2],
        )?;
        if !distinct_on_sql.contains("DISTINCT ON") {
            return Err(format!("expected DISTINCT ON in SQL: {distinct_on_sql}"));
        }
        check_eq(
            "distinct_on_winners",
            distinct_on_winners,
            vec![(10, "mine-2".to_owned()), (11, "colleague".to_owned())],
        )?;
        Ok(())
    }

    verify(produce().await)
}

// [spec:pgorm:sem:pipeline-ext.subquery-preds/test]
// [spec:pgorm:sem:pipeline-ext.recursive-loop/test]
#[pgorm_macros::test]
async fn pipeline_subqueries_and_recursive_loop_live() -> Result<(), String> {
    struct Observed {
        exists_companies: Vec<String>,
        not_exists_companies: Vec<String>,
        in_subquery_bodies: Vec<String>,
        not_in_subquery_bodies: Vec<String>,
        subquery_scope_refused: bool,
        chain_ids: Vec<i64>,
        bounded_chain_ids: Vec<i64>,
        empty_loop_refused: bool,
    }

    async fn produce() -> Result<Observed, String> {
        async {
            let ctx = TestContext::new("pipeline_subq_loop").await;
            let db = ctx.db.get().await?;
            db.batch_execute(
                "CREATE TABLE company (
                     id bigint PRIMARY KEY,
                     name text NOT NULL
                 );
                 CREATE TABLE note (
                     id bigserial PRIMARY KEY,
                     company_id bigint NOT NULL REFERENCES company (id),
                     author_id bigint NOT NULL,
                     body text NOT NULL
                 );
                 CREATE TABLE chain_node (
                     id bigint PRIMARY KEY,
                     parent_id bigint NULL,
                     depth bigint NOT NULL
                 );
                 INSERT INTO company VALUES (1, 'Acme'), (2, 'Globex'), (3, 'EmptyCo');
                 INSERT INTO note (company_id, author_id, body) VALUES
                     (1, 10, 'alpha'),
                     (1, 11, 'beta'),
                     (2, 20, 'gamma');
                 INSERT INTO chain_node VALUES
                     (1, NULL, 0),
                     (2, 1, 1),
                     (3, 2, 2),
                     (4, 3, 3);",
            )
            .await?;

            let admin1 = CompanyAdmin {
                company: CompanyId(1),
                users: Every::new(),
            };
            let member1 = Member {
                company: CompanyId(1),
                user: UserId(10),
            };

            // Correlated EXISTS with parameters in BOTH outer and inner pipelines.
            let co = alias("company");
            let sub_notes = Pipeline::from_for(&member1, note::Entity)
                .filter(note::Column::CompanyId.eq(col(co, alias("id"))))
                .filter_with(|b| note::Column::Body.eq(b.bind("alpha")))
                .select(note::Column::Id);
            let exists_companies: Vec<String> = Pipeline::from(co)
                .filter_with(|b| {
                    col(co, alias("id"))
                        .gte(b.bind(1_i64))
                        .and(exists(sub_notes))
                })
                .select(col(co, alias("name")))
                .sort(col(co, alias("name")))
                .into_tuple::<(String,)>()?
                .all(&db)
                .await?
                .into_iter()
                .map(|(n,)| n)
                .collect();

            // Correlated NOT EXISTS.
            let any_note = Pipeline::from(alias("note"))
                .filter(col(alias("note"), alias("company_id")).eq(col(co, alias("id"))))
                .select(col(alias("note"), alias("id")));
            let not_exists_companies: Vec<String> = Pipeline::from(co)
                .filter(not_exists(any_note))
                .select(col(co, alias("name")))
                .sort(col(co, alias("name")))
                .into_tuple::<(String,)>()?
                .all(&db)
                .await?
                .into_iter()
                .map(|(n,)| n)
                .collect();

            // IN (subquery) and NOT IN (subquery).
            let author_ids =
                Pipeline::from_for(&member1, note::Entity).select(note::Column::AuthorId);
            let in_subquery_bodies: Vec<String> = Pipeline::from_for(&admin1, note::Entity)
                .filter(note::Column::AuthorId.in_subquery(author_ids.clone()))
                .select(note::Column::Body)
                .sort(note::Column::Body)
                .into_tuple::<(String,)>()?
                .all(&db)
                .await?
                .into_iter()
                .map(|(b,)| b)
                .collect();
            let not_in_subquery_bodies: Vec<String> = Pipeline::from_for(&admin1, note::Entity)
                .filter(note::Column::AuthorId.not_in_subquery(author_ids))
                .select(note::Column::Body)
                .sort(note::Column::Body)
                .into_tuple::<(String,)>()?
                .all(&db)
                .await?
                .into_iter()
                .map(|(b,)| b)
                .collect();

            // ScopeError propagation from nested sub-pipeline.
            let bad_sub =
                Pipeline::from_for(&UserId(10), message::Entity).select(message::Column::Id);
            let subquery_scope_refused = matches!(
                Pipeline::from(co).filter(exists(bad_sub)).into_sql(),
                Err(PipelineError::Scope(ScopeError::Unpiped { .. }))
            );

            // Recursive chain walk via loop_step (4 -> 3 -> 2 -> 1).
            let cn = alias("chain_node");
            let next = alias("next_node");
            let id = alias("id");
            let parent_id = alias("parent_id");
            let depth = alias("depth");
            let chain_ids: Vec<i64> = Pipeline::from(cn)
                .filter_with(|b| col(cn, id).eq(b.bind(4_i64)))
                .select((col(cn, id), col(cn, parent_id), col(cn, depth)))
                .loop_step(|step| {
                    step.join(
                        JoinSide::Inner,
                        cn.named(next),
                        this(parent_id).eq(col(next, id)),
                    )
                    .select((
                        col(next, id),
                        col(next, parent_id),
                        col(next, depth),
                    ))
                })
                .select(id)
                .sort(id)
                .into_tuple::<(i64,)>()?
                .all(&db)
                .await?
                .into_iter()
                .map(|(v,)| v)
                .collect();

            // Recursive walk with bound parameter in BOTH anchor and step via loop_step_with.
            let bounded_chain_ids: Vec<i64> = Pipeline::from(cn)
                .filter_with(|b| col(cn, id).eq(b.bind(4_i64)))
                .select((col(cn, id), col(cn, parent_id), col(cn, depth)))
                .loop_step_with(|mut step| {
                    let min_depth = step.bind(2_i64);
                    step.filter(depth.gt(min_depth))
                        .join(
                            JoinSide::Inner,
                            cn.named(next),
                            this(parent_id).eq(col(next, id)),
                        )
                        .select((col(next, id), col(next, parent_id), col(next, depth)))
                })
                .select(id)
                .sort(id)
                .into_tuple::<(i64,)>()?
                .all(&db)
                .await?
                .into_iter()
                .map(|(v,)| v)
                .collect();

            let empty_loop_refused = matches!(
                Pipeline::from(cn).loop_step(|step| step).into_sql(),
                Err(PipelineError::Compile(_))
            );

            drop(db);
            ctx.delete().await;

            Ok::<_, Error>(Observed {
                exists_companies,
                not_exists_companies,
                in_subquery_bodies,
                not_in_subquery_bodies,
                subquery_scope_refused,
                chain_ids,
                bounded_chain_ids,
                empty_loop_refused,
            })
        }
        .await
        .map_err(|err| err.to_string())
    }

    fn verify(res: Result<Observed, String>) -> Result<(), String> {
        let Observed {
            exists_companies,
            not_exists_companies,
            in_subquery_bodies,
            not_in_subquery_bodies,
            subquery_scope_refused,
            chain_ids,
            bounded_chain_ids,
            empty_loop_refused,
        } = res?;

        check_eq(
            "exists_companies",
            exists_companies,
            vec!["Acme".to_owned()],
        )?;
        check_eq(
            "not_exists_companies",
            not_exists_companies,
            vec!["EmptyCo".to_owned()],
        )?;
        check_eq(
            "in_subquery_bodies",
            in_subquery_bodies,
            vec!["alpha".to_owned()],
        )?;
        check_eq(
            "not_in_subquery_bodies",
            not_in_subquery_bodies,
            vec!["beta".to_owned()],
        )?;
        check_eq("subquery_scope_refused", subquery_scope_refused, true)?;
        check_eq("chain_ids", chain_ids, vec![1, 2, 3, 4])?;
        check_eq("bounded_chain_ids", bounded_chain_ids, vec![3, 4])?;
        check_eq("empty_loop_refused", empty_loop_refused, true)?;
        Ok(())
    }

    verify(produce().await)
}

// [spec:pgorm:req:pipeline-ext.row-locks/test]
#[pgorm_macros::test]
async fn pipeline_row_locks_live() -> Result<(), String> {
    struct Observed {
        shared_sql: String,
        exclusive_sql: String,
        skip_locked_sql: String,
        unlocked_on_ro_count: usize,
        locked_in_tx_bodies: Vec<String>,
        distinct_lock_refused: bool,
        group_lock_refused: bool,
    }

    async fn produce() -> Result<Observed, String> {
        async {
            let ctx = TestContext::new("pipeline_row_locks").await;
            let db = ctx.db.get().await?;
            db.batch_execute(
                "CREATE TABLE company (
                     id bigint PRIMARY KEY,
                     name text NOT NULL
                 );
                 CREATE TABLE note (
                     id bigserial PRIMARY KEY,
                     company_id bigint NOT NULL REFERENCES company (id),
                     author_id bigint NOT NULL,
                     body text NOT NULL
                 );
                 INSERT INTO company VALUES (1, 'Acme');
                 INSERT INTO note (company_id, author_id, body) VALUES
                     (1, 10, 'first'),
                     (1, 10, 'second');",
            )
            .await?;

            let member = Member {
                company: CompanyId(1),
                user: UserId(10),
            };
            let (shared_sql, _) = Pipeline::from_for(&member, note::Entity)
                .lock_shared()
                .into_sql()?;
            let (exclusive_sql, _) = Pipeline::from_for(&member, note::Entity)
                .lock_exclusive()
                .into_sql()?;
            let (skip_locked_sql, _) = Pipeline::from_for(&member, note::Entity)
                .lock_with(LockStrength::Update, LockWait::SkipLocked)
                .into_sql()?;

            // Unlocked pipeline runs on ReadOnly<'_, _>.
            let ro = db.read_only();
            let unlocked_rows: Vec<note::Model> =
                Pipeline::from_for(&member, note::Entity).all(&ro).await?;

            // Locked pipeline runs inside a writable transaction and executes FOR UPDATE SKIP LOCKED.
            let mut db = db;
            let locked_rows: Vec<note::Model> = db
                .transaction(async |tx| {
                    Pipeline::from_for(&member, note::Entity)
                        .sort(note::Column::Id)
                        .lock_with(LockStrength::Update, LockWait::SkipLocked)
                        .all(tx)
                        .await
                })
                .await?;

            let distinct_lock_refused = matches!(
                Pipeline::from_for(&member, note::Entity)
                    .distinct()
                    .lock_exclusive()
                    .into_sql(),
                Err(PipelineError::Compile(_))
            );
            let group_lock_refused = matches!(
                Pipeline::from_for(&member, note::Entity)
                    .group(note::Column::CompanyId)
                    .aggregate(count_rows().as_(alias("n")))
                    .lock_shared()
                    .into_sql(),
                Err(PipelineError::Compile(_))
            );

            drop(db);
            ctx.delete().await;

            Ok::<_, Error>(Observed {
                shared_sql,
                exclusive_sql,
                skip_locked_sql,
                unlocked_on_ro_count: unlocked_rows.len(),
                locked_in_tx_bodies: locked_rows.into_iter().map(|m| m.body).collect(),
                distinct_lock_refused,
                group_lock_refused,
            })
        }
        .await
        .map_err(|err| err.to_string())
    }

    fn verify(res: Result<Observed, String>) -> Result<(), String> {
        let Observed {
            shared_sql,
            exclusive_sql,
            skip_locked_sql,
            unlocked_on_ro_count,
            locked_in_tx_bodies,
            distinct_lock_refused,
            group_lock_refused,
        } = res?;

        if !shared_sql.ends_with(" FOR SHARE") {
            return Err(format!("expected FOR SHARE, got {shared_sql}"));
        }
        if !exclusive_sql.ends_with(" FOR UPDATE") {
            return Err(format!("expected FOR UPDATE, got {exclusive_sql}"));
        }
        if !skip_locked_sql.ends_with(" FOR UPDATE SKIP LOCKED") {
            return Err(format!(
                "expected FOR UPDATE SKIP LOCKED, got {skip_locked_sql}"
            ));
        }
        check_eq("unlocked_on_ro_count", unlocked_on_ro_count, 2)?;
        check_eq(
            "locked_in_tx_bodies",
            locked_in_tx_bodies,
            vec!["first".to_owned(), "second".to_owned()],
        )?;
        check_eq("distinct_lock_refused", distinct_lock_refused, true)?;
        check_eq("group_lock_refused", group_lock_refused, true)?;
        Ok(())
    }

    verify(produce().await)
}

// [spec:pgorm:sem:pipeline-ext.recursive-loop/test]
// [spec:pgorm:req:pipeline-ext.agg-filter/test]
// [spec:pgorm:req:pipeline-ext.distinct-on/test]
#[pgorm_macros::test]
async fn pipeline_edge_cases_live() -> Result<(), String> {
    mod chain_node {
        use pgorm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, Eq, Entity)]
        #[pgorm(table_name = "chain_node")]
        pub struct Model {
            #[pgorm(primary_key, auto_increment = false)]
            pub id: i64,
            pub parent_id: Option<i64>,
            pub company_id: i64,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {}
    }

    struct Observed {
        chained_loop_sql: String,
        chained_loop_ids: Vec<i64>,
        filtered_chained_loop_ids: Vec<i64>,
        multi_join_filter_agg_sql: String,
        multi_join_agg_row: (String, i64, i64, i64, bool),
        multi_join_window_vals: Vec<i64>,
        distinct_on_repeated_key_asc: Vec<(i64, String)>,
        distinct_on_repeated_key_desc: Vec<(i64, String)>,
        distinct_on_key_only_sort_len: usize,
        distinct_on_multi_key_winners: Vec<(i64, String)>,
    }

    async fn produce() -> Result<Observed, String> {
        async {
            let ctx = TestContext::new("pipeline_edge_cases").await;
            let db = ctx.db.get().await?;
            db.batch_execute(
                "CREATE TABLE company (
                     id bigint PRIMARY KEY,
                     name text NOT NULL
                 );
                 CREATE TABLE note (
                     id bigserial PRIMARY KEY,
                     company_id bigint NOT NULL REFERENCES company (id),
                     author_id bigint NOT NULL,
                     body text NOT NULL
                 );
                 CREATE TABLE chain_node (
                     id bigint PRIMARY KEY,
                     parent_id bigint,
                     company_id bigint NOT NULL
                 );
                 INSERT INTO company VALUES (1, 'Acme'), (2, 'Globex');
                 INSERT INTO note (company_id, author_id, body) VALUES
                     (1, 10, 'mine-1'),
                     (1, 10, 'mine-2'),
                     (1, 11, 'colleague'),
                     (2, 20, 'other');
                 INSERT INTO chain_node VALUES
                     (1, NULL, 1),
                     (2, 1, 1),
                     (3, 2, 1),
                     (10, 3, 1),
                     (11, 10, 1);",
            )
            .await?;

            let admin = CompanyAdmin {
                company: CompanyId(1),
                users: Every::new(),
            };

            // 1. Chained .loop_step(...).loop_step(...) must settle into a CTE
            //    and compile without stack overflow.
            let next1 = alias("next1");
            let next2 = alias("next2");
            let chained = Pipeline::from(chain_node::Entity)
                .filter_with(|b| chain_node::Column::Id.eq(b.bind(1_i64)))
                .select((chain_node::Column::Id, chain_node::Column::ParentId))
                .loop_step_with(|step| {
                    let mut step = step;
                    let limit_id = step.bind(3_i64);
                    step.join(
                        JoinSide::Inner,
                        chain_node::Entity.named(next1),
                        this(chain_node::Column::Id)
                            .eq(col(next1, chain_node::Column::ParentId))
                            .and(col(next1, chain_node::Column::Id).lte(limit_id)),
                    )
                    .select((
                        col(next1, chain_node::Column::Id),
                        col(next1, chain_node::Column::ParentId),
                    ))
                })
                .loop_step_with(|step| {
                    let mut step = step;
                    let min_id = step.bind(10_i64);
                    step.join(
                        JoinSide::Inner,
                        chain_node::Entity.named(next2),
                        this(chain_node::Column::Id)
                            .eq(col(next2, chain_node::Column::ParentId))
                            .and(col(next2, chain_node::Column::Id).gte(min_id)),
                    )
                    .select((
                        col(next2, chain_node::Column::Id),
                        col(next2, chain_node::Column::ParentId),
                    ))
                })
                .select(this(chain_node::Column::Id))
                .sort(this(chain_node::Column::Id).asc());

            let (chained_loop_sql, _) = chained.clone().into_sql()?;
            let chained_loop_ids: Vec<i64> = chained
                .into_tuple::<(i64,)>()?
                .all(&db)
                .await?
                .into_iter()
                .map(|(id,)| id)
                .collect();

            // Chained loop_step with an intervening filter stage.
            let n_a = alias("n_a");
            let n_b = alias("n_b");
            let filtered_chained_loop_ids: Vec<i64> = Pipeline::from(chain_node::Entity)
                .filter_with(|b| chain_node::Column::Id.eq(b.bind(1_i64)))
                .select((chain_node::Column::Id, chain_node::Column::ParentId))
                .loop_step(|step| {
                    step.join(
                        JoinSide::Inner,
                        chain_node::Entity.named(n_a),
                        this(chain_node::Column::Id)
                            .eq(col(n_a, chain_node::Column::ParentId))
                            .and(col(n_a, chain_node::Column::Id).lte(3_i64)),
                    )
                    .select((
                        col(n_a, chain_node::Column::Id),
                        col(n_a, chain_node::Column::ParentId),
                    ))
                })
                .filter_with(|b| this(chain_node::Column::Id).eq(b.bind(3_i64)))
                .loop_step(|step| {
                    step.join(
                        JoinSide::Inner,
                        chain_node::Entity.named(n_b),
                        this(chain_node::Column::Id).eq(col(n_b, chain_node::Column::ParentId)),
                    )
                    .select((
                        col(n_b, chain_node::Column::Id),
                        col(n_b, chain_node::Column::ParentId),
                    ))
                })
                .select(this(chain_node::Column::Id))
                .sort(this(chain_node::Column::Id).asc())
                .into_tuple::<(i64,)>()?
                .all(&db)
                .await?
                .into_iter()
                .map(|(id,)| id)
                .collect();

            // 2. filter_agg on a multi-table join (top-level + nested inside
            //    coalesce, cast, arithmetic, comparison, window, and filter/HAVING).
            let mine_cnt = alias("mine_cnt");
            let mine_sum_zero = alias("mine_sum_zero");
            let diff_cnt = alias("diff_cnt");
            let has_mine = alias("has_mine");
            let multi_join_agg = Pipeline::from_for(&admin, company::Entity)
                .join_for(
                    &admin,
                    JoinSide::Inner,
                    note::Entity,
                    company::Column::Id.eq(note::Column::CompanyId),
                )
                .group(company::Column::Name)
                .aggregate_with(|b| {
                    let u10 = b.bind(10_i64);
                    let u11 = b.bind(11_i64);
                    let u99 = b.bind(99_i64);
                    [
                        filter_agg(count_rows(), note::Column::AuthorId.eq(u10.clone()))
                            .as_(mine_cnt),
                        sum(note::Column::Id)
                            .filter(note::Column::AuthorId.eq(u99))
                            .cast(pgorm::pipeline::CastType::BigInt)
                            .coalesce(0_i64)
                            .as_(mine_sum_zero),
                        filter_agg(count_rows(), note::Column::AuthorId.eq(u10.clone()))
                            .sub(filter_agg(count_rows(), note::Column::AuthorId.eq(u11)))
                            .as_(diff_cnt),
                        filter_agg(count_rows(), note::Column::AuthorId.eq(u10))
                            .gt(0_i64)
                            .as_(has_mine),
                    ]
                })
                .filter(mine_cnt.gt(0_i64))
                .select((
                    company::Column::Name,
                    mine_cnt,
                    mine_sum_zero,
                    diff_cnt,
                    has_mine,
                ));
            let (multi_join_filter_agg_sql, _) = multi_join_agg.clone().into_sql()?;
            let multi_join_agg_row: (String, i64, i64, i64, bool) =
                multi_join_agg.into_tuple()?.one(&db).await?;

            let win_sum = alias("win_sum");
            let multi_join_window_vals: Vec<i64> = Pipeline::from_for(&admin, company::Entity)
                .join_for(
                    &admin,
                    JoinSide::Inner,
                    note::Entity,
                    company::Column::Id.eq(note::Column::CompanyId),
                )
                .window_with(by(company::Column::Id), |b| {
                    [sum(note::Column::Id)
                        .filter(note::Column::AuthorId.eq(b.bind(99_i64)))
                        .cast(pgorm::pipeline::CastType::BigInt)
                        .coalesce(0_i64)
                        .as_(win_sum)]
                })
                .select(win_sum)
                .into_tuple::<(i64,)>()?
                .all(&db)
                .await?
                .into_iter()
                .map(|(v,)| v)
                .collect();

            // 3. distinct_on(k) when k is repeated in the preceding sort(...).
            let distinct_on_repeated_key_asc: Vec<(i64, String)> =
                Pipeline::from_for(&admin, note::Entity)
                    .sort((note::Column::AuthorId.asc(), note::Column::Id.desc()))
                    .distinct_on(note::Column::AuthorId)
                    .sort(note::Column::AuthorId.asc())
                    .select((note::Column::AuthorId, note::Column::Body))
                    .into_tuple()?
                    .all(&db)
                    .await?;

            let distinct_on_repeated_key_desc: Vec<(i64, String)> =
                Pipeline::from_for(&admin, note::Entity)
                    .sort((note::Column::AuthorId.desc(), note::Column::Id.desc()))
                    .distinct_on(note::Column::AuthorId)
                    .sort(note::Column::AuthorId.asc())
                    .select((note::Column::AuthorId, note::Column::Body))
                    .into_tuple()?
                    .all(&db)
                    .await?;

            let distinct_on_key_only_sort_len = Pipeline::from_for(&admin, note::Entity)
                .sort(note::Column::AuthorId.asc())
                .distinct_on(note::Column::AuthorId)
                .select(note::Column::AuthorId)
                .into_tuple::<(i64,)>()?
                .all(&db)
                .await?
                .len();

            let distinct_on_multi_key_winners: Vec<(i64, String)> =
                Pipeline::from_for(&admin, note::Entity)
                    .sort((
                        note::Column::CompanyId.asc(),
                        note::Column::AuthorId.asc(),
                        note::Column::Id.desc(),
                    ))
                    .distinct_on((note::Column::CompanyId, note::Column::AuthorId))
                    .sort(note::Column::AuthorId.asc())
                    .select((note::Column::AuthorId, note::Column::Body))
                    .into_tuple()?
                    .all(&db)
                    .await?;

            drop(db);
            ctx.delete().await;

            Ok::<_, Error>(Observed {
                chained_loop_sql,
                chained_loop_ids,
                filtered_chained_loop_ids,
                multi_join_filter_agg_sql,
                multi_join_agg_row,
                multi_join_window_vals,
                distinct_on_repeated_key_asc,
                distinct_on_repeated_key_desc,
                distinct_on_key_only_sort_len,
                distinct_on_multi_key_winners,
            })
        }
        .await
        .map_err(|err| err.to_string())
    }

    fn verify(res: Result<Observed, String>) -> Result<(), String> {
        let Observed {
            chained_loop_sql,
            chained_loop_ids,
            filtered_chained_loop_ids,
            multi_join_filter_agg_sql,
            multi_join_agg_row,
            multi_join_window_vals,
            distinct_on_repeated_key_asc,
            distinct_on_repeated_key_desc,
            distinct_on_key_only_sort_len,
            distinct_on_multi_key_winners,
        } = res?;

        if !chained_loop_sql.contains("WITH RECURSIVE") {
            return Err(format!(
                "chained loop_step should emit WITH RECURSIVE: {chained_loop_sql}"
            ));
        }
        check_eq("chained_loop_ids", chained_loop_ids, vec![1, 2, 3, 10, 11])?;
        check_eq(
            "filtered_chained_loop_ids",
            filtered_chained_loop_ids,
            vec![3, 10, 11],
        )?;
        if multi_join_filter_agg_sql.contains("__pgorm_filter_agg") {
            return Err(format!(
                "__pgorm_filter_agg leaked into SQL: {multi_join_filter_agg_sql}"
            ));
        }
        check_eq(
            "multi_join_agg_row",
            multi_join_agg_row,
            ("Acme".to_owned(), 2, 0, 1, true),
        )?;
        check_eq(
            "multi_join_window_vals",
            multi_join_window_vals,
            vec![0, 0, 0],
        )?;
        let expected_winners = vec![(10, "mine-2".to_owned()), (11, "colleague".to_owned())];
        check_eq(
            "distinct_on_repeated_key_asc",
            distinct_on_repeated_key_asc,
            expected_winners.clone(),
        )?;
        check_eq(
            "distinct_on_repeated_key_desc",
            distinct_on_repeated_key_desc,
            expected_winners.clone(),
        )?;
        check_eq(
            "distinct_on_key_only_sort_len",
            distinct_on_key_only_sort_len,
            2,
        )?;
        check_eq(
            "distinct_on_multi_key_winners",
            distinct_on_multi_key_winners,
            expected_winners,
        )?;
        Ok(())
    }

    verify(produce().await)
}
