use super::State;
use crate::panics::future_into_py;
use crate::{
    errors::{ConstructionError, LifecycleError, Raise},
    execution::{Executor, Target},
    results,
    runtime::{Loop, Owned},
};
use pgorm::{IsolationLevel, TransactionMode, metric::QueryBudget};
use pgorm_bindings::transaction::Retrying;
use pyo3::{exceptions::PyTypeError, prelude::*};
use std::{
    fmt,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio_util::sync::CancellationToken;

pub(crate) fn mode(mode: &str, isolation: Option<&str>) -> PyResult<TransactionMode> {
    let isolation = isolation
        .map(|level| match level {
            "read_uncommitted" => Ok(IsolationLevel::ReadUncommitted),
            "read_committed" => Ok(IsolationLevel::ReadCommitted),
            "repeatable_read" => Ok(IsolationLevel::RepeatableRead),
            "serializable" => Ok(IsolationLevel::Serializable),
            _ => Err(PyTypeError::new_err(
                "unsupported transaction isolation level",
            )),
        })
        .transpose()?;
    match (mode, isolation) {
        ("default", None) => Ok(TransactionMode::Default),
        ("read_write", isolation) => Ok(TransactionMode::ReadWrite { isolation }),
        ("read_only", isolation) => Ok(TransactionMode::ReadOnly { isolation }),
        ("deferrable", None) => Ok(TransactionMode::Snapshot),
        ("default" | "deferrable", Some(_)) => Err(ConstructionError::new_err(
            "default and deferrable modes take no isolation override; choose read_write or read_only",
        )),
        _ => Err(PyTypeError::new_err(
            "a transaction's mode is default, read_write, read_only or deferrable",
        )),
    }
}

#[pyclass(name = "_Transaction", module = "pgorm._native", frozen)]
pub(crate) struct NativeTransaction {
    pub(crate) state: Arc<State>,
    pub(crate) budget: Option<QueryBudget>,
    pub(crate) detached: Arc<AtomicBool>,
    pub(crate) read_only: bool,
    pub(crate) owned: bool,
}

impl NativeTransaction {
    pub(crate) fn ensure_attached(&self) -> PyResult<()> {
        if self.detached.load(Ordering::SeqCst) {
            Err(LifecycleError::new_err(
                "the budgeted transaction scope is closed",
            ))
        } else {
            Ok(())
        }
    }
}

impl fmt::Debug for NativeTransaction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NativeTransaction")
            .field("closed", &self.state.closed())
            .finish()
    }
}

#[pymethods]
impl NativeTransaction {
    /// A non-owning read-only view of this transaction: dropping it never
    /// abandons the underlying transaction.
    fn as_read_only(&self) -> Self {
        Self {
            state: self.state.clone(),
            budget: self.budget.clone(),
            detached: self.detached.clone(),
            read_only: true,
            owned: false,
        }
    }

    /// A non-owning budgeted view of this transaction: dropping or detaching
    /// it never abandons the underlying transaction.
    fn with_budget(
        &self,
        py: Python<'_>,
        budget: &crate::budget::NativeQueryBudget,
    ) -> PyResult<Self> {
        self.state.check_owner(py)?;
        self.ensure_attached()?;
        Ok(Self {
            state: self.state.clone(),
            budget: Some(budget.inner.inner().clone()),
            detached: Arc::new(AtomicBool::new(false)),
            read_only: self.read_only,
            owned: false,
        })
    }

    fn detach(&self) {
        self.detached.store(true, Ordering::SeqCst);
    }

