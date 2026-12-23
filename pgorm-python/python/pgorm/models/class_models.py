"""Class-form model declarations: annotated subclasses of ``pgorm.Model``
typed for strict mypy through ``dataclass_transform``, lowered to the exact
same ``Model`` and ``Column`` declarations as the object form."""

from __future__ import annotations

import datetime
import inspect
import ipaddress
import sys
import types
import uuid
from collections.abc import Callable, Mapping, Sequence
from dataclasses import FrozenInstanceError, dataclass
from decimal import Decimal
from types import MappingProxyType, MethodType
from typing import (
    TYPE_CHECKING,
    Annotated,
    Any,
    ClassVar,
    Literal,
    Union,
    cast,
    get_args,
    get_origin,
)

from .. import _native as p
from ..personal_decl import (
    ClassifiedData,
    ColumnLink,
    PersonalData,
    Subject,
    _OfOption,
    _RetainFrom,
)
from ..scopes import Scope
from .columns import Column

if TYPE_CHECKING:
    from .._schema import ColumnType as DdlType
    from .active import ModelHooks
    from .model import CaseStyle, Model, UniqueKey

_UNSET: Any = object()

_SIMPLE_TYPE_KINDS: dict[type[Any], str] = {
    bool: "bool",
    int: "i64",
    float: "f64",
    str: "text",
    bytes: "bytes",
    Decimal: "decimal",
    uuid.UUID: "uuid",
    datetime.datetime: "datetime_utc",
    datetime.date: "date",
    datetime.time: "time",
    p.Interval: "interval",
    ipaddress.IPv4Network: "ipnetwork",
    ipaddress.IPv6Network: "ipnetwork",
    dict: "json",
}

_RANGE_TYPE_KINDS: dict[type[Any], str] = {
    int: "int8range",
    Decimal: "numrange",
    datetime.date: "daterange",
    datetime.datetime: "tstzrange",
}

_MULTIRANGE_TYPE_KINDS: dict[type[Any], str] = {
    int: "int8multirange",
    Decimal: "nummultirange",
    datetime.date: "datemultirange",
    datetime.datetime: "tstzmultirange",
}


class _Redacted:
    """Marker for ``Annotated[T, pgorm.redacted]`` on class-form models."""

    __slots__ = ()

    def __repr__(self) -> str:
        return "pgorm.redacted"


redacted = _Redacted()


class _Immutable:
    """Marker for ``Annotated[T, pgorm.immutable]`` on class-form models."""

    __slots__ = ()

    def __repr__(self) -> str:
        return "pgorm.immutable"


immutable = _Immutable()


@dataclass(frozen=True, slots=True)
class _FieldSpec:
    """Column options declared through ``pgorm.column(...)`` or ``pgorm.key(...)``
    on a class model field, either inside ``Annotated[...]`` or as the field's
    assignment value."""

    kind: str | p.TypeName | p.CreatedRange | p.CreatedMultirange | None = None
    name: str | None = None
    nullable: bool | None = None
    primary_key: bool = False
    array: bool | None = None
    default: bool = False
    generated: Literal["always", "by_default"] | None = None
    values: Sequence[str] | None = None
    column_type: DdlType | None = None
    default_value: Any = _UNSET
    default_expr: p.Expr | None = None
    generated_stored: p.Expr | None = None
    generated_virtual: p.Expr | None = None
    auto_increment: bool = False
    indexed: bool = False
    unique: bool = False
    comment: str | None = None
    without_overlaps: bool = False
    select_as: DdlType | None = None
    save_as: DdlType | None = None
    select_with: Callable[[p.Expr], p.Expr] | None = None
    save_with: Callable[[p.Expr], p.Expr] | None = None
    save_array_with: Callable[[p.Expr], p.Expr] | None = None
    decode: Callable[[Any], Any] | None = None
    encode: Callable[[Any], Any] | None = None
    scope: type[Scope[Any]] | None = None
    subject: type[Subject[Any]] | None = None
    personal: PersonalData | None = None
    classified: ClassifiedData | None = None
    of: str | ColumnLink | None = None
    retain_from: bool = False
    personal_label: str | None = None
    redacted: bool = False
    immutable: bool = False


