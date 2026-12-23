//! Scoped entities: the statements a context builds, the rows they read and
//! write, and what is refused before anything is sent.
#![allow(unused_imports, dead_code)]

use crate::common;

pub use common::{TestContext, setup::*};
use pgorm::entity::prelude::*;
use pgorm::pgorm_query::OnConflict;
use pgorm::pipeline::{Pipeline, PipelineError};
use pgorm::tests_cfg::scoped::{CompanyAdmin, CompanyId, Member, UserId, company, message, note};
use pgorm::tests_cfg::{cake, fruit};
use pgorm::{Held, Provides};
use pretty_assertions::assert_eq;
use std::any::{Any, TypeId};

const MEMBER: Member = Member {
    company: CompanyId(1),
    user: UserId(10),
};

const ADMIN: CompanyAdmin = CompanyAdmin {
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

/// A context whose `Provides` say it holds `CompanyId` and whose
/// `ScopeContext` holds nothing: how a `_for` form's types hold and its
/// statement is refused all the same.
struct Unheld;

impl ScopeContext for Unheld {
    type Activity = pgorm::personal::NoActivity;

    fn held(&self, _scope: TypeId) -> Option<Held<'_, dyn Any>> {
        None
    }
}

impl Provides<CompanyId> for Unheld {}

fn written(body: &str) -> note::ActiveModel {
    note::ActiveModel {
        body: set(body),
        ..Default::default()
    }
}

// [spec:pgorm:sem:scope.read/test]    every scope the context holds the value
// of is ANDed into the WHERE, an `Every` adds nothing, and a key and the
// scopes stand side by side
// [spec:pgorm:def:scope.every/test]    an administrator's `Every<UserId>` puts
// no condition on the read
// [spec:pgorm:def:scope.context/test]    a derived context holds its fields,
// and a scope value alone is a context
#[test]
fn reads_hold_to_the_contexts_scopes() {
    assert_eq!(
        note::Entity::find_for(&MEMBER).build().0,
        [
            r#"SELECT "note"."id", "note"."company_id", "note"."author_id", "note"."body""#,
            r#"FROM "note" WHERE "note"."company_id" = $1 AND "note"."author_id" = $2"#,
        ]
        .join(" ")
    );
    assert_eq!(
        note::Entity::find_for(&ADMIN).build().0,
        [
            r#"SELECT "note"."id", "note"."company_id", "note"."author_id", "note"."body""#,
            r#"FROM "note" WHERE "note"."company_id" = $1"#,
        ]
        .join(" ")
    );
    assert_eq!(
        note::Entity::find_by_id_for(&MEMBER, 5)
            .as_query()
            .to_string(),
        [
            r#"SELECT "note"."id", "note"."company_id", "note"."author_id", "note"."body""#,
            r#"FROM "note" WHERE "note"."company_id" = 1 AND "note"."author_id" = 10"#,
            r#"AND "note"."id" = 5"#,
        ]
        .join(" ")
    );
    assert_eq!(
        company::Entity::find_for(&CompanyId(1))
            .as_query()
            .to_string(),
        r#"SELECT "company"."id", "company"."name" FROM "company" WHERE "company"."id" = 1"#,
        "a scope value alone is a context, and a key can be the scope"
    );
}

// [spec:pgorm:def:scope.written+1/test]    a hand-written scope's condition is
// its own, qualified by the name the row is read under, and a pipeline, which
// cannot read it, refuses it; of the columns it reads, the one keyed
// `immutable` is immutable and the other is not
#[test]
fn a_written_scope_puts_its_own_condition() {
    assert!(message::Column::SenderId.def().is_immutable());
    assert!(!message::Column::RecipientId.def().is_immutable());
    assert_eq!(
        Pipeline::from_for(&UserId(10), message::Entity).into_sql(),
        Err(PipelineError::Scope(ScopeError::Unpiped {
            table: "message".to_owned(),
            scope: "UserId",
        }))
    );
    assert_eq!(
        message::Entity::find_for(&UserId(10))
            .as_query()
            .to_string(),
        [
            r#"SELECT "message"."id", "message"."sender_id", "message"."recipient_id", "message"."body""#,
            r#"FROM "message" WHERE "message"."sender_id" = 10 OR "message"."recipient_id" = 10"#,
        ]
        .join(" ")
    );
}