    fn abort<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        self.state.connection().pool.check_owner(py)?;
        self.state.abort();
        let state = self.state.clone();
        future_into_py(py, async move {
            state.finished().await;
            Ok(())
        })
    }

    fn owner_matches(&self, parent: &Bound<'_, PyAny>) -> bool {
        if self.state.is_lent() {
            return parent.is_none();
        }
        if let Ok(parent) = parent.extract::<PyRef<'_, NativeTransaction>>() {
            return self.state.is_child_of(&parent.state);
        }
        let Ok(parent) = parent.extract::<PyRef<'_, crate::runtime::NativeConnection>>() else {
            return false;
        };
        !self.state.is_savepoint() && Arc::ptr_eq(self.state.connection(), &parent.state)
    }

    fn wait_closed<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        self.state.connection().pool.check_owner(py)?;
        let state = self.state.clone();
        future_into_py(py, async move {
            state.wait_closed().await;
            Ok(())
        })
    }

    fn begin<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        self.state.check_owner(py)?;
        self.ensure_attached()?;
        let state = self.state.clone();
        let budget = self.budget.clone();
        let read_only = self.read_only;
        future_into_py(py, async move {
            let lock = state.lock().py()?;
            Ok(Self {
                state: state.begin(lock, &CancellationToken::new()).await.py()?,
                budget,
                detached: Arc::new(AtomicBool::new(false)),
                read_only,
                owned: true,
            })
        })
    }

    fn finish<'py>(&self, py: Python<'py>, commit: bool) -> PyResult<Bound<'py, PyAny>> {
        self.state.check_owner(py)?;
        let state = self.state.clone();
        future_into_py(py, async move {
            let lock = state.lock().py()?;
            state.finish(lock, commit).await.py()
        })
    }

    /// End one attempt of a retrying transaction, committing it or rolling
    /// it back, `retryable` saying whether the failure that ended the block
    /// is one to run it again after: `True` once pgorm has opened the next
    /// attempt, `False` once the transaction has ended.
    // [spec:pgorm:req:bindings.transaction-retry]
    fn finish_attempt<'py>(
        &self,
        py: Python<'py>,
        commit: bool,
        retryable: bool,
    ) -> PyResult<Bound<'py, PyAny>> {
        self.state.check_owner(py)?;
        let state = self.state.clone();
        future_into_py(py, async move {
            let lock = state.lock().py()?;
            state.finish_attempt(lock, commit, retryable).await.py()
        })
    }

    fn closed(&self, py: Python<'_>) -> PyResult<bool> {
        self.state.connection().pool.check_owner(py)?;
        Ok(self.detached.load(Ordering::SeqCst) || self.state.closed())
    }

    fn execute<'py>(
        &self,
        py: Python<'py>,
        query: &Bound<'_, PyAny>,
    ) -> PyResult<Bound<'py, PyAny>> {
        self.ensure_attached()?;
        if self.read_only {
            return Err(PyTypeError::new_err(
                "read-only transaction cannot execute write statements",
            ));
        }
        results::execute(
            py,
            Target::Transaction(self.state.clone(), false, self.budget.clone()),
            query,
        )
    }

    fn fetch<'py>(
        &self,
        py: Python<'py>,
        query: &Bound<'_, PyAny>,
        mode: &str,
    ) -> PyResult<Bound<'py, PyAny>> {
        self.ensure_attached()?;
        results::fetch(
            py,
            Executor::Held(Target::Transaction(
                self.state.clone(),
                self.read_only,
                self.budget.clone(),
            )),
            query,
            mode,
        )
    }

    /// A stream of `query`'s rows, each a `Record`, or what `decoder`, a
    /// disjoint read's or a registered read's, decodes it as, reserving this
    /// transaction until its last row.
    #[pyo3(signature = (query, decoder=None))]
    fn stream<'py>(
        &self,
        py: Python<'py>,
        query: &Bound<'_, PyAny>,
        decoder: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Bound<'py, PyAny>> {
        self.ensure_attached()?;
        results::open(
            py,
            results::Source::Transaction(self.state.clone(), self.read_only, self.budget.clone()),
            query,
            results::row_decoder(decoder)?,
        )
    }

    fn notify<'py>(
        &self,
        py: Python<'py>,
        channel: &Bound<'_, PyAny>,
        payload: &Bound<'_, PyAny>,
    ) -> PyResult<Bound<'py, PyAny>> {
        self.ensure_attached()?;
        if self.read_only {
            return Err(PyTypeError::new_err(
                "read-only transaction cannot send notifications",
            ));
        }
        crate::listen::notify(
            py,
            Target::Transaction(self.state.clone(), false, self.budget.clone()),
            channel,
            payload,
        )
    }
}

impl Drop for NativeTransaction {
    fn drop(&mut self) {
        if self.owned {
            self.state.abandon();
        }
    }
}

/// A transaction pgorm runs again from `BEGIN` while it fails retryably,
/// handing Python each attempt's frame in turn.
#[pyclass(name = "_Retrying", module = "pgorm._native", frozen)]
pub(crate) struct NativeRetrying {
    pub(crate) inner: Arc<Retrying<Loop>>,
    pub(crate) budget: Option<QueryBudget>,
    pub(crate) read_only: bool,
}

impl fmt::Debug for NativeRetrying {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NativeRetrying").finish_non_exhaustive()
    }
}

#[pymethods]
impl NativeRetrying {
    /// The next attempt's transaction, once pgorm has opened it.
    fn attempt<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        self.inner.connection().pool.check_owner(py)?;
        let inner = self.inner.clone();
        let budget = self.budget.clone();
        let read_only = self.read_only;
        future_into_py(py, async move {
            Ok(NativeTransaction {
                state: inner.attempt(&CancellationToken::new()).await.py()?,
                budget,
                detached: Arc::new(AtomicBool::new(false)),
                read_only,
                owned: true,
            })
        })
    }

    fn abort(&self, py: Python<'_>) -> PyResult<()> {
        self.inner.connection().pool.check_owner(py)?;
        self.inner.abort();
        Ok(())
    }
}

impl Drop for NativeRetrying {
    fn drop(&mut self) {
        self.inner.abort();
    }
}