def _resolve_column_name(name: str | None, column_name: str | None) -> str | None:
    if name is not None and column_name is not None:
        raise p.ConstructionError(
            "pass either name or column to override a field's SQL column name, not both"
        )
    resolved = column_name if name is None else name
    if resolved is not None and type(resolved) is not str:
        raise TypeError("a column's SQL name is a str")
    return resolved


def column(
    kind: str | p.TypeName | p.CreatedRange | p.CreatedMultirange | None = None,
    *,
    name: str | None = None,
    column: str | None = None,
    nullable: bool | None = None,
    primary_key: bool = False,
    array: bool | None = None,
    default: bool = False,
    generated: Literal["always", "by_default"] | None = None,
    values: Sequence[str] | None = None,
    column_type: DdlType | None = None,
    default_value: Any = _UNSET,
    default_expr: p.Expr | None = None,
    generated_stored: p.Expr | None = None,
    generated_virtual: p.Expr | None = None,
    auto_increment: bool = False,
    indexed: bool = False,
    unique: bool = False,
    comment: str | None = None,
    without_overlaps: bool = False,
    select_as: DdlType | None = None,
    save_as: DdlType | None = None,
    select_with: Callable[[p.Expr], p.Expr] | None = None,
    save_with: Callable[[p.Expr], p.Expr] | None = None,
    save_array_with: Callable[[p.Expr], p.Expr] | None = None,
    decode: Callable[[Any], Any] | None = None,
    encode: Callable[[Any], Any] | None = None,
    scope: type[Scope[Any]] | None = None,
    subject: type[Subject[Any]] | None = None,
    personal: PersonalData | None = None,
    classified: ClassifiedData | None = None,
    of: str | ColumnLink | None = None,
    retain_from: bool = False,
    personal_label: str | None = None,
    redacted: bool = False,
    immutable: bool = False,
) -> Any:
    """Declare column options for a field on a ``pgorm.Model`` subclass,
    usable either in ``Annotated[T, pgorm.column(...)]`` or as
    ``field: T = pgorm.column(...)``."""
    if nullable is not None and type(nullable) is not bool:
        raise TypeError("a column's nullable is a bool")
    if array is not None and type(array) is not bool:
        raise TypeError("a column's array is a bool")
    if type(unique) is not bool:
        raise TypeError("a column's unique is a bool")
    if type(primary_key) is not bool:
        raise TypeError("a column's primary_key is a bool")
    if type(default) is not bool:
        raise TypeError("a column's default is a bool")
    if type(auto_increment) is not bool:
        raise TypeError("a column's auto_increment is a bool")
    if type(indexed) is not bool:
        raise TypeError("a column's indexed is a bool")
    if type(without_overlaps) is not bool:
        raise TypeError("a column's without_overlaps is a bool")
    if type(retain_from) is not bool:
        raise TypeError("a column's retain_from is a bool")
    if type(redacted) is not bool:
        raise TypeError("a column's redacted is a bool")
    if type(immutable) is not bool:
        raise TypeError("a column's immutable is a bool")
    resolved_name = _resolve_column_name(name, column)
    return _FieldSpec(
        kind=kind,
        name=resolved_name,
        nullable=nullable,
        primary_key=primary_key,
        array=array,
        default=default,
        generated=generated,
        values=values,
        column_type=column_type,
        default_value=default_value,
        default_expr=default_expr,
        generated_stored=generated_stored,
        generated_virtual=generated_virtual,
        auto_increment=auto_increment,
        indexed=indexed,
        unique=unique,
        comment=comment,
        without_overlaps=without_overlaps,
        select_as=select_as,
        save_as=save_as,
        select_with=select_with,
        save_with=save_with,
        save_array_with=save_array_with,
        decode=decode,
        encode=encode,
        scope=scope,
        subject=subject,
        personal=personal,
        classified=classified,
        of=of,
        retain_from=retain_from,
        personal_label=personal_label,
        redacted=redacted,
        immutable=immutable,
    )


