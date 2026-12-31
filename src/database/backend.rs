use crate::{
    DatabaseConnection, DatabaseRef, DatabaseTransaction, HookConnection, ReadOnly,
    ReadOnlyConnection, ReadOnlyHookConnection, ReadOnlyTransaction, Unchecked,
    metric::{InstrumentedConnection, InstrumentedTransaction, MetricsCollector},
};

/// Backend identity for internal query compilation decisions (for example,
/// choosing parameterized `IN` over PostgreSQL array codecs on native Turso).
#[doc(hidden)]
pub trait BackendKind {
    #[cfg(feature = "turso")]
    fn is_turso(&self) -> bool {
        false
    }
}

impl<C: BackendKind> BackendKind for &mut C {
    #[cfg(feature = "turso")]
    fn is_turso(&self) -> bool {
        (**self).is_turso()
    }
}

impl BackendKind for DatabaseConnection {
    #[cfg(feature = "turso")]
    fn is_turso(&self) -> bool {
        self.0.is_turso()
    }
}

impl BackendKind for &DatabaseConnection {
    #[cfg(feature = "turso")]
    fn is_turso(&self) -> bool {
        self.0.is_turso()
    }
}

impl BackendKind for HookConnection<'_> {
    #[cfg(feature = "turso")]
    fn is_turso(&self) -> bool {
        self.0.is_turso()
    }
}

impl BackendKind for ReadOnlyHookConnection<'_> {
    #[cfg(feature = "turso")]
    fn is_turso(&self) -> bool {
        self.0.is_turso()
    }
}

impl BackendKind for DatabaseTransaction<'_> {
    #[cfg(feature = "turso")]
    fn is_turso(&self) -> bool {
        self.tx().is_turso()
    }
}

impl BackendKind for ReadOnlyConnection {
    #[cfg(feature = "turso")]
    fn is_turso(&self) -> bool {
        self.0.is_turso()
    }
}

impl BackendKind for ReadOnlyTransaction<'_> {
    #[cfg(feature = "turso")]
    fn is_turso(&self) -> bool {
        self.0.is_turso()
    }
}

impl<C: BackendKind> BackendKind for ReadOnly<'_, C> {
    #[cfg(feature = "turso")]
    fn is_turso(&self) -> bool {
        self.0.is_turso()
    }
}

impl<C: BackendKind> BackendKind for Unchecked<'_, C> {
    #[cfg(feature = "turso")]
    fn is_turso(&self) -> bool {
        self.0.is_turso()
    }
}

impl<M: MetricsCollector, C: BackendKind> BackendKind for InstrumentedConnection<M, C> {
    #[cfg(feature = "turso")]
    fn is_turso(&self) -> bool {
        self.inner().is_turso()
    }
}

impl<M: MetricsCollector, T: BackendKind> BackendKind for InstrumentedTransaction<'_, M, T> {
    #[cfg(feature = "turso")]
    fn is_turso(&self) -> bool {
        self.inner().is_turso()
    }
}

impl<M: MetricsCollector> BackendKind for DatabaseRef<'_, M> {
    #[cfg(feature = "turso")]
    fn is_turso(&self) -> bool {
        match self {
            DatabaseRef::Connection(connection) => connection.is_turso(),
            DatabaseRef::Transaction(transaction) => transaction.is_turso(),
            DatabaseRef::InstrumentedConnection(connection) => connection.is_turso(),
            DatabaseRef::InstrumentedTransaction(transaction) => transaction.is_turso(),
            DatabaseRef::Hook(connection) => connection.is_turso(),
            DatabaseRef::Budgeted(inner, _) => inner.is_turso(),
        }
    }
}
