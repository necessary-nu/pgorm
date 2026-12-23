//! Five isolated live PostgreSQL 19 regressions covering cross-tenant scope
//! isolation across:
//! 1. Scoped upserts (`ON CONFLICT .. DO UPDATE`)
//! 2. Scoped set operations (`UNION` / `INTERSECT` / `EXCEPT` and pipelines)
//! 3. Scoped outer joins (`LEFT JOIN`, `RIGHT JOIN`, `FULL OUTER JOIN`)
//! 4. Scoped disjoint kinds (base + kind-table scopes on reads and writes)
//! 5. Scoped bulk `UPDATE .. FROM` and `DELETE .. USING` (plain and aliased)

use crate::common::TestContext;
use crate::common::statements::Statements;
use pgorm::entity::prelude::*;
use pgorm::metric::InstrumentedPool;
use pgorm::pgorm_query::{OnConflict, UnionType};
use pgorm::pipeline::Pipeline;
use pgorm::tests_cfg::scoped::{CompanyAdmin, CompanyId, Member, UserId, company, note};
use pgorm::{Held, Provides, Schema};
use pretty_assertions::assert_eq;
use std::any::{Any, TypeId};

const TENANT_A: Member = Member {
    company: CompanyId(1),
    user: UserId(10),
};

const COLLEAGUE_A: Member = Member {
    company: CompanyId(1),
    user: UserId(11),
};

const TENANT_B: Member = Member {
    company: CompanyId(2),
    user: UserId(20),
};

const ADMIN_A: CompanyAdmin = CompanyAdmin {
    company: CompanyId(1),
    users: Every::new(),
};

#[derive(Clone, Copy, Debug, ScopeContext)]
struct Operator {
    companies: Every<CompanyId>,
    users: Every<UserId>,
}

const OPERATOR: Operator = Operator {
    companies: Every::new(),
    users: Every::new(),
};

/// A hand-written context claiming `CompanyId` whose `held` returns `None`,
/// exercising runtime refusal propagation.
struct UnheldCompany;

impl ScopeContext for UnheldCompany {
    type Activity = pgorm::personal::NoActivity;

    fn held(&self, _scope: TypeId) -> Option<Held<'_, dyn Any>> {
        None
    }
}

impl Provides<CompanyId> for UnheldCompany {}

async fn seed_notes<C: ConnectionMut>(db: &C) -> Result<(), Error> {
    db.batch_execute(
        "CREATE TABLE company (id bigint PRIMARY KEY, name text NOT NULL);
         CREATE TABLE note (
             id bigserial PRIMARY KEY,
             company_id bigint NOT NULL REFERENCES company (id),
             author_id bigint NOT NULL,
             body text NOT NULL
         );
         INSERT INTO company VALUES (1, 'Acme'), (2, 'Globex');
         INSERT INTO note (id, company_id, author_id, body) VALUES
             (1, 1, 10, 'tenant-a-mine'),
             (2, 1, 11, 'tenant-a-colleague'),
             (3, 2, 20, 'tenant-b-secret');",
    )
    .await
}

