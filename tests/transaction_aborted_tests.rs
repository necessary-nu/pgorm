#![allow(unused_imports, dead_code)]

//! A transaction whose closure caught a failed statement's error and then
//! returned `Ok`: PostgreSQL answers its `COMMIT` with a rollback, and pgorm
//! reports that rather than a commit.

use crate::common;

pub use common::{TestContext, bakery_chain::*, setup::*, wire::WireTap};
use pgorm::{TransactionError, TransactionMode, entity::prelude::*};
use pgorm_driver::error::SqlState;
use pretty_assertions::assert_eq;

async fn insert_bakery<C>(db: &C, name: &str) -> Result<(), Error>
where
    C: ConnectionMut,
{
    bakery::ActiveModel {
        name: set(name),
        profit_margin: set(10.0),
        ..Default::default()
    }
    .insert(db)
    .await?;
    Ok(())
}

async fn bakeries<C>(db: &C) -> Result<Vec<String>, Error>
where
    C: ConnectionMut,
{
    Ok(Bakery::find()
        .order_by_asc(bakery::Column::Name)
        .all(db)
        .await?
        .into_iter()
        .map(|bakery| bakery.name)
        .collect())
}

/// Run a statement that fails, and swallow its error, as a closure that
/// catches it does.
async fn fail_and_catch<C>(db: &C)
where
    C: ConnectionMut,
{
    let refused = db.batch_execute("SELECT 1 / 0").await;
    assert!(refused.is_err(), "the division fails");
}

/// The `TransactionAborted` a transaction's outcome must be, its source the
/// driver's report that the server answered the `COMMIT` with `ROLLBACK`.
// [spec:pgorm:def:error.model+17/test]    TransactionAborted renders pgorm's account and sources how pgorm learned it
fn assert_aborted<T: std::fmt::Debug>(outcome: Result<T, TransactionError<Error>>) {
    let source = aborted_source(outcome);
    assert_eq!(
        source.to_string(),
        "the server answered COMMIT with ROLLBACK: a statement that failed inside the transaction had aborted it",
    );
    assert!(source.as_db_error().is_none(), "the server sent no error");
}

/// The `TransactionAborted` a savepoint's outcome must be, its source the
/// server's `25P02` refusal of the `RELEASE`.
fn assert_savepoint_aborted<T: std::fmt::Debug>(outcome: Result<T, TransactionError<Error>>) {
    let refusal = aborted_source(outcome)
        .as_db_error()
        .map(|refusal| refusal.code().clone());
    assert_eq!(refusal, Some(SqlState::IN_FAILED_SQL_TRANSACTION));
}

/// The driver's error a `TransactionAborted` outcome holds, its account
/// checked.
fn aborted_source<T: std::fmt::Debug>(
    outcome: Result<T, TransactionError<Error>>,
) -> pgorm_driver::Error {
    let error = match outcome {
        Err(TransactionError::Connection(error)) => error,
        other => panic!("expected Connection(TransactionAborted), got {other:?}"),
    };
    assert_eq!(
        error.to_string(),
        "the transaction was rolled back, not committed: a statement that failed inside it had aborted it",
    );
    match error {
        Error::TransactionAborted(source) => source,
        other => panic!("expected TransactionAborted, got {other:?}"),
    }
}

// [spec:pgorm:sem:conn.tx.aborted+3/test]    the COMMIT of an aborted transaction is an error, nothing in it stands, and the connection carries on
#[pgorm_macros::test]
pub async fn an_aborted_transaction_reports_its_rollback() -> Result<(), Error> {
    let ctx = TestContext::new("aborted_transaction_rollback").await;
    create_tables(&ctx.db).await?;
    let mut db = ctx.db.get().await?;

    let outcome = db
        .transaction(async |txn| {
            insert_bakery(&txn, "Lost Bakery").await?;
            fail_and_catch(&txn).await;
            Ok::<_, Error>(())
        })
        .await;
    assert_aborted(outcome);
    assert_eq!(bakeries(&db).await?, Vec::<String>::new());

    db.transaction(async |txn| insert_bakery(&txn, "Kept Bakery").await)
        .await
        .expect("the connection is left idle, so the next transaction commits");
    assert_eq!(bakeries(&db).await?, ["Kept Bakery"]);

    drop(db);
    ctx.delete().await;
    Ok(())
}

