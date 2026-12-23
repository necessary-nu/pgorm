"""A keyset cursor over a disjoint read."""

from __future__ import annotations

from dataclasses import dataclass, replace
from typing import TYPE_CHECKING, Any, Generic, TypeVar

from .. import _native as p
from .record import ReadDatabase

if TYPE_CHECKING:
    from .disjoint_query import DisjointQuery

T = TypeVar("T")

ROWS_MAX = 2**63 - 1


def rows_count(value: object, what: str) -> int:
    if type(value) is not int:
        raise TypeError(f"{what} is an int")
    if not 0 <= value <= ROWS_MAX:
        raise p.ConstructionError(f"{what} is a non-negative int within bigint")
    return value


@dataclass(frozen=True, eq=False, slots=True)
class DisjointCursor(Generic[T]):
    """A keyset cursor over a disjoint read, as pgorm's ``Cursor`` pages
    one: ordered by base fields, each base row one row of the read, so the
    order fields are the whole keyset. Every method returns a new cursor."""

    query: DisjointQuery[T]
    fields: tuple[str, ...]
    after_values: tuple[Any, ...] | None = None
    before_values: tuple[Any, ...] | None = None
    window: tuple[bool, int] | None = None
    descending: bool = False

    def _values(self, values: tuple[Any, ...]) -> list[Any]:
        if len(values) != len(self.fields):
            raise p.ConstructionError(
                f"a cursor boundary of {len(values)} values does not match "
                f"{len(self.fields)} order field(s)"
            )
        return self.query.owner._boundary(self.fields, values)

    def after(self, *values: Any) -> DisjointCursor[T]:
        return replace(self, after_values=tuple(self._values(values)))

    def before(self, *values: Any) -> DisjointCursor[T]:
        return replace(self, before_values=tuple(self._values(values)))

    def first(self, rows: int) -> DisjointCursor[T]:
        return replace(self, window=(False, rows_count(rows, "a window's rows")))

    def last(self, rows: int) -> DisjointCursor[T]:
        return replace(self, window=(True, rows_count(rows, "a window's rows")))

    def asc(self) -> DisjointCursor[T]:
        return replace(self, descending=False)

    def desc(self) -> DisjointCursor[T]:
        return replace(self, descending=True)

    def _statement(self) -> tuple[p.Select, bool]:
        return self.query.owner._native.cursor(
            self.query.select,
            self.query.owner._columns(self.fields),
            after=None if self.after_values is None else list(self.after_values),
            before=None if self.before_values is None else list(self.before_values),
            window=self.window,
            descending=self.descending,
        )

    def inspect(self) -> p.Compiled:
        return self.query.owner._native.inspect(self._statement()[0])

    async def all(self, db: ReadDatabase) -> list[T]:
        """The window's rows in the cursor's order: a ``last`` window is read
        backwards and returned forwards."""
        statement, reversed_ = self._statement()
        items = await self.query.owner._native.run(db, statement, "all")
        rows = [self.query.owner._row(item) for item in items]
        return rows[::-1] if reversed_ else rows

    def __bool__(self) -> bool:
        raise p.ConstructionError("disjoint cursors cannot be tested as Python booleans")