def key(
    kind: str | p.TypeName | p.CreatedRange | p.CreatedMultirange | None = None,
    *,
    name: str | None = None,
    column: str | None = None,
    auto_increment: bool = False,
    generated: Literal["always", "by_default"] | None = None,
    default: bool = False,
    default_value: Any = _UNSET,
    default_expr: p.Expr | None = None,
    column_type: DdlType | None = None,
    without_overlaps: bool = False,
    comment: str | None = None,
    select_as: DdlType | None = None,
    save_as: DdlType | None = None,
    select_with: Callable[[p.Expr], p.Expr] | None = None,
    save_with: Callable[[p.Expr], p.Expr] | None = None,
    save_array_with: Callable[[p.Expr], p.Expr] | None = None,
    decode: Callable[[Any], Any] | None = None,
    encode: Callable[[Any], Any] | None = None,
    scope: type[Scope[Any]] | None = None,
    subject: type[Subject[Any]] | None = None,
    immutable: bool = False,
) -> Any:
    """Declare a primary-key field on a ``pgorm.Model`` subclass, usable
    either in ``Annotated[int, pgorm.key(auto_increment=True)]`` or as
    ``id: int = pgorm.key(auto_increment=True)``."""
    if type(immutable) is not bool:
        raise TypeError("a column's immutable is a bool")
    return _FieldSpec(
        kind=kind,
        name=_resolve_column_name(name, column),
        primary_key=True,
        auto_increment=auto_increment,
        generated=generated,
        default=default,
        default_value=default_value,
        default_expr=default_expr,
        column_type=column_type,
        without_overlaps=without_overlaps,
        comment=comment,
        select_as=select_as,
        save_as=save_as,
        select_with=select_with,
        save_with=save_with,
        save_array_with=save_array_with,
        decode=decode,
        encode=encode,
        scope=scope,
        subject=subject,
        immutable=immutable,
    )


def _scope_type_arg(cls: type[Any]) -> type[Any] | None:
    """The underlying Python value type ``T`` of a ``Scope[T]`` subclass."""
    for base in getattr(cls, "__orig_bases__", ()):
        origin = get_origin(base)
        if origin is Scope:
            args = get_args(base)
            if len(args) == 1 and isinstance(args[0], type):
                return args[0]
        elif isinstance(origin, type) and issubclass(origin, Scope):
            args = get_args(base)
            if len(args) == 1 and isinstance(args[0], type):
                return args[0]
            nested = _scope_type_arg(origin)
            if nested is not None:
                return nested
        elif isinstance(base, type) and issubclass(base, Scope) and base is not Scope:
            nested = _scope_type_arg(base)
            if nested is not None:
                return nested
    return None


def _unwrap_annotation(annotation: Any) -> tuple[Any, bool, list[Any]]:
    """Strip ``Annotated[...]`` and ``X | None`` / ``Optional[X]`` in any
    nesting order, returning ``(inner_type, is_optional, metadata_list)``."""
    nullable = False
    metadata: list[Any] = []
    current = annotation
    while True:
        origin = get_origin(current)
        if origin is Annotated:
            args = get_args(current)
            current = args[0]
            metadata.extend(args[1:])
            continue
        if origin is Union or origin is types.UnionType:
            args = get_args(current)
            non_none = [arg for arg in args if arg is not types.NoneType]
            if len(non_none) == len(args) - 1 and len(non_none) == 1:
                nullable = True
                current = non_none[0]
                continue
        break
    return current, nullable, metadata