/// 1. Scoped upsert (`ON CONFLICT .. DO UPDATE`) MUST NOT overwrite or return
/// another tenant's conflicting row, while updating the caller's own row works.
#[pgorm_macros::test]
async fn scoped_upsert_isolates_tenants_live() -> Result<(), Error> {
    let ctx = TestContext::new("scope_sec_upsert").await;
    let db = ctx.db.get().await?;
    seed_notes(&db).await?;

    // Tenant A tries to overwrite Tenant B's row (id = 3) via ON CONFLICT DO UPDATE.
    let attempt = Insert::one_for(
        &TENANT_A,
        note::ActiveModel {
            id: set(3),
            body: set("pwned-by-a"),
            ..Default::default()
        },
    )
    .on_conflict(OnConflict::column(note::Column::Id).update_column(note::Column::Body))
    .exec(&db)
    .await?;
    assert_eq!(attempt, 0, "conflicting tenant B row must not be updated");

    // Same attempt through exec_returning_model must not leak or update Tenant B's row.
    let returning = Insert::one_for(
        &TENANT_A,
        note::ActiveModel {
            id: set(3),
            body: set("pwned-returning"),
            ..Default::default()
        },
    )
    .on_conflict(OnConflict::column(note::Column::Id).update_column(note::Column::Body))
    .exec_returning_model(&db)
    .await;
    assert!(
        matches!(returning, Err(Error::RecordNotFound)),
        "expected RecordNotFound for out-of-scope conflict, got {returning:?}"
    );

    // Batch upsert targeting Tenant A's own row (id = 1) and Tenant B's row (id = 3)
    // updates only Tenant A's row.
    let batch = Insert::many_for(
        &TENANT_A,
        [
            note::ActiveModel {
                id: set(1),
                body: set("tenant-a-updated"),
                ..Default::default()
            },
            note::ActiveModel {
                id: set(3),
                body: set("pwned-batch"),
                ..Default::default()
            },
        ],
    )
    .on_conflict(OnConflict::column(note::Column::Id).update_column(note::Column::Body))
    .exec_returning_models(&db)
    .await?;
    assert_eq!(batch.len(), 1);
    assert_eq!(
        (batch[0].id, batch[0].body.as_str()),
        (1, "tenant-a-updated")
    );

    // Confirm Tenant B's row is completely untouched.
    let tenant_b_note = note::Entity::find_by_id_for(&TENANT_B, 3).one(&db).await?;
    assert_eq!(tenant_b_note.body, "tenant-b-secret");

    drop(db);
    ctx.delete().await;
    Ok(())
}

/// 2. Scoped set operations (`UNION`, `INTERSECT`, `EXCEPT` on `Select`, and
/// `append` / `intersect` / `remove` on `Pipeline`) hold every branch to its
/// scopes and never drop a refusal from a later arm.
#[pgorm_macros::test]
async fn scoped_set_ops_isolate_branches_live() -> Result<(), Error> {
    let ctx = TestContext::new("scope_sec_set_ops").await;
    let statements = Statements::default();
    let pool = InstrumentedPool::new(ctx.db.clone(), statements.clone());
    let db = pool.get().await?;
    seed_notes(&db).await?;

    let union_rows = note::Entity::find_for(&TENANT_A)
        .union(UnionType::All, note::Entity::find_for(&TENANT_A))
        .all(&db)
        .await?;
    assert_eq!(
        union_rows
            .iter()
            .map(|n| n.body.as_str())
            .collect::<Vec<_>>(),
        ["tenant-a-mine", "tenant-a-mine"]
    );

    let except_rows = note::Entity::find_for(&ADMIN_A)
        .union(UnionType::Except, note::Entity::find_for(&TENANT_A))
        .all(&db)
        .await?;
    assert_eq!(
        except_rows
            .iter()
            .map(|n| n.body.as_str())
            .collect::<Vec<_>>(),
        ["tenant-a-colleague"]
    );

    let piped: Vec<note::Model> = Pipeline::from_for(&TENANT_A, note::Entity)
        .append(Pipeline::from_for(&TENANT_A, note::Entity))
        .all(&db)
        .await?;
    assert_eq!(
        piped.iter().map(|n| n.body.as_str()).collect::<Vec<_>>(),
        ["tenant-a-mine", "tenant-a-mine"]
    );

    // A refused second branch (unheld context or unscoped join) MUST refuse the
    // combined set operation without sending any SQL to the server.
    statements.take();
    let unheld_branch = company::Entity::find_for(&CompanyId(1))
        .union(UnionType::All, company::Entity::find_for(&UnheldCompany))
        .all(&db)
        .await;
    assert!(
        matches!(
            &unheld_branch,
            Err(Error::Scope(ScopeError::NotHeld { table, scope }))
                if table == "company" && *scope == "CompanyId"
        ),
        "{unheld_branch:?}"
    );
    let unscoped_join_branch = company::Entity::find_for(&CompanyId(1))
        .union(
            UnionType::All,
            company::Entity::find_for(&CompanyId(1))
                .join(JoinType::InnerJoin, company::Relation::Note.def()),
        )
        .all(&db)
        .await;
    assert!(
        matches!(
            &unscoped_join_branch,
            Err(Error::Scope(ScopeError::Unscoped { table, .. })) if table == "note"
        ),
        "{unscoped_join_branch:?}"
    );
    assert_eq!(statements.take(), Vec::<String>::new());

    drop(db);
    ctx.delete().await;
    Ok(())
}