// [spec:pgorm:sem:scope.join/test]    a graph's slot, a typed join and a
// relation joined with its context put the joined table's scopes in its ON,
// under the alias it is read by
#[test]
fn joins_scope_the_joined_table_in_on() {
    let graph = company::Entity::graph_for(&MEMBER)
        .join_maybe::<note::Entity>(company::Relation::Note.def())
        .as_query()
        .to_string();
    assert!(
        graph.ends_with(
            r#"FROM "company" LEFT JOIN "note" ON "company"."id" = "note"."company_id" AND ("note"."company_id" = 1 AND "note"."author_id" = 10) WHERE "company"."id" = 1"#
        ),
        "{graph}"
    );
    assert_eq!(
        company::Entity::find_for(&MEMBER)
            .join_as_for(
                &MEMBER,
                JoinType::InnerJoin,
                company::Relation::Note.def(),
                alias("n")
            )
            .as_query()
            .to_string(),
        [
            r#"SELECT "company"."id", "company"."name" FROM "company""#,
            r#"INNER JOIN "note" AS "n" ON "company"."id" = "n"."company_id""#,
            r#"AND ("n"."company_id" = 1 AND "n"."author_id" = 10)"#,
            r#"WHERE "company"."id" = 1"#,
        ]
        .join(" ")
    );
    let related = company::Model {
        id: CompanyId(1),
        name: "Acme".to_owned(),
    }
    .find_related_for(&MEMBER, note::Entity)
    .as_query()
    .to_string();
    assert!(
        related.contains(
            r#"INNER JOIN "company" ON "company"."id" = "note"."company_id" AND "company"."id" = 1"#
        ),
        "{related}"
    );
}

// [spec:pgorm:sem:scope.insert/test]    an insert fills each scope column
// from the context, keeps a row already holding the context's value, and
// under `Every` takes the row's own
// [spec:pgorm:def:scope.every/test]    an insert under `Every` fills nothing
#[test]
fn an_insert_fills_its_scope_columns() {
    assert_eq!(
        Insert::one_for(&MEMBER, written("hello"))
            .as_query()
            .to_string(),
        r#"INSERT INTO "note" ("company_id", "author_id", "body") VALUES (1, 10, 'hello')"#
    );
    assert_eq!(
        Insert::one_for(
            &ADMIN,
            note::ActiveModel {
                author_id: set(UserId(11)),
                ..written("for 11")
            }
        )
        .as_query()
        .to_string(),
        r#"INSERT INTO "note" ("company_id", "author_id", "body") VALUES (1, 11, 'for 11')"#
    );
    assert_eq!(
        Insert::one_for(
            &UserId(10),
            message::ActiveModel {
                recipient_id: set(UserId(11)),
                body: set("hi"),
                ..Default::default()
            }
        )
        .as_query()
        .to_string(),
        r#"INSERT INTO "message" ("sender_id", "recipient_id", "body") VALUES (10, 11, 'hi')"#
    );
}

