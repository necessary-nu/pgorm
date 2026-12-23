"""Owned Python query view used by generated concrete registration modules."""

from typing import Generic, TypeVar

from .. import _native as native_types
from .raw import RawQueryView

M = TypeVar("M")


class QueryView(Generic[M]):
    __slots__ = ("_query", "_model_class")

    def __init__(self, query: native_types.EntityQuery, model: type[M]):
        if query.entity_name != model._entity_name:  # type: ignore[attr-defined]
            raise TypeError(
                f"the query is {query.entity_name}'s, not {model._entity_name}'s"  # type: ignore[attr-defined]
            )
        self._query, self._model_class = query, model

    def where(self, predicate) -> "QueryView[M]":
        return QueryView(self._query.where(predicate), self._model_class)

    def order_by(self, *ordering) -> "QueryView[M]":
        return QueryView(self._query.order_by(*ordering), self._model_class)

    def limit(self, value=None) -> "QueryView[M]":
        return QueryView(self._query.limit(value), self._model_class)

    def offset(self, value=None) -> "QueryView[M]":
        return QueryView(self._query.offset(value), self._model_class)

    def inspect(self, *, terminal="all"):
        return self._query.inspect(terminal=terminal)

    async def all(self, connection) -> list[M]:
        return [self._model_class(row) for row in await self._query.all(connection)]

    async def one(self, connection) -> M:
        return self._model_class(await self._query.one(connection))

    async def optional(self, connection) -> M | None:
        row = await self._query.optional(connection)
        return None if row is None else self._model_class(row)

    def from_raw_sql(self, statement) -> "RawQueryView[M]":
        return RawQueryView(self._query.from_raw_sql(statement), self._model_class)

    def join(self, relation, *, kind=native_types.Join.Inner) -> "QueryView[M]":
        return QueryView(self._query.join(relation, kind=kind), self._model_class)

    def join_for(self, cx, relation, *, kind=native_types.Join.Inner) -> "QueryView[M]":
        return QueryView(self._query.join_for(cx, relation, kind=kind), self._model_class)

    def select(self, *columns):
        return self._query.select(*columns)

    async def count(self, connection) -> int:
        return await self._query.count(connection)

    async def stream(self, connection):
        return (await self._query.stream(connection))._decoding(self._model_class)

    def paginate(self, page_size):
        from .reads import PaginatorView

        return PaginatorView(self._query.paginate(page_size), self._model_class)

    def cursor(self, *columns):
        from .reads import CursorView

        return CursorView(self._query.cursor(*columns), self._model_class)

    def __bool__(self) -> bool:
        return bool(self._query)