// [spec:pgorm:sem:conn.tx.aborted+3/test]    transaction_with and transaction_with_retry, which does not replay it
#[pgorm_macros::test]
pub async fn an_aborted_configured_transaction_reports_its_rollback() -> Result<(), Error> {
    let ctx = TestContext::new("aborted_configured_transaction").await;
    create_tables(&ctx.db).await?;
    let mut db = ctx.db.get().await?;

    let mode = TransactionMode::ReadWrite {
        isolation: Some(pgorm::IsolationLevel::Serializable),
    };
    let outcome = db
        .transaction_with(mode, async |txn| {
            insert_bakery(&txn, "Lost Bakery").await?;
            fail_and_catch(&txn).await;
            Ok::<_, Error>(())
        })
        .await;
    assert_aborted(outcome);

    let mut attempts = 0;
    let outcome = db
        .transaction_with_retry(mode, 3, async |txn| {
            attempts += 1;
            insert_bakery(&txn, "Lost Bakery").await?;
            fail_and_catch(&txn).await;
            Ok::<_, Error>(())
        })
        .await;
    assert_aborted(outcome);
    assert_eq!(attempts, 1, "an aborted transaction is not retryable");
    assert_eq!(bakeries(&db).await?, Vec::<String>::new());

    drop(db);
    ctx.delete().await;
    Ok(())
}

// [spec:pgorm:sem:conn.tx.aborted+3/test]    an instrumented connection's transactions, configured and retried ones included, report the same rollback
#[pgorm_macros::test]
pub async fn an_aborted_instrumented_transaction_reports_its_rollback() -> Result<(), Error> {
    use pgorm::{
        Transact,
        metric::{InstrumentedPool, NoOpMetrics},
    };

    let ctx = TestContext::new("aborted_instrumented_transaction").await;
    create_tables(&ctx.db).await?;
    let pool = InstrumentedPool::new(ctx.db.clone(), NoOpMetrics);
    let mut db = pool.get().await?;

    let outcome = db
        .transaction(async |txn| {
            insert_bakery(&txn, "Lost Bakery").await?;
            fail_and_catch(&txn).await;
            Ok::<_, Error>(())
        })
        .await;
    assert_aborted(outcome);
    let outcome = db
        .transaction_with(TransactionMode::Default, async |txn| {
            insert_bakery(&txn, "Lost Bakery").await?;
            fail_and_catch(&txn).await;
            Ok::<_, Error>(())
        })
        .await;
    assert_aborted(outcome);
    let outcome = db
        .transaction_with_retry(TransactionMode::Default, 2, async |txn| {
            insert_bakery(&txn, "Lost Bakery").await?;
            fail_and_catch(&txn).await;
            Ok::<_, Error>(())
        })
        .await;
    assert_aborted(outcome);
    assert_eq!(bakeries(&db).await?, Vec::<String>::new());

    drop(db);
    ctx.delete().await;
    Ok(())
}

// [spec:pgorm:sem:conn.tx.aborted+3/test]    an aborted savepoint is rolled back to, and the transaction around it commits
#[pgorm_macros::test]
pub async fn an_aborted_savepoint_rolls_back_alone() -> Result<(), Error> {
    let ctx = TestContext::new("aborted_savepoint").await;
    create_tables(&ctx.db).await?;
    let mut db = ctx.db.get().await?;

    db.transaction(async |txn| {
        insert_bakery(&txn, "Before Bakery").await?;
        let savepoint = txn
            .transaction(async |savepoint| {
                insert_bakery(&savepoint, "Lost Bakery").await?;
                fail_and_catch(&savepoint).await;
                Ok::<_, Error>(())
            })
            .await;
        assert_savepoint_aborted(savepoint);
        insert_bakery(&txn, "After Bakery").await?;
        Ok::<_, Error>(())
    })
    .await
    .expect("the transaction around the aborted savepoint commits");
    assert_eq!(bakeries(&db).await?, ["After Bakery", "Before Bakery"]);

    let outcome = db
        .transaction(async |txn| {
            insert_bakery(&txn, "Lost Bakery").await?;
            txn.transaction(async |savepoint| {
                fail_and_catch(&savepoint).await;
                Ok::<_, Error>(())
            })
            .await?;
            Ok::<_, Error>(())
        })
        .await;
    match outcome {
        Err(TransactionError::Transaction(Error::TransactionAborted(_))) => {}
        other => panic!("`?` carries the savepoint's TransactionAborted out, got {other:?}"),
    }
    assert_eq!(bakeries(&db).await?, ["After Bakery", "Before Bakery"]);

    drop(db);
    ctx.delete().await;
    Ok(())
}