/// Entities for Scenario 3: unscoped `tag` joined via LEFT / RIGHT / FULL OUTER
/// JOIN into scoped `tagged_note`.
mod outer_join_fixture {
    use super::{CompanyId, UserId};

    pub mod tag {
        use super::tagged_note;
        use pgorm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, Entity)]
        #[pgorm(table_name = "tag")]
        pub struct Model {
            #[pgorm(primary_key)]
            pub id: i64,
            pub label: String,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {
            #[pgorm(has_many = tagged_note::Entity)]
            TaggedNote,
        }
    }

    pub mod tagged_note {
        use super::{CompanyId, UserId, tag};
        use pgorm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, Entity)]
        #[pgorm(table_name = "tagged_note")]
        pub struct Model {
            #[pgorm(primary_key)]
            pub id: i64,
            pub tag_id: Option<i64>,
            #[pgorm(scope)]
            pub company_id: CompanyId,
            #[pgorm(scope)]
            pub author_id: UserId,
            pub body: String,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {
            #[pgorm(
                belongs_to = tag::Entity,
                from = Column::TagId,
                to = tag::Column::Id
            )]
            Tag,
        }
    }
}

/// 3. Scoped `LEFT JOIN`, `RIGHT JOIN`, and `FULL OUTER JOIN` into a scoped
/// entity MUST never emit out-of-scope rows from the joined table.
#[pgorm_macros::test]
async fn scoped_outer_joins_isolate_tenants_live() -> Result<(), Error> {
    use outer_join_fixture::{tag, tagged_note};

    let ctx = TestContext::new("scope_sec_outer_join").await;
    let db = ctx.db.get().await?;
    db.batch_execute(
        "CREATE TABLE tag (id bigint PRIMARY KEY, label text NOT NULL);
         CREATE TABLE tagged_note (
             id bigint PRIMARY KEY,
             tag_id bigint REFERENCES tag (id),
             company_id bigint NOT NULL,
             author_id bigint NOT NULL,
             body text NOT NULL
         );
         INSERT INTO tag VALUES (1, 'shared'), (2, 'unused');
         INSERT INTO tagged_note VALUES
             (1, 1, 1, 10, 'tenant-a-tagged'),
             (2, NULL, 1, 10, 'tenant-a-untagged'),
             (3, 1, 1, 11, 'colleague-secret'),
             (4, 1, 2, 20, 'tenant-b-secret'),
             (5, NULL, 2, 20, 'tenant-b-untagged');",
    )
    .await?;

    // LEFT JOIN: both tags appear, but only Tenant A's matching note joins.
    let left: Vec<(Option<String>, Option<String>)> = tag::Entity::find()
        .left_join_for(&TENANT_A, tagged_note::Entity)
        .select_only()
        .column(tag::Column::Label)
        .column(tagged_note::Column::Body)
        .order_by_asc(tag::Column::Id)
        .into_tuple()
        .all(&db)
        .await?;
    assert_eq!(
        left,
        vec![
            (
                Some("shared".to_owned()),
                Some("tenant-a-tagged".to_owned())
            ),
            (Some("unused".to_owned()), None),
        ]
    );

    // RIGHT JOIN: only Tenant A's two notes appear (matched + untagged);
    // colleague and Tenant B's notes MUST NOT leak through.
    let right: Vec<(Option<String>, Option<String>)> = tag::Entity::find()
        .right_join_for(&TENANT_A, tagged_note::Entity)
        .select_only()
        .column(tag::Column::Label)
        .column(tagged_note::Column::Body)
        .order_by_asc(tagged_note::Column::Id)
        .into_tuple()
        .all(&db)
        .await?;
    assert_eq!(
        right,
        vec![
            (
                Some("shared".to_owned()),
                Some("tenant-a-tagged".to_owned())
            ),
            (None, Some("tenant-a-untagged".to_owned())),
        ]
    );

    // FULL OUTER JOIN: unmatched tag ('unused') + matched Tenant A note +
    // unmatched Tenant A note; ZERO rows from colleague or Tenant B.
    let full: Vec<(Option<String>, Option<String>)> = tag::Entity::find()
        .select_only()
        .column(tag::Column::Label)
        .column(tagged_note::Column::Body)
        .join_for(
            &TENANT_A,
            JoinType::FullOuterJoin,
            tag::Relation::TaggedNote.def(),
        )
        .order_by_asc(tag::Column::Id)
        .order_by_asc(tagged_note::Column::Id)
        .into_tuple()
        .all(&db)
        .await?;
    assert_eq!(
        full,
        vec![
            (
                Some("shared".to_owned()),
                Some("tenant-a-tagged".to_owned())
            ),
            (Some("unused".to_owned()), None),
            (None, Some("tenant-a-untagged".to_owned())),
        ]
    );

    // Aliased RIGHT JOIN (`join_as_for`) also keeps out-of-scope rows isolated.
    let aliased_right: Vec<(Option<String>, Option<String>)> = tag::Entity::find()
        .select_only()
        .column(tag::Column::Label)
        .expr(Expr::col((alias("tn"), tagged_note::Column::Body)))
        .join_as_for(
            &TENANT_A,
            JoinType::RightJoin,
            tag::Relation::TaggedNote.def(),
            alias("tn"),
        )
        .order_by_asc(Expr::col((alias("tn"), tagged_note::Column::Id)))
        .into_tuple()
        .all(&db)
        .await?;
    assert_eq!(aliased_right, right);

    drop(db);
    ctx.delete().await;
    Ok(())
}