# [spec:pgorm:req:python.personal-data-classes]
def _infer_type(
    field_name: str,
    inner: Any,
    *,
    explicit_kind: Any,
    explicit_array: bool | None,
) -> tuple[
    str | p.TypeName | p.CreatedRange | p.CreatedMultirange,
    bool,
    type[Scope[Any]] | None,
    type[Subject[Any]] | None,
]:
    """Infer ``(kind, array, scope, subject)`` from an unwrapped Python type annotation."""
    origin = get_origin(inner)
    args = get_args(inner)

    if origin is list or inner is list:
        if explicit_array is False:
            raise p.ConstructionError(
                f"field {field_name!r} is annotated as a list, which conflicts with array=False"
            )
        if inner is list or len(args) != 1:
            if explicit_kind is not None:
                return explicit_kind, True, None, None
            raise p.ConstructionError(
                f"field {field_name!r} annotated as bare `list` must specify an element type "
                "such as `list[str]`, or an explicit kind via pgorm.column(...)"
            )
        elem = args[0]
        elem_inner, _, _ = _unwrap_annotation(elem)
        elem_origin = get_origin(elem_inner)
        if elem_origin is list or elem_inner is list:
            raise p.ConstructionError(
                f"field {field_name!r} has nested list annotation; pgorm columns support 1D arrays"
            )
        if explicit_kind is not None:
            return explicit_kind, True, None, None
        elem_kind, _, elem_scope, elem_subject = _infer_type(
            field_name,
            elem_inner,
            explicit_kind=None,
            explicit_array=False,
        )
        return elem_kind, True, elem_scope, elem_subject

    array = False if explicit_array is None else explicit_array

    if origin in (dict, Mapping):
        kind: Any = "json" if explicit_kind is None else explicit_kind
        return kind, array, None, None

    if origin is p.Range:
        if explicit_kind is not None:
            return explicit_kind, array, None, None
        if len(args) == 1 and isinstance(args[0], type) and args[0] in _RANGE_TYPE_KINDS:
            return _RANGE_TYPE_KINDS[args[0]], array, None, None
        raise p.ConstructionError(
            f"field {field_name!r} has unsupported Range type {inner!r}: pass an explicit kind "
            "via pgorm.column(...)"
        )
    if origin is p.Multirange:
        if explicit_kind is not None:
            return explicit_kind, array, None, None
        if (
            len(args) == 1
            and isinstance(args[0], type)
            and args[0] in _MULTIRANGE_TYPE_KINDS
        ):
            return _MULTIRANGE_TYPE_KINDS[args[0]], array, None, None
        raise p.ConstructionError(
            f"field {field_name!r} has unsupported Multirange type {inner!r}: pass an explicit "
            "kind via pgorm.column(...)"
        )

    if isinstance(inner, type) and issubclass(inner, Scope):
        if inner is Scope:
            raise TypeError(
                "a scope is a subclass of Scope: class CompanyId(Scope[int])"
            )
        if explicit_kind is not None:
            return explicit_kind, array, inner, None
        py_type = _scope_type_arg(inner)
        if py_type is None:
            raise p.ConstructionError(
                f"scope `{inner.__name__}` on field {field_name!r} has no type argument: "
                f"declare `class {inner.__name__}(pgorm.Scope[int]): ...` or pass an explicit "
                "kind via pgorm.column(...)"
            )
        mapped = _SIMPLE_TYPE_KINDS.get(py_type)
        if mapped is None:
            raise p.ConstructionError(
                f"unsupported scope value type `{py_type.__name__}` on `{inner.__name__}`: "
                "pass an explicit kind via pgorm.column(...)"
            )
        return mapped, array, inner, None

    if isinstance(inner, type) and issubclass(inner, Subject):
        if inner is Subject:
            raise TypeError(
                "a subject is a subclass of Subject: class CustomerId(Subject[int])"
            )
        resolved_kind = inner._subject_kind if explicit_kind is None else explicit_kind
        return resolved_kind, array, None, inner

    if explicit_kind is not None:
        return explicit_kind, array, None, None

    if isinstance(inner, type) and inner in _SIMPLE_TYPE_KINDS:
        return _SIMPLE_TYPE_KINDS[inner], array, None, None

    raise p.ConstructionError(
        f"cannot infer a PostgreSQL column kind for field {field_name!r} from annotation "
        f"{inner!r}: pass an explicit kind via pgorm.column(...)"
    )


def _merge_specs(field_name: str, specs: list[_FieldSpec]) -> _FieldSpec:
    """Merge multiple ``_FieldSpec`` objects (e.g. from ``Annotated`` and ``=``),
    refusing conflicting values for the same option."""
    if not specs:
        return _FieldSpec()
    if len(specs) == 1:
        return specs[0]
    merged: dict[str, Any] = {}
    bool_or_fields = (
        "primary_key",
        "default",
        "auto_increment",
        "indexed",
        "unique",
        "without_overlaps",
        "retain_from",
        "redacted",
        "immutable",
    )
    for flag in bool_or_fields:
        merged[flag] = any(getattr(spec, flag) for spec in specs)

    for attr in (
        "kind",
        "name",
        "nullable",
        "array",
        "generated",
        "values",
        "column_type",
        "default_expr",
        "generated_stored",
        "generated_virtual",
        "comment",
        "select_as",
        "save_as",
        "select_with",
        "save_with",
        "save_array_with",
        "decode",
        "encode",
        "scope",
        "subject",
        "personal",
        "classified",
        "of",
        "personal_label",
    ):
        found = [getattr(spec, attr) for spec in specs if getattr(spec, attr) is not None]
        if len(found) > 1:
            raise p.ConstructionError(
                f"field {field_name!r} sets {attr!r} more than once"
            )
        merged[attr] = found[0] if found else None

    default_values = [
        spec.default_value for spec in specs if spec.default_value is not _UNSET
    ]
    if len(default_values) > 1:
        raise p.ConstructionError(
            f"field {field_name!r} sets 'default_value' more than once"
        )
    merged["default_value"] = default_values[0] if default_values else _UNSET
    return _FieldSpec(**merged)


