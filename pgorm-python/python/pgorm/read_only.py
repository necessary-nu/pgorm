"""Read-only pools, connections and downgrade views over native PostgreSQL resources."""

from __future__ import annotations

from collections.abc import AsyncIterator, Awaitable, Callable
from contextlib import AbstractAsyncContextManager, asynccontextmanager
from functools import partial
from pathlib import Path
from typing import TYPE_CHECKING, Any, Literal, TypeVar, cast

from . import _native
from .copy import CopyOutStream, CopyRowStream
from .copy_rows import ReadRowCopies
from .pool_options import PoolHook, QueueMode, Recycle, TlsMode, _shape, _shared, _tls
from .raw_methods import ReadRawStatements
from .results import ReadQuery, Record, RowStream
from .transactions import (
    IsolationLevel,
    ReadOnlyTransaction,
    ReadOnlyTransactionMode,
    _read_only_scope,
    _with_read_only_retry,
)

if TYPE_CHECKING:
    from .runtime import PoolStatus

T = TypeVar("T")

_RETRIES_MAX = 2**32 - 1


def _ro_retries(retries: object) -> int:
    if type(retries) is not int:
        raise TypeError("retries is an int")
    if not 0 <= retries <= _RETRIES_MAX:
        raise _native.ConstructionError("retries is a non-negative int within u32")
    return retries


class ReadOnlyPool(ReadRowCopies, ReadRawStatements):
    """A pool whose sessions may only read.

    On PostgreSQL every session starts with ``-c default_transaction_read_only=on``;
    on native Turso the file opens read-only and ``:memory:`` is refused before
    anything opens. Every write operation is rejected statically by type checkers
    and raises ``TypeError`` at run time before sending SQL to the server.
    """

    def __init__(
        self,
        dsn: str | Path,
        *,
        tls: TlsMode | None = None,
        ca: str | bytes | None = None,
        cafile: str | Path | None = None,
        cert: str | bytes | None = None,
        certfile: str | Path | None = None,
        key: str | bytes | None = None,
        keyfile: str | Path | None = None,
        max_size: int = 10,
        connect_timeout: float | None = None,
        acquire_timeout: float = 30.0,
        wait_timeout: float | None = None,
        create_timeout: float | None = None,
        recycle_timeout: float | None = None,
        queue_mode: QueueMode = "fifo",
        statement_cache_size: int = 128,
        recycle: Recycle | None = None,
        recycle_sql: str | None = None,
        statement_cache_channel: str | None = None,
        tag: str | None = None,
        post_create: PoolHook | None = None,
        pre_recycle: PoolHook | None = None,
        post_recycle: PoolHook | None = None,
    ) -> None:
        if isinstance(dsn, Path):
            dsn = str(dsn.absolute())
        shared = _shared(dsn, recycle, recycle_sql, statement_cache_size, statement_cache_channel, connect_timeout)
        if tag is not None and not isinstance(tag, str):
            raise TypeError("tag is a str or None")
        shape = _shape(
            max_size, acquire_timeout, wait_timeout, create_timeout, recycle_timeout, queue_mode,
            post_create, pre_recycle, post_recycle,
        )
        try:
            self._native = _native._Pool(
                dsn,
                shape,
                tag=tag,
                read_only=True,
                **_tls(tls, ca, cafile, cert, certfile, key, keyfile),
                **shared,
            )
        except OverflowError as error:
            raise _native.ConstructionError(str(error)) from None

    @classmethod
    def _adopt(cls, native: _native._Pool) -> ReadOnlyPool:
        pool = cls.__new__(cls)
        pool._native = native
        return pool

    @property
    def closed(self) -> bool:
        return self._native.closed()

    @property
    def tag(self) -> str:
        return self._native.tag()

    def status(self) -> PoolStatus:
        from .runtime import PoolStatus

        return PoolStatus(*self._native.status())

    def clear_statement_caches(self) -> None:
        self._native.clear_statement_caches()

    async def acquire(self) -> ReadOnlyConnection:
        return ReadOnlyConnection(await self._native.acquire(), self)

    @asynccontextmanager
    async def connection(self) -> AsyncIterator[ReadOnlyConnection]:
        connection = await self.acquire()
        try:
            yield connection
        finally:
            await connection.close()

    async def ping(self) -> bool:
        async with self.connection() as connection:
            return await connection.ping()

    @asynccontextmanager
    async def transaction(
        self, *, mode: ReadOnlyTransactionMode = "default", isolation: IsolationLevel | None = None
    ) -> AsyncIterator[ReadOnlyTransaction]:
        async with self.connection() as connection:
            async with connection.transaction(mode=mode, isolation=isolation) as transaction:
                yield transaction

    @asynccontextmanager
    async def read_only_transaction(
        self, *, isolation: IsolationLevel | None = None
    ) -> AsyncIterator[ReadOnlyTransaction]:
        async with self.connection() as connection:
            async with connection.read_only_transaction(isolation=isolation) as transaction:
                yield transaction

    @asynccontextmanager
    async def snapshot(self) -> AsyncIterator[ReadOnlyTransaction]:
        async with self.connection() as connection:
            async with connection.snapshot() as transaction:
                yield transaction

    async def transaction_with_retry(
        self,
        work: Callable[[ReadOnlyTransaction], Awaitable[T]],
        *,
        retries: int,
        mode: ReadOnlyTransactionMode = "default",
        isolation: IsolationLevel | None = None,
    ) -> T:
        async with self.connection() as connection:
            return await connection.transaction_with_retry(
                work, retries=retries, mode=mode, isolation=isolation
            )

    async def query(self, query: ReadQuery) -> list[Record]:
        async with self.connection() as connection:
            return await connection.query(query)

    async def one(self, query: ReadQuery) -> Record:
        async with self.connection() as connection:
            return await connection.one(query)

    async def optional(self, query: ReadQuery) -> Record | None:
        async with self.connection() as connection:
            return await connection.optional(query)

    async def stream(self, query: ReadQuery) -> RowStream[Record]:
        connection = await self.acquire()
        try:
            native = await connection._native.stream(query)
        except BaseException:
            await connection.close()
            raise
        return RowStream(native, connection, release_connection=True)

    async def copy_out(self, statement: _native.CopyTo[Any]) -> CopyOutStream:
        connection = await self.acquire()
        try:
            native = await _native._copy_out(connection._native, statement)
        except BaseException:
            await connection.close()
            raise
        return CopyOutStream(native, connection)

    async def _copy_holder(self) -> tuple[_native._Connection, ReadOnlyConnection]:
        connection = await self.acquire()
        return connection._native, connection

    async def copy_out_rows(self, statement: _native.CopyTo[Literal["binary"]]) -> CopyRowStream:
        connection = await self.acquire()
        try:
            native = await _native._copy_out(connection._native, statement, True)
        except BaseException:
            await connection.close()
            raise
        return CopyRowStream(native, connection)

    async def close(self) -> None:
        await self._native.close()

    aclose = close

    async def __aenter__(self) -> ReadOnlyPool:
        try:
            await self.ping()
        except BaseException:
            await self.close()
            raise
        return self

    async def __aexit__(self, *exc: Any) -> None:
        await self.close()

    def __repr__(self) -> str:
        return f"ReadOnlyPool(closed={self.closed})"


