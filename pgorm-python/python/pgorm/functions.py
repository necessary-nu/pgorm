"""Typed PostgreSQL stored functions and ``SECURITY DEFINER`` doors.

Each descriptor validates its SQL identifiers, enforces ``reads`` vs ``writes``
access (defaulting to ``writes``) before any SQL reaches PostgreSQL, binds
scoped parameters from a ``ScopeContext``, scrubs ``Redacted`` arguments from
errors and metrics, and composes with ``db.batch(...)`` wire pipelining and
``QueryBudget``.
"""

from __future__ import annotations

from collections.abc import Mapping, Sequence
from dataclasses import dataclass
import re
from typing import Any, Literal

from . import _native as p
from .scopes import Context, Scope, _extract_context, scope_name

AccessMode = Literal["reads", "writes"]
ReturnMode = Literal["void", "scalar", "opt_scalar", "row", "opt_row", "rows"]

_ACCESS_MODES = frozenset(("reads", "writes"))
_RETURN_MODES = frozenset(("void", "scalar", "opt_scalar", "row", "opt_row", "rows"))
_CAST_RE = re.compile(r'^[A-Za-z_][A-Za-z0-9_.\[\] "]*$')


def _quote_ident(name: str, what: str) -> str:
    if type(name) is not str or not name:
        raise p.ConstructionError(f"a DB function {what} must be a non-empty identifier")
    if "\0" in name:
        raise p.ConstructionError(f"a DB function {what} cannot contain NUL")
    return '"' + name.replace('"', '""') + '"'


def _validate_cast(cast: str) -> str:
    if type(cast) is not str or not _CAST_RE.match(cast):
        raise p.ConstructionError(f"invalid PostgreSQL parameter cast: {cast!r}")
    return cast


def _scope_label(scope: type[Scope[Any]] | str | None) -> str | None:
    if scope is None:
        return None
    if type(scope) is str:
        if not scope:
            raise p.ConstructionError("a DB parameter scope name must be non-empty")
        return scope
    return scope_name(scope)


def _is_read_only_handle(db: object) -> bool:
    from .budget import (
        _ScopedBudgetReadOnlyConnection,
        _ScopedBudgetReadOnlyPool,
        _ScopedBudgetReadOnlyTransaction,
    )
    from .metrics import InstrumentedReadOnlyPool
    from .runtime import ReadOnlyConnection, ReadOnlyPool
    from .transactions import ReadOnlyTransaction

    return isinstance(
        db,
        (
            ReadOnlyPool,
            ReadOnlyConnection,
            ReadOnlyTransaction,
            InstrumentedReadOnlyPool,
            _ScopedBudgetReadOnlyPool,
            _ScopedBudgetReadOnlyConnection,
            _ScopedBudgetReadOnlyTransaction,
        ),
    )


# [spec:pgorm:req:db-fn.bindings]
@dataclass(frozen=True)
class DbParam:
    """One ordered parameter of a :class:`DbFunction`."""

    name: str
    cast: str | None = None
    scope: type[Scope[Any]] | str | None = None
    optional: bool = False
    redacted: bool = False

    def __post_init__(self) -> None:
        if type(self.name) is not str or not self.name:
            raise p.ConstructionError("DbParam name must be a non-empty string")
        if self.cast is not None:
            _validate_cast(self.cast)
        _scope_label(self.scope)
        if type(self.optional) is not bool:
            raise TypeError("DbParam optional must be a bool")
        if type(self.redacted) is not bool:
            raise TypeError("DbParam redacted must be a bool")

    @property
    def scope_name(self) -> str | None:
        return _scope_label(self.scope)


# [spec:pgorm:req:db-fn.bindings]
class DbFunctionCall:
    """A prepared call to a :class:`DbFunction`, ready to run or pass to ``db.batch(...)``."""

    __slots__ = ("statement", "access", "returns")

    def __init__(self, statement: p.RawSQL, access: AccessMode, returns: ReturnMode) -> None:
        self.statement = statement
        self.access = access
        self.returns = returns

    def inspect(self) -> p.Compiled:
        return self.statement.inspect()

    def _batch_mode(self) -> str:
        if self.returns in ("scalar", "row"):
            return "one"
        if self.returns in ("opt_scalar", "opt_row"):
            return "optional"
        if self.returns == "void":
            return "execute" if self.access == "writes" else "all"
        return "all"

    def _decode_batch(self, raw: Any) -> Any:
        if self.returns == "void":
            return None
        if self.returns == "scalar":
            return next(iter(raw.values()))
        if self.returns == "opt_scalar":
            return None if raw is None else next(iter(raw.values()))
        return raw

    async def run(self, db: Any) -> Any:
        if self.access == "writes" and _is_read_only_handle(db):
            raise TypeError(
                "read-only connection cannot execute a writes DB function"
            )
        if self.returns == "void":
            if self.access == "writes":
                await db.execute(self.statement)
            else:
                await db.query(self.statement)
            return None
        if self.returns == "scalar":
            row = await db.one(self.statement)
            return next(iter(row.values()))
        if self.returns == "opt_scalar":
            row = await db.optional(self.statement)
            return None if row is None else next(iter(row.values()))
        if self.returns == "row":
            return await db.one(self.statement)
        if self.returns == "opt_row":
            return await db.optional(self.statement)
        return await db.query(self.statement)

    def __bool__(self) -> bool:
        raise p.ConstructionError("DB function calls cannot be tested as Python booleans")