// [spec:pgorm:sem:scope.write/test]    an update or delete by key carries the
// scopes beside the key, and a bulk one is filtered by them
#[test]
fn a_write_by_key_carries_its_scopes() -> Result<(), Error> {
    assert_eq!(
        Update::one_for(
            &MEMBER,
            note::ActiveModel {
                id: set(5),
                body: set("edited"),
                ..Default::default()
            }
        )?
        .as_query()
        .to_string(),
        [
            r#"UPDATE "note" SET "body" = 'edited' WHERE "note"."id" = 5"#,
            r#"AND "note"."company_id" = 1 AND "note"."author_id" = 10"#,
        ]
        .join(" ")
    );
    assert_eq!(
        Delete::many_for(&ADMIN, note::Entity)
            .filter(note::Column::Body.eq(""))
            .as_query()
            .to_string(),
        r#"DELETE FROM "note" WHERE "note"."company_id" = 1 AND "note"."body" = ''"#
    );
    assert_eq!(
        note::Entity::delete_by_id_for(&MEMBER, 5)
            .as_query()
            .to_string(),
        [
            r#"DELETE FROM "note" WHERE "note"."company_id" = 1 AND "note"."author_id" = 10"#,
            r#"AND "note"."id" = 5"#,
        ]
        .join(" ")
    );
    Ok(())
}

// [spec:pgorm:sem:scope.from-using/test]    an entity `from_for` or
// `using_for` adds has its context's scopes ANDed into the WHERE under its
// own name, a hand-written one's bracketed, and an unscoped one adds its
// table alone, as the plain form does
#[test]
fn from_and_using_hold_entities_to_scopes() {
    assert_eq!(
        Update::many_for(&CompanyId(1), company::Entity)
            .col_expr(
                company::Column::Name,
                Expr::col((note::Entity, note::Column::Body)).into()
            )
            .from_for(&MEMBER, note::Entity)
            .filter(company::Column::Id.eq_col(note::Column::CompanyId))
            .as_query()
            .to_string(),
        [
            r#"UPDATE "company" SET "name" = "note"."body" FROM "note""#,
            r#"WHERE "company"."id" = 1 AND "note"."company_id" = 1 AND "note"."author_id" = 10"#,
            r#"AND "company"."id" = "note"."company_id""#,
        ]
        .join(" ")
    );
    assert_eq!(
        Delete::many_for(&ADMIN, note::Entity)
            .using_for(&UserId(10), message::Entity)
            .filter(note::Column::AuthorId.eq_col(message::Column::SenderId))
            .as_query()
            .to_string(),
        [
            r#"DELETE FROM "note" USING "message" WHERE "note"."company_id" = 1"#,
            r#"AND ("message"."sender_id" = 10 OR "message"."recipient_id" = 10)"#,
            r#"AND "note"."author_id" = "message"."sender_id""#,
        ]
        .join(" ")
    );
    let renamed = |update: pgorm::UpdateMany<fruit::Entity>| {
        update
            .col_expr(
                fruit::Column::Name,
                Expr::col((cake::Entity, cake::Column::Name)).into(),
            )
            .filter(fruit::Column::CakeId.eq_col(cake::Column::Id))
            .as_query()
            .to_string()
    };
    assert_eq!(
        renamed(Update::many(fruit::Entity).from_for(&MEMBER, cake::Entity)),
        renamed(Update::many(fruit::Entity).from(cake::Entity)),
    );
    assert_eq!(
        Delete::many(fruit::Entity)
            .using_for(&MEMBER, cake::Entity)
            .as_query()
            .to_string(),
        r#"DELETE FROM "fruit" USING "cake""#,
    );
    assert_eq!(
        Update::many_for(&CompanyId(1), company::Entity)
            .col_expr(
                company::Column::Name,
                Expr::col((alias("n"), note::Column::Body)).into()
            )
            .from_as_for(&MEMBER, note::Entity, alias("n"))
            .filter(
                Expr::col((company::Entity, company::Column::Id))
                    .equals((alias("n"), note::Column::CompanyId))
            )
            .as_query()
            .to_string(),
        [
            r#"UPDATE "company" SET "name" = "n"."body" FROM "note" AS "n""#,
            r#"WHERE "company"."id" = 1 AND "n"."company_id" = 1 AND "n"."author_id" = 10"#,
            r#"AND "company"."id" = "n"."company_id""#,
        ]
        .join(" ")
    );
    assert_eq!(
        Delete::many_for(&ADMIN, note::Entity)
            .using_as_for(&UserId(10), message::Entity, alias("m"))
            .filter(
                Expr::col((note::Entity, note::Column::AuthorId))
                    .equals((alias("m"), message::Column::SenderId))
            )
            .as_query()
            .to_string(),
        [
            r#"DELETE FROM "note" USING "message" AS "m" WHERE "note"."company_id" = 1"#,
            r#"AND ("m"."sender_id" = 10 OR "m"."recipient_id" = 10)"#,
            r#"AND "note"."author_id" = "m"."sender_id""#,
        ]
        .join(" ")
    );
    assert_eq!(
        Update::many(fruit::Entity)
            .col_expr(
                fruit::Column::Name,
                Expr::col((alias("c"), cake::Column::Name)).into(),
            )
            .from_as(cake::Entity, alias("c"))
            .as_query()
            .to_string(),
        r#"UPDATE "fruit" SET "name" = "c"."name" FROM "cake" AS "c""#,
    );
    assert_eq!(
        Delete::many(fruit::Entity)
            .using_as(cake::Entity, alias("c"))
            .as_query()
            .to_string(),
        r#"DELETE FROM "fruit" USING "cake" AS "c""#,
    );
}

