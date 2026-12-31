"""Request- and test-scoped query budgets and fingerprint-based N+1 detection."""

from __future__ import annotations

from collections.abc import Awaitable, Callable
from typing import Any, Self, TypeVar, overload

from . import _native
from ._native import QueryBudgetError
from .runtime import (
    Connection,
    Pool,
    ReadOnlyConnection,
    ReadOnlyPool,
)
from .transactions import (
    ReadOnlyTransaction,
    Transaction,
)

__all__ = [
    "BudgetPolicy",
    "BudgetReport",
    "QueryBudget",
    "QueryBudgetError",
]

_T = TypeVar(
    "_T",
    Pool,
    ReadOnlyPool,
    Connection,
    ReadOnlyConnection,
    Transaction,
    ReadOnlyTransaction,
)
_R = TypeVar("_R")


# [spec:pgorm:req:n-plus-one.budget.bindings]
class BudgetPolicy:
    """How a ``QueryBudget`` reacts when a limit is exceeded."""

    Warn: BudgetPolicy
    Error: BudgetPolicy
    Record: BudgetPolicy

    def __init__(self, value: str) -> None:
        if type(value) is not str:
            raise TypeError("BudgetPolicy value must be a string")
        self._value = value

    @property
    def value(self) -> str:
        return self._value

    def __str__(self) -> str:
        return self._value

    def __repr__(self) -> str:
        return f"BudgetPolicy.{self._value.capitalize()}"

    def __eq__(self, other: object) -> bool:
        return isinstance(other, BudgetPolicy) and self._value == other._value

    def __hash__(self) -> int:
        return hash(self._value)


BudgetPolicy.Warn = BudgetPolicy("warn")
BudgetPolicy.Error = BudgetPolicy("error")
BudgetPolicy.Record = BudgetPolicy("record")


def _policy_str(policy: object) -> str:
    if isinstance(policy, BudgetPolicy):
        return policy.value
    if type(policy) is str:
        return policy
    raise TypeError('policy must be a BudgetPolicy or one of "warn", "error", "record"')


class _BudgetExemption:
    """Context-manager guard restoring prior limits on exit."""

    def __init__(self, native: Any) -> None:
        self._native = native

    def __enter__(self) -> Self:
        return self

    def __exit__(self, exc_type: object, exc: object, tb: object) -> None:
        self._native.release()

    async def __aenter__(self) -> Self:
        return self

    async def __aexit__(self, exc_type: object, exc: object, tb: object) -> None:
        self._native.release()

    def release(self) -> None:
        self._native.release()


# [spec:pgorm:req:n-plus-one.budget.bindings]
class BudgetReport:
    """Snapshot of statements and violations observed under a ``QueryBudget``."""

    def __init__(self, native: Any) -> None:
        self._native = native

    @property
    def total_queries(self) -> int:
        return int(self._native.total_queries)

    @property
    def fingerprints(self) -> list[dict[str, Any]]:
        return list(self._native.fingerprints)

    @property
    def violations(self) -> list[dict[str, Any]]:
        return list(self._native.violations)

    def assert_within(
        self,
        *,
        max_queries: int | None = None,
        max_repeated_fingerprint: int | None = None,
    ) -> None:
        """Raise ``QueryBudgetError`` if observed counts exceed the supplied bounds."""
        self._native.assert_within(
            max_queries=max_queries,
            max_repeated_fingerprint=max_repeated_fingerprint,
        )

    def __repr__(self) -> str:
        return (
            f"BudgetReport(total_queries={self.total_queries}, "
            f"fingerprints={len(self.fingerprints)}, violations={len(self.violations)})"
        )


class _ScopedBudgetPool(Pool):
    """Scoped budgeted view over a writable ``Pool`` that detaches on exit
    without closing the underlying pool."""

    def __init__(self, pool: Pool, native: Any) -> None:
        self._native = native
        self._inner = pool

    async def close(self) -> None:
        self._native.detach()

    async def __aenter__(self) -> Self:
        if self._native.closed():
            raise _native.LifecycleError("the budgeted pool scope is closed")
        return self

    async def __aexit__(self, exc_type: object, exc: object, tb: object) -> None:
        self._native.detach()