// [spec:pgorm:sem:conn.tx.aborted+3/test]    a commit sends its COMMIT alone and a savepoint its
// RELEASE alone, nothing ahead of either to ask, and an aborted savepoint
// its ROLLBACK TO after the refused RELEASE
#[pgorm_macros::test]
pub async fn a_commit_sends_nothing_ahead_to_ask() -> Result<(), String> {
    /// What each of three transactions sent through the wire tap, its
    /// statements' texts and its round trips: one that commits a released
    /// savepoint, one a caught failure aborted, and one holding a savepoint
    /// a caught failure aborted, each after the statement it reads had been
    /// prepared.
    async fn sent(ctx: &TestContext) -> Result<Vec<(Vec<String>, usize)>, String> {
        let tap = WireTap::start(&ctx.config()).await;
        let pool = pgorm::connect_with_builder(tap.config(&ctx.config()), |pool| pool.max_size(1))
            .map_err(|error| error.to_string())?;
        let mut db = pool.get().await.map_err(|error| error.to_string())?;
        let read = |sent: pgorm::Result<Vec<String>>| sent.map(|_| ());
        read(bakeries(&db).await).map_err(|error| error.to_string())?;
        let taken = |tap: &WireTap| {
            let recorded = tap.take();
            let statements = recorded
                .statements()
                .into_iter()
                .map(str::to_owned)
                .collect();
            (statements, recorded.flights)
        };
        taken(&tap);
        let mut transactions = Vec::new();

        db.transaction(async |txn| {
            bakeries(&txn).await?;
            txn.transaction(async |savepoint| bakeries(&savepoint).await)
                .await?;
            Ok::<_, Error>(())
        })
        .await
        .map_err(|error| error.to_string())?;
        transactions.push(taken(&tap));

        let aborted = db
            .transaction(async |txn| {
                fail_and_catch(&txn).await;
                Ok::<_, Error>(())
            })
            .await;
        if aborted.is_ok() {
            return Err("the aborted transaction committed".to_owned());
        }
        transactions.push(taken(&tap));

        db.transaction(async |txn| {
            let aborted = txn
                .transaction(async |savepoint| {
                    fail_and_catch(&savepoint).await;
                    Ok::<_, Error>(())
                })
                .await;
            if aborted.is_ok() {
                return roll_back::<()>();
            }
            Ok::<_, Error>(())
        })
        .await
        .map_err(|error| error.to_string())?;
        transactions.push(taken(&tap));
        Ok(transactions)
    }

    /// The statements `sent` shows hold no `SELECT` asking whether a
    /// transaction aborted, and cost no round trip for one.
    fn ask_nothing(sent: Result<Vec<(Vec<String>, usize)>, String>) -> Result<(), String> {
        let sent = sent?;
        let texts = |texts: &[&str]| texts.iter().map(|text| (*text).to_owned()).collect();
        assert_eq!(
            sent,
            [
                (
                    texts(&[
                        "START TRANSACTION",
                        "SAVEPOINT sp_1",
                        "RELEASE sp_1",
                        "COMMIT",
                    ]),
                    6,
                ),
                (texts(&["START TRANSACTION", "SELECT 1 / 0", "COMMIT"]), 3,),
                (
                    texts(&[
                        "START TRANSACTION",
                        "SAVEPOINT sp_1",
                        "SELECT 1 / 0",
                        "RELEASE sp_1",
                        "ROLLBACK TO sp_1",
                        "COMMIT",
                    ]),
                    6,
                ),
            ],
        );
        Ok(())
    }

    let ctx = TestContext::new("aborted_commit_asks_nothing").await;
    create_tables(&ctx.db)
        .await
        .map_err(|error| error.to_string())?;
    ask_nothing(sent(&ctx).await)?;
    ctx.delete().await;
    Ok(())
}

// [spec:pgorm:sem:conn.tx.aborted+3/test]    a COMMIT that fails is still the server's error, not an aborted transaction
#[pgorm_macros::test]
pub async fn a_failed_commit_is_still_its_own_error() -> Result<(), Error> {
    let ctx = TestContext::new("aborted_failed_commit").await;
    create_tables(&ctx.db).await?;
    let mut db = ctx.db.get().await?;
    db.batch_execute("CREATE TABLE deferred_key (id integer UNIQUE DEFERRABLE INITIALLY DEFERRED)")
        .await?;

    let outcome = db
        .transaction(async |txn| {
            txn.batch_execute("INSERT INTO deferred_key VALUES (1), (1)")
                .await?;
            Ok::<_, Error>(())
        })
        .await;
    match outcome {
        Err(TransactionError::Connection(Error::Postgres(error))) => assert_eq!(
            error.as_db_error().map(|error| error.code()),
            Some(&SqlState::UNIQUE_VIOLATION),
        ),
        other => panic!("expected the COMMIT's unique violation, got {other:?}"),
    }
    let rows = db
        .query_one("SELECT count(*) FROM deferred_key", &[])
        .await?;
    assert_eq!(rows.get::<_, i64>(0), 0);

    drop(db);
    ctx.delete().await;
    Ok(())
}