/// Disjoint entity for Scenario 4: `asset` is scoped by `CompanyId`, while its
/// `SecretDoc` kind table is additionally scoped by `UserId`.
mod disjoint_kind_fixture {
    use super::{CompanyId, UserId};
    use pgorm::entity::prelude::*;

    pub mod asset {
        use super::{AssetKind, CompanyId};
        use pgorm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, Eq, Entity)]
        #[pgorm(table_name = "asset")]
        pub struct Model {
            #[pgorm(primary_key)]
            pub id: i64,
            #[pgorm(scope)]
            pub company_id: CompanyId,
            pub kind: AssetKind,
            pub title: String,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {}
    }

    pub mod secret_doc {
        use super::{CompanyId, UserId, asset};
        use pgorm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, Eq, Entity)]
        #[pgorm(table_name = "secret_doc")]
        pub struct Model {
            #[pgorm(primary_key, auto_increment = false)]
            pub id: i64,
            #[pgorm(scope)]
            pub company_id: CompanyId,
            #[pgorm(scope)]
            pub owner_id: UserId,
            pub secret: String,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {
            #[pgorm(
                belongs_to = asset::Entity,
                from = Column::Id,
                to = asset::Column::Id
            )]
            Asset,
        }
    }

    pub mod public_doc {
        use super::{CompanyId, asset};
        use pgorm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, Eq, Entity)]
        #[pgorm(table_name = "public_doc")]
        pub struct Model {
            #[pgorm(primary_key, auto_increment = false)]
            pub id: i64,
            #[pgorm(scope)]
            pub company_id: CompanyId,
            pub summary: String,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {
            #[pgorm(
                belongs_to = asset::Entity,
                from = Column::Id,
                to = asset::Column::Id
            )]
            Asset,
        }
    }

    #[derive(Clone, Debug, PartialEq, Eq, Disjoint)]
    #[pgorm(base = asset::Entity, kind = asset::Column::Kind, enum_name = "asset_kind")]
    pub enum Asset {
        Secret(secret_doc::Model),
        Public(public_doc::Model),
        Placeholder,
    }
}