class _ScopedBudgetReadOnlyPool(ReadOnlyPool):
    """Scoped budgeted view over a ``ReadOnlyPool`` that detaches on exit
    without closing the underlying pool."""

    def __init__(self, pool: ReadOnlyPool, native: Any) -> None:
        self._native = native
        self._inner = pool

    async def close(self) -> None:
        self._native.detach()

    async def __aenter__(self) -> Self:
        if self._native.closed():
            raise _native.LifecycleError("the budgeted pool scope is closed")
        return self

    async def __aexit__(self, exc_type: object, exc: object, tb: object) -> None:
        self._native.detach()


class _ScopedBudgetConnection(Connection):
    """Scoped budgeted view over a writable ``Connection`` that detaches on
    exit without closing the underlying connection."""

    def __init__(self, connection: Connection, native: Any) -> None:
        self._native = native
        self._inner = connection

    async def close(self) -> None:
        self._native.detach()

    async def __aenter__(self) -> Self:
        if self._native.closed():
            raise _native.LifecycleError("the budgeted connection scope is closed")
        return self

    async def __aexit__(self, exc_type: object, exc: object, tb: object) -> None:
        self._native.detach()


class _ScopedBudgetReadOnlyConnection(ReadOnlyConnection):
    """Scoped budgeted view over a ``ReadOnlyConnection`` that detaches on exit
    without closing the underlying connection."""

    def __init__(self, connection: ReadOnlyConnection, native: Any) -> None:
        self._native = native
        self._inner = connection

    async def close(self) -> None:
        self._native.detach()

    async def __aenter__(self) -> Self:
        if self._native.closed():
            raise _native.LifecycleError("the budgeted connection scope is closed")
        return self

    async def __aexit__(self, exc_type: object, exc: object, tb: object) -> None:
        self._native.detach()


class _ScopedBudgetTransaction(Transaction):
    """Scoped budgeted view over a writable ``Transaction`` that detaches on
    exit without committing or rolling back the underlying transaction."""

    def __init__(self, transaction: Transaction, native: Any) -> None:
        self._native = native
        self._inner = transaction
        self._closed = False

    async def __aenter__(self) -> Self:
        if self._native.closed():
            raise _native.LifecycleError("the budgeted transaction scope is closed")
        return self

    async def __aexit__(self, exc_type: object, exc: object, tb: object) -> None:
        self._native.detach()


class _ScopedBudgetReadOnlyTransaction(ReadOnlyTransaction):
    """Scoped budgeted view over a ``ReadOnlyTransaction`` that detaches on
    exit without committing or rolling back the underlying transaction."""

    def __init__(self, transaction: ReadOnlyTransaction, native: Any) -> None:
        self._native = native
        self._inner = transaction
        self._closed = False

    async def __aenter__(self) -> Self:
        if self._native.closed():
            raise _native.LifecycleError("the budgeted transaction scope is closed")
        return self

    async def __aexit__(self, exc_type: object, exc: object, tb: object) -> None:
        self._native.detach()


