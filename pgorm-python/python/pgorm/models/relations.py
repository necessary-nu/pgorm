"""Relations between models: fields of one model's table equal to fields of
another's, which a query joins by, a graph decodes along, and ``find`` and
``load`` read the far end of; and the paths of more than one relation, a
junction's (``Related``) and a chain's (``Linked``)."""

from __future__ import annotations

import json
from collections.abc import Callable, Hashable, Mapping, Sequence
from dataclasses import dataclass, replace
from typing import TYPE_CHECKING, Any, Literal, TypeAlias, cast

from .. import _native as p
from ..scopes import Context, held
from .batch import (
    SOURCE,
    _back,
    _free,
    _key_values,
    _keyed,
    _load,
    _scoped,
    _start_key,
    _wheres,
    attach_loaded,
    load_linked,
    validate_attach_attr,
)

if TYPE_CHECKING:
    from .model import Model, ModelLike
    from .clauses import Joined, Recipe
    from .queries import ModelQuery
    from .record import ModelRecord, ReadDatabase

KINDS = ("belongs_to", "has_one", "has_many")

# A foreign key's referential actions, as the schema builders spell them.
ACTIONS = ("no_action", "restrict", "cascade", "set_null", "set_default")

ReferentialAction = Literal["no_action", "restrict", "cascade", "set_null", "set_default"]


def _action(value: object, option: str) -> ReferentialAction | None:
    if value is None:
        return None
    if type(value) is not str or value not in ACTIONS:
        raise TypeError(f"a relation's {option} is one of {', '.join(ACTIONS)}")
    return cast(ReferentialAction, value)

ConditionType: TypeAlias = Literal["all", "any"]
OnCondition: TypeAlias = "Callable[[Model, Model], p.Expr | p.Condition]"

# The name a load joins its starting model back under, pgorm's loader's for
# the input entity; a find joins it under its own name unless that is taken.
SOURCE = "pgorm_loader_src"


def _fields(model: Model, names: object, side: str) -> tuple[str, ...]:
    listed = (names,) if isinstance(names, str) else names
    if not isinstance(listed, (list, tuple)) or not all(isinstance(name, str) for name in listed):
        raise TypeError(f"a relation's {side} is a field or a list of fields")
    if not listed:
        raise p.ConstructionError(f"a relation's {side} names at least one field")
    fields = tuple(model.col(name).field_name for name in listed)
    if len(set(fields)) != len(fields):
        raise p.ConstructionError(f"a relation's {side} names each field once")
    return fields


