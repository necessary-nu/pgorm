"""The raw-SQL methods a pool, a connection and a transaction share."""

from __future__ import annotations

from collections.abc import Sequence
from typing import TYPE_CHECKING, Any, cast

from . import _native

if TYPE_CHECKING:
    from .models.model import ModelLike
    from .runtime import Connection, Pool, ReadOnlyConnection, ReadOnlyPool
    from .transactions import ReadOnlyTransaction, Transaction


class ReadRawStatements:
    """``batch`` and ``verify``, shared by writable and read-only pools,
    connections and transactions."""

    # [spec:pgorm:req:n-plus-one.wire-pipeline.bindings]
    async def batch(self, operations: Sequence[Any]) -> list[Any]:
        """Execute ``operations`` over a single connection or transaction via
        pgorm's wire pipelining, returning results in submission order.

        Each entry may be a ``Select``, ``sql(...)`` / ``RawSQL``, ``ModelQuery``,
        or a ``(statement, mode)`` pair where ``mode`` is ``"all"``, ``"one"``,
        ``"optional"``, or ``"execute"``. On read-only handles any write
        statement or ``"execute"`` mode is refused with ``TypeError`` before
        any statement runs."""
        from .functions import DbFunctionCall
        from .models.queries import ModelQuery
        from .models.record import ModelRecord

        if not isinstance(operations, (list, tuple)):
            raise TypeError("batch takes a list or tuple of operations")
        compiled: list[tuple[Any, str]] = []
        decoders: list[Any] = []
        for entry in operations:
            if isinstance(entry, tuple) and len(entry) == 2:
                stmt, mode = entry
            else:
                stmt, mode = entry, "all"
            if type(mode) is not str:
                raise TypeError("batch operation mode must be a str")
            if isinstance(stmt, ModelQuery):
                compiled.append((stmt.statement, mode))
                decoders.append(("model", stmt.model, stmt.recipe.fields))
            elif isinstance(stmt, DbFunctionCall):
                compiled.append((stmt.statement, stmt._batch_mode()))
                decoders.append(("fn", stmt))
            else:
                compiled.append((stmt, mode))
                decoders.append(None)

        raw_results: list[Any] = await _native._batch_run(getattr(self, "_native"), compiled)
        out: list[Any] = []
        for item, decoder in zip(raw_results, decoders):
            if decoder is None:
                out.append(item)
            elif decoder[0] == "fn":
                out.append(decoder[1]._decode_batch(item))
            else:
                _, model, fields = decoder
                if isinstance(item, list):
                    out.append([ModelRecord(model, rec, fields) for rec in item])
                elif item is None:
                    out.append(None)
                else:
                    out.append(ModelRecord(model, item, fields))
        return out

    async def verify(self, statement: _native.RawSQL, model: ModelLike[Any]) -> None:
        """Check ``model`` against the result the server describes for
        ``statement``, without running it, as Rust's ``verify`` does: every
        field's column must be returned, of a type the field's kind reads,
        or ``DecodeError`` names the field. The statement's values are
        neither bound nor checked."""
        from .raw import verify

        await verify(
            cast(
                "Pool | Connection | Transaction | ReadOnlyPool | ReadOnlyConnection | ReadOnlyTransaction",
                self,
            ),
            statement,
            model,
        )


class RawStatements(ReadRawStatements):
    """``batch_execute`` and ``verify``, which a pool runs on a connection of
    its own, a connection on itself and a transaction inside itself, each
    through the native handle it holds."""

    async def batch_execute(self, script: str) -> None:
        """Run ``script``, statements separated by ``;`` with no parameters,
        as Rust's ``batch_execute`` does: sent as it is through the
        simple-query protocol, nothing prepared. It is for DDL and fixed
        scripts, never for values a user supplied."""
        await _native._batch_execute(getattr(self, "_native"), script)
