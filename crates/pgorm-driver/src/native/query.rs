use super::{
    codecs::{self, NativeParam},
    rows::{BATCH_BYTES, BATCH_ROWS, Output},
    statement_store::{Entry, Store},
    worker::{
        Control, Failure, Operation, cancelled, finish_statement, install_progress, next_row,
    },
};
use crate::{Error, Statement};
use std::sync::Arc;
use tokio::{
    runtime::Handle,
    sync::{oneshot, watch},
};
use turso_pg::{PgConnection, StatementResultKind};

fn bind(entry: &mut Entry, params: Vec<NativeParam>) -> Result<(), Error> {
    let count = entry.parameter_slots.len();
    if params.len() != count {
        return Err(Error::parameters(params.len(), count));
    }
    for (position, param) in entry.parameter_slots.iter().copied().zip(params) {
        match param {
            NativeParam::Value(value) => entry
                .statement
                .bind_at(position, value)
                .map_err(Error::turso)?,
            NativeParam::Binary(bytes) => entry
                .statement
                .bind_binary_at(position, &bytes)
                .map_err(Error::turso)?,
        }
    }
    Ok(())
}

// [spec:pgorm:sem:turso.execution] one execution path counts completion and establishes cleanup
// [spec:pgorm:req:turso.capabilities] command-internal rows never become public results
fn run(
    connection: &PgConnection,
    entry: &mut Entry,
    operation: &Arc<Operation>,
    control: &Control,
    mut row: impl FnMut(&turso_core::Row) -> Result<(), Error>,
) -> Result<u64, Failure> {
    if entry.transaction_boundary {
        operation.transaction_boundary(control);
    }
    install_progress(connection, operation, control);
    let returns_rows = entry.statement.result_kind() == StatementResultKind::Rows;
    let mut returned = 0_u64;
    let outcome = loop {
        let stepped = next_row(&mut entry.statement, operation, control);
        // Native step can automatically reprepare after our preflight, both
        // at startup and on an internal SchemaUpdated retry. Never expose a
        // row under metadata from the previous compiled program. Commands
        // have no public row metadata and native prerequisites can replace
        // their internal program. Completion still invalidates that handle.
        // This check is after execution: refusal does not prove zero effects.
        if returns_rows && stepped.is_ok() && !entry.metadata_is_current() {
            break Err(Error::turso_statement_invalidated());
        }
        match stepped {
            Ok(true) if returns_rows => {
                returned = match returned.checked_add(1) {
                    Some(count) => count,
                    None => {
                        break Err(Error::turso_worker(std::io::Error::other(
                            "native row count overflow",
                        )));
                    }
                };
                if let Err(error) =
                    row(entry.statement.row().expect("Row step must expose its row"))
                {
                    break Err(error);
                }
            }
            Ok(true) => continue,
            Ok(false) => {
                let affected = if returns_rows {
                    returned
                } else {
                    match u64::try_from(entry.statement.n_change()) {
                        Ok(changes) => changes,
                        Err(_) => {
                            break Err(Error::turso_worker(std::io::Error::other(
                                "negative native affected-row count",
                            )));
                        }
                    }
                };
                break Ok(affected);
            }
            Err(error) => break Err(error),
        }
    };
    let affected = outcome.as_ref().ok().copied();
    finish_statement(
        connection,
        &mut entry.statement,
        operation,
        control,
        outcome.map(|_| ()),
    )?;
    Ok(affected.expect("successful execution has an affected-row count"))
}

// [spec:pgorm:sem:turso.execution] discarded RETURNING values are not materialized as driver Rows
pub(super) fn execute(
    connection: &PgConnection,
    entry: &mut Entry,
    params: Vec<NativeParam>,
    operation: &Arc<Operation>,
    control: &Control,
) -> Result<u64, Failure> {
    if control.cancelled(operation) {
        return Err(Failure::recoverable(cancelled()));
    }
    if let Err(error) = bind(entry, params) {
        return finish_statement(
            connection,
            &mut entry.statement,
            operation,
            control,
            Err(error),
        )
        .map(|_| 0);
    }
    run(connection, entry, operation, control, |_| Ok(()))
}