# [spec:pgorm:req:bindings.relations+3]
@dataclass(frozen=True, eq=False, slots=True, init=False)
class Relation:
    """A relation from one model to another: the fields of each that are
    equal in a related pair of rows, matched in order, and a condition of
    its own it adds, as pgorm's ``on_condition`` does. A ``belongs_to`` or
    ``has_one`` relation reads at most one row at its far end, a
    ``has_many`` any number. A ``belongs_to`` relation is the side holding
    the foreign key, whose actions and name it carries for the schema its
    model writes."""

    kind: Literal["belongs_to", "has_one", "has_many"]
    from_: Model
    to: Model
    from_fields: tuple[str, ...]
    to_fields: tuple[str, ...]
    on_delete: ReferentialAction | None
    on_update: ReferentialAction | None
    fk_name: str | None
    on_condition: OnCondition | None
    condition_type: ConditionType
    start: str | None

    def __init__(
        self,
        kind: Literal["belongs_to", "has_one", "has_many"],
        origin: ModelLike[Any],
        target: ModelLike[Any],
        from_: str | Sequence[str],
        to: str | Sequence[str],
        on_delete: ReferentialAction | None = None,
        on_update: ReferentialAction | None = None,
        fk_name: str | None = None,
        on_condition: OnCondition | None = None,
        condition_type: ConditionType = "all",
    ) -> None:
        from .model import unwrap_model

        if kind not in KINDS:
            raise TypeError("a relation is belongs_to, has_one or has_many")
        origin_model = unwrap_model(origin)
        target_model = unwrap_model(target)
        if origin_model is None or target_model is None:
            raise TypeError("a relation joins two models")
        origin = origin_model
        target = target_model
        if on_condition is not None and not callable(on_condition):
            raise TypeError(
                "a relation's on_condition is a function of the two ends, giving a condition"
            )
        if condition_type not in ("all", "any"):
            raise TypeError('a relation\'s condition_type is "all" or "any"')
        from_fields = _fields(origin, from_, "from_")
        to_fields = _fields(target, to, "to")
        if len(from_fields) != len(to_fields):
            raise p.ConstructionError("a relation pairs as many fields at each end")
        keyed = (_action(on_delete, "on_delete"), _action(on_update, "on_update"))
        if fk_name is not None:
            fk_name = p._identifier(fk_name)
        if kind != "belongs_to" and (keyed != (None, None) or fk_name is not None):
            raise TypeError(
                "a foreign key is the belongs_to side's: only it takes on_delete, on_update "
                "and fk_name"
            )
        for name, value in (
            ("kind", kind),
            ("from_", origin),
            ("to", target),
            ("from_fields", from_fields),
            ("to_fields", to_fields),
            ("on_delete", keyed[0]),
            ("on_update", keyed[1]),
            ("fk_name", fk_name),
            ("on_condition", on_condition),
            ("condition_type", condition_type),
            ("start", None),
        ):
            object.__setattr__(self, name, value)

    # [spec:pgorm:req:bindings.schema-from-model]
    def _described(self) -> dict[str, Any]:
        """The relation's foreign key as the native table shape takes it."""
        return {
            "schema": self.to.table.schema,
            "table": self.to.table.name,
            "from": [self.from_._sql(field) for field in self.from_fields],
            "to": [self.to._sql(field) for field in self.to_fields],
            "on_delete": self.on_delete,
            "on_update": self.on_update,
            "fk_name": self.fk_name,
        }

    @property
    def cardinality(self) -> Literal["one", "many"]:
        """Whether a row reads at most one row at the far end, or any number."""
        return "many" if self.kind == "has_many" else "one"

    def from_alias(self, alias: str) -> Relation:
        """The relation starting from the table a query or a graph reads
        under ``alias``, as pgorm's ``RelationDef::from_alias`` points it:
        how a path goes on from a second visit to one table."""
        moved = object.__new__(Relation)
        for name in (
            "kind",
            "from_",
            "to",
            "from_fields",
            "to_fields",
            "on_delete",
            "on_update",
            "fk_name",
            "on_condition",
            "condition_type",
        ):
            object.__setattr__(moved, name, getattr(self, name))
        object.__setattr__(moved, "start", p._identifier(alias))
        return moved

    def find(self, row: Mapping[str, Any]) -> ModelQuery:
        """The rows at the far end related to ``row``, a record of the model
        the relation starts at: none when one of its key fields is None. A
        relation with an ``on_condition`` joins the model it starts at back,
        so the condition reads both ends, keyed by its primary key, as
        pgorm's ``find_related`` does."""
        return self._find(None, row)

    def find_for(self, cx: Context, row: Mapping[str, Any]) -> ModelQuery:
        """Rust's ``find_related_for``: ``find`` under ``cx``, the far end's
        scopes in the ``WHERE`` and a table joined back held to its own in
        its join's ``ON``."""
        return self._find(held(cx), row)

    def _find(self, cx: p._ScopeContext | None, row: Mapping[str, Any]) -> ModelQuery:
        from .clauses import Recipe
        from .queries import ModelQuery

        to = self.to
        if self.on_condition is None:
            values = _key_values(self.from_fields, row)
            found = to._query(cx, ())
            if values is None:
                return found.where(p.Condition.any())
            return found.where(
                p.Condition.all(
                    *(to.col(field).eq(value) for field, value in zip(self.to_fields, values))
                )
            )
        start = _free(self.from_.qualifier, {to.qualifier})
        recipe = Recipe(
            to,
            to._selection(()),
            joins=(_scoped(cx, _back(self, start, to.qualifier, p.Join.Inner)),),
            wheres=_wheres(to._held(cx)),
            cx=cx,
        )
        return _keyed(ModelQuery(recipe), self.from_, start, _start_key(self.from_, self.from_fields), row)

    # [spec:pgorm:req:n-plus-one.per-parent-limit.bindings]
    async def load(
        self,
        db: ReadDatabase,
        rows: Sequence[Mapping[str, Any]],
        query: ModelQuery | None = None,
        *,
        limit_per_parent: int | None = None,
        offset_per_parent: int | None = None,
    ) -> list[Any]:
        """The far end of each of ``rows``, read in one query, with optional
        per-parent ``limit_per_parent`` / ``offset_per_parent`` slicing for
        ``has_many`` relations."""
        return await _load(
            db,
            rows,
            self,
            (),
            query,
            self.cardinality == "many",
            limit_per_parent=limit_per_parent,
            offset_per_parent=offset_per_parent,
        )

    # [spec:pgorm:req:n-plus-one.batch-primitives.bindings]
    # [spec:pgorm:req:n-plus-one.per-parent-limit.bindings]
    async def load_paired(
        self,
        db: ReadDatabase,
        rows: Sequence[Mapping[str, Any]],
        query: ModelQuery | None = None,
        *,
        limit_per_parent: int | None = None,
        offset_per_parent: int | None = None,
    ) -> list[tuple[Mapping[str, Any], Any]]:
        """Pair each input record in ``rows`` with its loaded related value(s)
        without mutating ``rows``."""
        loaded = await self.load(
            db,
            rows,
            query,
            limit_per_parent=limit_per_parent,
            offset_per_parent=offset_per_parent,
        )
        return list(zip(rows, loaded))

    # [spec:pgorm:req:n-plus-one.batch-primitives.bindings]
    # [spec:pgorm:req:n-plus-one.per-parent-limit.bindings]
    async def attach(
        self,
        db: ReadDatabase,
        rows: Sequence[Mapping[str, Any]],
        attr: str,
        query: ModelQuery | None = None,
        *,
        limit_per_parent: int | None = None,
        offset_per_parent: int | None = None,
    ) -> list[dict[str, Any]]:
        """Return shallow copies of ``rows`` with the loaded related value(s)
        attached under ``attr``, without mutating ``rows`` in place."""
        name = validate_attach_attr(attr)
        loaded = await self.load(
            db,
            rows,
            query,
            limit_per_parent=limit_per_parent,
            offset_per_parent=offset_per_parent,
        )
        return attach_loaded(rows, loaded, name)


