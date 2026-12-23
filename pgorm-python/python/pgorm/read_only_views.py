"""Read-only view and read-only transaction mixins for writable pools and connections."""

from __future__ import annotations

from collections.abc import AsyncIterator
from contextlib import AbstractAsyncContextManager, asynccontextmanager
from functools import partial
from typing import TYPE_CHECKING, cast

from . import _native
from .transactions import IsolationLevel, ReadOnlyTransaction, _read_only_scope

if TYPE_CHECKING:
    from .read_only import ReadOnlyConnection, ReadOnlyPool
    from .runtime import Connection


class _PoolReadOnlyMixin:
    """Read-only view and read-only transaction helpers inherited by ``Pool``."""

    _native: _native._Pool

    if TYPE_CHECKING:
        def connection(self) -> AbstractAsyncContextManager[Connection]: ...

    def read_only(self) -> ReadOnlyPool:
        """A read-only view over this pool sharing its connections and
        lifecycle, refusing writes statically and at run time."""
        from .read_only import ReadOnlyPool

        return ReadOnlyPool._adopt(self._native.as_read_only())

    @asynccontextmanager
    async def read_only_transaction(
        self, *, isolation: IsolationLevel | None = None
    ) -> AsyncIterator[ReadOnlyTransaction]:
        """Open a ``READ ONLY`` transaction on a connection of its own, yielding
        a ``ReadOnlyTransaction`` that refuses writes statically and at run time."""
        async with self.connection() as connection:
            async with connection.read_only_transaction(isolation=isolation) as transaction:
                yield transaction

    @asynccontextmanager
    async def snapshot(self) -> AsyncIterator[ReadOnlyTransaction]:
        """Open a ``SERIALIZABLE, READ ONLY, DEFERRABLE`` snapshot transaction on
        a connection of its own, yielding a ``ReadOnlyTransaction``."""
        async with self.connection() as connection:
            async with connection.snapshot() as transaction:
                yield transaction


class _ConnectionReadOnlyMixin:
    """Read-only view and read-only transaction helpers inherited by ``Connection``."""

    _native: _native._Connection

    def read_only(self) -> ReadOnlyConnection:
        """A non-owning read-only view of this connection that refuses writes
        statically and at run time without closing this connection when dropped."""
        from .read_only import ReadOnlyConnection

        view = ReadOnlyConnection.__new__(ReadOnlyConnection)
        view._native = self._native.as_read_only()
        view._pool = None
        return view

    def read_only_transaction(
        self, *, isolation: IsolationLevel | None = None
    ) -> AbstractAsyncContextManager[ReadOnlyTransaction]:
        """Open a ``READ ONLY`` transaction on this connection, yielding a
        ``ReadOnlyTransaction`` that refuses writes statically and at run time."""
        return _read_only_scope(
            partial(self._native.begin, mode="read_only", isolation=isolation, read_only=True),
            cast("Connection", self),
        )

    def snapshot(self) -> AbstractAsyncContextManager[ReadOnlyTransaction]:
        """Open a ``SERIALIZABLE, READ ONLY, DEFERRABLE`` snapshot transaction on
        this connection, yielding a ``ReadOnlyTransaction``."""
        return _read_only_scope(
            partial(self._native.begin, mode="deferrable", isolation=None, read_only=True),
            cast("Connection", self),
        )