class ReadOnlyConnection(ReadRowCopies, ReadRawStatements):
    """One checked-out read-only native connection, or a read-only view of a
    writable connection."""

    def __init__(self, native: _native._Connection, pool: ReadOnlyPool | None) -> None:
        if not isinstance(native, _native._Connection):
            raise TypeError("connections must be acquired from a pool")
        self._native = native
        self._pool = pool

    @property
    def closed(self) -> bool:
        return self._native.closed()

    def transaction(
        self, *, mode: ReadOnlyTransactionMode = "default", isolation: IsolationLevel | None = None
    ) -> AbstractAsyncContextManager[ReadOnlyTransaction]:
        if cast(object, mode) == "read_write":
            raise TypeError("a read-only connection cannot open a read_write transaction")
        return _read_only_scope(
            partial(self._native.begin, mode=mode, isolation=isolation, read_only=True),
            self,
        )

    def read_only_transaction(
        self, *, isolation: IsolationLevel | None = None
    ) -> AbstractAsyncContextManager[ReadOnlyTransaction]:
        return _read_only_scope(
            partial(self._native.begin, mode="read_only", isolation=isolation, read_only=True),
            self,
        )

    def snapshot(self) -> AbstractAsyncContextManager[ReadOnlyTransaction]:
        return _read_only_scope(
            partial(self._native.begin, mode="deferrable", isolation=None, read_only=True),
            self,
        )

    async def transaction_with_retry(
        self,
        work: Callable[[ReadOnlyTransaction], Awaitable[T]],
        *,
        retries: int,
        mode: ReadOnlyTransactionMode = "default",
        isolation: IsolationLevel | None = None,
    ) -> T:
        if cast(object, mode) == "read_write":
            raise TypeError("a read-only connection cannot open a read_write transaction")
        retrying = await self._native.begin_retrying(
            _ro_retries(retries), mode=mode, isolation=isolation, read_only=True
        )
        return await _with_read_only_retry(retrying, self, work)

    async def ping(self) -> bool:
        return await self._native.ping()

    async def query(self, query: ReadQuery) -> list[Record]:
        return await self._native.fetch(query, "all")

    async def one(self, query: ReadQuery) -> Record:
        return await self._native.fetch(query, "one")

    async def optional(self, query: ReadQuery) -> Record | None:
        return await self._native.fetch(query, "optional")

    async def stream(self, query: ReadQuery) -> RowStream[Record]:
        native = await self._native.stream(query)
        return RowStream(native, self, release_connection=False)

    async def copy_out(self, statement: _native.CopyTo[Any]) -> CopyOutStream:
        return CopyOutStream(await _native._copy_out(self._native, statement), None)

    async def _copy_holder(self) -> tuple[_native._Connection, None]:
        return self._native, None

    async def copy_out_rows(self, statement: _native.CopyTo[Literal["binary"]]) -> CopyRowStream:
        return CopyRowStream(await _native._copy_out(self._native, statement, True), None)

    async def close(self) -> None:
        if not self._native.close_now():
            await self._native.close()

    async def discard(self) -> None:
        await self._native.discard()

    aclose = close

    async def __aenter__(self) -> ReadOnlyConnection:
        if self.closed:
            raise _native.LifecycleError("the connection is closed")
        return self

    async def __aexit__(self, *exc: Any) -> None:
        await self.close()

    def __repr__(self) -> str:
        return f"ReadOnlyConnection(closed={self.closed})"


async def connect_read_only(dsn: str | Path, **options: Any) -> ReadOnlyPool:
    """Construct a read-only pool and validate its database connection before return."""
    pool = ReadOnlyPool(dsn, **options)
    return await pool.__aenter__()