# [spec:pgorm:req:bindings.related]
@dataclass(frozen=True, eq=False, slots=True, init=False)
class Related:
    """The path from one model to another through a junction table, as a
    Rust ``Related`` implementation with a ``via`` declares it: ``via`` from
    the model to the junction, then ``relation`` from the junction to the far
    end, which reaches at most one row from each junction row."""

    via: Relation
    relation: Relation

    def __init__(self, origin: ModelLike[Any], relation: Relation, via: Relation) -> None:
        from .model import unwrap_model

        resolved = unwrap_model(origin)
        if resolved is None:
            raise TypeError("a related path starts at a model")
        origin = resolved
        if not isinstance(relation, Relation) or not isinstance(via, Relation):
            raise TypeError("a related path is a Relation through a via Relation")
        if relation.start is not None or via.start is not None:
            raise p.ConstructionError("a related path's relations start from their own tables")
        if not same_table(via.from_, origin):
            raise p.ConstructionError(
                f"the via relation starts at {via.from_.table.name}, not {origin.table.name}"
            )
        if not same_table(relation.from_, via.to):
            raise p.ConstructionError(
                f"the relation starts at {relation.from_.table.name}, where the via relation "
                f"reaches {via.to.table.name}"
            )
        if relation.cardinality != "one":
            raise p.ConstructionError(
                "a junction's relation to the far end reaches one row, a belongs_to or a has_one"
            )
        object.__setattr__(self, "via", via)
        object.__setattr__(self, "relation", relation)

    @property
    def from_(self) -> Model:
        """The model the path starts at."""
        return self.via.from_

    @property
    def to(self) -> Model:
        """The model at its far end."""
        return self.relation.to

    @property
    def cardinality(self) -> Literal["many"]:
        return "many"

    def find(self, row: Mapping[str, Any]) -> ModelQuery:
        """The rows at the far end related to ``row`` through the junction:
        the far end's query joined to the junction and to the model the path
        starts at, keyed by that model's primary key, as pgorm's
        ``find_related`` writes it; none when one of the row's key fields is
        None."""
        return self._find(None, row)

    def find_for(self, cx: Context, row: Mapping[str, Any]) -> ModelQuery:
        """Rust's ``find_related_for``: ``find`` under ``cx``, the far end's
        scopes in the ``WHERE``, and the junction's and the starting model's
        in their joins' ``ON``."""
        return self._find(held(cx), row)

    def _find(self, cx: p._ScopeContext | None, row: Mapping[str, Any]) -> ModelQuery:
        from .clauses import Recipe
        from .queries import ModelQuery

        to = self.to
        junction = _free(self.relation.from_.qualifier, {to.qualifier})
        start = _free(self.from_.qualifier, {to.qualifier, junction})
        recipe = Recipe(
            to,
            to._selection(()),
            joins=(
                _scoped(cx, _back(self.relation, junction, to.qualifier, p.Join.Inner)),
                _scoped(cx, _back(self.via, start, junction, p.Join.Inner)),
            ),
            wheres=_wheres(to._held(cx)),
            cx=cx,
        )
        return _keyed(
            ModelQuery(recipe), self.from_, start, _start_key(self.from_, self.via.from_fields), row
        )

    # [spec:pgorm:req:n-plus-one.per-parent-limit.bindings]
    async def load(
        self,
        db: ReadDatabase,
        rows: Sequence[Mapping[str, Any]],
        query: ModelQuery | None = None,
        *,
        limit_per_parent: int | None = None,
        offset_per_parent: int | None = None,
    ) -> list[list[ModelRecord]]:
        """The far end of each of ``rows`` through the junction, read in one
        query, with optional per-parent slicing."""
        loaded: list[list[ModelRecord]] = await _load(
            db,
            rows,
            self.via,
            (self.relation,),
            query,
            True,
            limit_per_parent=limit_per_parent,
            offset_per_parent=offset_per_parent,
        )
        return loaded

    # [spec:pgorm:req:n-plus-one.batch-primitives.bindings]
    # [spec:pgorm:req:n-plus-one.per-parent-limit.bindings]
    async def load_paired(
        self,
        db: ReadDatabase,
        rows: Sequence[Mapping[str, Any]],
        query: ModelQuery | None = None,
        *,
        limit_per_parent: int | None = None,
        offset_per_parent: int | None = None,
    ) -> list[tuple[Mapping[str, Any], list[ModelRecord]]]:
        """Pair each input record in ``rows`` with its loaded junction targets."""
        loaded = await self.load(
            db,
            rows,
            query,
            limit_per_parent=limit_per_parent,
            offset_per_parent=offset_per_parent,
        )
        return list(zip(rows, loaded))

    # [spec:pgorm:req:n-plus-one.batch-primitives.bindings]
    # [spec:pgorm:req:n-plus-one.per-parent-limit.bindings]
    async def attach(
        self,
        db: ReadDatabase,
        rows: Sequence[Mapping[str, Any]],
        attr: str,
        query: ModelQuery | None = None,
        *,
        limit_per_parent: int | None = None,
        offset_per_parent: int | None = None,
    ) -> list[dict[str, Any]]:
        """Return shallow copies of ``rows`` with the loaded junction targets
        attached under ``attr``, without mutating ``rows`` in place."""
        name = validate_attach_attr(attr)
        loaded = await self.load(
            db,
            rows,
            query,
            limit_per_parent=limit_per_parent,
            offset_per_parent=offset_per_parent,
        )
        return attach_loaded(rows, loaded, name)


