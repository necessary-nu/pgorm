use crate::errors::Raise as _;
use crate::runtime::Owned as _;
use crate::{
    runtime::{ConnectionState, NativeConnection, NativePool, Operation, PoolState},
    transactions::{
        NativeTransaction, State,
        work::{Output, Work},
    },
};
use pgorm::metric::{InstrumentedPool, QueryBudget};
use pgorm_bindings::Metrics;
use pyo3::{exceptions::PyTypeError, prelude::*};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

pub(crate) enum Target {
    Connection(Arc<ConnectionState>, bool, Option<QueryBudget>),
    Transaction(Arc<State>, bool, Option<QueryBudget>),
    /// A pool hook's connection, which only `HookConnection`'s own
    /// statements reach: `held` never finds one.
    Hook(Arc<crate::hooks::HookState>),
}

/// The native handle behind a Python `Pool`, `Connection`, `Transaction`, or
/// their read-only counterparts.
fn native<'py>(value: &Bound<'py, PyAny>) -> Bound<'py, PyAny> {
    value.getattr("_native").unwrap_or_else(|_| value.clone())
}

impl Target {
    pub(crate) fn extract(py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<Self> {
        Self::held(py, &native(value))?.ok_or_else(|| {
            PyTypeError::new_err("execution requires an acquired pgorm Connection or Transaction")
        })
    }

    pub(crate) fn extract_writable(py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<Self> {
        let target = Self::extract(py, value)?;
        if target.is_read_only() {
            return Err(PyTypeError::new_err(
                "write operations require a writable Connection or Transaction",
            ));
        }
        Ok(target)
    }

    pub(crate) fn is_read_only(&self) -> bool {
        match self {
            Self::Connection(_, read_only, _) | Self::Transaction(_, read_only, _) => *read_only,
            Self::Hook(_) => false,
        }
    }

    /// The connection or transaction `native` is, checked usable from here.
    fn held(py: Python<'_>, native: &Bound<'_, PyAny>) -> PyResult<Option<Self>> {
        let target = if let Ok(connection) = native.extract::<PyRef<'_, NativeConnection>>() {
            connection.ensure_attached()?;
            Self::Connection(
                connection.state.clone(),
                connection.read_only,
                connection.budget.clone(),
            )
        } else if let Ok(transaction) = native.extract::<PyRef<'_, NativeTransaction>>() {
            transaction.ensure_attached()?;
            Self::Transaction(
                transaction.state.clone(),
                transaction.read_only,
                transaction.budget.clone(),
            )
        } else {
            return Ok(None);
        };
        target.check(py)?;
        Ok(Some(target))
    }

    pub(crate) fn check(&self, py: Python<'_>) -> PyResult<()> {
        match self {
            Self::Connection(state, _, _) => {
                state.pool.check_owner(py)?;
                state.ensure_open().py()
            }
            Self::Transaction(state, _, _) => state.check_owner(py),
            Self::Hook(state) => state.check(py),
        }
    }

    pub(crate) async fn run(self, work: Work) -> PyResult<Output> {
        match self {
            Self::Transaction(state, _, budget) => {
                crate::transactions::run(&state, budget, work).await
            }
            Self::Hook(state) => state.run(work).await,
            Self::Connection(state, _, budget) => {
                let operation = Operation::begin(state.clone()).py()?;
                let pool = state.pool.clone();
                ConnectionState::run(operation, &CancellationToken::new(), async |db| {
                    let base = db.database();
                    let exec = match &budget {
                        Some(b) => pgorm_bindings::Database::Budgeted(&base, b),
                        None => base,
                    };
                    work.run_classified(exec, &pool.secrets).await
                })
                .await
                .py()
            }
        }
    }
}

/// Where an operation on a registration runs: on a connection a pool lends it
/// alone, or on the connection or transaction its caller holds.
pub(crate) enum Executor {
    /// A pool, its pgorm wrapper when it is instrumented, whether it is read-only,
    /// and any scoped query budget attached to the handle.
    Pool(
        Arc<PoolState>,
        Option<InstrumentedPool<Metrics>>,
        bool,
        Option<QueryBudget>,
    ),
    Held(Target),
}

impl Executor {
    // [spec:pgorm:req:bindings.registered-pools]
    pub(crate) fn extract(py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<Self> {
        let native = native(value);
        if let Ok(pool) = native.extract::<PyRef<'_, NativePool>>() {
            pool.ensure_attached()?;
            let executor = Self::Pool(
                pool.state.clone(),
                pool.metered.clone(),
                pool.read_only,
                pool.budget.clone(),
            );
            executor.check(py)?;
            return Ok(executor);
        }
        Target::held(py, &native)?.map(Self::Held).ok_or_else(|| {
            PyTypeError::new_err(
                "a registration or a pipeline runs on a Pool, a Connection or a Transaction",
            )
        })
    }

    pub(crate) fn extract_writable(py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<Self> {
        let executor = Self::extract(py, value)?;
        if executor.is_read_only() {
            return Err(PyTypeError::new_err(
                "write operations require a writable Pool, Connection or Transaction",
            ));
        }
        Ok(executor)
    }

    pub(crate) fn is_read_only(&self) -> bool {
        match self {
            Self::Pool(_, _, read_only, _) => *read_only,
            Self::Held(target) => target.is_read_only(),
        }
    }

    /// Whether what this runs on is still usable from here.
    pub(crate) fn check(&self, py: Python<'_>) -> PyResult<()> {
        match self {
            Self::Pool(pool, _, _, _) => {
                pool.check_owner(py)?;
                pool.ensure_open().py()
            }
            Self::Held(target) => target.check(py),
        }
    }

    /// Run `work`. A pool's connection goes back to it once the work has
    /// finished, and is discarded if the work is cut off, as a statement's is.
    pub(crate) async fn run(self, work: Work) -> PyResult<Output> {
        match self {
            Self::Held(target) => target.run(work).await,
            Self::Pool(pool, metered, read_only, budget) => {
                Target::Connection(pool.lend(metered.as_ref()).await.py()?, read_only, budget)
                    .run(work)
                    .await
            }
        }
    }
}
