"""Application-defined model metadata, lowered through native statement builders."""

from __future__ import annotations

from collections.abc import Callable, Mapping, Sequence
from dataclasses import FrozenInstanceError, dataclass, replace
from types import MappingProxyType
from typing import (
    TYPE_CHECKING,
    Any,
    ClassVar,
    Literal,
    Never,
    Required,
    TypeAlias,
    TypedDict,
    TypeVar,
    cast,
    dataclass_transform,
)

from .. import _native as p
from ..scopes import Context, Scope, held
from . import casts
from .class_models import (
    _ModelMethod,
    _ModelProp,
    build_class_model,
    column,
    key,
    row_mapping as _row_mapping,
)
from .columns import Column, ModelColumn

if TYPE_CHECKING:
    from ..raw import SelectorRaw
    from .active import ModelActive, ModelHooks
    from .graphs import Graph
    from .queries import ModelQuery
    from .record import ModelRecord
    from .relations import (
        ConditionType,
        Linked,
        OnCondition,
        ReferentialAction,
        Related,
        Relation,
    )
    from .writes import ModelDelete, ModelInsert, ModelInsertMany, ModelUpdate


# The case styles a model's rename_all renames its columns by, as Rust's
# entity derive spells them.
CaseStyle: TypeAlias = Literal[
    "camelCase",
    "PascalCase",
    "kebab-case",
    "snake_case",
    "SCREAMING_SNAKE_CASE",
    "SCREAMING-KEBAB-CASE",
    "lowercase",
    "UPPERCASE",
    "title_case",
    "mixed_case",
]

_S = TypeVar("_S", bound=Scope[Any])


# [spec:pgorm:req:bindings.model-unique-keys+2]
class UniqueKey(TypedDict, total=False):
    """A unique key of a model's table as it is declared: its fields in key
    order, the constraint's name, which PostgreSQL chooses when none is
    given, and whether nulls are equal under it."""

    fields: Required[str | Sequence[str]]
    name: str | None
    nulls_not_distinct: bool


# [spec:pgorm:req:bindings.model-unique-keys+2]
@dataclass(frozen=True, slots=True)
class _DeclaredKey:
    """A unique key a model declares, its fields checked against the
    model's."""

    name: str | None
    fields: tuple[str, ...]
    nulls_not_distinct: bool


_UNIQUE_OPTIONS = frozenset({"fields", "name", "nulls_not_distinct"})


# [spec:pgorm:req:bindings.model-unique-keys+2]
# [spec:pgorm:req:bindings.schema-from-model]
def _check_key(declarations: Mapping[str, Column[Any]], key: tuple[str, ...]) -> None:
    """Refuse a key the serial family or a period cannot be part of: a
    serial key is of one column, and a period is the key's last column and
    is preceded by another, as PostgreSQL requires of ``WITHOUT OVERLAPS``."""
    columns = [declarations[field] for field in key]
    if any(column.auto_increment for column in columns) and len(columns) != 1:
        raise p.ConstructionError(
            "auto_increment draws a one-column key from the serial family"
        )
    periods = [index for index, column in enumerate(columns) if column.without_overlaps]
    if periods and (periods != [len(columns) - 1] or len(columns) < 2):
        raise p.ConstructionError(
            "without_overlaps marks the last field of a key of two or more as its period"
        )


def _unique_key(key: object, declarations: Mapping[str, Column[Any]]) -> _DeclaredKey:
    """``key`` as the model whose fields are ``declarations`` declares it:
    refused as PostgreSQL or the Rust derive would refuse it, as the model is
    declared."""
    if not isinstance(key, Mapping):
        raise TypeError("a unique key is a mapping of its fields and options")
    unknown = sorted(str(option) for option in key if option not in _UNIQUE_OPTIONS)
    if unknown:
        raise TypeError(
            f"{unknown[0]!r} is no unique key option: a key takes fields, name and "
            "nulls_not_distinct"
        )
    given = key.get("fields", ())
    if isinstance(given, str):
        given = (given,)
    elif not isinstance(given, (list, tuple)):
        raise TypeError("a unique key's fields are a field or a list or tuple of them")
    fields: list[str] = []
    for field_name in given:
        if type(field_name) is not str:
            raise TypeError("a unique key's field is named by a string")
        if field_name not in declarations:
            raise p.ConstructionError(
                f"a unique key names {field_name!r}, which is no field of the model"
            )
        if field_name in fields:
            raise p.ConstructionError(
                f"a unique key names {field_name!r} twice, which PostgreSQL refuses"
            )
        fields.append(field_name)
    if not fields:
        raise p.ConstructionError("a unique key names at least one field")
    name = key.get("name")
    if name is not None:
        name = p._identifier(name)
    nulls_not_distinct = key.get("nulls_not_distinct", False)
    if type(nulls_not_distinct) is not bool:
        raise TypeError("a unique key's nulls_not_distinct is a bool")
    return _DeclaredKey(name, tuple(fields), nulls_not_distinct)