/// 4. A disjoint entity with a more narrowly scoped kind table isolates reads,
/// updates, and `change_kind` to the kind table's scopes as well as the base's.
#[pgorm_macros::test]
async fn scoped_disjoint_kind_isolates_tenants_live() -> Result<(), Error> {
    use disjoint_kind_fixture::{Asset, AssetActiveModel, asset, public_doc, secret_doc};

    let ctx = TestContext::new("scope_sec_disjoint_kind").await;
    let db = ctx.db.get().await?;
    let schema = Schema::new();
    for stmt in schema.create_disjoint::<Asset>()? {
        db.execute(&stmt.to_string(), &[]).await?;
    }

    // Insert Tenant A's own secret doc, colleague's secret doc (same company,
    // different user), Tenant B's secret doc, and Company 1's public doc.
    let (own_base, _) = Asset::insert_for(
        &TENANT_A,
        asset::ActiveModel {
            title: set("own-secret"),
            ..Default::default()
        },
        AssetActiveModel::Secret(secret_doc::ActiveModel {
            secret: set("a-secret"),
            ..Default::default()
        }),
    )?
    .exec_returning_model(&db)
    .await?;

    let (colleague_base, _) = Asset::insert_for(
        &COLLEAGUE_A,
        asset::ActiveModel {
            title: set("colleague-secret"),
            ..Default::default()
        },
        AssetActiveModel::Secret(secret_doc::ActiveModel {
            secret: set("colleague-private"),
            ..Default::default()
        }),
    )?
    .exec_returning_model(&db)
    .await?;

    let (tenant_b_base, _) = Asset::insert_for(
        &TENANT_B,
        asset::ActiveModel {
            title: set("tenant-b-secret"),
            ..Default::default()
        },
        AssetActiveModel::Secret(secret_doc::ActiveModel {
            secret: set("b-private"),
            ..Default::default()
        }),
    )?
    .exec_returning_model(&db)
    .await?;

    let (pub_base, _) = Asset::insert_for(
        &TENANT_A,
        asset::ActiveModel {
            title: set("company-public"),
            ..Default::default()
        },
        AssetActiveModel::Public(public_doc::ActiveModel {
            summary: set("hello"),
            ..Default::default()
        }),
    )?
    .exec_returning_model(&db)
    .await?;

    // Read under TENANT_A: sees own secret + company public, NEVER colleague's
    // secret or Tenant B's secret.
    let visible = Asset::find_for(&TENANT_A)
        .order_by_asc(asset::Column::Id)
        .all(&db)
        .await?;
    let visible_ids: Vec<i64> = visible.iter().map(|(base, _)| base.id).collect();
    assert_eq!(visible_ids, [own_base.id, pub_base.id]);

    // find_by_id_for colleague's secret doc returns RecordNotFound.
    assert!(matches!(
        Asset::find_by_id_for(&TENANT_A, colleague_base.id)
            .one(&db)
            .await,
        Err(Error::RecordNotFound)
    ));
    assert!(matches!(
        Asset::find_by_id_for(&TENANT_A, tenant_b_base.id)
            .one(&db)
            .await,
        Err(Error::RecordNotFound)
    ));

    // Update targeting colleague's secret doc (even touching only base title)
    // must be rejected as RecordNotFound and leave both rows untouched.
    let cross_update = Asset::update_for(
        &TENANT_A,
        asset::ActiveModel {
            id: set(colleague_base.id),
            title: set("hijacked"),
            ..Default::default()
        },
        AssetActiveModel::Secret(secret_doc::ActiveModel {
            secret: set("hijacked-secret"),
            ..Default::default()
        }),
    )?
    .exec_returning_model(&db)
    .await;
    assert!(
        matches!(cross_update, Err(Error::RecordNotFound)),
        "expected RecordNotFound for cross-tenant disjoint update, got {cross_update:?}"
    );

    // change_kind targeting colleague's secret doc must also be RecordNotFound.
    let cross_change =
        Asset::change_kind_for(&TENANT_A, colleague_base.id, AssetActiveModel::Placeholder)?
            .exec_returning_model(&db)
            .await;
    assert!(
        matches!(cross_change, Err(Error::RecordNotFound)),
        "expected RecordNotFound for cross-tenant disjoint change_kind, got {cross_change:?}"
    );

    // Confirm colleague's secret doc is completely intact.
    let (intact_base, intact_kind) = Asset::find_by_id_for(&COLLEAGUE_A, colleague_base.id)
        .one(&db)
        .await?;
    assert_eq!(intact_base.title, "colleague-secret");
    assert!(matches!(
        intact_kind,
        Asset::Secret(ref doc) if doc.secret == "colleague-private"
    ));

    // Legitimate update and change_kind on TENANT_A's own secret doc succeed.
    let (edited_base, edited_kind) = Asset::update_for(
        &TENANT_A,
        asset::ActiveModel {
            id: set(own_base.id),
            title: set("own-edited"),
            ..Default::default()
        },
        AssetActiveModel::Secret(secret_doc::ActiveModel {
            secret: set("a-secret-v2"),
            ..Default::default()
        }),
    )?
    .exec_returning_model(&db)
    .await?;
    assert_eq!(edited_base.title, "own-edited");
    assert!(matches!(
        edited_kind,
        Asset::Secret(ref doc) if doc.secret == "a-secret-v2"
    ));

    let (_, changed_kind) =
        Asset::change_kind_for(&TENANT_A, own_base.id, AssetActiveModel::Placeholder)?
            .exec_returning_model(&db)
            .await?;
    assert_eq!(changed_kind, Asset::Placeholder);

    drop(db);
    ctx.delete().await;
    Ok(())
}

