//! Live PostgreSQL and build-time tests for registered entities with written
//! (`ScopeOn`) scopes in `pgorm-bindings`, covering both `ValueType` scopes
//! (`Registry::scope`) and non-`ValueType` scopes (`Registry::scope_with`).

use pgorm::pgorm_query::{JoinType, Value};
use pgorm::{Connection, DatabasePool};
use pgorm_bindings::entity::{Assignment, Change, Read, Registry, VersionWrite, Write, Written};
use pgorm_bindings::scope::{Context, Holding, Scoping};
use pgorm_bindings::{
    Class, Database, Dialect, Failure, InsertTerminal, InsertWrite, Insertion, Redactions, classify,
};
use pgorm_test_support::{config, create_database, drop_database, scoped_name};

mod written {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Scope)]
    pub struct UserId(pub i64);

    /// A non-`ValueType` written scope, registered via `Registry::scope_with`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Scope)]
    pub struct Recipient(pub UserId);

    pub mod thread {
        use pgorm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, Eq, Entity)]
        #[pgorm(table_name = "thread")]
        pub struct Model {
            #[pgorm(primary_key, auto_increment = false)]
            pub id: i64,
            pub title: String,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {
            #[pgorm(has_many = super::message::Entity)]
            Message,
            #[pgorm(has_many = super::mail::Entity)]
            Mail,
        }
    }

    /// Written scope using a `ValueType` scope (`UserId`).
    pub mod message {
        use super::UserId;
        use pgorm::entity::prelude::*;
        use pgorm::pgorm_query::Name;

        #[derive(Clone, Debug, PartialEq, Eq, Entity)]
        #[pgorm(table_name = "message", scope(UserId))]
        pub struct Model {
            #[pgorm(primary_key, auto_increment = false)]
            pub id: i64,
            pub thread_id: i64,
            #[pgorm(immutable)]
            pub sender_id: UserId,
            pub recipient_id: UserId,
            pub body: String,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {
            #[pgorm(
                belongs_to = super::thread::Entity,
                from = Column::ThreadId,
                to = super::thread::Column::Id
            )]
            Thread,
        }

        impl ScopeOn<Entity> for UserId {
            fn condition(&self, table: Name) -> Condition {
                Condition::any()
                    .add(Expr::col((table.clone(), Column::SenderId)).eq(self.0))
                    .add(Expr::col((table, Column::RecipientId)).eq(self.0))
            }

            fn insert(&self, row: &mut ActiveModel) -> Result<(), ScopeError> {
                match &row.sender_id {
                    ActiveValue::NotSet => {
                        row.sender_id = set(*self);
                        Ok(())
                    }
                    ActiveValue::Set(sender) | ActiveValue::Unchanged(sender) if sender == self => {
                        Ok(())
                    }
                    _ => Err(ScopeError::Refused(
                        "a message is sent by the user writing it".to_owned(),
                    )),
                }
            }
        }
    }

    /// Written scope using a non-`ValueType` scope (`Recipient`), registered
    /// through `Registry::scope_with`.
    pub mod mail {
        use super::{Recipient, UserId};
        use pgorm::entity::prelude::*;
        use pgorm::pgorm_query::Name;

        #[derive(Clone, Debug, PartialEq, Eq, Entity)]
        #[pgorm(table_name = "mail", scope(Recipient))]
        pub struct Model {
            #[pgorm(primary_key, auto_increment = false)]
            pub id: i64,
            pub thread_id: i64,
            #[pgorm(immutable)]
            pub sender_id: UserId,
            pub recipient_id: UserId,
            pub subject: String,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {
            #[pgorm(
                belongs_to = super::thread::Entity,
                from = Column::ThreadId,
                to = super::thread::Column::Id
            )]
            Thread,
        }

        impl ScopeOn<Entity> for Recipient {
            fn condition(&self, table: Name) -> Condition {
                Condition::any()
                    .add(Expr::col((table.clone(), Column::SenderId)).eq(self.0))
                    .add(Expr::col((table, Column::RecipientId)).eq(self.0))
            }

            fn insert(&self, row: &mut ActiveModel) -> Result<(), ScopeError> {
                match &row.sender_id {
                    ActiveValue::NotSet => {
                        row.sender_id = set(self.0);
                        Ok(())
                    }
                    ActiveValue::Set(sender) | ActiveValue::Unchanged(sender)
                        if *sender == self.0 =>
                    {
                        Ok(())
                    }
                    _ => Err(ScopeError::Refused(
                        "mail is sent by the user writing it".to_owned(),
                    )),
                }
            }
        }
    }
}

struct ScratchDb {
    base_url: String,
    name: String,
    pool: DatabasePool,
}

impl ScratchDb {
    async fn open(label: &str) -> Result<Self, Box<dyn std::error::Error>> {
        let base_url = std::env::var("DATABASE_URL")
            .unwrap_or_else(|_| "postgres://postgres:postgres@127.0.0.1:54319".to_owned());
        let name = scoped_name(label);
        create_database(&base_url, &name).await?;
        let pool = pgorm::connect(config(&base_url, &name));
        Ok(Self {
            base_url,
            name,
            pool,
        })
    }

