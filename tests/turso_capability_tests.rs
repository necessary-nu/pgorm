//! Public capability boundaries for the pinned experimental native backend.
#![cfg(feature = "turso")]

use pgorm::{
    Connection, ConnectionMut, CopyConnection, CopyConnectionMut, DatabaseTransaction, Error,
    Transact, connect, notify,
};
use pgorm_migration::{Migration, MigrationName, Migrator};
use pgorm_query::{CopyBinary, CopyFromStatement, CopyText, CopyToStatement, Name};
use std::{
    error::Error as StdError,
    num::NonZeroUsize,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

fn postgres(error: &Error) -> &pgorm_driver::Error {
    match error {
        Error::Postgres(error) => error,
        other => panic!("expected a preserved driver error, got {other:?}"),
    }
}

fn unsupported(error: &Error, operation: &str) {
    let error = postgres(error);
    assert!(error.code().is_none(), "local refusals have no SQLSTATE");
    assert!(error.to_string().contains(operation), "{error}");
    assert!(error.to_string().contains("does not support"), "{error}");
}

fn unsupported_function(error: &Error, function: &str) {
    let error = postgres(error);
    let database = error.as_db_error().expect("native function diagnostic");
    assert_eq!(database.code().code(), "0A000");
    assert!(
        database.message().contains(function),
        "expected {function} in {:?}",
        database.message()
    );
    assert!(database.source().is_some(), "keep the native error cause");
}

async fn count(db: &impl ConnectionMut) -> Result<i64, Error> {
    Ok(db
        .query_one("SELECT count(*) FROM capability_items", &[])
        .await?
        .get(0))
}

async fn refuse_row_copy(db: &mut (impl CopyConnectionMut + Send)) {
    let input = CopyFromStatement::new(Name::runtime("missing_copy_table"), CopyBinary);
    let output = CopyToStatement::new(Name::runtime("missing_copy_table"), CopyBinary);
    unsupported(
        &db.copy_in_columns(&input)
            .await
            .expect_err("refuse before describing a missing table"),
        "COPY",
    );
    unsupported(
        &db.copy_out_columns(&output)
            .await
            .expect_err("refuse before describing a missing table"),
        "COPY",
    );
    unsupported(
        &db.copy_in_rows(&input)
            .await
            .map(drop)
            .expect_err("refuse row COPY before metadata queries"),
        "COPY",
    );
    unsupported(
        &db.copy_out_rows(&output)
            .await
            .map(drop)
            .expect_err("refuse row COPY before metadata queries"),
        "COPY",
    );
}

// [spec:pgorm:req:turso.capabilities/test]
// [spec:pgorm:req:conn.copy.rows+7/test]
#[tokio::test]
async fn dedicated_copy_refuses_without_poisoning_connection() -> Result<(), Error> {
    let pool = connect(":memory:".parse()?);
    let mut db = pool.get().await?;
    db.batch_execute("CREATE TABLE capability_items(id INTEGER PRIMARY KEY)")
        .await?;
    let input = CopyFromStatement::new(Name::runtime("capability_items"), CopyText);
    let output = CopyToStatement::new(Name::runtime("capability_items"), CopyText);
    unsupported(
        &db.copy_in(&input).await.map(drop).expect_err("COPY FROM"),
        "COPY",
    );
    unsupported(
        &db.copy_out(&output).await.map(drop).expect_err("COPY TO"),
        "COPY",
    );
    refuse_row_copy(&mut db).await;
    assert_eq!(count(&db).await?, 0);

    db.transaction(async |tx| {
        tx.execute("INSERT INTO capability_items VALUES(1)", &[])
            .await?;
        unsupported(
            &tx.copy_in(&input).await.map(drop).expect_err("COPY FROM"),
            "COPY",
        );
        unsupported(
            &tx.copy_out(&output).await.map(drop).expect_err("COPY TO"),
            "COPY",
        );
        refuse_row_copy(tx).await;
        assert_eq!(count(tx).await?, 1);
        Ok::<_, Error>(())
    })
    .await?;
    assert_eq!(count(&db).await?, 1);
    db.execute("INSERT INTO capability_items VALUES(2)", &[])
        .await?;
    assert_eq!(count(&db).await?, 2);
    Ok(())
}

// [spec:pgorm:req:turso.capabilities/test]
#[tokio::test]
async fn generic_copy_refuses_before_any_script_effects() -> Result<(), Error> {
    let pool = connect(":memory:".parse()?);
    let db = pool.get().await?;
    db.batch_execute("CREATE TABLE capability_items(id INTEGER)")
        .await?;
    let copy = "COPY capability_items TO STDOUT";
    assert!(matches!(
        db.query_all(copy, &[]).await,
        Err(Error::CopyStatement)
    ));
    assert!(matches!(
        db.execute(copy, &[]).await,
        Err(Error::CopyStatement)
    ));
    assert!(matches!(
        db.batch_execute("INSERT INTO capability_items VALUES(1); COPY capability_items TO STDOUT")
            .await,
        Err(Error::CopyStatement)
    ));
    assert_eq!(count(&db).await?, 0);
    assert_eq!(
        db.execute("INSERT INTO capability_items VALUES(2)", &[])
            .await?,
        1
    );
    assert_eq!(count(&db).await?, 1);
    Ok(())
}

// [spec:pgorm:req:turso.capabilities/test]
#[tokio::test]
async fn notification_refusals_identify_the_failing_layer() -> Result<(), Error> {
    let pool = connect(":memory:".parse()?);
    let db = pool.get().await?;
    let listener = match pool.listener(NonZeroUsize::MIN).await {
        Ok(_) => panic!("native notifications cannot supply a listener"),
        Err(error) => error,
    };
    unsupported(&listener, "native notification connections");
    let sending = notify(&db, "capability_topic", "payload")
        .await
        .expect_err("the pinned engine refuses pg_notify");
    unsupported_function(&sending, "pg_notify");
    assert_eq!(db.query_one("SELECT 7", &[]).await?.get::<_, i32>(0), 7);
    Ok(())
}

// [spec:pgorm:req:turso.capabilities/test]
#[tokio::test]
async fn commands_hide_internal_rows_and_keep_effects() -> Result<(), Error> {
    let pool = connect(":memory:".parse()?);
    let db = pool.get().await?;
    assert!(
        db.query_all("SET application_name = 'queried'", &[])
            .await?
            .is_empty()
    );
    assert_eq!(
        db.query_one("SELECT current_setting('application_name')::text", &[])
            .await?
            .get::<_, &str>(0),
        "queried"
    );
    assert_eq!(
        db.execute("SET application_name = 'executed'", &[]).await?,
        0
    );
    assert_eq!(
        db.query_one("SELECT current_setting('application_name')::text", &[])
            .await?
            .get::<_, &str>(0),
        "executed"
    );
    assert!(
        db.query_all("CREATE TABLE capability_items(id INTEGER)", &[])
            .await?
            .is_empty()
    );
    assert_eq!(
        db.execute("INSERT INTO capability_items VALUES(1),(2)", &[])
            .await?,
        2
    );
    assert_eq!(count(&db).await?, 2);
    Ok(())
}

// [spec:pgorm:req:turso.capabilities/test]
// [spec:pgorm:req:turso.errors/test]
#[tokio::test]
async fn supported_sql_keeps_native_constraint_diagnostics() -> Result<(), Error> {
    let pool = connect(":memory:".parse()?);
    let db = pool.get().await?;
    db.batch_execute("CREATE TABLE capability_items(id INTEGER PRIMARY KEY); INSERT INTO capability_items VALUES(1)")
        .await?;
    let error = db
        .execute("INSERT INTO capability_items VALUES(1)", &[])
        .await
        .expect_err("duplicate primary key");
    let database = postgres(&error)
        .as_db_error()
        .expect("native database error");
    assert_eq!(database.code().code(), "23505");
    assert_eq!(database.table(), Some("capability_items"));
    assert_eq!(database.constraint(), Some("capability_items_pkey"));
    assert!(database.detail().is_some());
    assert!(database.source().is_some());
    assert!(
        error.sql_error().is_some(),
        "ORM constraint classification remains available"
    );
    assert_eq!(count(&db).await?, 1);
    Ok(())
}

struct ProbeMigration(Arc<AtomicUsize>);

impl MigrationName for ProbeMigration {
    fn name(&self) -> &str {
        "native_capability_probe"
    }
}

#[async_trait::async_trait]
impl Migration for ProbeMigration {
    async fn up(&self, transaction: &mut DatabaseTransaction<'_>) -> Result<(), Error> {
        self.0.fetch_add(1, Ordering::SeqCst);
        transaction
            .batch_execute("CREATE TABLE migration_effect(id INTEGER)")
            .await
    }
}

struct ProbeMigrator(Arc<AtomicUsize>);

#[async_trait::async_trait]
impl Migrator for ProbeMigrator {
    fn migrations(&self) -> Vec<Box<dyn Migration>> {
        vec![Box::new(ProbeMigration(Arc::clone(&self.0)))]
    }
}

async fn migration_tables(db: &impl ConnectionMut) -> Result<Vec<String>, Error> {
    Ok(db.query_all(
        "SELECT relname::text FROM pg_catalog.pg_class WHERE relname IN ('pgorm_migrations', 'seaql_migrations', 'migration_effect') ORDER BY relname", &[])
        .await?.iter().map(|row| row.get(0)).collect())
}

#[tokio::test]
async fn migration_status_reports_pending_without_creating_tables() -> Result<(), Error> {
    let pool = connect(":memory:".parse()?);
    let db = pool.get().await?;
    let calls = Arc::new(AtomicUsize::new(0));
    let migrator = ProbeMigrator(Arc::clone(&calls));
    assert!(migration_tables(&db).await?.is_empty());
    migrator.status(&db).await?;
    let statuses = migrator.get_migration_with_status(&db).await?;
    assert_eq!(statuses.len(), 1);
    assert_eq!(statuses[0].name(), "native_capability_probe");
    assert_eq!(
        statuses[0].status(),
        pgorm_migration::MigrationStatus::Pending
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(migration_tables(&db).await?.is_empty());
    Ok(())
}

// [spec:pgorm:req:turso.capabilities/test]
#[tokio::test]
async fn migration_up_refuses_before_ledger_or_body() -> Result<(), Error> {
    let pool = connect(":memory:".parse()?);
    let calls = Arc::new(AtomicUsize::new(0));
    let migrator = ProbeMigrator(Arc::clone(&calls));
    let db = pool.get().await?;
    assert!(migration_tables(&db).await?.is_empty());
    drop(db);
    let error = migrator
        .up(pool.clone(), None)
        .await
        .expect_err("unsupported native advisory lock");
    unsupported_function(&error, "pg_advisory_xact_lock");
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let db = pool.get().await?;
    assert!(migration_tables(&db).await?.is_empty());
    db.batch_execute("CREATE TABLE capability_items(id INTEGER)")
        .await?;
    assert_eq!(
        db.execute("INSERT INTO capability_items VALUES(1)", &[])
            .await?,
        1
    );
    assert_eq!(count(&db).await?, 1);
    Ok(())
}

// [spec:pgorm:req:personal.export/test]    a native Turso connection refuses an export, an erasure, choices, restrictions, a disclosure, `recipients`, `verify`, `export_scope`, `dispose_scope` and `sweep` with the driver's unsupported-operation error, the layer being PostgreSQL's, before anything reaches the engine
// [spec:pgorm:req:personal.restriction/test]    a native Turso connection refuses `restrict` and `unrestrict` with the driver's unsupported-operation error before anything reaches the engine
#[tokio::test]
async fn personal_layer_calls_refuse_native_connections() -> Result<(), String> {
    struct Refused {
        export: Result<(), Error>,
        erase: Result<(), Error>,
        opt_out: Result<(), Error>,
        opt_in: Result<(), Error>,
        disclose: Result<(), Error>,
        recipients: Result<(), Error>,
        restrict: Result<(), Error>,
        unrestrict: Result<(), Error>,
        verify: Result<(), Error>,
        export_scope: Result<(), Error>,
        dispose_scope: Result<(), Error>,
        sweep: Result<(), Error>,
        items: Result<i64, Error>,
    }
    async fn refused() -> Result<Refused, String> {
        let produced: Result<Refused, Error> = async {
            let pool = connect(":memory:".parse()?);
            let db = pool.get().await?;
            db.batch_execute("CREATE TABLE capability_items(id INTEGER)")
                .await?;
            let inventory = crate::personal_api_tests::club::inventory();
            let member = crate::personal_api_tests::club::privacy::MemberId(1);
            let gated = pgorm_guide_support::privacy::inventory();
            let restrictable: pgorm::personal::Inventory = pgorm::personal::Inventory::new()
                .entity::<pgorm_guide_support::privacy::customer::Entity>()
                .functions(pgorm::personal::FunctionSecurity::Invoker)
                .evidence(
                    pgorm::personal::Period::Years(3),
                    pgorm_guide_support::privacy::declared::ConsentRecords,
                )
                .restrictable()
                .build()?;
            let customer = pgorm_guide_support::privacy::declared::CustomerId(1);
            let platform = crate::personal_layer_tests::platform_inventory();
            let scope = pgorm::tests_cfg::scoped::Member {
                company: pgorm::tests_cfg::scoped::CompanyId(7),
                user: pgorm::tests_cfg::scoped::UserId(3),
            };
            let disclosure = pgorm::personal::Disclosure::new::<
                crate::personal_api_tests::club::privacy::Membership,
                crate::personal_api_tests::club::privacy::Hosting,
            >(crate::personal_api_tests::club::privacy::Contact)?;
            Ok(Refused {
                export: inventory.export(&db, &member).await.map(drop),
                erase: inventory.erase(&db, &member).await.map(drop),
                opt_out: gated
                    .opt_out(
                        &db,
                        &customer,
                        pgorm_guide_support::privacy::declared::Newsletter,
                    )
                    .await
                    .map(drop),
                opt_in: gated
                    .opt_in(
                        &db,
                        &customer,
                        pgorm_guide_support::privacy::declared::Newsletter,
                    )
                    .await
                    .map(drop),
                disclose: inventory
                    .disclose(&db, &member, &disclosure)
                    .await
                    .map(drop),
                recipients: inventory.recipients(&db, &member).await.map(drop),
                restrict: restrictable.restrict(&db, &customer).await.map(drop),
                unrestrict: restrictable.unrestrict(&db, &customer).await.map(drop),
                verify: inventory.verify(&db).await.map(drop),
                export_scope: platform.export_scope(&db, &scope).await.map(drop),
                dispose_scope: platform.dispose_scope(&db, &scope).await.map(drop),
                sweep: inventory.sweep(&db, 10).await.map(drop),
                items: count(&db).await,
            })
        }
        .await;
        produced.map_err(|error| error.to_string())
    }
    fn by_the_driver(refused: Result<Refused, String>) -> Result<(), String> {
        let Refused {
            export,
            erase,
            opt_out,
            opt_in,
            disclose,
            recipients,
            restrict,
            unrestrict,
            verify,
            export_scope,
            dispose_scope,
            sweep,
            items,
        } = refused?;
        for (call, result) in [
            ("export", export),
            ("erase", erase),
            ("opt_out", opt_out),
            ("opt_in", opt_in),
            ("disclose", disclose),
            ("recipients", recipients),
            ("restrict", restrict),
            ("unrestrict", unrestrict),
            ("verify", verify),
            ("export_scope", export_scope),
            ("dispose_scope", dispose_scope),
            ("sweep", sweep),
        ] {
            match result {
                Err(error) => unsupported(&error, "the personal-data layer"),
                Ok(()) => return Err(format!("native Turso ran the layer's {call}")),
            }
        }
        match items {
            Ok(0) => Ok(()),
            other => Err(format!(
                "the connection is unusable after the refusals: {other:?}"
            )),
        }
    }
    by_the_driver(refused().await)
}
