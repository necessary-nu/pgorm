//! A transaction sends nothing as it opens: its `START TRANSACTION` goes out
//! with its first statement, inside that statement's `Sync`, or alone ahead
//! of a request that cannot carry it, and a refused one is that statement's
//! error. Each test watches the wire through a proxy between its pool and
//! the server.

use crate::common;

use common::{TestContext, bakery_chain::*, wire::WireTap};
use futures::FutureExt;
use pgorm::{TransactionError, TransactionMode, entity::prelude::*};

fn tapped(ctx: &TestContext, tap: &WireTap) -> Result<pgorm::DatabasePool, String> {
    pgorm::connect_with_builder(tap.config(&ctx.config()), |pool| pool.max_size(1))
        .map_err(|error| error.to_string())
}

/// How many bakeries there are, read through a statement the connection's
/// cache holds once it has run.
async fn bakeries<C: Connection>(db: &C) -> Result<u64, Error> {
    Bakery::find().count(db).await
}

/// Every message `tap` recorded since it was last taken, as its debug form,
/// and the round trips they took.
fn sent(tap: &WireTap) -> (Vec<String>, usize) {
    let recorded = tap.take();
    let messages = recorded
        .sent
        .iter()
        .map(|message| format!("{message:?}"))
        .collect();
    (messages, recorded.flights)
}

fn owned(texts: &[&str]) -> Vec<String> {
    texts.iter().map(|text| (*text).to_owned()).collect()
}

/// The SQLSTATE `error` carries, or its text where it carries none.
fn sqlstate(error: &Error) -> String {
    match error {
        Error::Postgres(error) => error
            .code()
            .map_or_else(|| error.to_string(), |code| code.code().to_owned()),
        other => other.to_string(),
    }
}

/// How a transaction ended: the variant of its failure and the SQLSTATE
/// that failure carries.
fn ended<T: std::fmt::Debug>(outcome: Result<T, TransactionError<Error>>) -> String {
    match outcome {
        Err(TransactionError::Connection(error)) => format!("Connection({})", sqlstate(&error)),
        Err(TransactionError::Transaction(error)) => format!("Transaction({})", sqlstate(&error)),
        other => format!("{other:?}"),
    }
}

/// A closure's `Ok` with nothing to give.
fn nothing() -> Result<(), Error> {
    Ok(())
}

/// The closure's error when the statement it means to drop unanswered was
/// answered at its first poll.
fn answered_early() -> Error {
    Error::Custom("the statement was answered before it was polled again".to_owned())
}

// [spec:pgorm:sem:conn.tx.deferred/test]    the START TRANSACTION goes out with the first
// statement, in its Sync and its round trip; alone ahead of a SAVEPOINT; with its mode's
// clauses; and a transaction that sends no statement sends nothing
// [spec:pgorm:sem:conn.tx.closure+8/test]    the closure runs before anything is sent
#[pgorm_macros::test]
pub async fn a_transaction_opens_with_its_first_statement() -> Result<(), String> {
    /// What four transactions sent, each after the statement it reads had
    /// been prepared: one of a statement, one of nothing, one whose first
    /// request is a savepoint, and a read-only one of a statement.
    async fn openings(ctx: &TestContext) -> Result<Vec<(Vec<String>, usize)>, String> {
        let tap = WireTap::start(&ctx.config()).await;
        let pool = tapped(ctx, &tap)?;
        let mut db = pool.get().await.map_err(|error| error.to_string())?;
        bakeries(&db).await.map_err(|error| error.to_string())?;
        sent(&tap);
        let mut openings = Vec::new();

        db.transaction(async |txn| bakeries(&txn).await)
            .await
            .map_err(|error| error.to_string())?;
        openings.push(sent(&tap));

        db.transaction(async |_| nothing())
            .await
            .map_err(|error| error.to_string())?;
        openings.push(sent(&tap));

        db.transaction(async |txn| {
            txn.transaction(async |savepoint| bakeries(&savepoint).await)
                .await
        })
        .await
        .map_err(|error| error.to_string())?;
        openings.push(sent(&tap));

        let read_only = TransactionMode::ReadOnly { isolation: None };
        db.transaction_with(read_only, async |txn| bakeries(&txn).await)
            .await
            .map_err(|error| error.to_string())?;
        openings.push(sent(&tap));
        Ok(openings)
    }

    /// `openings` shows each `START TRANSACTION` where it belongs.
    fn sent_with_the_first_statement(
        openings: Result<Vec<(Vec<String>, usize)>, String>,
    ) -> Result<(), String> {
        let carried = |statement: &str| {
            owned(&[
                &format!("Parse({statement:?})"),
                "Bind",
                "Execute",
                "Bind",
                "Execute",
                "Sync",
                "Query(\"COMMIT\")",
            ])
        };
        let openings = openings?;
        assert_eq!(
            openings,
            [
                (carried("START TRANSACTION"), 2),
                (Vec::new(), 0),
                (
                    owned(&[
                        "Query(\"START TRANSACTION\")",
                        "Query(\"SAVEPOINT sp_1\")",
                        "Bind",
                        "Execute",
                        "Sync",
                        "Query(\"RELEASE sp_1\")",
                        "Query(\"COMMIT\")",
                    ]),
                    5,
                ),
                (carried("START TRANSACTION READ ONLY"), 2),
            ],
        );
        Ok(())
    }

    let ctx = TestContext::new("deferred_opening_wire").await;
    create_tables(&ctx.db)
        .await
        .map_err(|error| error.to_string())?;
    sent_with_the_first_statement(openings(&ctx).await)?;
    ctx.delete().await;
    Ok(())
}

