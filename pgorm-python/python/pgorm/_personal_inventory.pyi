from collections.abc import Awaitable
from os import PathLike
from typing import Any, Never

from ._models import _ScopeContext
from ._personal_decl import _HoldDef, _Period, _SubjectDef
from ._schema import MigrationFile

class PseudonymKey:
    def __init__(self, data: bytes) -> None: ...

class _Disclosure:
    def __init__(
        self,
        activity: str,
        recipient: str,
        categories: list[str],
        *,
        source: str | None = ...,
        authority: str | None = ...,
    ) -> None: ...

class _SubjectExport:
    def __init__(self, _native_only: Never, /) -> None: ...
    def to_json(self, /) -> str: ...

class _Inventory:
    def __init__(
        self,
        tables: list[Any],
        *,
        regimes: list[Any],
        context_label: str | None,
        context_scopes: list[str],
        functions: str | None,
        evidence_period: _Period | None,
        evidence_hold: _HoldDef | None,
        pgcrypto_schema: str | None = ...,
        restrictable: bool = ...,
        access_record: str | None = ...,
    ) -> None: ...
    @property
    def digest(self) -> str: ...
    @property
    def regimes(self) -> list[str]: ...
    @property
    def context_scopes(self) -> list[str]: ...
    def completeness(self, /) -> str: ...
    def verify(self, /, conn: Any) -> Awaitable[str]: ...
    def migration_file(self, /, name: str) -> MigrationFile: ...
    def anonymizer_file(self, /, name: str) -> MigrationFile: ...
    def access_record_file(self, /, name: str) -> MigrationFile: ...
    def check_frozen(self, /, directory: str | PathLike[str]) -> None: ...
    def check_frozen_anonymizer(self, /, directory: str | PathLike[str]) -> None: ...
    def check_frozen_access_record(self, /, directory: str | PathLike[str]) -> None: ...
    def export(
        self, /, conn: Any, subject_def: _SubjectDef, value: Any
    ) -> Awaitable[_SubjectExport]: ...
    def export_for(
        self, /, conn: Any, cx: _ScopeContext, subject_def: _SubjectDef, value: Any
    ) -> Awaitable[_SubjectExport]: ...
    def erase(
        self,
        /,
        conn: Any,
        subject_def: _SubjectDef,
        value: Any,
        key: PseudonymKey | None = ...,
    ) -> Awaitable[str]: ...
    def erase_for(
        self,
        /,
        conn: Any,
        cx: _ScopeContext,
        subject_def: _SubjectDef,
        value: Any,
        key: PseudonymKey | None = ...,
    ) -> Awaitable[str]: ...
    def sweep(
        self, /, conn: Any, batch: int, key: PseudonymKey | None = ...
    ) -> Awaitable[str]: ...
    def sweep_for(
        self,
        /,
        conn: Any,
        cx: _ScopeContext,
        batch: int,
        key: PseudonymKey | None = ...,
    ) -> Awaitable[str]: ...
    def opt_out(
        self,
        /,
        conn: Any,
        subject_def: _SubjectDef,
        value: Any,
        activity: str,
        statement: str | None = ...,
        by: str | None = ...,
    ) -> Awaitable[str]: ...
    def opt_out_for(
        self,
        /,
        conn: Any,
        cx: _ScopeContext,
        subject_def: _SubjectDef,
        value: Any,
        activity: str,
        statement: str | None = ...,
        by: str | None = ...,
    ) -> Awaitable[str]: ...
    def opt_in(
        self,
        /,
        conn: Any,
        subject_def: _SubjectDef,
        value: Any,
        activity: str,
        statement: str | None = ...,
        by: str | None = ...,
    ) -> Awaitable[str]: ...
    def opt_in_for(
        self,
        /,
        conn: Any,
        cx: _ScopeContext,
        subject_def: _SubjectDef,
        value: Any,
        activity: str,
        statement: str | None = ...,
        by: str | None = ...,
    ) -> Awaitable[str]: ...
    def restrict(
        self,
        /,
        conn: Any,
        subject_def: _SubjectDef,
        value: Any,
        statement: str | None = ...,
        by: str | None = ...,
    ) -> Awaitable[str]: ...
    def restrict_for(
        self,
        /,
        conn: Any,
        cx: _ScopeContext,
        subject_def: _SubjectDef,
        value: Any,
        statement: str | None = ...,
        by: str | None = ...,
    ) -> Awaitable[str]: ...
    def unrestrict(
        self,
        /,
        conn: Any,
        subject_def: _SubjectDef,
        value: Any,
        statement: str | None = ...,
        by: str | None = ...,
    ) -> Awaitable[str]: ...
    def unrestrict_for(
        self,
        /,
        conn: Any,
        cx: _ScopeContext,
        subject_def: _SubjectDef,
        value: Any,
        statement: str | None = ...,
        by: str | None = ...,
    ) -> Awaitable[str]: ...
    def disclose(
        self,
        /,
        conn: Any,
        subject_def: _SubjectDef,
        value: Any,
        disclosure: _Disclosure,
    ) -> Awaitable[str]: ...
    def disclose_for(
        self,
        /,
        conn: Any,
        cx: _ScopeContext,
        subject_def: _SubjectDef,
        value: Any,
        disclosure: _Disclosure,
    ) -> Awaitable[str]: ...
    def recipients(
        self, /, conn: Any, subject_def: _SubjectDef, value: Any
    ) -> Awaitable[str]: ...
    def recipients_for(
        self, /, conn: Any, cx: _ScopeContext, subject_def: _SubjectDef, value: Any
    ) -> Awaitable[str]: ...
    def export_scope(self, /, conn: Any, cx: _ScopeContext) -> Awaitable[str]: ...
    def dispose_scope(
        self, /, conn: Any, cx: _ScopeContext, key: PseudonymKey | None = ...
    ) -> Awaitable[str]: ...
    def processor_report(
        self, /, customers: list[tuple[str, str, str]]
    ) -> tuple[str, str]: ...
    def report(self, /) -> tuple[str, str]: ...