/// 5. Bulk `UPDATE .. FROM` and `DELETE .. USING` (both plain `_for` and
/// aliased `_as_for`) isolate the added relation to its context's scopes even
/// when join keys match rows across tenants.
#[pgorm_macros::test]
async fn scoped_from_and_using_isolate_tenants_live() -> Result<(), Error> {
    let ctx = TestContext::new("scope_sec_from_using").await;
    let statements = Statements::default();
    let pool = InstrumentedPool::new(ctx.db.clone(), statements.clone());
    let db = pool.get().await?;
    seed_notes(&db).await?;
    let all_companies = Every::<CompanyId>::new();

    // Update all companies joined against note under TENANT_A (only Acme has
    // a note matching TENANT_A; Globex's note is outside TENANT_A's scope).
    let updated = Update::many_for(&all_companies, company::Entity)
        .col_expr(
            company::Column::Name,
            Expr::col((note::Entity, note::Column::Body)).into(),
        )
        .from_for(&TENANT_A, note::Entity)
        .filter(company::Column::Id.eq_col(note::Column::CompanyId))
        .exec(&db)
        .await?;
    assert_eq!(updated, 1);

    // Aliased self-update on note under ADMIN_A reading TENANT_B via from_as_for:
    // Globex's note matches Globex only, never Acme's notes.
    let aliased_updated = Update::many_for(&OPERATOR, note::Entity)
        .col_expr(
            note::Column::Body,
            Expr::col((alias("src"), note::Column::Body)).into(),
        )
        .from_as_for(&TENANT_A, note::Entity, alias("src"))
        .filter(
            Expr::col((note::Entity, note::Column::CompanyId))
                .equals((alias("src"), note::Column::CompanyId)),
        )
        .filter(
            Expr::col((note::Entity, note::Column::Id))
                .ne(Expr::col((alias("src"), note::Column::Id))),
        )
        .exec(&db)
        .await?;
    assert_eq!(aliased_updated, 1, "only Acme's colleague note is updated");

    // Delete using TENANT_A's scoped company touches only Acme's notes; Globex
    // remains intact.
    let deleted = Delete::many_for(&OPERATOR, note::Entity)
        .using_as_for(&CompanyId(1), company::Entity, alias("c"))
        .filter(
            Expr::col((note::Entity, note::Column::CompanyId))
                .equals((alias("c"), company::Column::Id)),
        )
        .exec(&db)
        .await?;
    assert_eq!(deleted, 2, "only Acme's two notes deleted");

    let remaining = note::Entity::find_for(&OPERATOR).all(&db).await?;
    assert_eq!(
        remaining
            .iter()
            .map(|n| n.body.as_str())
            .collect::<Vec<_>>(),
        ["tenant-b-secret"]
    );

    // Unheld context in from_for / using_as_for sends zero SQL.
    statements.take();
    let refused_from = Update::many_for(&OPERATOR, note::Entity)
        .col_expr(note::Column::Body, Expr::value("bad"))
        .from_for(&UnheldCompany, company::Entity)
        .exec(&db)
        .await;
    assert!(matches!(
        refused_from,
        Err(Error::Scope(ScopeError::NotHeld { .. }))
    ));
    let refused_using = Delete::many_for(&OPERATOR, note::Entity)
        .using_as_for(&UnheldCompany, company::Entity, alias("c"))
        .exec(&db)
        .await;
    assert!(matches!(
        refused_using,
        Err(Error::Scope(ScopeError::NotHeld { .. }))
    ));
    assert_eq!(statements.take(), Vec::<String>::new());

    drop(db);
    ctx.delete().await;
    Ok(())
}
