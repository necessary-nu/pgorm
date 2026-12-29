use std::{
    fmt,
    sync::{Arc, OnceLock},
};

use crate::panics::future_into_py;
use pgorm::ValueHolder;
use pyo3::prelude::*;
use tokio_util::sync::CancellationToken;

use super::{PyRecord, record::Layout};
use crate::{
    errors::Raise,
    runtime::{ConnectionState, Loop, Operation, Owned},
    statements,
    transactions::State,
};

/// What a stream makes of each row: a `Record`, or what a read that decodes
/// its own rows, a disjoint one's, makes of it.
pub(crate) type RowDecode = Arc<dyn Fn(pgorm_driver::Row) -> PyResult<Py<PyAny>> + Send + Sync>;

// [spec:pgorm:req:bindings.streams+3]
// [spec:pgorm:req:bindings.cancellation]
#[pyclass(name = "_Stream", module = "pgorm._native", frozen)]
pub(crate) struct NativeStream {
    state: Arc<pgorm_bindings::StreamState<Loop, PyErr>>,
    decode: Option<RowDecode>,
    /// The layout of the statement's rows, made from the first.
    layout: Arc<OnceLock<Arc<Layout>>>,
}

/// One pulled row: a `Record`, made into its Python object with the batch's
/// others under one attach, or what the stream's decode made of it.
enum Pulled {
    Record(PyRecord),
    Decoded(Py<PyAny>),
}

impl fmt::Debug for NativeStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NativeStream")
            .field("closed", &self.closed())
            .finish()
    }
}

#[pymethods]
impl NativeStream {
    /// The rows the pull took, at least one, and whether they are the
    /// stream's last, whose end or failure `end` then reports; or `None` at
    /// the end.
    fn next<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        self.state.connection().pool.check_owner(py)?;
        let (state, decode, layout) =
            (self.state.clone(), self.decode.clone(), self.layout.clone());
        future_into_py(py, async move {
            let pulled = state
                .next(&CancellationToken::new(), |row| match &decode {
                    Some(decode) => decode(row).map(Pulled::Decoded),
                    None => PyRecord::decode(layout.get_or_init(|| Layout::of(&row)), &row)
                        .map(Pulled::Record),
                })
                .await
                .py()?;
            let Some(pgorm_bindings::Batch { rows, last }) = pulled.transpose()? else {
                return Ok(None);
            };
            Python::attach(|py| {
                rows.into_iter()
                    .map(|row| match row {
                        Pulled::Record(record) => Py::new(py, record).map(Py::into_any),
                        Pulled::Decoded(decoded) => Ok(decoded),
                    })
                    .collect::<PyResult<Vec<_>>>()
            })
            .map(|rows| Some((rows, last)))
        })
    }

    /// What follows the rows of a batch `next` marked the stream's last,
    /// reported at once: nothing at the end, which releases what the stream
    /// holds, or the failure raised; once the stream, its connection, its
    /// pool or its transaction has closed, what a pull then reports.
    // [spec:pgorm:req:bindings.streams+3]
    fn end(&self, py: Python<'_>) -> PyResult<()> {
        self.state.connection().pool.check_owner(py)?;
        self.state.end().py()?
    }

    /// Whether a pull could give a row, which `RowStream` asks before
    /// yielding a row it holds; refused on another loop, as `next` is.
    fn pullable(&self, py: Python<'_>) -> PyResult<bool> {
        self.state.connection().pool.check_owner(py)?;
        Ok(self.state.pullable())
    }

    fn close<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        self.state.connection().pool.check_owner(py)?;
        let state = self.state.clone();
        future_into_py(py, async move {
            state.close().await;
            Ok(())
        })
    }

    fn closed(&self) -> bool {
        self.state.closed()
    }
}

impl Drop for NativeStream {
    fn drop(&mut self) {
        self.state.close_now();
    }
}

/// What decodes a stream's rows in place of a `Record`: a disjoint read's
/// codec or a registered read's selector, as `decoder` names one.
pub(crate) fn row_decoder(decoder: Option<&Bound<'_, PyAny>>) -> PyResult<Option<RowDecode>> {
    let Some(decoder) = decoder.filter(|decoder| !decoder.is_none()) else {
        return Ok(None);
    };
    if let Ok(disjoint) = decoder.extract::<PyRef<'_, crate::disjoint::NativeDisjoint>>() {
        return Ok(Some(disjoint.row_decode()));
    }
    Ok(Some(
        decoder
            .extract::<PyRef<'_, crate::entities::reads::NativeRowDecoder>>()?
            .row_decode(),
    ))
}

/// What a stream reads from.
pub(crate) enum Source {
    Connection(
        Arc<ConnectionState>,
        bool,
        Option<pgorm::metric::QueryBudget>,
    ),
    Transaction(Arc<State>, bool, Option<pgorm::metric::QueryBudget>),
}

impl Source {
    fn connection(&self) -> &Arc<ConnectionState> {
        match self {
            Self::Connection(connection, _, _) => connection,
            Self::Transaction(state, _, _) => state.connection(),
        }
    }

    fn is_read_only(&self) -> bool {
        match self {
            Self::Connection(_, read_only, _) | Self::Transaction(_, read_only, _) => *read_only,
        }
    }

    fn budget(&self) -> Option<&pgorm::metric::QueryBudget> {
        match self {
            Self::Connection(_, _, budget) | Self::Transaction(_, _, budget) => budget.as_ref(),
        }
    }
}

// [spec:pgorm:req:bindings.streams+3]
pub(crate) fn open<'py>(
    py: Python<'py>,
    source: Source,
    query: &Bound<'_, PyAny>,
    decode: Option<RowDecode>,
) -> PyResult<Bound<'py, PyAny>> {
    let connection = source.connection().clone();
    connection.pool.check_owner(py)?;
    match &source {
        Source::Connection(connection, _, _) => connection.ensure_open().py()?,
        Source::Transaction(state, _, _) => state.check_owner(py)?,
    }
    let compiled = if source.is_read_only() {
        statements::compile_read(query)?
    } else {
        statements::compile(query)?
    };
    let budget = source.budget().cloned();
    let secrets = connection.pool.secrets.clone();
    future_into_py(py, async move {
        if let Some(budget) = &budget {
            budget
                .check_statement("query_raw", Some(&compiled.sql))
                .map_err(|err| crate::errors::database_error(err, &secrets))?;
        }
        let values: Vec<_> = compiled.values.0.into_iter().map(ValueHolder).collect();
        let never = CancellationToken::new();
        let state = match source {
            Source::Connection(connection, _, _) => {
                let operation = Operation::begin(connection).py()?;
                pgorm_bindings::StreamState::on_connection(
                    operation,
                    compiled.sql,
                    values,
                    |value| Some(&value.0),
                    &never,
                )
                .await
            }
            Source::Transaction(state, _, _) => {
                let lock = state.lock().py()?;
                pgorm_bindings::StreamState::in_transaction(
                    &state,
                    lock,
                    compiled.sql,
                    values,
                    |value| Some(&value.0),
                    &never,
                )
                .await
            }
        }
        .py()?;
        Ok(NativeStream {
            state,
            decode,
            layout: Arc::default(),
        })
    })
}