// [spec:pgorm:req:scope.immutable+1/test]    a scope column set in an update is
// refused, by key or in bulk, and so is one an upsert's DO UPDATE SET names
#[test]
fn a_scope_column_is_never_changed() {
    let moved = Update::one_for(
        &ADMIN,
        note::ActiveModel {
            id: set(5),
            author_id: set(UserId(11)),
            ..Default::default()
        },
    );
    assert!(
        matches!(
            &moved,
            Err(Error::ImmutableColumn { table, column }) if table == "note" && column == "author_id"
        ),
        "{moved:?}"
    );
    assert!(note::Column::CompanyId.def().is_immutable());
    assert!(!note::Column::Body.def().is_immutable());
}

async fn schema(db: &DatabaseConnection) -> Result<(), Error> {
    db.batch_execute(
        "CREATE TABLE company (id bigint PRIMARY KEY, name text NOT NULL);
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
             (1, 10, 'mine'), (1, 11, 'a colleague''s'), (2, 20, 'another company''s');
         INSERT INTO message (sender_id, recipient_id, body) VALUES
             (10, 11, 'sent'), (11, 10, 'received'), (11, 20, 'not mine');",
    )
    .await
}

fn bodies(notes: Vec<note::Model>) -> Vec<String> {
    notes.into_iter().map(|note| note.body).collect()
}