# [spec:pgorm:req:bindings.linked+1]
@dataclass(frozen=True, eq=False, slots=True, init=False)
class Linked:
    """A chain of relations from one model to another, each starting where
    the one before it ends, as a Rust ``Linked`` type lists them. A query
    along it joins every hop under an alias of its own, ``r0`` the last
    relation's start, ``r1`` the one before, as pgorm's ``find_linked``
    does, so a chain may pass through one table more than once."""

    relations: tuple[Relation, ...]

    def __init__(self, origin: ModelLike[Any], relations: Sequence[Relation]) -> None:
        from .model import unwrap_model

        resolved = unwrap_model(origin)
        if resolved is None:
            raise TypeError("a linked chain starts at a model")
        origin = resolved
        chain = tuple(relations)
        if not chain:
            raise p.ConstructionError("a linked chain has at least one relation")
        if not all(isinstance(relation, Relation) for relation in chain):
            raise TypeError("a linked chain is made of Relations")
        if any(relation.start is not None for relation in chain):
            raise p.ConstructionError("a linked chain's relations start from their own tables")
        if not same_table(chain[0].from_, origin):
            raise p.ConstructionError(
                f"the chain's first relation starts at {chain[0].from_.table.name}, "
                f"not {origin.table.name}"
            )
        for index, (before, after) in enumerate(zip(chain, chain[1:]), start=1):
            if not same_table(after.from_, before.to):
                raise p.ConstructionError(
                    f"relation {index} starts at {after.from_.table.name}, where the one "
                    f"before it reaches {before.to.table.name}"
                )
        object.__setattr__(self, "relations", chain)

    @property
    def from_(self) -> Model:
        return self.relations[0].from_

    @property
    def to(self) -> Model:
        return self.relations[-1].to

    def hop(self, index: int) -> Model:
        """The model a query along the chain reads at hop ``index``, under
        the alias pgorm's ``LinkedAlias::hop`` names it by: ``r0`` the last
        relation's start, counting back towards the chain's own."""
        if type(index) is not int:
            raise TypeError("a hop is its index")
        if not 0 <= index < len(self.relations):
            raise p.ConstructionError(f"the chain has no hop {index}")
        return self.relations[len(self.relations) - 1 - index].from_.as_(f"r{index}")

    def last_hop(self) -> Model:
        """The model the chain starts at, under the alias pgorm's
        ``last_hop_alias`` names: what a condition on the starting row names."""
        return self.hop(len(self.relations) - 1)

    def find_linked(self) -> ModelQuery:
        """Every row at the chain's far end that a chain of rows reaches, read
        along each hop by an INNER JOIN, as pgorm's ``Linked::find_linked``
        writes it."""
        return self._linked(None)

    def find_linked_for(self, cx: Context) -> ModelQuery:
        """Rust's ``find_linked_for``: ``find_linked`` under ``cx``, the far
        end's scopes in the ``WHERE`` and each hop's in its join's ``ON``."""
        return self._linked(held(cx))

    def _linked(self, cx: p._ScopeContext | None) -> ModelQuery:
        from .clauses import Recipe
        from .queries import ModelQuery

        to = self.to
        joins: list[Joined] = []
        right = to.qualifier
        for index, relation in enumerate(reversed(self.relations)):
            left = f"r{index}"
            joins.append(_scoped(cx, _back(relation, left, right, p.Join.Inner)))
            right = left
        return ModelQuery(
            Recipe(
                to,
                to._selection(()),
                joins=tuple(joins),
                wheres=_wheres(to._held(cx)),
                cx=cx,
            )
        )

    def find(self, row: Mapping[str, Any]) -> ModelQuery:
        """The rows at the far end the chain reaches from ``row``, a record of
        the model it starts at, keyed by that model's primary key, as pgorm's
        ``pgorm::Model::find_linked`` keys it: none when one of the row's key
        fields is None."""
        return self._found(self._linked(None), row)

    def find_for(self, cx: Context, row: Mapping[str, Any]) -> ModelQuery:
        """Rust's ``pgorm::Model::find_linked_for``: ``find`` under ``cx``,
        each table it reads held to its scopes."""
        return self._found(self._linked(held(cx)), row)

    def _found(self, linked: ModelQuery, row: Mapping[str, Any]) -> ModelQuery:
        first = self.relations[0]
        return _keyed(
            linked,
            first.from_,
            self.last_hop().qualifier,
            _start_key(first.from_, first.from_fields),
            row,
        )

    # [spec:pgorm:req:n-plus-one.batch-primitives.bindings]
    # [spec:pgorm:req:n-plus-one.per-parent-limit.bindings]
    async def load(
        self,
        db: ReadDatabase,
        rows: Sequence[Mapping[str, Any]],
        query: ModelQuery | None = None,
        *,
        limit_per_parent: int | None = None,
        offset_per_parent: int | None = None,
    ) -> list[list[ModelRecord]]:
        """The far end of each of ``rows`` along the linked chain, read in one
        batched query using pgorm's ``r0``, ``r1``, ... hop aliases."""
        return await load_linked(
            db,
            rows,
            self.relations,
            query,
            limit_per_parent=limit_per_parent,
            offset_per_parent=offset_per_parent,
        )

    # [spec:pgorm:req:n-plus-one.batch-primitives.bindings]
    # [spec:pgorm:req:n-plus-one.per-parent-limit.bindings]
    async def load_paired(
        self,
        db: ReadDatabase,
        rows: Sequence[Mapping[str, Any]],
        query: ModelQuery | None = None,
        *,
        limit_per_parent: int | None = None,
        offset_per_parent: int | None = None,
    ) -> list[tuple[Mapping[str, Any], list[ModelRecord]]]:
        """Pair each input record in ``rows`` with its loaded linked targets."""
        loaded = await self.load(
            db,
            rows,
            query,
            limit_per_parent=limit_per_parent,
            offset_per_parent=offset_per_parent,
        )
        return list(zip(rows, loaded))

    # [spec:pgorm:req:n-plus-one.batch-primitives.bindings]
    # [spec:pgorm:req:n-plus-one.per-parent-limit.bindings]
    async def attach(
        self,
        db: ReadDatabase,
        rows: Sequence[Mapping[str, Any]],
        attr: str,
        query: ModelQuery | None = None,
        *,
        limit_per_parent: int | None = None,
        offset_per_parent: int | None = None,
    ) -> list[dict[str, Any]]:
        """Return shallow copies of ``rows`` with the loaded linked targets
        attached under ``attr``, without mutating ``rows`` in place."""
        name = validate_attach_attr(attr)
        loaded = await self.load(
            db,
            rows,
            query,
            limit_per_parent=limit_per_parent,
            offset_per_parent=offset_per_parent,
        )
        return attach_loaded(rows, loaded, name)