# [spec:pgorm:req:db-fn.bindings]
class DbFunction:
    """Typed descriptor for a PostgreSQL stored function or ``SECURITY DEFINER`` door."""

    __slots__ = ("name", "schema", "params", "access", "returns", "_qualified")

    def __init__(
        self,
        name: str,
        *,
        schema: str | None = None,
        params: Sequence[DbParam] = (),
        access: AccessMode = "writes",
        returns: ReturnMode = "void",
    ) -> None:
        quoted_name = _quote_ident(name, "name")
        if schema is not None:
            quoted_schema = _quote_ident(schema, "schema")
            qualified = f"{quoted_schema}.{quoted_name}"
        else:
            qualified = quoted_name
        if access not in _ACCESS_MODES:
            raise p.ConstructionError(f"DB function access must be 'reads' or 'writes', not {access!r}")
        if returns not in _RETURN_MODES:
            raise p.ConstructionError(
                "DB function returns must be one of 'void', 'scalar', 'opt_scalar', 'row', 'opt_row', 'rows'"
            )
        checked_params: list[DbParam] = []
        seen: set[str] = set()
        for param in params:
            if not isinstance(param, DbParam):
                raise TypeError("each parameter of db_function must be a DbParam")
            if param.name in seen:
                raise p.ConstructionError(f"duplicate parameter name {param.name!r}")
            seen.add(param.name)
            checked_params.append(param)
        self.name = name
        self.schema = schema
        self.params = tuple(checked_params)
        self.access: AccessMode = access
        self.returns: ReturnMode = returns
        self._qualified = qualified

    @property
    def is_scoped(self) -> bool:
        return any(param.scope_name is not None for param in self.params)

    @property
    def is_reads(self) -> bool:
        return self.access == "reads"

    def _bind_args(
        self,
        cx: Context | None,
        args: tuple[Any, ...],
        kwargs: Mapping[str, Any],
    ) -> DbFunctionCall:
        caller_params = [param for param in self.params if param.scope_name is None]
        if len(args) > len(caller_params):
            raise TypeError(
                f"{self.name}() takes {len(caller_params)} argument(s), got {len(args)}"
            )
        assigned: dict[str, Any] = {}
        for param, val in zip(caller_params, args):
            assigned[param.name] = val
        caller_names = {param.name for param in caller_params}
        for key, val in kwargs.items():
            if key not in caller_names:
                raise TypeError(f"{self.name}() got an unexpected keyword argument {key!r}")
            if key in assigned:
                raise TypeError(f"{self.name}() got multiple values for argument {key!r}")
            assigned[key] = val
        missing = [param.name for param in caller_params if param.name not in assigned]
        if missing:
            raise TypeError(f"{self.name}() missing required argument(s): {', '.join(missing)}")

        scope_map: dict[str, tuple[object, bool]] = {}
        if cx is not None:
            label, scopes, _ = _extract_context(cx)
            for s_name, s_val, is_every in scopes:
                if s_name in scope_map:
                    raise p.ConstructionError(f"context {label} holds scope {s_name} more than once")
                scope_map[s_name] = (s_val, is_every)

        placeholders: list[str] = []
        values: list[Any] = []
        for param in self.params:
            param_scope = param.scope_name
            if param_scope is not None:
                if param_scope not in scope_map:
                    raise p.ConstructionError(
                        f"DB function {self.name} requires scope {param_scope} in context"
                    )
                s_val, is_every = scope_map[param_scope]
                if is_every:
                    if not param.optional:
                        raise p.ConstructionError(
                            f"DB function {self.name} parameter {param.name!r} refuses Every({param_scope})"
                        )
                    raw_val: Any = None
                else:
                    raw_val = s_val
            else:
                raw_val = assigned[param.name]

            if raw_val is None:
                placeholders.append(f"NULL::{param.cast}" if param.cast else "NULL")
                continue

            if param.redacted and not isinstance(raw_val, p.Redacted):
                raw_val = p.Redacted(raw_val)
            values.append(raw_val)
            idx = len(values)
            placeholders.append(f"${idx}::{param.cast}" if param.cast else f"${idx}")

        call_sql = f"{self._qualified}({', '.join(placeholders)})"
        if self.returns in ("void", "scalar", "opt_scalar"):
            sql = f"SELECT {call_sql}"
        else:
            sql = f"SELECT * FROM {call_sql}"
        stmt = p._db_function_sql(sql, values, self.access == "reads")
        return DbFunctionCall(stmt, self.access, self.returns)

    def prepare(self, *args: Any, **kwargs: Any) -> DbFunctionCall:
        if self.is_scoped:
            raise p.ConstructionError(
                f"scoped DB function {self.name} requires prepare_for(cx, ...) or call_for(db, cx, ...)"
            )
        return self._bind_args(None, args, kwargs)

    def prepare_for(self, cx: Context, *args: Any, **kwargs: Any) -> DbFunctionCall:
        return self._bind_args(cx, args, kwargs)

    async def call(self, db: Any, *args: Any, **kwargs: Any) -> Any:
        return await self.prepare(*args, **kwargs).run(db)

    async def call_for(self, db: Any, cx: Context, *args: Any, **kwargs: Any) -> Any:
        return await self.prepare_for(cx, *args, **kwargs).run(db)

    def __bool__(self) -> bool:
        raise p.ConstructionError("DB function descriptors cannot be tested as Python booleans")


# [spec:pgorm:req:db-fn.bindings]
def db_function(
    name: str,
    *,
    schema: str | None = None,
    params: Sequence[DbParam] = (),
    access: AccessMode = "writes",
    returns: ReturnMode = "void",
) -> DbFunction:
    """Declare a typed PostgreSQL stored function or ``SECURITY DEFINER`` door."""
    return DbFunction(name, schema=schema, params=params, access=access, returns=returns)
