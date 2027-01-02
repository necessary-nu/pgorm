use pgorm::entity::prelude::*;
use pgorm::tests_cfg::scoped::{CompanyAdmin, CompanyId, Member, UserId, note};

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

// [spec:pgorm:sem:delete-returning.rust/test]
#[pgorm_macros::test]
async fn delete_one_and_many_returning_models_live() -> Result<(), String> {
    struct Observed {
        deleted_one_body: String,
        missing_is_not_found: bool,
        opt_found_body: Option<String>,
        opt_missing_is_none: bool,
        cross_scope_opt_is_none: bool,
        deleted_many_bodies: Vec<String>,
        remaining_company2_bodies: Vec<String>,
    }

    async fn produce() -> Result<Observed, String> {
        async {
            let ctx = TestContext::new("delete_returning").await;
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
                     (1, 10, 'alpha'),
                     (1, 10, 'beta'),
                     (1, 11, 'gamma'),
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
            let admin2 = CompanyAdmin {
                company: CompanyId(2),
                users: Every::new(),
            };

            let all_c1 = note::Entity::find_for(&admin)
                .order_by_asc(note::Column::Id)
                .all(&db)
                .await?;
            let alpha = all_c1[0].clone();
            let beta = all_c1[1].clone();
            let gamma = all_c1[2].clone();

            let deleted_one = Delete::one_for(&member, alpha.clone())?
                .exec_returning_model(&db)
                .await?;

            let missing_is_not_found = matches!(
                Delete::one_for(&member, alpha)?
                    .exec_returning_model(&db)
                    .await,
                Err(Error::RecordNotFound)
            );

            // Member cannot delete colleague's note (`gamma`) even by primary key.
            let cross_scope_opt = Delete::one_for(&member, gamma.clone())?
                .exec_returning_opt(&db)
                .await?;

            let opt_found = Delete::one_for(&member, beta.clone())?
                .exec_returning_opt(&db)
                .await?;
            let opt_missing = Delete::one_for(&member, beta)?
                .exec_returning_opt(&db)
                .await?;

            // Insert two more company 1 notes and bulk-delete returning all deleted models.
            let _ = Insert::one_for(
                &member,
                note::ActiveModel {
                    body: set("delta"),
                    ..Default::default()
                },
            )
            .exec(&db)
            .await?;

            let mut deleted_many = Delete::many_for(&admin, note::Entity)
                .exec_returning_models(&db)
                .await?;
            deleted_many.sort_by_key(|m| m.id);
            let deleted_many_bodies: Vec<String> =
                deleted_many.into_iter().map(|m| m.body).collect();

            let remaining_company2: Vec<String> = note::Entity::find_for(&admin2)
                .order_by_asc(note::Column::Id)
                .all(&db)
                .await?
                .into_iter()
                .map(|m| m.body)
                .collect();

            drop(db);
            ctx.delete().await;

            Ok::<_, Error>(Observed {
                deleted_one_body: deleted_one.body,
                missing_is_not_found,
                opt_found_body: opt_found.map(|m| m.body),
                opt_missing_is_none: opt_missing.is_none(),
                cross_scope_opt_is_none: cross_scope_opt.is_none(),
                deleted_many_bodies,
                remaining_company2_bodies: remaining_company2,
            })
        }
        .await
        .map_err(|err| err.to_string())
    }

    fn verify(res: Result<Observed, String>) -> Result<(), String> {
        let Observed {
            deleted_one_body,
            missing_is_not_found,
            opt_found_body,
            opt_missing_is_none,
            cross_scope_opt_is_none,
            deleted_many_bodies,
            remaining_company2_bodies,
        } = res?;

        check_eq("deleted_one_body", deleted_one_body.as_str(), "alpha")?;
        check_eq("missing_is_not_found", missing_is_not_found, true)?;
        check_eq("opt_found_body", opt_found_body.as_deref(), Some("beta"))?;
        check_eq("opt_missing_is_none", opt_missing_is_none, true)?;
        check_eq("cross_scope_opt_is_none", cross_scope_opt_is_none, true)?;
        check_eq(
            "deleted_many_bodies",
            deleted_many_bodies,
            vec!["gamma".to_owned(), "delta".to_owned()],
        )?;
        check_eq(
            "remaining_company2_bodies",
            remaining_company2_bodies,
            vec!["other".to_owned()],
        )?;
        Ok(())
    }

    verify(produce().await)
}