def _caller_locals(cls: type[Any]) -> dict[str, Any]:
    """Collect enclosing frame locals when a class model is defined inside a
    function so ``from __future__ import annotations`` resolves local types."""
    merged: dict[str, Any] = {}
    frame: types.FrameType | None = sys._getframe(1)
    while frame is not None:
        mod_name = frame.f_globals.get("__name__", "")
        if mod_name not in (__name__, "pgorm.models.model"):
            if mod_name == cls.__module__:
                # Innermost frame wins; collect outer frames below it.
                for key_name, val in frame.f_locals.items():
                    merged.setdefault(key_name, val)
            break
        frame = frame.f_back
    return merged


def _resolve_hints(cls: type[Any]) -> dict[str, Any]:
    from .model import Model

    localns = _caller_locals(cls)
    resolved: dict[str, Any] = {}
    for base in reversed(cls.__mro__):
        if base is object or base is Model:
            continue
        module = sys.modules.get(base.__module__)
        base_globals = vars(module) if module is not None else {}
        base_locals = localns if base is cls else {}
        own = inspect.get_annotations(
            base, globals=base_globals, locals=base_locals, eval_str=True
        )
        resolved.update(own)
    return resolved


def _normalize_unique(
    unique: Sequence[str | Sequence[str] | UniqueKey],
    unique_keys: Sequence[UniqueKey],
    field_uniques: Sequence[str],
) -> list[UniqueKey]:
    if not isinstance(unique, (list, tuple)):
        raise TypeError(
            "a model's unique is a list or tuple of field tuples, field names, or unique key mappings"
        )
    if not isinstance(unique_keys, (list, tuple)):
        raise TypeError("a model's unique_keys are a list or tuple of keys")
    out: list[UniqueKey] = []
    for entry in unique:
        if isinstance(entry, Mapping):
            out.append(cast("UniqueKey", entry))
        elif type(entry) is str:
            out.append({"fields": (entry,)})
        elif isinstance(entry, (list, tuple)):
            out.append({"fields": tuple(entry)})
        else:
            raise TypeError(
                "each entry of unique is a tuple/list of field names, a field name, or a unique key mapping"
            )
    out.extend(unique_keys)
    for field_name in field_uniques:
        out.append({"fields": (field_name,)})
    return out


def _is_classvar(annotation: Any) -> bool:
    if annotation is ClassVar:
        return True
    origin = get_origin(annotation)
    return origin is ClassVar


def _make_init(
    cls_name: str,
    fields: tuple[str, ...],
    defaults: Mapping[str, Any],
) -> Callable[..., None]:
    """Build a frozen-model ``__init__`` with an exact ``inspect.Signature``."""
    params: list[inspect.Parameter] = [
        inspect.Parameter("self", inspect.Parameter.POSITIONAL_OR_KEYWORD)
    ]
    for field_name in fields:
        if field_name in defaults:
            params.append(
                inspect.Parameter(
                    field_name,
                    inspect.Parameter.POSITIONAL_OR_KEYWORD,
                    default=defaults[field_name],
                )
            )
        else:
            params.append(
                inspect.Parameter(
                    field_name,
                    inspect.Parameter.POSITIONAL_OR_KEYWORD,
                )
            )
    try:
        sig = inspect.Signature(params)
    except ValueError as error:
        raise TypeError(
            f"non-default field follows default field on {cls_name}"
        ) from error

    def __init__(self: Any, *args: Any, **kwargs: Any) -> None:
        bound = sig.bind(self, *args, **kwargs)
        bound.apply_defaults()
        for name in fields:
            object.__setattr__(self, name, bound.arguments[name])

    __init__.__name__ = "__init__"
    __init__.__qualname__ = f"{cls_name}.__init__"
    __init__.__signature__ = sig  # type: ignore[attr-defined]
    return __init__


