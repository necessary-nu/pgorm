//! Live PostgreSQL integration tests for compound scopes in `pgorm-bindings`:
//! registered graphs (`graph_for`), registered source tuples (`sources`),
//! registered disjoint enums (`disjoint`), registered one-of enums (`one_of`),
//! and declared disjoint models (`DisjointCore` with `DeclaredScopes`).

use pgorm::entity::prelude::*;
use pgorm::pgorm_query::{Name, Value};
use pgorm::pipeline::{self as pl, ExprOps};
use pgorm::{Connection, CursorPlan, Opt, QueryResult};
use pgorm_bindings::Database;
use pgorm_bindings::entity::{DisjointCore, Kinded, Read, Registry, Write};
use pgorm_bindings::scope::{Context, DeclaredScopes, Holding, ScopeColumn};
use pgorm_bindings::{Dialect, Failure};
use pgorm_test_support::{config, create_database, drop_database, scoped_name};

/// Company tenant scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Scope)]
pub struct CompanyId(pub i64);

/// Author user scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Scope)]
pub struct UserId(pub i64);

mod company {
    use super::CompanyId;
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, Entity)]
    #[pgorm(schema_name = "compound_scopes_live", table_name = "company")]
    pub struct Model {
        #[pgorm(primary_key, auto_increment = false, scope)]
        pub id: CompanyId,
        pub name: String,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {
        #[pgorm(has_many = super::note::Entity)]
        Note,
    }
}

mod note {
    use super::{CompanyId, UserId};
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, Entity)]
    #[pgorm(schema_name = "compound_scopes_live", table_name = "note")]
    pub struct Model {
        #[pgorm(primary_key, auto_increment = false)]
        pub id: i64,
        #[pgorm(scope)]
        pub company_id: CompanyId,
        #[pgorm(scope)]
        pub author_id: UserId,
        pub body: String,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {
        #[pgorm(
            belongs_to = super::company::Entity,
            from = Column::CompanyId,
            to = super::company::Column::Id
        )]
        Company,
    }
}

mod pin {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, Entity)]
    #[pgorm(schema_name = "compound_scopes_live", table_name = "pin")]
    pub struct Model {
        #[pgorm(primary_key, auto_increment = false)]
        pub id: i64,
        pub note_id: Option<i64>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {
        #[pgorm(
            belongs_to = super::note::Entity,
            from = Column::NoteId,
            to = super::note::Column::Id
        )]
        Note,
    }

    #[derive(Clone, Debug, OneOf)]
    #[pgorm(entity = Entity)]
    pub enum Pinned {
        #[pgorm(column = Column::NoteId)]
        Note(super::note::Entity),
        None,
    }
}

mod entry {
    use super::CompanyId;

    pub mod item {
        use super::CompanyId;
        use pgorm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, Eq, Entity)]
        #[pgorm(schema_name = "compound_scopes_live", table_name = "item")]
        pub struct Model {
            #[pgorm(primary_key, auto_increment = false)]
            pub id: i64,
            #[pgorm(scope)]
            pub company_id: CompanyId,
            pub kind: EntryKind,
            pub title: String,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {}

        #[derive(Clone, Debug, PartialEq, Eq, Disjoint)]
        #[pgorm(base = Entity, schema_name = "compound_scopes_live")]
        pub enum Entry {
            Doc(super::doc::Model),
            Link(super::link::Model),
            Blank,
        }
    }

    pub mod doc {
        use pgorm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, Eq, Entity)]
        #[pgorm(schema_name = "compound_scopes_live", table_name = "doc")]
        pub struct Model {
            #[pgorm(primary_key, auto_increment = false)]
            pub id: i64,
            pub body: String,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {}
    }

    pub mod link {
        use pgorm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, Eq, Entity)]
        #[pgorm(schema_name = "compound_scopes_live", table_name = "link")]
        pub struct Model {
            #[pgorm(primary_key, auto_increment = false)]
            pub id: i64,
            pub url: String,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {}
    }
}

fn dsn() -> String {
    std::env::var("PGORM_TEST_DSN")
        .or_else(|_| std::env::var("DATABASE_URL"))
        .unwrap_or_else(|_| "postgres://postgres:postgres@127.0.0.1:54319".to_owned())
}

fn company_cx(id: i64) -> Result<Context<Value>, Failure> {
    Context::new(
        "CompanyId",
        vec![("CompanyId".to_owned(), Holding::One(Value::from(id)))],
    )
}