// [spec:pgorm:sem:scope.read/test]    a context reads its rows and no other
// [spec:pgorm:sem:scope.write/test]    another scope's row is not updated or
// deleted, and reads as not found
// [spec:pgorm:sem:scope.insert/test]    an inserted row holds the context's
// values
#[pgorm_macros::test]
async fn a_context_reads_and_writes_its_own_rows() -> Result<(), Error> {
    let ctx = TestContext::new("scope_rows").await;
    let db = ctx.db.get().await?;
    schema(&db).await?;

    let mine = note::Entity::find_for(&MEMBER)
        .order_by_asc(note::Column::Id)
        .all(&db)
        .await?;
    assert_eq!(bodies(mine), ["mine"]);
    let company = note::Entity::find_for(&ADMIN)
        .order_by_asc(note::Column::Id)
        .all(&db)
        .await?;
    assert_eq!(bodies(company), ["mine", "a colleague's"]);
    let messages = message::Entity::find_for(&UserId(10))
        .order_by_asc(message::Column::Id)
        .all(&db)
        .await?;
    assert_eq!(
        messages.iter().map(|m| m.body.as_str()).collect::<Vec<_>>(),
        ["sent", "received"]
    );
    let piped: Vec<note::Model> = Pipeline::from_for(&MEMBER, note::Entity).all(&db).await?;
    assert_eq!(bodies(piped), ["mine"]);

    let inserted = Insert::one_for(&MEMBER, written("new"))
        .exec_returning_model(&db)
        .await?;
    assert_eq!(
        (inserted.company_id, inserted.author_id),
        (CompanyId(1), UserId(10))
    );

    let colleague = note::Entity::find_for(&ADMIN)
        .filter(note::Column::AuthorId.eq(UserId(11)))
        .one(&db)
        .await?;
    let edit = note::ActiveModel {
        id: set(colleague.id),
        body: set("edited"),
        ..Default::default()
    };
    assert!(matches!(
        Update::one_for(&MEMBER, edit.clone())?
            .exec_returning_model(&db)
            .await,
        Err(Error::RecordNotFound)
    ));
    assert_eq!(
        Update::one_for(&ADMIN, edit)?
            .exec_returning_model(&db)
            .await?
            .body,
        "edited"
    );
    assert_eq!(
        note::Entity::delete_by_id_for(&MEMBER, colleague.id)
            .exec(&db)
            .await?,
        0
    );
    let other = note::Entity::find_for(&CompanyAdmin {
        company: CompanyId(2),
        users: Every::new(),
    })
    .one(&db)
    .await?;
    assert!(matches!(
        note::Entity::find_by_id_for(&MEMBER, other.id)
            .one(&db)
            .await,
        Err(Error::RecordNotFound)
    ));
    assert_eq!(
        Update::many_for(&ADMIN, note::Entity)
            .col_expr(note::Column::Body, Expr::value("bulk"))
            .exec(&db)
            .await?,
        3,
        "company 1's three notes, and not company 2's"
    );

    drop(db);
    ctx.delete().await;
    Ok(())
}

// [spec:pgorm:sem:scope.from-using/test]    an update reading another table
// through `from_for` and a delete narrowed through `using_for` touch only the
// rows the added table's scopes hold, where the statements with those scopes
// left out would touch every company's
#[pgorm_macros::test]
async fn from_and_using_read_only_scoped_rows() -> Result<(), Error> {
    let ctx = TestContext::new("scope_from_using").await;
    let db = ctx.db.get().await?;
    schema(&db).await?;
    let companies = Every::<CompanyId>::new();

    let renamed = Update::many_for(&companies, company::Entity)
        .col_expr(
            company::Column::Name,
            Expr::col((note::Entity, note::Column::Body)).into(),
        )
        .from_for(&MEMBER, note::Entity)
        .filter(company::Column::Id.eq_col(note::Column::CompanyId))
        .exec(&db)
        .await?;
    assert_eq!(
        renamed, 1,
        "Ada's note is Acme's, and no Globex note is hers"
    );
    let names: Vec<String> = company::Entity::find_for(&companies)
        .order_by_asc(company::Column::Id)
        .all(&db)
        .await?
        .into_iter()
        .map(|company| company.name)
        .collect();
    assert_eq!(names, ["mine", "Globex"]);

    let deleted = Delete::many_for(&OPERATOR, note::Entity)
        .using_for(&CompanyId(2), company::Entity)
        .filter(note::Column::CompanyId.eq_col(company::Column::Id))
        .exec(&db)
        .await?;
    assert_eq!(deleted, 1, "Globex's note, and neither of Acme's");
    let left = note::Entity::find_for(&OPERATOR)
        .order_by_asc(note::Column::Id)
        .all(&db)
        .await?;
    assert_eq!(bodies(left), ["mine", "a colleague's"]);

    drop(db);
    ctx.delete().await;
    Ok(())
}