    async fn drop(self) {
        self.pool.close();
        let _ = drop_database(&self.base_url, &self.name).await;
    }
}

fn registry() -> Result<Registry, Failure> {
    let mut registry = Registry::new(Dialect::Python);
    registry.scope::<written::UserId>()?;
    registry.scope_with::<written::Recipient, i64, _>(|id| {
        if id > 0 {
            Ok(written::Recipient(written::UserId(id)))
        } else {
            Err("recipient id must be positive".to_owned())
        }
    })?;
    registry.entity::<written::thread::Entity>("app.Thread")?;
    registry.scoped::<written::message::Entity>("app.Message")?;
    registry.scoped::<written::mail::Entity>("app.Mail")?;
    Ok(registry)
}

#[test]
fn written_scopes_register_and_build_conditions() -> Result<(), Failure> {
    let mut empty = Registry::new(Dialect::Python);
    assert!(empty.scoped::<written::mail::Entity>("app.Mail").is_err());
    let registry = registry()?;
    let message = registry.entities()["app.Message"].clone();
    let mail = registry.entities()["app.Mail"].clone();
    let thread = registry.entities()["app.Thread"].clone();
    assert_eq!(message.info().scoped, ["UserId"]);
    assert_eq!(mail.info().scoped, ["Recipient"]);

    assert!(message.info().scoping(None, Dialect::Python).is_err());
    assert!(mail.info().scoping(None, Dialect::JavaScript).is_err());
    let wrong = Context::new(
        "UserId",
        vec![("UserId".to_owned(), Holding::One(Value::from(10i64)))],
    )?;
    assert!(mail.info().scoping(Some(&wrong), Dialect::Python).is_err());

    let invalid = Context::new(
        "Recipient",
        vec![("Recipient".to_owned(), Holding::One(Value::from(0i64)))],
    )?;
    let err = mail
        .info()
        .scoping(Some(&invalid), Dialect::Python)
        .expect_err("non-positive recipient id must be refused");
    assert!(
        err.message().contains("recipient id must be positive"),
        "{}",
        err.message()
    );

    let ada = Context::new(
        "Recipient",
        vec![("Recipient".to_owned(), Holding::One(Value::from(10i64)))],
    )?;
    let scoping = mail.info().scoping(Some(&ada), Dialect::Python)?;
    let sql = mail.select(&scoping).statement().to_string();
    assert!(
        sql.contains(r#""mail"."sender_id" = 10 OR "mail"."recipient_id" = 10"#),
        "{sql}"
    );

    let rel = thread.relation("Mail")?;
    assert!(
        thread
            .info()
            .join_scoping(&rel, None, Dialect::Python)
            .is_err()
    );
    let joined = thread
        .info()
        .join_scoping(&rel, Some(&ada), Dialect::Python)?;
    let join_sql = thread
        .select(&Scoping::default())
        .change(Change::Join(
            JoinType::InnerJoin,
            thread.clone(),
            "Mail".to_owned(),
            joined,
        ))
        .statement()
        .to_string();
    assert!(
        join_sql.contains(r#""mail"."sender_id" = 10 OR "mail"."recipient_id" = 10"#),
        "{join_sql}"
    );

    assert!(mail.info().check_update_column("sender_id").is_err());
    mail.info().check_update_column("recipient_id")?;

    let unpiped = mail
        .pipeline(&scoping)
        .into_sql()
        .expect_err("pipeline under concrete ScopeOn must fail");
    assert!(unpiped.to_string().contains("pgorm-query condition"));
    let every = Context::new("Recipient", vec![("Recipient".to_owned(), Holding::Every)])?;
    let every_scoping = mail.info().scoping(Some(&every), Dialect::Python)?;
    assert!(mail.pipeline(&every_scoping).into_sql().is_ok());
    Ok(())
}

#[tokio::test]
async fn written_scopes_hold_live_statements() -> Result<(), Box<dyn std::error::Error>> {
    let db = ScratchDb::open("written_scopes").await?;
    let result = async {
        let registry = registry()?;
        let thread = registry.entities()["app.Thread"].clone();
        let message = registry.entities()["app.Message"].clone();
        let mail = registry.entities()["app.Mail"].clone();

        let conn = db.pool.get().await?;
        for entity in [&thread, &message, &mail] {
            let ddl = entity.schema()?.table.to_string();
            conn.batch_execute(&ddl).await?;
        }
        let handle = Database::Connection(&conn);
        let t1 = thread
            .active()
            .set("id", Value::from(1i64))?
            .set("title", Value::from("general"))?;
        t1.run(handle, Write::Insert, &Scoping::default()).await?;

        let ada_user = Context::new(
            "UserId",
            vec![("UserId".to_owned(), Holding::One(Value::from(10i64)))],
        )?;
        let bo_user = Context::new(
            "UserId",
            vec![("UserId".to_owned(), Holding::One(Value::from(11i64)))],
        )?;
        let cy_user = Context::new(
            "UserId",
            vec![("UserId".to_owned(), Holding::One(Value::from(20i64)))],
        )?;
        let every_user = Context::new("UserId", vec![("UserId".to_owned(), Holding::Every)])?;

        let ada_scoping = message.info().scoping(Some(&ada_user), Dialect::Python)?;
        let bo_scoping = message.info().scoping(Some(&bo_user), Dialect::Python)?;
        let cy_scoping = message.info().scoping(Some(&cy_user), Dialect::Python)?;
        let every_scoping = message.info().scoping(Some(&every_user), Dialect::Python)?;

        let m1 = message
            .active()
            .set("id", Value::from(1i64))?
            .set("thread_id", Value::from(1i64))?
            .set("recipient_id", Value::from(11i64))?
            .set("body", Value::from("hi bo"))?;
        let Written::Model(written_m1) = m1.run(handle, Write::Insert, &ada_scoping).await? else {
            panic!("expected inserted model");
        };
        assert_eq!(written_m1.get("sender_id")?, Value::from(10i64));

        let spoofed = message
            .active()
            .set("id", Value::from(2i64))?
            .set("thread_id", Value::from(1i64))?
            .set("sender_id", Value::from(11i64))?
            .set("recipient_id", Value::from(20i64))?
            .set("body", Value::from("spoofed"))?;
        let err = message
            .insert(
                handle,
                Insertion {
                    models: vec![spoofed.clone()],
                    one: true,
                    write: InsertWrite::Insert(None, InsertTerminal::Count),
                },
                &ada_scoping,
            )
            .await
            .expect_err("spoofed sender_id must be refused");
        let classified = classify(&err, &Redactions::default(), Dialect::Python);
        assert_eq!(classified.class(), Class::Construction);
        assert!(
            classified
                .message()
                .contains("a message is sent by the user writing it"),
            "{}",
            classified.message()
        );

        spoofed.run(handle, Write::Insert, &every_scoping).await?;

        assert_eq!(
            message
                .select(&ada_scoping)
                .run(handle, Read::All)
                .await?
                .len(),
            1
        );
        assert_eq!(
            message
                .select(&bo_scoping)
                .run(handle, Read::All)
                .await?
                .len(),
            2
        );
        assert_eq!(
            message
                .select(&cy_scoping)
                .run(handle, Read::All)
                .await?
                .len(),
            1
        );
        assert_eq!(
            message
                .select(&every_scoping)
                .run(handle, Read::All)
                .await?
                .len(),
            2
        );

        let edit_m1 = message
            .active()
            .set("id", Value::from(1i64))?
            .set("body", Value::from("edited"))?;
        assert!(
            edit_m1
                .run(handle, Write::Update, &cy_scoping)
                .await
                .is_err()
        );
        let updated = message
            .versions(
                handle,
                VersionWrite::Changes(
                    vec![("body".to_owned(), Assignment::Value(Value::from("bulk")))],
                    pgorm::pgorm_query::Condition::all(),
                ),
                &ada_scoping,
            )
            .await?;
        assert_eq!(updated.len(), 1);
        assert_eq!(updated[0].new.get("id")?, Value::from(1i64));

        let del_m1 = message.active().set("id", Value::from(1i64))?;
        let Written::Count(c0) = del_m1.run(handle, Write::Delete, &cy_scoping).await? else {
            panic!("expected count");
        };
        assert_eq!(c0, 0);
        let Written::Count(c1) = del_m1.run(handle, Write::Delete, &bo_scoping).await? else {
            panic!("expected count");
        };
        assert_eq!(c1, 1);

        let ada_rcpt = Context::new(
            "Recipient",
            vec![("Recipient".to_owned(), Holding::One(Value::from(10i64)))],
        )?;
        let cy_rcpt = Context::new(
            "Recipient",
            vec![("Recipient".to_owned(), Holding::One(Value::from(20i64)))],
        )?;
        let mail_ada = mail.info().scoping(Some(&ada_rcpt), Dialect::Python)?;
        let mail_cy = mail.info().scoping(Some(&cy_rcpt), Dialect::Python)?;
        let letter = mail
            .active()
            .set("id", Value::from(1i64))?
            .set("thread_id", Value::from(1i64))?
            .set("recipient_id", Value::from(11i64))?
            .set("subject", Value::from("hello"))?;
        let Written::Model(sent) = letter.run(handle, Write::Insert, &mail_ada).await? else {
            panic!("expected model");
        };
        assert_eq!(sent.get("sender_id")?, Value::from(10i64));
        assert_eq!(
            mail.select(&mail_ada).run(handle, Read::All).await?.len(),
            1
        );
        assert_eq!(mail.select(&mail_cy).run(handle, Read::All).await?.len(), 0);
        Ok::<_, Box<dyn std::error::Error>>(())
    }
    .await;
    db.drop().await;
    result
}