fn every_company_cx() -> Result<Context<Value>, Failure> {
    Context::new(
        "Every(CompanyId)",
        vec![("CompanyId".to_owned(), Holding::Every)],
    )
}

fn member_cx(company: i64, user: i64) -> Result<Context<Value>, Failure> {
    Context::new(
        "Member",
        vec![
            ("CompanyId".to_owned(), Holding::One(Value::from(company))),
            ("UserId".to_owned(), Holding::One(Value::from(user))),
        ],
    )
}

fn admin_cx(company: i64) -> Result<Context<Value>, Failure> {
    Context::new(
        "Admin",
        vec![
            ("CompanyId".to_owned(), Holding::One(Value::from(company))),
            ("UserId".to_owned(), Holding::Every),
        ],
    )
}

async fn run_disjoint_select(
    db: Database<'_>,
    core: &DisjointCore,
    stmt: &pgorm::pgorm_query::SelectStatement,
) -> Result<Vec<pgorm_bindings::entity::EntityRow>, Box<dyn std::error::Error>> {
    let (sql, values) = stmt.build();
    let holders: Vec<pgorm::ValueHolder> = values.0.into_iter().map(pgorm::ValueHolder).collect();
    let params: Vec<&(dyn pgorm::types::ToSql + Sync)> = holders
        .iter()
        .map(|h| h as &(dyn pgorm::types::ToSql + Sync))
        .collect();
    let rows = Connection::query_all(&db, &sql, &params).await?;
    rows.into_iter()
        .map(|row| {
            core.entity_row(&QueryResult::from(row))
                .map_err(|e| Box::<dyn std::error::Error>::from(e.message().to_owned()))
        })
        .collect()
}

