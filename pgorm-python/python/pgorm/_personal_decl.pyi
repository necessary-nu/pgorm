from typing import Any, Never

class _SubjectDef:
    def __init__(
        self, name: str, kind: Any, *, label: str | None = ..., layer: str | None = ...
    ) -> None: ...
    @property
    def name(self) -> str: ...
    @property
    def label(self) -> str: ...
    @property
    def layer(self) -> str: ...
    @property
    def key_type(self) -> str: ...

class _Level:
    def __init__(self, _native_only: Never, /) -> None: ...
    @property
    def scheme(self) -> str: ...
    @property
    def name(self) -> str: ...
    @property
    def label(self) -> str: ...
    @property
    def rank(self) -> int: ...

class _ClassificationDef:
    def __init__(self, name: str, levels: list[tuple[str, str | None]]) -> None: ...
    @property
    def name(self) -> str: ...
    def levels(self, /) -> list[_Level]: ...

class _Retain:
    def __init__(self, _native_only: Never, /) -> None: ...
    @staticmethod
    def choice(value: str, personal: bool) -> _Retain: ...
    @staticmethod
    def for_period(
        *,
        days: int | None = ...,
        months: int | None = ...,
        years: int | None = ...,
        from_: str | None = ...,
    ) -> _Retain: ...

class _Period:
    def __init__(
        self,
        *,
        days: int | None = ...,
        months: int | None = ...,
        years: int | None = ...,
    ) -> None: ...

class _Erase:
    def __init__(self, _native_only: Never, /) -> None: ...
    @staticmethod
    def choice(value: str) -> _Erase: ...
    @staticmethod
    def replace(value: Any) -> _Erase: ...

class _ColumnLink:
    def __init__(self, _native_only: Never, /) -> None: ...
    @staticmethod
    def column(name: str) -> _ColumnLink: ...
    @staticmethod
    def via(table: str, schema: str | None = ...) -> _ColumnLink: ...
    @staticmethod
    def any_of(links: list[_ColumnLink]) -> _ColumnLink: ...
    @staticmethod
    def all_of(columns: list[str]) -> _ColumnLink: ...

class _RecipientDef:
    def __init__(
        self,
        name: str,
        *,
        kind: str,
        countries: list[str],
        label: str | None = ...,
        facts: dict[str, str] | None = ...,
    ) -> None: ...
    @property
    def name(self) -> str: ...
    @property
    def label(self) -> str: ...

class _ActivityDef:
    def __init__(
        self,
        name: str,
        *,
        purposes: list[str],
        recipients: list[_RecipientDef],
        gate: str,
        automated_decisions: list[str],
        when_restricted: str = ...,
        processor: bool = ...,
        label: str | None = ...,
        facts: dict[str, str] | None = ...,
    ) -> None: ...
    @property
    def name(self) -> str: ...
    @property
    def label(self) -> str: ...

class _HoldDef:
    def __init__(
        self,
        name: str,
        *,
        label: str | None = ...,
        facts: dict[str, str] | None = ...,
    ) -> None: ...
    @property
    def name(self) -> str: ...
    @property
    def label(self) -> str: ...

class _CategoryDef:
    def __init__(self, _native_only: Never, /) -> None: ...
    @staticmethod
    def personal(
        name: str,
        *,
        activities: list[_ActivityDef],
        retain: _Retain,
        erase: _Erase,
        label: str | None = ...,
        hold: _HoldDef | None = ...,
        level: _Level | None = ...,
        source_choice: str | None = ...,
        source_third_party: str | None = ...,
        anon: str | None = ...,
        facts: dict[str, str] | None = ...,
    ) -> _CategoryDef: ...
    @staticmethod
    def classified(
        name: str,
        *,
        retain: _Retain,
        erase: _Erase,
        label: str | None = ...,
        level: _Level | None = ...,
        anon: str | None = ...,
    ) -> _CategoryDef: ...
    @property
    def name(self) -> str: ...
    @property
    def label(self) -> str: ...
    @property
    def is_personal(self) -> bool: ...