def _row_setattr(self: Any, name: str, value: object) -> None:
    raise FrozenInstanceError(f"cannot assign to field {name!r}")


def _row_delattr(self: Any, name: str) -> None:
    raise FrozenInstanceError(f"cannot delete field {name!r}")


def _row_eq(self: Any, other: object) -> bool:
    if type(other) is not type(self):
        return cast(bool, NotImplemented)
    fields: tuple[str, ...] = getattr(type(self), "_fields")
    return all(bool(getattr(self, name) == getattr(other, name)) for name in fields)


def _row_hash(self: Any) -> int:
    fields: tuple[str, ...] = getattr(type(self), "_fields")
    return hash((type(self), *(getattr(self, name) for name in fields)))


def _row_repr(self: Any) -> str:
    model: Model[Any] = getattr(type(self), "_model")
    fields: tuple[str, ...] = getattr(type(self), "_fields")
    rendered: list[tuple[str, str | None, str]] = []
    for name in fields:
        col = model.columns[name]
        mask = (
            "redacted"
            if col.redacted
            else "personal"
            if col.personal is not None
            else "classified"
            if col.classified is not None
            else None
        )
        rendered.append((name, mask, "" if mask is not None else repr(getattr(self, name))))
    return p._format_record_text(type(self).__name__, rendered)