def answering(model: Model, qualifier: str) -> Model:
    """``model`` answering to ``qualifier``: itself when that is its name,
    otherwise aliased to it."""
    return model if model.qualifier == qualifier else model.as_(qualifier)


def hashable(key: tuple[Any, ...]) -> Hashable:
    """A key two equal keys share, whatever containers its values are in."""
    return tuple(
        json.dumps(value, sort_keys=True, default=repr) if isinstance(value, (list, dict)) else value
        for value in key
    )


def same_table(left: Model, right: Model) -> bool:
    """Whether two models read one table, whatever each is aliased as."""
    return (left.table.name, left.table.schema) == (right.table.name, right.table.schema)


# [spec:pgorm:req:bindings.relations+3]
def joined_on(relation: Relation, left: str, right: str) -> p.Condition:
    """The condition joining ``relation`` between the tables answering to
    ``left`` and ``right``, as pgorm's ``join_condition`` writes it: each
    pair of its fields equal, the pairs ANDed, then its ``on_condition``
    given the two ends as they are named, the two composed by its
    ``condition_type``."""
    pairs = zip(relation.from_fields, relation.to_fields)
    parts: list[p.Expr | p.Condition] = [
        p.Condition.all(
            *(
                p.col(relation.from_._sql(origin), table=left)
                == p.col(relation.to._sql(target), table=right)
                for origin, target in pairs
            )
        )
    ]
    if relation.on_condition is not None:
        parts.append(
            condition_of(
                relation.on_condition(
                    answering(relation.from_, left), answering(relation.to, right)
                ),
                "a relation's on_condition",
            )
        )
    compose = p.Condition.any if relation.condition_type == "any" else p.Condition.all
    return compose(*parts)


def condition_of(value: object, what: str) -> p.Expr | p.Condition:
    if not isinstance(value, (p.Expr, p.Condition)):
        raise TypeError(f"{what} gives an expression or a Condition")
    return value
