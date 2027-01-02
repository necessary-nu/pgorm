use pgorm::entity::prelude::*;
use pgorm::pgorm_query::{Expr, Expression, alias};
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

// [spec:pgorm:sem:adhoc-scoped-join.rust/test]
#[pgorm_macros::test]
async fn adhoc_scoped_entity_joins_live() -> Result<(), String> {
    struct Observed {
        inner_member_count: usize,
        inner_admin_count: usize,
        aliased_written_scope_sql: String,
        left_member_company_names: Vec<String>,
        right_scoped_row_count: usize,
    }

    async fn produce() -> Result<Observed, String> {
        async {
            let ctx = TestContext::new("adhoc_scoped_join").await;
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
                 CREATE TABLE message (
                     id bigserial PRIMARY KEY,
                     sender_id bigint NOT NULL,
                     recipient_id bigint NOT NULL,
                     body text NOT NULL
                 );
                 INSERT INTO company VALUES (1, 'Acme'), (2, 'Globex');
                 INSERT INTO note (company_id, author_id, body) VALUES
                     (1, 10, 'mine'),
                     (1, 11, 'colleague'),
                     (2, 20, 'other');
                 INSERT INTO message (sender_id, recipient_id, body) VALUES
                     (10, 11, 'hi'),
                     (20, 21, 'secret');",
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

            // Ad-hoc inner join without any Relation edge between company and note.
            let inner_member = company::Entity::find_for(&CompanyId(1))
                .inner_join_entity_for(
                    &member,
                    note::Entity,
                    company::Column::Id.eq_col(note::Column::CompanyId),
                )
                .all(&db)
                .await?;

            let inner_admin = company::Entity::find_for(&CompanyId(1))
                .inner_join_entity_for(
                    &admin,
                    note::Entity,
                    company::Column::Id.eq_col(note::Column::CompanyId),
                )
                .all(&db)
                .await?;

            // Aliased join with a hand-written ScopeOn (`message`) qualifies its scope under alias.
            let msg = alias("m");
            let aliased_written = note::Entity::find_for(&member).left_join_entity_as_for(
                &UserId(10),
                message::Entity,
                msg,
                Expr::col((note::Entity, note::Column::AuthorId))
                    .equals((msg, message::Column::SenderId)),
            );
            let aliased_written_scope_sql = aliased_written.as_query().to_string();
            let _ = aliased_written.all(&db).await?;

            // Left join keeps company even when filtered note does not match.
            let left_member = company::Entity::find_for(&CompanyId(1))
                .left_join_entity_for(
                    &Member {
                        company: CompanyId(1),
                        user: UserId(999),
                    },
                    note::Entity,
                    company::Column::Id.eq_col(note::Column::CompanyId),
                )
                .all(&db)
                .await?;

            // Right join pre-filters right-hand scoped table so company 2's note never leaks.
            let right_rows = company::Entity::find_for(&CompanyId(1))
                .join_entity_for(
                    &member,
                    pgorm::JoinType::RightJoin,
                    note::Entity,
                    None::<pgorm::pgorm_query::Name>,
                    company::Column::Id.eq_col(note::Column::CompanyId),
                )
                .all(&db)
                .await?;

            drop(db);
            ctx.delete().await;

            Ok::<_, Error>(Observed {
                inner_member_count: inner_member.len(),
                inner_admin_count: inner_admin.len(),
                aliased_written_scope_sql,
                left_member_company_names: left_member.into_iter().map(|c| c.name).collect(),
                right_scoped_row_count: right_rows.len(),
            })
        }
        .await
        .map_err(|err| err.to_string())
    }

    fn verify(res: Result<Observed, String>) -> Result<(), String> {
        let Observed {
            inner_member_count,
            inner_admin_count,
            aliased_written_scope_sql,
            left_member_company_names,
            right_scoped_row_count,
        } = res?;

        check_eq("inner_member_count", inner_member_count, 1)?;
        check_eq("inner_admin_count", inner_admin_count, 2)?;
        if !aliased_written_scope_sql
            .contains(r#"("m"."sender_id" = 10 OR "m"."recipient_id" = 10)"#)
        {
            return Err(format!(
                "expected aliased ScopeOn condition in SQL: {aliased_written_scope_sql}"
            ));
        }
        check_eq(
            "left_member_company_names",
            left_member_company_names,
            vec!["Acme".to_owned()],
        )?;
        check_eq("right_scoped_row_count", right_scoped_row_count, 1)?;
        Ok(())
    }

    verify(produce().await)
}