def build_class_model(
    cls: type[Any],
    *,
    table: str | p.Table | None,
    schema: str | None,
    unique: Sequence[str | Sequence[str] | UniqueKey],
    unique_keys: Sequence[UniqueKey],
    comment: str | None,
    rename_all: CaseStyle | None,
    hooks: ModelHooks | None,
    no_personal_data: bool,
    gated: bool,
) -> Model[Any]:
    """Parse ``cls``'s annotated fields into ``Column`` declarations, construct
    its underlying ``Model``, and attach frozen data-record methods to ``cls``."""
    from .model import Model

    hints = _resolve_hints(cls)
    own_dict = cls.__dict__

    for attr_name, attr_val in own_dict.items():
        if isinstance(attr_val, _FieldSpec) and attr_name not in hints:
            raise p.ConstructionError(
                f"field {attr_name!r} on {cls.__name__} has a column declaration without a type annotation"
            )
        if isinstance(attr_val, Column) and attr_name not in hints:
            raise TypeError(
                f"field {attr_name!r} on {cls.__name__} uses pgorm.Column; "
                "on a class model, annotate the field and use pgorm.column(...) or pgorm.key(...)"
            )

    columns: dict[str, Column[Any]] = {}
    field_uniques: list[str] = []
    field_defaults: dict[str, Any] = {}
    fields_order: list[str] = []
    to_remove: list[str] = []

    for field_name, annotation in hints.items():
        if _is_classvar(annotation):
            continue
        if field_name.startswith("_"):
            continue

        raw_default = own_dict.get(field_name, _UNSET)
        if isinstance(raw_default, Column):
            raise TypeError(
                f"field {field_name!r} on {cls.__name__} uses pgorm.Column; "
                "on a class model, use pgorm.column(...) or pgorm.key(...)"
            )

        inner, is_optional, metadata = _unwrap_annotation(annotation)

        specs: list[_FieldSpec] = []
        personal_metas: list[PersonalData] = []
        classified_metas: list[ClassifiedData] = []
        of_metas: list[ColumnLink] = []
        annotated_retain_from = False
        annotated_redacted = False
        annotated_immutable = False
        for meta in metadata:
            if isinstance(meta, _FieldSpec):
                specs.append(meta)
            elif isinstance(meta, PersonalData):
                personal_metas.append(meta)
            elif isinstance(meta, ClassifiedData):
                classified_metas.append(meta)
            elif isinstance(meta, _OfOption):
                of_metas.append(meta.link)
            elif isinstance(meta, _RetainFrom):
                annotated_retain_from = True
            elif isinstance(meta, _Redacted):
                annotated_redacted = True
            elif isinstance(meta, _Immutable):
                annotated_immutable = True
            elif isinstance(meta, ColumnLink):
                raise p.ConstructionError(
                    f"field {field_name!r} on {cls.__name__} places a column link directly in "
                    "Annotated; wrap it in pgorm.of(...)"
                )
            elif isinstance(meta, Column):
                raise TypeError(
                    f"field {field_name!r} on {cls.__name__} places pgorm.Column in Annotated; "
                    "use pgorm.column(...) or pgorm.key(...)"
                )

        has_py_default = False
        py_default: Any = _UNSET
        if isinstance(raw_default, _FieldSpec):
            specs.append(raw_default)
            to_remove.append(field_name)
        elif raw_default is not _UNSET:
            has_py_default = True
            py_default = raw_default
            to_remove.append(field_name)

        spec = _merge_specs(field_name, specs)

        if is_optional and spec.nullable is False:
            raise p.ConstructionError(
                f"field {field_name!r} is annotated as optional (| None), "
                "which conflicts with nullable=False"
            )
        nullable = is_optional if spec.nullable is None else spec.nullable

        inferred_redacted = False
        if get_origin(inner) is p.Redacted or inner is p.Redacted:
            inferred_redacted = True
            redacted_args = get_args(inner)
            if len(redacted_args) == 1:
                inner, inner_opt, inner_meta = _unwrap_annotation(redacted_args[0])
                if inner_opt:
                    nullable = True
                for meta in inner_meta:
                    if isinstance(meta, _FieldSpec):
                        specs.append(meta)
            elif spec.kind is None:
                raise p.ConstructionError(
                    f"field {field_name!r} annotated as bare `Redacted` must specify a value type "
                    "such as `Redacted[str]`, or an explicit kind via pgorm.column(...)"
                )

        inferred_kind, array, inferred_scope, inferred_subject = _infer_type(
            field_name,
            inner,
            explicit_kind=spec.kind,
            explicit_array=spec.array,
        )

        if inferred_scope is not None and spec.scope is not None and spec.scope is not inferred_scope:
            raise p.ConstructionError(
                f"field {field_name!r} is annotated as scope `{inferred_scope.__name__}`, "
                f"which conflicts with scope={spec.scope.__name__}"
            )
        scope = inferred_scope if inferred_scope is not None else spec.scope

        if (
            inferred_subject is not None
            and spec.subject is not None
            and spec.subject is not inferred_subject
        ):
            raise p.ConstructionError(
                f"field {field_name!r} is annotated as subject `{inferred_subject.__name__}`, "
                f"which conflicts with subject={spec.subject.__name__}"
            )
        subject = inferred_subject if inferred_subject is not None else spec.subject

        if len(personal_metas) > 1 or (personal_metas and spec.personal is not None):
            raise p.ConstructionError(
                f"field {field_name!r} sets a personal category more than once"
            )
        personal = personal_metas[0] if personal_metas else spec.personal

        if len(classified_metas) > 1 or (
            classified_metas and spec.classified is not None
        ):
            raise p.ConstructionError(
                f"field {field_name!r} sets a classified category more than once"
            )
        classified = classified_metas[0] if classified_metas else spec.classified

        if len(of_metas) > 1 or (of_metas and spec.of is not None):
            raise p.ConstructionError(
                f"field {field_name!r} sets 'of' more than once"
            )
        of_link: str | ColumnLink | None = of_metas[0] if of_metas else spec.of
        retain_from_flag = spec.retain_from or annotated_retain_from
        redacted_flag = spec.redacted or annotated_redacted or inferred_redacted
        immutable_flag = spec.immutable or annotated_immutable

        default_value = None if spec.default_value is _UNSET else spec.default_value
        if has_py_default:
            field_defaults[field_name] = py_default
            if py_default is not None and default_value is None and not spec.default and spec.default_expr is None:
                default_value = py_default

        col_decl = Column(
            inferred_kind,
            name=spec.name,
            nullable=nullable,
            primary_key=spec.primary_key,
            array=array,
            default=spec.default,
            generated=spec.generated,
            values=spec.values,
            column_type=spec.column_type,
            default_value=default_value,
            default_expr=spec.default_expr,
            generated_stored=spec.generated_stored,
            generated_virtual=spec.generated_virtual,
            auto_increment=spec.auto_increment,
            indexed=spec.indexed,
            comment=spec.comment,
            without_overlaps=spec.without_overlaps,
            select_as=spec.select_as,
            save_as=spec.save_as,
            select_with=spec.select_with,
            save_with=spec.save_with,
            save_array_with=spec.save_array_with,
            decode=spec.decode,
            encode=spec.encode,
            scope=scope,
            subject=subject,
            personal=personal,
            classified=classified,
            of=of_link,
            retain_from=retain_from_flag,
            personal_label=spec.personal_label,
            redacted=redacted_flag,
            immutable=immutable_flag,
        )
        columns[field_name] = col_decl
        fields_order.append(field_name)
        if spec.unique:
            field_uniques.append(field_name)

    resolved_table: str | p.Table = (
        p._renamed(cls.__name__, "snake_case") if table is None else table
    )
    all_unique_keys = _normalize_unique(unique, unique_keys, field_uniques)

    model = Model(
        resolved_table,
        columns,
        schema=schema,
        unique_keys=all_unique_keys,
        comment=comment,
        rename_all=rename_all,
        hooks=hooks,
        no_personal_data=no_personal_data,
        gated=gated,
    )
    object.__setattr__(model, "_class", cls)

    # Remove field-specifier / plain defaults from class namespace so class
    # attribute access doesn't leak raw `_FieldSpec` or shadow `_ModelProp`.
    for attr_name in to_remove:
        if attr_name in cls.__dict__:
            delattr(cls, attr_name)

    fields_tuple = tuple(fields_order)
    cls._model = model
    cls._fields = fields_tuple
    cls._field_defaults = MappingProxyType(field_defaults)

    if "__init__" not in own_dict:
        setattr(cls, "__init__", _make_init(cls.__name__, fields_tuple, field_defaults))
    if "__eq__" not in own_dict:
        setattr(cls, "__eq__", _row_eq)
    if "__hash__" not in own_dict:
        setattr(cls, "__hash__", _row_hash)
    if "__repr__" not in own_dict:
        setattr(cls, "__repr__", _row_repr)
    if "__setattr__" not in own_dict:
        setattr(cls, "__setattr__", _row_setattr)
    if "__delattr__" not in own_dict:
        setattr(cls, "__delattr__", _row_delattr)

    return model