#[tokio::test]
async fn compound_scopes_hold_all_shapes_live() -> Result<(), Box<dyn std::error::Error>> {
    let mut registry = Registry::new(Dialect::Python);
    registry.scope::<CompanyId>().unwrap();
    registry.scope::<UserId>().unwrap();
    registry.scoped::<company::Entity>("app.Company").unwrap();
    registry.scoped::<note::Entity>("app.Note").unwrap();
    registry.entity::<pin::Entity>("app.Pin").unwrap();
    registry.scoped::<entry::item::Entity>("app.Item").unwrap();
    registry.entity::<entry::doc::Entity>("app.Doc").unwrap();
    registry.entity::<entry::link::Entity>("app.Link").unwrap();

    // Register scoped graph, scoped source tuples, scoped disjoint, scoped one-of.
    registry
        .graph_for::<company::Entity, (Opt<note::Entity>,), _>("app.CompanyNotes", |cx, aliases| {
            company::Entity::graph_for(cx).join_maybe_as::<note::Entity>(
                company::Relation::Note.def(),
                Name::runtime(&aliases[0]),
            )
        })
        .unwrap();
    registry
        .sources::<(note::Entity,)>("app.ScopedNoteTuple")
        .unwrap();
    registry
        .sources::<(company::Entity, note::Entity)>("app.ScopedCompanyNoteTuple")
        .unwrap();
    registry
        .disjoint::<entry::item::Entry>("app.Entries")
        .unwrap();
    registry.one_of::<pin::Pinned>("app.Pinned").unwrap();

    let company_entity = registry.entities()["app.Company"].clone();
    let note_entity = registry.entities()["app.Note"].clone();
    let item_entity = registry.entities()["app.Item"].clone();
    let doc_entity = registry.entities()["app.Doc"].clone();
    let link_entity = registry.entities()["app.Link"].clone();
    let graph = registry.graphs()["app.CompanyNotes"].clone();
    let note_tuple = registry.source_tuples()["app.ScopedNoteTuple"].clone();
    let pair_tuple = registry.source_tuples()["app.ScopedCompanyNoteTuple"].clone();
    let entries = registry.disjoints()["app.Entries"].clone();

    assert_eq!(graph.info().scopes(), vec!["CompanyId", "UserId"]);
    assert_eq!(note_tuple.info().scopes(), vec!["CompanyId", "UserId"]);
    assert_eq!(pair_tuple.info().scopes(), vec!["CompanyId", "UserId"]);
    assert_eq!(entries.scopes(), vec!["CompanyId"]);

    // Graph refuses missing context or missing scope.
    assert!(matches!(
        graph.info().scoping(None),
        Err(Failure::Construction(_))
    ));
    assert!(matches!(
        graph.info().scoping(Some(&company_cx(1).unwrap())),
        Err(Failure::Construction(_))
    ));

    // Disjoint refuses plain unscoped find/insert/update/change_kind.
    assert!(matches!(
        entries.find_under(None),
        Err(Failure::Construction(_))
    ));
    assert!(matches!(
        entries.insert_entities(None, &item_entity.active(), "blank", None),
        Err(Failure::Construction(_))
    ));
    assert!(matches!(
        entries.update_entities(None, &item_entity.active(), "blank", None),
        Err(Failure::Construction(_))
    ));
    assert!(matches!(
        entries.change_kind_entities(None, vec![Value::from(1i64)], "blank", None),
        Err(Failure::Construction(_))
    ));

    // Live PostgreSQL 19 setup in an isolated scratch database.
    let base_url = dsn();
    let db_name = scoped_name("compound_scopes");
    create_database(&base_url, &db_name).await.unwrap();
    let pool = pgorm::connect(config(&base_url, &db_name));
    let conn = pool.get().await.unwrap();
    conn.batch_execute(
        "DROP SCHEMA IF EXISTS compound_scopes_live CASCADE;
         CREATE SCHEMA compound_scopes_live;
         CREATE TABLE compound_scopes_live.company (id bigint PRIMARY KEY, name text NOT NULL);
         CREATE TABLE compound_scopes_live.note (
             id bigint PRIMARY KEY,
             company_id bigint NOT NULL REFERENCES compound_scopes_live.company(id),
             author_id bigint NOT NULL,
             body text NOT NULL
         );
         CREATE TABLE compound_scopes_live.pin (
             id bigint PRIMARY KEY,
             note_id bigint REFERENCES compound_scopes_live.note(id)
         );",
    )
    .await
    .unwrap();
    for stmt in entries.shape.create().unwrap() {
        conn.batch_execute(&stmt.to_string()).await.unwrap();
    }
    let handle = Database::Connection(&conn);

    // Seed companies and notes via scoped entity inserts.
    let c1 = company_entity
        .info()
        .scoping(Some(&company_cx(1).unwrap()), Dialect::Python)
        .unwrap();
    let c2 = company_entity
        .info()
        .scoping(Some(&company_cx(2).unwrap()), Dialect::Python)
        .unwrap();
    for (scoping, name) in [(&c1, "Acme"), (&c2, "Globex")] {
        let active = company_entity
            .active()
            .set("name", Value::from(name))
            .unwrap();
        active.run(handle, Write::Insert, scoping).await.unwrap();
    }
    for (id, comp, author, body) in [
        (1i64, 1i64, 10i64, "Ada's plan"),
        (2, 1, 11, "Bo's draft"),
        (3, 2, 20, "Cy's memo"),
    ] {
        let sc = note_entity
            .info()
            .scoping(Some(&member_cx(comp, author).unwrap()), Dialect::Python)
            .unwrap();
        let active = note_entity
            .active()
            .set("id", Value::from(id))
            .unwrap()
            .set("body", Value::from(body))
            .unwrap();
        active.run(handle, Write::Insert, &sc).await.unwrap();
    }

    // 1. Live scoped graph (`all`, `all_grouped`, `cursor`).
    let ada_scoping = graph
        .info()
        .scoping(Some(&member_cx(1, 10).unwrap()))
        .unwrap();
    let admin_scoping = graph.info().scoping(Some(&admin_cx(1).unwrap())).unwrap();
    let aliases = graph.info().aliases(None).unwrap();

    let ada_rows = graph
        .find(aliases.clone(), &ada_scoping)
        .run(handle, false)
        .await
        .unwrap();
    assert_eq!(ada_rows.len(), 1);
    assert_eq!(
        ada_rows[0][0].as_ref().unwrap().get("name").unwrap(),
        Value::from("Acme")
    );
    assert_eq!(
        ada_rows[0][1].as_ref().unwrap().get("body").unwrap(),
        Value::from("Ada's plan")
    );

    let grouped_fn = graph
        .find(aliases.clone(), &admin_scoping)
        .grouped()
        .unwrap();
    let admin_grouped = grouped_fn(handle).await.unwrap();
    assert_eq!(admin_grouped.len(), 1);
    assert_eq!(admin_grouped[0].1.len(), 2);

    let cursor_rows = graph
        .find(aliases, &admin_scoping)
        .keyset(0, &["id".to_owned()])
        .unwrap()
        .cursor
        .all(handle, CursorPlan::default())
        .await
        .unwrap();
    assert_eq!(cursor_rows.len(), 2);

    // 2. Live scoped source tuples (`Pipeline::from_for` + `select_sources`).
    let ada_pipe = note_entity.pipeline(&ada_scoping);
    let q = note_tuple.select(ada_pipe, note_tuple.info().qualifiers(None).unwrap());
    let rows = q.run(handle, Read::All).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0][0].as_ref().unwrap().get("body").unwrap(),
        Value::from("Ada's plan")
    );

    let admin_comp_pipe = company_entity.pipeline(&admin_scoping);
    let admin_note_pipe = note_entity.pipeline(&admin_scoping);
    let joined_pipe = admin_comp_pipe.join(
        pl::JoinSide::Left,
        pl::named_runtime(admin_note_pipe, Name::runtime("n")),
        pl::col(Name::runtime("company"), Name::runtime("id"))
            .eq(pl::col(Name::runtime("n"), Name::runtime("company_id"))),
    );
    let pair_rows = pair_tuple
        .select(
            joined_pipe,
            pair_tuple
                .info()
                .qualifiers(Some(vec!["company".to_owned(), "n".to_owned()]))
                .unwrap(),
        )
        .run(handle, Read::All)
        .await
        .unwrap();
    assert_eq!(pair_rows.len(), 2);
    assert!(
        pair_rows
            .iter()
            .all(|r| r[0].as_ref().unwrap().get("name").unwrap() == Value::from("Acme"))
    );

    // 3. Live registered scoped disjoint enum.
    let c1_cx = company_cx(1).unwrap();
    let c2_cx = company_cx(2).unwrap();
    let every_cx = every_company_cx().unwrap();
    let base1 = item_entity
        .active()
        .set("id", Value::from(10i64))
        .unwrap()
        .set("title", Value::from("Acme Spec"))
        .unwrap();
    let doc1 = doc_entity
        .active()
        .set("body", Value::from("hello"))
        .unwrap();
    let ins1 = entries
        .insert_entities(Some(&c1_cx), &base1, "doc", Some(&doc1))
        .unwrap();
    let written1 = run_disjoint_select(handle, &entries, &ins1).await?;
    assert_eq!(written1.len(), 1);
    assert_eq!(
        written1[0].base.get("company_id").unwrap(),
        Value::from(1i64)
    );
    assert_eq!(written1[0].kind, "doc");

    // Refuses conflicting scope value on insert.
    let bad_base = item_entity
        .active()
        .set("id", Value::from(11i64))
        .unwrap()
        .set("company_id", Value::from(2i64))
        .unwrap()
        .set("title", Value::from("Wrong"))
        .unwrap();
    assert!(
        entries
            .insert_entities(Some(&c1_cx), &bad_base, "blank", None)
            .is_err()
    );

    // Refuses unset scope column under Every(CompanyId).
    let unset_base = item_entity
        .active()
        .set("id", Value::from(12i64))
        .unwrap()
        .set("title", Value::from("Unset"))
        .unwrap();
    assert!(
        entries
            .insert_entities(Some(&every_cx), &unset_base, "blank", None)
            .is_err()
    );

    // Insert a company 2 entry.
    let base2 = item_entity
        .active()
        .set("id", Value::from(20i64))
        .unwrap()
        .set("title", Value::from("Globex Blank"))
        .unwrap();
    let ins2 = entries
        .insert_entities(Some(&c2_cx), &base2, "blank", None)
        .unwrap();
    assert_eq!(run_disjoint_select(handle, &entries, &ins2).await?.len(), 1);

    // Scoped finds isolate companies.
    let c1_rows =
        run_disjoint_select(handle, &entries, &entries.find_under(Some(&c1_cx)).unwrap()).await?;
    assert_eq!(c1_rows.len(), 1);
    assert_eq!(c1_rows[0].base.get("id").unwrap(), Value::from(10i64));
    let all_rows = run_disjoint_select(
        handle,
        &entries,
        &entries.find_under(Some(&every_cx)).unwrap(),
    )
    .await?;
    assert_eq!(all_rows.len(), 2);

    // Scoped update refuses scope column mutation and refuses out-of-scope row.
    let mutate_scope = item_entity
        .active()
        .set("id", Value::from(10i64))
        .unwrap()
        .set("company_id", Value::from(2i64))
        .unwrap();
    assert!(
        entries
            .update_entities(Some(&c1_cx), &mutate_scope, "doc", None)
            .is_err()
    );

    let cross_upd = item_entity
        .active()
        .set("id", Value::from(10i64))
        .unwrap()
        .set("title", Value::from("Hacked"))
        .unwrap();
    let upd_c2 = entries
        .update_entities(Some(&c2_cx), &cross_upd, "doc", None)
        .unwrap();
    assert!(
        run_disjoint_select(handle, &entries, &upd_c2)
            .await?
            .is_empty()
    );

    let own_upd = item_entity
        .active()
        .set("id", Value::from(10i64))
        .unwrap()
        .set("title", Value::from("Acme Spec v2"))
        .unwrap();
    let own_doc = doc_entity
        .active()
        .set("body", Value::from("updated"))
        .unwrap();
    let upd_c1 = entries
        .update_entities(Some(&c1_cx), &own_upd, "doc", Some(&own_doc))
        .unwrap();
    let updated = run_disjoint_select(handle, &entries, &upd_c1).await?;
    assert_eq!(updated.len(), 1);
    assert_eq!(
        updated[0].base.get("title").unwrap(),
        Value::from("Acme Spec v2")
    );
    assert_eq!(
        updated[0].row.as_ref().unwrap().get("body").unwrap(),
        Value::from("updated")
    );

    // Scoped change_kind refuses out-of-scope row and mutates in-scope row.
    let new_link = link_entity
        .active()
        .set("url", Value::from("https://acme.example"))
        .unwrap();
    let ck_c2 = entries
        .change_kind_entities(
            Some(&c2_cx),
            vec![Value::from(10i64)],
            "link",
            Some(&new_link),
        )
        .unwrap();
    assert!(
        run_disjoint_select(handle, &entries, &ck_c2)
            .await?
            .is_empty()
    );

    let ck_c1 = entries
        .change_kind_entities(
            Some(&c1_cx),
            vec![Value::from(10i64)],
            "link",
            Some(&new_link),
        )
        .unwrap();
    let changed = run_disjoint_select(handle, &entries, &ck_c1).await?;
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].kind, "link");
    assert_eq!(
        changed[0].row.as_ref().unwrap().get("url").unwrap(),
        Value::from("https://acme.example")
    );

    // 4. Declared disjoint model with `DeclaredScopes` over the exact same tables.
    let declared_core = DisjointCore::model(
        Dialect::Python,
        "entry",
        ("item".to_owned(), entries.shape.base().clone()),
        Some(Kinded {
            column: "kind".to_owned(),
            field: "kind".to_owned(),
            kind_type: pgorm_bindings::TypeName {
                schema: Some("compound_scopes_live".to_owned()),
                name: "entry_kind".to_owned(),
            },
        }),
        vec![
            (
                "doc".to_owned(),
                Some((
                    "doc".to_owned(),
                    entries.shape.kinds()[0].table().unwrap().clone(),
                )),
            ),
            (
                "link".to_owned(),
                Some((
                    "link".to_owned(),
                    entries.shape.kinds()[1].table().unwrap().clone(),
                )),
            ),
            ("blank".to_owned(), None),
        ],
    )
    .unwrap()
    .with_model_scopes(
        DeclaredScopes::new(
            "item",
            vec![ScopeColumn {
                field: "company_id".to_owned(),
                column: "company_id".to_owned(),
                scope: "CompanyId".to_owned(),
            }],
        )
        .unwrap(),
        vec![
            Some(DeclaredScopes::new("doc", vec![]).unwrap()),
            Some(DeclaredScopes::new("link", vec![]).unwrap()),
            None,
        ],
    );
    assert_eq!(declared_core.scopes(), vec!["CompanyId"]);
    assert!(declared_core.find_under(None).is_err());
    let model_ins = declared_core
        .insert_models(
            Some(&c2_cx),
            vec![
                ("id".to_owned(), Value::from(30i64)),
                ("title".to_owned(), Value::from("Globex Doc")),
            ],
            "doc",
            Some(vec![("body".to_owned(), Value::from("model body"))]),
        )
        .unwrap();
    let model_rows = run_disjoint_select(handle, &entries, &model_ins).await?;
    assert_eq!(model_rows.len(), 1);
    assert_eq!(
        model_rows[0].base.get("company_id").unwrap(),
        Value::from(2i64)
    );
    let model_upd_refused = declared_core.update_models(
        Some(&c2_cx),
        vec![
            ("id".to_owned(), Value::from(30i64)),
            ("company_id".to_owned(), Value::from(1i64)),
        ],
        "doc",
        None,
    );
    assert!(model_upd_refused.is_err());

    // Cleanup.
    drop(conn);
    pool.close();
    let _ = drop_database(&base_url, &db_name).await;
    Ok(())
}