// [spec:pgorm:sem:scope.from-using/test]    aliased `from_as_for` and
// `using_as_for` qualify the added table's scopes by its alias, isolating
// self-joins and aliased tables on a live server and refusing unheld contexts
#[pgorm_macros::test]
async fn aliased_from_and_using_read_scoped_rows() -> Result<(), Error> {
    struct Checked {
        renamed: u64,
        company_names: Vec<String>,
        deleted: u64,
        left_bodies: Vec<String>,
        from_unheld: Result<u64, Error>,
        using_unheld: Result<u64, Error>,
    }

    async fn produce(db: &DatabaseConnection) -> Checked {
        let companies = Every::<CompanyId>::new();
        let renamed = Update::many_for(&companies, company::Entity)
            .col_expr(
                company::Column::Name,
                Expr::col((alias("n"), note::Column::Body)).into(),
            )
            .from_as_for(&MEMBER, note::Entity, alias("n"))
            .filter(
                Expr::col((company::Entity, company::Column::Id))
                    .equals((alias("n"), note::Column::CompanyId)),
            )
            .exec(db)
            .await
            .expect("aliased from_as_for update");
        let company_names: Vec<String> = company::Entity::find_for(&companies)
            .order_by_asc(company::Column::Id)
            .all(db)
            .await
            .expect("read companies")
            .into_iter()
            .map(|company| company.name)
            .collect();

        let deleted = Delete::many_for(&OPERATOR, note::Entity)
            .using_as_for(&MEMBER, note::Entity, alias("other"))
            .filter(
                Expr::col((note::Entity, note::Column::CompanyId))
                    .equals((alias("other"), note::Column::CompanyId)),
            )
            .filter(
                Expr::col((note::Entity, note::Column::Id))
                    .ne(Expr::col((alias("other"), note::Column::Id))),
            )
            .exec(db)
            .await
            .expect("aliased using_as_for delete");
        let left_bodies = bodies(
            note::Entity::find_for(&OPERATOR)
                .order_by_asc(note::Column::Id)
                .all(db)
                .await
                .expect("read remaining notes"),
        );

        let from_unheld = Update::many_for(&ADMIN, note::Entity)
            .col_expr(note::Column::Body, Expr::value("unheld"))
            .from_as_for(&Unheld, company::Entity, alias("c"))
            .filter(
                Expr::col((note::Entity, note::Column::CompanyId))
                    .equals((alias("c"), company::Column::Id)),
            )
            .exec(db)
            .await;

        let using_unheld = Delete::many_for(&OPERATOR, note::Entity)
            .using_as_for(&Unheld, company::Entity, alias("c"))
            .filter(
                Expr::col((note::Entity, note::Column::CompanyId))
                    .equals((alias("c"), company::Column::Id)),
            )
            .exec(db)
            .await;

        Checked {
            renamed,
            company_names,
            deleted,
            left_bodies,
            from_unheld,
            using_unheld,
        }
    }

    fn verify(
        Checked {
            renamed,
            company_names,
            deleted,
            left_bodies,
            from_unheld,
            using_unheld,
        }: Checked,
    ) -> Result<(), Error> {
        if renamed != 1 {
            return Err(Error::Type(format!(
                "expected 1 renamed row, got {renamed}"
            )));
        }
        if company_names != ["mine", "Globex"] {
            return Err(Error::Type(format!(
                "unexpected company names: {company_names:?}"
            )));
        }
        if deleted != 1 {
            return Err(Error::Type(format!(
                "expected 1 deleted row, got {deleted}"
            )));
        }
        if left_bodies != ["mine", "another company's"] {
            return Err(Error::Type(format!(
                "unexpected remaining notes: {left_bodies:?}"
            )));
        }
        let check_unheld = |res: Result<u64, Error>| match res {
            Err(Error::Scope(ScopeError::NotHeld { table, scope }))
                if table == "company" && scope == "CompanyId" =>
            {
                Ok(())
            }
            other => Err(Error::Type(format!(
                "expected company NotHeld(CompanyId), got {other:?}"
            ))),
        };
        check_unheld(from_unheld)?;
        check_unheld(using_unheld)
    }

    let ctx = TestContext::new("scope_from_using_alias").await;
    let db = ctx.db.get().await?;
    schema(&db).await?;
    let produced = produce(&db).await;
    drop(db);
    ctx.delete().await;
    verify(produced)
}

