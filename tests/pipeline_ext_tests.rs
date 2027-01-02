use pgorm::entity::prelude::*;
use pgorm::pipeline::{
    ExprOps, JoinSide, Pipeline, PipelineError, alias, by, col, count_rows, filter_agg, sum,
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
                .filter_with(|b| note::Column::Body.eq_any(b.bind(vec!["mine-1", "colleague"])))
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

        if join_for_sql.contains("WITH ") {
            return Err(format!(
                "join_for should not wrap RHS in CTE: {join_for_sql}"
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