class _ModelProp[R]:
    """Non-data descriptor exposing a ``Model`` attribute on both object-form
    instances and class-form ``Model`` subclasses without colliding with row
    fields of the same name."""

    __slots__ = ("_name", "_slot", "_getter")

    def __init__(
        self,
        name: str,
        slot: str | None = None,
        getter: Callable[[Model[Any]], R] | None = None,
    ) -> None:
        self._name = name
        self._slot = slot
        self._getter = getter

    def __get__(self, instance: Any, owner: Any = None) -> R:
        from .model import Model

        if instance is None:
            if owner is None or owner is Model:
                raise AttributeError(
                    f"{self._name!r} belongs to a declared Model or Model subclass"
                )
            target = owner._model
        elif type(instance) is Model:
            target = instance
        else:
            target = type(instance)._model
        if self._getter is not None:
            return self._getter(target)
        return cast(R, object.__getattribute__(target, cast(str, self._slot)))


class _ModelMethod:
    """Callable descriptor binding a ``Model`` method to an object-form
    instance or to a class-form subclass's underlying ``Model``."""

    __slots__ = ("_fn",)

    def __init__(self, fn: Callable[..., Any]) -> None:
        self._fn = fn

    def __get__(self, instance: Any, owner: Any = None) -> Any:
        from .model import Model

        if instance is None:
            if owner is None or owner is Model:
                return self._fn
            return MethodType(self._fn, owner._model)
        if type(instance) is Model:
            return MethodType(self._fn, instance)
        return MethodType(self._fn, type(instance)._model)

    def __call__(self, *args: Any, **kwargs: Any) -> Any:
        return self._fn(*args, **kwargs)


def row_mapping(model: Model[Any], values: Any) -> Any:
    """Convert a class-model row instance matching ``model`` into a field
    mapping, rejecting instances of other class models with ``TypeError``."""
    from .model import Model

    if isinstance(values, Mapping):
        return values
    owner_cls: type[Any] | None = object.__getattribute__(model, "_class")
    if owner_cls is not None and type(values) is owner_cls:
        fields: tuple[str, ...] = owner_cls._fields
        return {name: getattr(values, name) for name in fields}
    if (
        isinstance(values, Model)
        and not isinstance(values, type)
        and type(values) is not Model
    ):
        expected = owner_cls.__name__ if owner_cls is not None else model.table.name
        raise TypeError(
            f"expected a {expected} row or mapping of fields, not {type(values).__name__}"
        )
    return values