// [spec:pgorm:req:scope.refusals+1/test]    a join into a scoped table with no
// context, a row naming another scope's value, a row leaving a lifted scope's
// column unset, and a bulk update or upsert changing a scope column are each
// refused when the statement would run, and nothing is sent
// [spec:pgorm:req:scope.immutable+1/test]
// [spec:pgorm:sem:scope.from-using/test]    a `from_for` or `using_for` whose
// context does not hold the added entity's scope is refused when the
// statement would run, and nothing is sent
#[pgorm_macros::test]
async fn a_statement_outside_its_scopes_is_refused() -> Result<(), Error> {
    let ctx = TestContext::new("scope_refusals").await;
    let db = ctx.db.get().await?;
    schema(&db).await?;

    let unscoped = company::Entity::find_for(&MEMBER)
        .join(JoinType::InnerJoin, company::Relation::Note.def())
        .all(&db)
        .await;
    assert!(
        matches!(&unscoped, Err(Error::Scope(ScopeError::Unscoped { table, .. })) if table == "note"),
        "{unscoped:?}"
    );

    let elsewhere = Insert::one_for(
        &MEMBER,
        note::ActiveModel {
            company_id: set(CompanyId(2)),
            ..written("elsewhere")
        },
    )
    .exec(&db)
    .await;
    assert!(
        matches!(&elsewhere, Err(Error::Scope(ScopeError::Conflict { column, .. })) if column == "company_id"),
        "{elsewhere:?}"
    );
    let unset = Insert::one_for(&ADMIN, written("whose?")).exec(&db).await;
    assert!(
        matches!(&unset, Err(Error::Scope(ScopeError::Unset { column, .. })) if column == "author_id"),
        "{unset:?}"
    );

    let moved = Update::many_for(&ADMIN, note::Entity)
        .col_expr(note::Column::CompanyId, Expr::value(2))
        .exec(&db)
        .await;
    assert!(
        matches!(&moved, Err(Error::ImmutableColumn { column, .. }) if column == "company_id"),
        "{moved:?}"
    );
    let upsert = Insert::one_for(
        &MEMBER,
        note::ActiveModel {
            id: set(1),
            ..written("again")
        },
    )
    .on_conflict(OnConflict::column(note::Column::Id).update_column(note::Column::AuthorId))
    .exec(&db)
    .await;
    assert!(
        matches!(&upsert, Err(Error::ImmutableColumn { column, .. }) if column == "author_id"),
        "{upsert:?}"
    );

    let not_held = |refused: &Result<u64, Error>| {
        matches!(
            refused,
            Err(Error::Scope(ScopeError::NotHeld { table, scope }))
                if table == "company" && *scope == "CompanyId"
        )
    };
    let from_unheld = Update::many_for(&ADMIN, note::Entity)
        .col_expr(note::Column::Body, Expr::value("unheld"))
        .from_for(&Unheld, company::Entity)
        .filter(note::Column::CompanyId.eq_col(company::Column::Id))
        .exec(&db)
        .await;
    assert!(not_held(&from_unheld), "{from_unheld:?}");
    let using_unheld = Delete::many_for(&OPERATOR, note::Entity)
        .using_for(&Unheld, company::Entity)
        .filter(note::Column::CompanyId.eq_col(company::Column::Id))
        .exec(&db)
        .await;
    assert!(not_held(&using_unheld), "{using_unheld:?}");
    assert!(
        note::Entity::find_for(&OPERATOR)
            .all(&db)
            .await?
            .iter()
            .all(|note| note.body != "unheld"),
        "the refused update set nothing"
    );

    assert_eq!(
        note::Entity::find_for(&CompanyAdmin {
            company: CompanyId(2),
            users: Every::new(),
        })
        .all(&db)
        .await?
        .len(),
        1,
        "nothing refused reached the table"
    );
    assert_eq!(note::Entity::find_for(&ADMIN).all(&db).await?.len(), 2);

    drop(db);
    ctx.delete().await;
    Ok(())
}