// [spec:pgorm:sem:conn.tx.deferred/test]    a refused START TRANSACTION skips the statement
// that carried it and is its error; every later statement is refused unsent, and the
// transaction's end sends nothing
// [spec:pgorm:sem:conn.tx.closure+8/test]    a refused opening ends the transaction as the
// closure says: its Err is Transaction, its Ok is Connection holding the refusal
#[pgorm_macros::test]
pub async fn a_refused_opening_is_the_statements_error() -> Result<(), String> {
    /// Each transaction's statements' SQLSTATEs, how it ended, and what it
    /// sent.
    type Refusals = Vec<(Vec<String>, String, Vec<String>)>;

    /// Two transactions opened on a session a failed statement had left in
    /// an aborted transaction block, whose `START TRANSACTION` the server
    /// refuses: one whose closure catches its statements' errors and returns
    /// `Ok`, and one that returns the first. Each gives the SQLSTATEs its
    /// statements failed with, how it ended, and what it sent.
    async fn refused(ctx: &TestContext) -> Result<Refusals, String> {
        let tap = WireTap::start(&ctx.config()).await;
        let pool = tapped(ctx, &tap)?;
        let mut db = pool.get().await.map_err(|error| error.to_string())?;
        bakeries(&db).await.map_err(|error| error.to_string())?;
        if db.batch_execute("BEGIN; SELECT 1 / 0").await.is_ok() {
            return Err("the division succeeded".to_owned());
        }
        sent(&tap);
        let mut transactions = Vec::new();

        let mut failed = Vec::new();
        let outcome = db
            .transaction(async |txn| {
                for _ in 0..2 {
                    if let Err(error) = bakeries(&txn).await {
                        failed.push(sqlstate(&error));
                    }
                }
                nothing()
            })
            .await;
        transactions.push((failed, ended(outcome), sent(&tap).0));

        let mut failed = Vec::new();
        let outcome = db
            .transaction(async |txn| {
                let first = bakeries(&txn).await;
                if let Err(error) = &first {
                    failed.push(sqlstate(error));
                }
                first
            })
            .await;
        transactions.push((failed, ended(outcome), sent(&tap).0));

        db.batch_execute("ROLLBACK")
            .await
            .map_err(|error| error.to_string())?;
        Ok(transactions)
    }

    /// `transactions` each refused its statements with `25P02` and sent
    /// only the carrier, the statement skipped inside its one `Sync`.
    fn refused_as_its_statement(transactions: Result<Refusals, String>) -> Result<(), String> {
        let carrier = owned(&[
            "Parse(\"START TRANSACTION\")",
            "Bind",
            "Execute",
            "Bind",
            "Execute",
            "Sync",
        ]);
        let transactions = transactions?;
        assert_eq!(
            transactions,
            [
                (
                    owned(&["25P02", "25P02"]),
                    "Connection(25P02)".to_owned(),
                    carrier.clone(),
                ),
                (owned(&["25P02"]), "Transaction(25P02)".to_owned(), carrier,),
            ],
        );
        Ok(())
    }

    let ctx = TestContext::new("deferred_opening_refused").await;
    create_tables(&ctx.db)
        .await
        .map_err(|error| error.to_string())?;
    refused_as_its_statement(refused(&ctx).await)?;
    ctx.delete().await;
    Ok(())
}

// [spec:pgorm:sem:conn.tx.deferred/test]    a statement dropped with the START TRANSACTION
// unanswered leaves the next request to ask with a lone Sync, and the transaction carries on
#[pgorm_macros::test]
pub async fn a_dropped_carrier_leaves_a_sync_asking() -> Result<(), String> {
    /// A transaction whose first statement is dropped once it has been sent,
    /// then reads and commits: what it sent, and what it read.
    async fn asked(ctx: &TestContext) -> Result<(Vec<String>, u64), String> {
        let tap = WireTap::start(&ctx.config()).await;
        let pool = tapped(ctx, &tap)?;
        let mut db = pool.get().await.map_err(|error| error.to_string())?;
        bakeries(&db).await.map_err(|error| error.to_string())?;
        sent(&tap);
        let read = db
            .transaction(async |txn| {
                if bakeries(&txn).now_or_never().is_some() {
                    return Err(answered_early());
                }
                bakeries(&txn).await
            })
            .await
            .map_err(|error| error.to_string())?;
        Ok((sent(&tap).0, read))
    }

    /// `asked` sent the dropped carrier, a lone `Sync`, the next statement
    /// and the `COMMIT`, and read the table.
    fn asked_with_a_sync(asked: Result<(Vec<String>, u64), String>) -> Result<(), String> {
        let asked = asked?;
        assert_eq!(
            asked,
            (
                owned(&[
                    "Parse(\"START TRANSACTION\")",
                    "Bind",
                    "Execute",
                    "Bind",
                    "Execute",
                    "Sync",
                    "Sync",
                    "Bind",
                    "Execute",
                    "Sync",
                    "Query(\"COMMIT\")",
                ]),
                0,
            ),
        );
        Ok(())
    }

    let ctx = TestContext::new("deferred_opening_dropped").await;
    create_tables(&ctx.db)
        .await
        .map_err(|error| error.to_string())?;
    asked_with_a_sync(asked(&ctx).await)?;
    ctx.delete().await;
    Ok(())
}