pub(super) struct Request {
    pub(super) statement: Statement,
    pub(super) params: Vec<NativeParam>,
    pub(super) ready: oneshot::Sender<Result<(), Error>>,
    pub(super) output: Output,
}

pub(super) struct Context<'a> {
    pub(super) connection: &'a PgConnection,
    pub(super) store: &'a mut Store,
    pub(super) operation: &'a Arc<Operation>,
    pub(super) control: &'a Control,
    pub(super) shutdown: &'a mut watch::Receiver<bool>,
    pub(super) runtime: &'a Handle,
}

pub(super) fn query(id: u64, request: Request, context: Context<'_>) -> bool {
    let Request {
        statement,
        params,
        ready,
        output,
    } = request;
    let Context {
        connection,
        store,
        operation,
        control,
        shutdown,
        runtime,
    } = context;
    if control.cancelled(operation) {
        control.complete(connection, operation, store);
        let _ = ready.send(Err(cancelled()));
        output.finish(Err(cancelled()));
        return false;
    }
    let entry = match store.get(id, connection) {
        Ok(entry) => entry,
        Err(error) => {
            if error.is_statement_invalidated() {
                statement.mark_invalidated();
            }
            control.complete(connection, operation, store);
            let _ = ready.send(Err(error));
            output.finish(Err(Error::closed()));
            return false;
        }
    };
    if let Err(error) = bind(entry, params) {
        let result = finish_statement(
            connection,
            &mut entry.statement,
            operation,
            control,
            Err(error),
        );
        let fatal = result.as_ref().err().is_some_and(|failure| failure.fatal);
        if fatal {
            control.quarantine();
        }
        control.complete(connection, operation, store);
        let _ = ready.send(result.map_err(|failure| failure.error));
        output.finish(Err(Error::closed()));
        return fatal;
    }
    if ready.send(Ok(())).is_err() {
        let result = finish_statement(
            connection,
            &mut entry.statement,
            operation,
            control,
            Err(cancelled()),
        );
        let fatal = result.as_ref().err().is_some_and(|failure| failure.fatal);
        if fatal {
            control.quarantine();
        }
        control.complete(connection, operation, store);
        return fatal;
    }
    let mut batch = Vec::with_capacity(BATCH_ROWS);
    let mut bytes = 0;
    // The plan is small and prepared once. Split the entry's fields so native
    // row values remain borrowed until each ordinary Row owns its bytes.
    let result_codecs = std::mem::take(&mut entry.result_codecs);
    let result = run(connection, entry, operation, control, |native| {
        let row = codecs::encode_row(
            statement.clone(),
            &result_codecs,
            native,
            connection.inner(),
        )?;
        bytes += row.raw_size_bytes();
        batch.push(row);
        if batch.len() >= BATCH_ROWS || bytes >= BATCH_BYTES {
            output.send(
                std::mem::replace(&mut batch, Vec::with_capacity(BATCH_ROWS)),
                operation,
                control,
                shutdown,
                runtime,
            )?;
            bytes = 0;
        }
        Ok(())
    });
    entry.result_codecs = result_codecs;
    let result = match result {
        Ok(affected) if !batch.is_empty() => output
            .send(batch, operation, control, shutdown, runtime)
            .map(|_| affected)
            .map_err(Failure::recoverable),
        result => result,
    };
    let fatal = result.as_ref().err().is_some_and(|failure| failure.fatal);
    if fatal {
        control.quarantine();
    }
    if !entry.metadata_is_current()
        || result
            .as_ref()
            .err()
            .is_some_and(|failure| failure.error.is_statement_invalidated())
    {
        statement.mark_invalidated();
    }
    control.complete(connection, operation, store);
    output.finish(result.map_err(|failure| failure.error));
    fatal
}