# [spec:pgorm:req:n-plus-one.budget.bindings]
class QueryBudget:
    """Request- or test-scoped query budget tracking total query count and
    per-fingerprint repeats."""

    def __init__(
        self,
        *,
        max_queries: int | None = None,
        max_repeated_fingerprint: int | None = None,
        policy: BudgetPolicy | str = BudgetPolicy.Error,
    ) -> None:
        self._native = _native._QueryBudget(
            max_queries=max_queries,
            max_repeated_fingerprint=max_repeated_fingerprint,
            policy=_policy_str(policy),
        )

    @classmethod
    def warn(
        cls,
        *,
        max_queries: int | None = None,
        max_repeated_fingerprint: int | None = None,
    ) -> QueryBudget:
        return cls(
            max_queries=max_queries,
            max_repeated_fingerprint=max_repeated_fingerprint,
            policy=BudgetPolicy.Warn,
        )

    @classmethod
    def error(
        cls,
        *,
        max_queries: int | None = None,
        max_repeated_fingerprint: int | None = None,
    ) -> QueryBudget:
        return cls(
            max_queries=max_queries,
            max_repeated_fingerprint=max_repeated_fingerprint,
            policy=BudgetPolicy.Error,
        )

    @classmethod
    def record(
        cls,
        *,
        max_queries: int | None = None,
        max_repeated_fingerprint: int | None = None,
    ) -> QueryBudget:
        return cls(
            max_queries=max_queries,
            max_repeated_fingerprint=max_repeated_fingerprint,
            policy=BudgetPolicy.Record,
        )

    @property
    def policy(self) -> BudgetPolicy:
        return BudgetPolicy(self._native.policy)

    @property
    def max_queries(self) -> int | None:
        return self._native.max_queries

    @property
    def max_repeated_fingerprint(self) -> int | None:
        return self._native.max_repeated_fingerprint

    @overload
    def attach(self, target: Pool) -> Pool: ...
    @overload
    def attach(self, target: ReadOnlyPool) -> ReadOnlyPool: ...
    @overload
    def attach(self, target: Connection) -> Connection: ...
    @overload
    def attach(self, target: ReadOnlyConnection) -> ReadOnlyConnection: ...
    @overload
    def attach(self, target: Transaction) -> Transaction: ...
    @overload
    def attach(self, target: ReadOnlyTransaction) -> ReadOnlyTransaction: ...

    def attach(self, target: Any) -> Any:
        """Attach this budget to a pool, read-only pool, connection or
        transaction, returning a scoped handle usable directly or with
        ``async with`` without mutating ``target``."""
        if isinstance(target, Pool):
            return _ScopedBudgetPool(target, target._native.with_budget(self._native))
        if isinstance(target, ReadOnlyPool):
            return _ScopedBudgetReadOnlyPool(target, target._native.with_budget(self._native))
        if isinstance(target, Connection):
            return _ScopedBudgetConnection(target, target._native.with_budget(self._native))
        if isinstance(target, ReadOnlyConnection):
            return _ScopedBudgetReadOnlyConnection(
                target, target._native.with_budget(self._native)
            )
        if isinstance(target, Transaction):
            return _ScopedBudgetTransaction(target, target._native.with_budget(self._native))
        if isinstance(target, ReadOnlyTransaction):
            return _ScopedBudgetReadOnlyTransaction(
                target, target._native.with_budget(self._native)
            )
        raise TypeError(
            "QueryBudget.attach expects a Pool, ReadOnlyPool, Connection, "
            "ReadOnlyConnection, Transaction, or ReadOnlyTransaction"
        )

    async def scope(self, target: _T, fn: Callable[[_T], Awaitable[_R]]) -> _R:
        """Run ``fn(budgeted)`` with this budget attached to ``target`` and
        detach the scoped handle when ``fn`` finishes."""
        if not callable(fn):
            raise TypeError("QueryBudget.scope expects a callable")
        scoped: Any = self.attach(target)
        async with scoped as db:
            return await fn(db)

    def allow_repeated(self, max_repeated: int) -> _BudgetExemption:
        """Temporarily raise ``max_repeated_fingerprint`` within a ``with`` or
        ``async with`` block."""
        return _BudgetExemption(self._native.allow_repeated(max_repeated))

    def with_higher_budget(
        self,
        *,
        max_queries: int | None = None,
        max_repeated_fingerprint: int | None = None,
    ) -> _BudgetExemption:
        """Temporarily raise budget limits within a ``with`` or ``async with`` block."""
        return _BudgetExemption(
            self._native.with_higher_budget(
                max_queries=max_queries,
                max_repeated_fingerprint=max_repeated_fingerprint,
            )
        )

    def report(self) -> BudgetReport:
        """Return a snapshot of counts, fingerprints, and recorded violations."""
        return BudgetReport(self._native.report())

    def assert_within(
        self,
        *,
        max_queries: int | None = None,
        max_repeated_fingerprint: int | None = None,
    ) -> None:
        """Raise ``QueryBudgetError`` if observed counts exceed the supplied
        (or configured) bounds."""
        self._native.assert_within(
            max_queries=max_queries,
            max_repeated_fingerprint=max_repeated_fingerprint,
        )

    def __repr__(self) -> str:
        return (
            f"QueryBudget(policy={self.policy!r}, max_queries={self.max_queries!r}, "
            f"max_repeated_fingerprint={self.max_repeated_fingerprint!r})"
        )