if TYPE_CHECKING:
    _model_method = classmethod
else:
    _model_method = _ModelMethod


@dataclass_transform(frozen_default=True, field_specifiers=(column, key))
class _ModelMeta(type):
    """Metaclass for ``Model``: enables ``dataclass_transform`` on class-form
    subclasses and lets ``isinstance(Customer, Model)`` recognise declared
    class models."""

    def __instancecheck__(cls, instance: object) -> bool:
        if cls is Model:
            if type(instance) is Model:
                return True
            if (
                isinstance(instance, type)
                and issubclass(instance, Model)
                and instance is not Model
            ):
                return getattr(instance, "_model", None) is not None
        return super().__instancecheck__(instance)


def unwrap_model(value: object) -> Model[Any] | None:
    """Return the underlying declared ``Model`` for either an object-form
    ``Model`` instance or a class-form ``Model`` subclass, or ``None`` for
    anything else (including row instances of a class model)."""
    if type(value) is Model:
        return value
    if (
        isinstance(value, type)
        and issubclass(value, Model)
        and value is not Model
    ):
        resolved = getattr(value, "_model", None)
        if type(resolved) is Model:
            return resolved
    return None


# [spec:pgorm:req:bindings.models+7]
# [spec:pgorm:req:bindings.model-unique-keys+2]
# [spec:pgorm:req:bindings.schema-from-model]
# [spec:pgorm:req:python.scopes]
class Model[S: Scope[Any] = Any](metaclass=_ModelMeta):
    """A table and its columns, declared either in object form
    (``Model("accounts", {...})``) or as a subclass of annotated fields
    (``class Customer(Model, table="customer"): ...``). ``S`` is the scopes
    its columns hold, ``Never`` for a model holding none: the forms taking no
    context are typed for ``Model[Never]`` alone, so a type checker refuses
    them on a scoped model as its builder does."""

    _model: ClassVar[Model[Any]]
    _fields: ClassVar[tuple[str, ...]]
    _field_defaults: ClassVar[Mapping[str, Any]]

    table: ClassVar[_ModelProp[p.Table]] = _ModelProp("table", "_table")
    columns: ClassVar[_ModelProp[Mapping[str, Column[Any]]]] = _ModelProp(
        "columns", "_columns"
    )
    primary_key: ClassVar[_ModelProp[tuple[str, ...]]] = _ModelProp(
        "primary_key", "_primary_key"
    )
    comment: ClassVar[_ModelProp[str | None]] = _ModelProp("comment", "_comment")
    no_personal_data: ClassVar[_ModelProp[bool]] = _ModelProp(
        "no_personal_data", "_no_personal_data"
    )
    gated: ClassVar[_ModelProp[bool]] = _ModelProp("gated", "_gated")
    qualifier: ClassVar[_ModelProp[str]] = _ModelProp(
        "qualifier", getter=lambda m: m.table.alias or m.table.name
    )
    scopes: ClassVar[_ModelProp[tuple[str, ...]]] = _ModelProp(
        "scopes",
        getter=lambda m: () if m._scopes is None else tuple(m._scopes.names),
    )
    _unique_keys: ClassVar[_ModelProp[tuple[_DeclaredKey, ...]]] = _ModelProp(
        "_unique_keys", "__unique_keys"
    )
    _hooks: ClassVar[_ModelProp[Mapping[str, Callable[..., Any]]]] = _ModelProp(
        "_hooks", "__hooks"
    )
    _scopes: ClassVar[_ModelProp[p._ModelScopes | None]] = _ModelProp(
        "_scopes", "__scopes"
    )
    _via_models: ClassVar[_ModelProp[tuple[Model[Any], ...]]] = _ModelProp(
        "_via_models", "__via_models"
    )
    _belongs_to: ClassVar[_ModelProp[list[Relation]]] = _ModelProp(
        "_belongs_to", "__belongs_to"
    )
    _gate_cache: ClassVar[_ModelProp[list[Any]]] = _ModelProp(
        "_gate_cache", "__gate_cache"
    )
    _masked_columns: ClassVar[_ModelProp[tuple[tuple[str, str], ...]]] = _ModelProp(
        "_masked_columns", "__masked_columns"
    )
    _immutable_columns: ClassVar[_ModelProp[tuple[str, ...]]] = _ModelProp(
        "_immutable_columns", "__immutable_columns"
    )
    _selections: ClassVar[_ModelProp[dict[tuple[str, ...], tuple[str, ...]]]] = (
        _ModelProp("_selections", "__selections")
    )

    def __init_subclass__(
        cls,
        *,
        table: str | p.Table | None = None,
        schema: str | None = None,
        unique: Sequence[str | Sequence[str] | UniqueKey] = (),
        unique_keys: Sequence[UniqueKey] = (),
        comment: str | None = None,
        rename_all: CaseStyle | None = None,
        hooks: ModelHooks | None = None,
        no_personal_data: bool = False,
        gated: bool = False,
    ) -> None:
        super().__init_subclass__()
        build_class_model(
            cls,
            table=table,
            schema=schema,
            unique=unique,
            unique_keys=unique_keys,
            comment=comment,
            rename_all=rename_all,
            hooks=hooks,
            no_personal_data=no_personal_data,
            gated=gated,
        )

    def __init__(
        self,
        table: str | p.Table,
        columns: Mapping[str, Column[S]],
        *,
        schema: str | None = None,
        unique_keys: Sequence[UniqueKey] = (),
        comment: str | None = None,
        rename_all: CaseStyle | None = None,
        hooks: ModelHooks | None = None,
        no_personal_data: bool = False,
        gated: bool = False,
    ) -> None:
        from .active import hooks_of

        if isinstance(table, p.Table):
            if schema is not None:
                raise p.ConstructionError(
                    "schema is already part of the supplied Table"
                )
            native = table
        else:
            native = p.Table(table, schema=schema)
        if not isinstance(columns, Mapping):
            raise TypeError("a model's columns are a mapping of fields to Columns")
        if not columns:
            raise p.ConstructionError("model columns require a non-empty mapping")
        if comment is not None and type(comment) is not str:
            raise TypeError("a model's comment is a string")
        if rename_all is not None and type(rename_all) is not str:
            raise TypeError("a model's rename_all is a case style's name")
        if type(no_personal_data) is not bool:
            raise TypeError("a model's no_personal_data is a bool")
        if type(gated) is not bool:
            raise TypeError("a model's gated is a bool")
        declarations = {}
        physical = set()
        for identity, col_decl in columns.items():
            identity = p._identifier(identity)
            if identity in declarations:
                raise p.ConstructionError("duplicate model field identity")
            if not isinstance(col_decl, Column):
                raise TypeError("each model field is a Column declaration")
            if col_decl.name is None:
                name = (
                    identity if rename_all is None else p._renamed(identity, rename_all)
                )
                col_decl = replace(col_decl, name=name)
            if col_decl.name in physical:
                raise p.ConstructionError(
                    "multiple model fields map to the same SQL column"
                )
            declarations[identity] = col_decl
            physical.add(col_decl.name)
        object.__setattr__(self, "_table", native)
        object.__setattr__(self, "_columns", MappingProxyType(declarations))
        object.__setattr__(self, "__selections", {})
        primary = tuple(
            name for name, col_decl in declarations.items() if col_decl.primary_key
        )
        _check_key(declarations, primary)
        object.__setattr__(self, "_primary_key", primary)
        object.__setattr__(self, "_comment", comment)
        object.__setattr__(self, "_no_personal_data", no_personal_data)
        object.__setattr__(self, "_gated", gated)
        if not isinstance(unique_keys, (list, tuple)):
            raise TypeError("a model's unique_keys are a list or tuple of keys")
        object.__setattr__(
            self,
            "__unique_keys",
            tuple(_unique_key(uk, declarations) for uk in unique_keys),
        )
        object.__setattr__(self, "__hooks", hooks_of(hooks))
        scoped = [
            (field_name, cast(str, col_decl.name), col_decl.scope.__name__)
            for field_name, col_decl in declarations.items()
            if col_decl.scope is not None
        ]
        object.__setattr__(
            self, "__scopes", p._ModelScopes(native.name, scoped) if scoped else None
        )
        via_models: list[Model[Any]] = []
        masked: list[tuple[str, str]] = []
        for col_decl in declarations.values():
            if col_decl._link is not None:
                for target in col_decl._link._via_models:
                    if target not in via_models:
                        via_models.append(target)
            mask = (
                "redacted"
                if col_decl.redacted
                else "personal"
                if col_decl.personal is not None
                else "classified"
                if col_decl.classified is not None
                else None
            )
            if mask is not None:
                masked.append((cast(str, col_decl.name), mask))
        object.__setattr__(self, "__via_models", tuple(via_models))
        object.__setattr__(self, "__belongs_to", [])
        object.__setattr__(self, "__gate_cache", [])
        object.__setattr__(self, "__masked_columns", tuple(masked))
        object.__setattr__(
            self,
            "__immutable_columns",
            tuple(
                cast(str, col_decl.name)
                for col_decl in declarations.values()
                if col_decl.immutable
            ),
        )
        object.__setattr__(self, "_class", None)
        p._model_table(self._described(), bool(via_models))

    def __setattr__(self, name: str, value: object) -> None:
        raise FrozenInstanceError(f"cannot assign to field {name!r}")

    def __delattr__(self, name: str) -> None:
        raise FrozenInstanceError(f"cannot delete field {name!r}")

    def __repr__(self) -> str:
        return (
            f"Model(table={self.table!r}, columns={self.columns!r}, "
            f"primary_key={self.primary_key!r})"
        )

    @_model_method
    def as_(self: type[Model[_S]], alias: str) -> Model[_S]:
        inst = cast(Model[_S], self)
        aliased: Model[_S] = Model(
            inst.table.as_(alias),
            inst.columns,
            comment=inst.comment,
            no_personal_data=inst.no_personal_data,
            gated=inst.gated,
        )
        object.__setattr__(aliased, "__unique_keys", inst._unique_keys)
        object.__setattr__(aliased, "__hooks", inst._hooks)
        object.__setattr__(aliased, "__belongs_to", inst._belongs_to)
        object.__setattr__(aliased, "_class", object.__getattribute__(inst, "_class"))
        return aliased

    # [spec:pgorm:req:bindings.personal-gates]
    @_model_method
    def _gate(self) -> p._ModelGate | None:
        """Runtime gate and purpose helper for this model, or None when it is
        neither gated nor holds any personal column."""
        if not self.gated and not any(
            col.personal is not None for col in self.columns.values()
        ):
            return None
        rel_count = len(self._belongs_to)
        if self._gate_cache and self._gate_cache[0] == rel_count:
            return cast(p._ModelGate | None, self._gate_cache[1])
        gate = p._ModelGate.of(
            self._described(),
            [rel._described() for rel in self._belongs_to],
            [
                (target._described(), [rel._described() for rel in target._belongs_to])
                for target in self._via_models
            ],
        )
        self._gate_cache[:] = [rel_count, gate]
        return gate

    # [spec:pgorm:req:python.scopes]
    # [spec:pgorm:req:bindings.personal-gates]
    @_model_method
    def _held(
        self,
        cx: p._ScopeContext | None,
        qualifier: str | None = None,
        *,
        join: bool = False,
    ) -> p.Condition | None:
        """The condition ``cx``'s scopes and activity gate put on a row of the
        model read under ``qualifier``, its own by default."""
        parts: list[p.Condition] = []
        if self._scopes is not None:
            pairs = self._scopes.condition(cx)
            if pairs:
                model: Model[Any] = (
                    cast(Model[Any], self)
                    if qualifier is None or qualifier == self.qualifier
                    else self.as_(qualifier)
                )
                parts.append(
                    p.Condition.all(
                        *(model.col(field_name).eq(value) for field_name, value in pairs)
                    )
                )
        gate = self._gate()
        if gate is not None:
            target_qualifier = self.qualifier if qualifier is None else qualifier
            gate_cond = (
                gate.join_condition(cx, target_qualifier)
                if join
                else gate.gate_condition(cx, target_qualifier)
            )
            if gate_cond is not None:
                parts.append(gate_cond)
        if not parts:
            return None
        return parts[0] if len(parts) == 1 else p.Condition.all(*parts)

    @_model_method
    def _query(self, cx: p._ScopeContext | None, fields: tuple[str, ...]) -> ModelQuery:
        from .clauses import Recipe
        from .queries import ModelQuery

        inst = cast(Model[Any], self)
        scoped = inst._held(cx)
        return ModelQuery(
            Recipe(
                inst,
                inst._selection(fields),
                wheres=() if scoped is None else (scoped,),
                cx=cx,
            )
        )

    @_model_method
    def _described(self) -> dict[str, Any]:
        """The model's table as the native table shape is described from:
        its columns, key, unique keys, comment, scopes, and personal options."""
        key_cols = [self.columns[field_name] for field_name in self.primary_key]
        return {
            "schema": self.table.schema,
            "table": self.table.name,
            "columns": [
                col_decl._described(self._sql(name), field_name=name)
                for name, col_decl in self.columns.items()
            ],
            "key": [self._sql(field_name) for field_name in self.primary_key],
            "auto_increment": any(col_decl.auto_increment for col_decl in key_cols),
            "without_overlaps": any(col_decl.without_overlaps for col_decl in key_cols),
            "unique_keys": [
                (
                    unique.name,
                    [self._sql(field_name) for field_name in unique.fields],
                    unique.nulls_not_distinct,
                )
                for unique in self._unique_keys
            ],
            "comment": self.comment,
            "no_personal_data": self.no_personal_data,
            "gated": self.gated,
            "scopes": [
                (col_decl.scope.__name__, self._sql(name))
                for name, col_decl in self.columns.items()
                if col_decl.scope is not None
            ],
            "via_targets": [
                (target.table.schema, target.table.name) for target in self._via_models
            ],
        }

    @_model_method
    def col(self, field: str) -> ModelColumn:
        return self._column(field, self.qualifier)

    @_model_method
    def _column(self, field: str, qualifier: str) -> ModelColumn:
        name = p._identifier(field)
        if name not in self.columns:
            raise p.ConstructionError(f"{self.table.name} has no field {name!r}")
        return ModelColumn(
            name, self.columns[name], p.col(self._sql(name), table=qualifier)
        )

    @_model_method
    def _sql(self, field: str) -> str:
        return cast(str, self.columns[field].name)

    @_model_method
    def _projected(
        self, field: str, col_expr: p.Expr, name: str | None = None
    ) -> p.Expr | p.Aliased:
        """``col_expr`` projected under ``name``, the field's own by default:
        as it is when that is its column's name, aliased otherwise, and cast
        to ``text``, or ``text[]`` for an array, when the field is read as its
        text."""
        name = field if name is None else name
        return casts.projected(self.columns[field], col_expr, name, self._sql(field))

    @_model_method
    def _selection(self, fields: tuple[str, ...]) -> tuple[str, ...]:
        try:
            known = self._selections.get(fields)
        except TypeError:
            known = None
        if known is not None:
            return known
        selected = tuple(self.columns) if not fields else fields
        names = tuple(self.col(name).field_name for name in selected)
        if len(set(names)) != len(names):
            raise p.ConstructionError("duplicate model output identity")
        self._selections[fields] = names
        return names

    @_model_method
    def select(self: type[Model[Never]], *fields: str) -> ModelQuery:
        return self._query(None, fields)

    @_model_method
    def select_for(self, cx: Context, *fields: str) -> ModelQuery:
        """``select`` under ``cx``, its scopes ANDed into the ``WHERE``."""
        return self._query(held(cx), fields)

    @_model_method
    def find(self: type[Model[Never]]) -> ModelQuery:
        return self._query(None, ())

    @_model_method
    def find_for(self, cx: Context) -> ModelQuery:
        """Rust's ``find_for``: every field of the rows ``cx``'s scopes hold."""
        return self._query(held(cx), ())

    @_model_method
    def find_by_statement(self, statement: p.RawSQL) -> SelectorRaw[ModelRecord]:
        """``statement``'s rows decoded into this model's records, as Rust's
        ``FromQueryResult::find_by_statement`` decodes them: each field read
        from the column of its SQL name and held to its declared kind. Raw
        SQL is outside scopes."""
        from ..raw import SelectorRaw

        return SelectorRaw(statement, cast(Model[Any], self))

    @_model_method
    def find_by_key(self: type[Model[Never]], values: Mapping[str, Any]) -> ModelQuery:
        """The row whose primary key ``values`` gives."""
        return self._query(None, ()).where(self.key(values))

    @_model_method
    def find_by_key_for(self, cx: Context, values: Mapping[str, Any]) -> ModelQuery:
        """Rust's ``find_by_id_for``: the row of the key, read only where
        ``cx``'s scopes hold it, so ``one`` finds no row outside them."""
        return self._query(held(cx), ()).where(self.key(values))

    @_model_method
    def key(self, values: Mapping[str, Any]) -> p.Condition:
        if not self.primary_key:
            raise p.ConstructionError("model has no declared primary key")
        if not isinstance(values, Mapping):
            raise TypeError("a key is a mapping of the key's fields")
        if set(values) != set(self.primary_key):
            raise p.ConstructionError(
                "key lookup requires every declared primary-key field and no others"
            )
        return p.Condition.all(
            *(self.col(name).eq(values[name]) for name in self.primary_key)
        )

    @_model_method
    def active(
        self: type[Model[_S]], values: Mapping[str, Any] | Model[Any] | None = None
    ) -> ModelActive[_S]:
        """The fields one record write sets, whose ``insert``, ``update`` and
        ``delete`` run the model's hooks around the write, as a Rust
        ``ActiveModel``'s do; on a scoped model ``insert_for``,
        ``update_for`` and ``delete_for``."""
        from .active import ModelActive

        inst = cast(Model[_S], self)
        mapped = {} if values is None else _row_mapping(inst, values)
        return ModelActive(inst, mapped)

    # [spec:pgorm:req:python.scopes]
    @_model_method
    def _filled(
        self, cx: p._ScopeContext | None, values: Mapping[str, Any]
    ) -> Mapping[str, Any]:
        """``values``, a row an insert under ``cx`` writes, with each scope
        column it leaves out set to the value ``cx`` holds, refused where it
        sets one to another value or leaves one out under every value."""
        if self._scopes is None:
            return values
        if not isinstance(values, Mapping):
            raise TypeError("a model write takes a mapping of the fields it sets")
        for name in values:
            self.col(name)
        fills = self._scopes.fill(
            cx, values, lambda field_name, value: self.columns[field_name]._value(value)
        )
        return {**values, **dict(fills)} if fills else values

    @_model_method
    def _insert(
        self, cx: p._ScopeContext | None, values: Mapping[str, Any] | Model[Any]
    ) -> ModelInsert:
        from .writes import ModelInsert, appended

        inst = cast(Model[Any], self)
        gate = inst._gate()
        if gate is not None:
            gate.check_context(cx)
        mapped = _row_mapping(inst, values)
        filled = inst._filled(cx, mapped)
        if gate is not None and cx is not None and cx.has_activity:
            gate.check_columns(cx, [inst._sql(name) for name in filled])
        statement, fields = appended(inst, None, None, [filled])
        return ModelInsert(inst, statement, cx=cx, fields=fields)

    @_model_method
    def _insert_many(
        self,
        cx: p._ScopeContext | None,
        rows: Sequence[Mapping[str, Any] | Model[Any]],
    ) -> ModelInsertMany:
        from .writes import ModelInsertMany, appended

        inst = cast(Model[Any], self)
        if not isinstance(rows, (list, tuple)):
            raise TypeError("insert_many takes a list or tuple of rows")
        inst._held(cx)
        gate = inst._gate()
        filled = [inst._filled(cx, _row_mapping(inst, row)) for row in rows]
        if gate is not None and cx is not None and cx.has_activity:
            for row in filled:
                gate.check_columns(cx, [inst._sql(name) for name in row])
        statement, fields = appended(inst, None, None, filled)
        return ModelInsertMany(inst, statement, cx=cx, fields=fields)

    @_model_method
    def insert(
        self: type[Model[Never]], values: Mapping[str, Any] | Model[Never]
    ) -> ModelInsert:
        """An INSERT of one row, Rust's ``Insert::one``."""
        return self._insert(None, values)

    @_model_method
    def insert_for(
        self, cx: Context, values: Mapping[str, Any] | Model[Any]
    ) -> ModelInsert:
        """Rust's ``Insert::one_for``: the row's scope columns filled from
        ``cx``, a row setting one to another value refused."""
        return self._insert(held(cx), values)

    @_model_method
    def insert_many(
        self: type[Model[Never]], rows: Sequence[Mapping[str, Any] | Model[Never]]
    ) -> ModelInsertMany:
        """An INSERT of rows that each set the same fields, Rust's
        ``Insert::many``; no rows writes nothing and sends nothing."""
        return self._insert_many(None, rows)

    @_model_method
    def insert_many_for(
        self, cx: Context, rows: Sequence[Mapping[str, Any] | Model[Any]]
    ) -> ModelInsertMany:
        """Rust's ``Insert::many_for``: each row's scope columns filled from
        ``cx``."""
        return self._insert_many(held(cx), rows)

    @_model_method
    def _update(
        self, cx: p._ScopeContext | None, values: Mapping[str, Any] | Model[Any]
    ) -> ModelUpdate:
        from .writes import updated

        inst = cast(Model[Any], self)
        mapped = _row_mapping(inst, values)
        gate = inst._gate()
        if gate is not None and cx is not None and cx.has_activity:
            gate.check_columns(cx, [inst._sql(name) for name in mapped])
        update = updated(inst, mapped, cx=cx)
        scoped = inst._held(cx)
        return update if scoped is None else update.where(scoped)

    @_model_method
    def update(
        self: type[Model[Never]], values: Mapping[str, Any] | Model[Never]
    ) -> ModelUpdate:
        return self._update(None, values)

    @_model_method
    def update_for(
        self, cx: Context, values: Mapping[str, Any] | Model[Any]
    ) -> ModelUpdate:
        """Rust's ``Update::many_for``: the rows ``cx``'s scopes hold, their
        condition the update's first. A scope column is never set."""
        return self._update(held(cx), values)

    @_model_method
    def _delete(self, cx: p._ScopeContext | None) -> ModelDelete:
        from .writes import ModelDelete

        inst = cast(Model[Any], self)
        delete = ModelDelete(inst, p.Delete(inst.table), cx=cx)
        scoped = inst._held(cx)
        return delete if scoped is None else delete.where(scoped)

    @_model_method
    def delete(self: type[Model[Never]]) -> ModelDelete:
        """A DELETE, which needs a ``where`` or ``all_rows()`` before it
        runs."""
        return self._delete(None)

    @_model_method
    def delete_for(self, cx: Context) -> ModelDelete:
        """Rust's ``Delete::many_for``: the rows ``cx``'s scopes hold, their
        condition the delete's first."""
        return self._delete(held(cx))

    @_model_method
    def belongs_to(
        self,
        target: ModelLike[Any],
        *,
        from_: str | Sequence[str],
        to: str | Sequence[str],
        on_delete: ReferentialAction | None = None,
        on_update: ReferentialAction | None = None,
        fk_name: str | None = None,
        on_condition: OnCondition | None = None,
        condition_type: ConditionType = "all",
    ) -> Relation:
        """A relation from this model's foreign key to the key of ``target``,
        whose actions and constraint name the table's foreign key takes when
        ``schema.from_model`` writes it. ``on_condition``, given the two ends
        as a join names them, adds a condition of its own, ANDed with the
        fields' equality, or ORed when ``condition_type`` is ``"any"``."""
        from .relations import Relation

        inst = cast(Model[Any], self)
        rel = Relation(
            "belongs_to",
            inst,
            target,
            from_,
            to,
            on_delete=on_delete,
            on_update=on_update,
            fk_name=fk_name,
            on_condition=on_condition,
            condition_type=condition_type,
        )
        if rel not in inst._belongs_to:
            inst._belongs_to.append(rel)
            inst._gate_cache.clear()
        return rel

    @_model_method
    def has_one(
        self,
        target: ModelLike[Any],
        *,
        from_: str | Sequence[str],
        to: str | Sequence[str],
        on_condition: OnCondition | None = None,
        condition_type: ConditionType = "all",
    ) -> Relation:
        """A relation from this model's key to at most one row of ``target``."""
        from .relations import Relation

        return Relation(
            "has_one",
            cast(Model[Any], self),
            target,
            from_,
            to,
            on_condition=on_condition,
            condition_type=condition_type,
        )

    @_model_method
    def has_many(
        self,
        target: ModelLike[Any],
        *,
        from_: str | Sequence[str],
        to: str | Sequence[str],
        on_condition: OnCondition | None = None,
        condition_type: ConditionType = "all",
    ) -> Relation:
        """A relation from this model's key to any number of rows of ``target``."""
        from .relations import Relation

        return Relation(
            "has_many",
            cast(Model[Any], self),
            target,
            from_,
            to,
            on_condition=on_condition,
            condition_type=condition_type,
        )

    @_model_method
    def related(self, relation: Relation, *, via: Relation) -> Related:
        """The path from this model through a junction, as a Rust ``Related``
        implementation with a ``via`` declares it: ``via`` from this model to
        the junction, then ``relation`` from the junction to the far end."""
        from .relations import Related

        return Related(cast(Model[Any], self), relation, via)

    @_model_method
    def linked(self, *relations: Relation) -> Linked:
        """A chain of relations from this model, each starting where the one
        before it ends, as a Rust ``Linked`` type lists them."""
        from .relations import Linked

        return Linked(cast(Model[Any], self), relations)

    @_model_method
    def _graph(self, cx: p._ScopeContext | None) -> Graph[Literal[False]]:
        from .graphs import Graph, State, Table

        inst = cast(Model[Any], self)
        scoped = inst._held(cx)
        return Graph(
            State(
                (Table(inst, inst.qualifier, "root", False),),
                wheres=() if scoped is None else (scoped,),
                cx=cx,
            )
        )

    @_model_method
    def graph(self: type[Model[Never]]) -> Graph[Literal[False]]:
        """A graph rooted at this model, decoding its records alone until a
        slot is joined."""
        return self._graph(None)

    @_model_method
    def graph_for(self, cx: Context) -> Graph[Literal[False]]:
        """Rust's ``graph_for``: a graph under ``cx``, its root's scopes in
        the ``WHERE`` and each slot's and hop's in its join's ``ON``."""
        return self._graph(held(cx))

    @_model_method
    def describe(self) -> dict[str, Any]:
        """The declaration as data: the table, its primary key and unique
        keys, and each field's column with every option it was declared
        with, its kind spelled as a decoded column's is compared: ``i64``,
        ``text[]``, ``enum "app"."mood"``."""
        return {
            "schema": self.table.schema,
            "table": self.table.name,
            "alias": self.table.alias,
            "primary_key": list(self.primary_key),
            "unique_keys": [
                {
                    "name": uk.name,
                    "fields": list(uk.fields),
                    "nulls_not_distinct": uk.nulls_not_distinct,
                }
                for uk in self._unique_keys
            ],
            "hooks": list(self._hooks),
            "fields": {
                name: {
                    "column": col_decl.name,
                    "kind": col_decl._null._kind_key(),
                    "nullable": col_decl.nullable,
                    "primary_key": col_decl.primary_key,
                    "default": col_decl.default,
                    "generated": col_decl.generated,
                    "values": None if col_decl.values is None else list(col_decl.values),
                }
                for name, col_decl in self.columns.items()
            },
        }


type ModelLike[S: Scope[Any] = Any] = Model[S] | type[Model[S]]
