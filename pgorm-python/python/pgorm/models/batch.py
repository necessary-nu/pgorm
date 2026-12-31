"""Batched lookup primitives: ``find_by_ids``, relation/linked loaders,
paired loaders, and non-mutating record attachment."""

from __future__ import annotations

from collections.abc import Hashable, Mapping, Sequence
from dataclasses import replace
from typing import TYPE_CHECKING, Any

from .. import _native as p
from .record import Source, decode_all

if TYPE_CHECKING:
    from .clauses import Joined, Recipe
    from .columns import Column
    from .model import Model, _DeclaredKey
    from .queries import ModelQuery
    from .record import ModelRecord, ReadDatabase
    from .relations import Relation

_UNIQUE_OPTIONS = frozenset({"fields", "name", "nulls_not_distinct"})


# [spec:pgorm:req:bindings.model-unique-keys+2]
# [spec:pgorm:req:bindings.schema-from-model]
def _check_key(declarations: Mapping[str, Column[Any]], key: tuple[str, ...]) -> None:
    """Refuse a key the serial family or a period cannot be part of."""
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
    from .model import _DeclaredKey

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

# The name a load joins its starting model back under, pgorm's loader's for
# the input entity; a find joins it under its own name unless that is taken.
SOURCE = "pgorm_loader_src"
LATERAL = "pgorm_lateral"


def _wheres(scoped: p.Condition | None) -> tuple[p.Condition, ...]:
    return () if scoped is None else (scoped,)


# [spec:pgorm:req:python.scopes]
def _scoped(cx: p._ScopeContext | None, join: Joined) -> Joined:
    """``join`` held to its table's scopes as ``cx`` holds them, ANDed into
    its ``ON``: refused where its table is scoped and ``cx`` is None."""
    scoped = join.model._held(cx, join.qualifier, join=True)
    if scoped is None:
        return join if cx is None else replace(join, cx=cx)
    return replace(join, on=p.Condition.all(join.on, scoped), cx=cx)


def _key_values(fields: tuple[str, ...], row: Mapping[str, Any]) -> tuple[Any, ...] | None:
    if not isinstance(row, Mapping):
        raise TypeError("a relation reads a record of the model it starts at")
    for field in fields:
        if field not in row:
            raise p.ConstructionError(f"the record has no {field}")
    values = tuple(row[field] for field in fields)
    return None if any(value is None for value in values) else values


def _free(qualifier: str, taken: set[str]) -> str:
    """``qualifier``, or ``SOURCE`` where a table the read has answers to it."""
    if qualifier not in taken:
        return qualifier
    if SOURCE in taken:
        raise p.ConstructionError(f"the read already has a table called {SOURCE!r}")
    return SOURCE


def _back(relation: Relation, left: str, right: str, kind: p.Join) -> Joined:
    """The relation's starting table joined under ``left`` from the table
    answering to ``right``, its far end."""
    from .clauses import Joined
    from .relations import joined_on

    model = relation.from_
    table = model.table if left == model.qualifier else model.table.as_(left)
    return Joined(model, table, left, joined_on(relation, left, right), kind)


def _start_key(model: Model[Any], fields: tuple[str, ...]) -> tuple[str, ...]:
    """The fields a find/linked load keys the starting row by: the model's
    primary key, or where it declares none, the fields its path starts from."""
    return model.primary_key or fields


def _keyed(
    query: ModelQuery,
    model: Model[Any],
    qualifier: str,
    fields: tuple[str, ...],
    row: Mapping[str, Any],
) -> ModelQuery:
    values = _key_values(fields, row)
    if values is None:
        return query.where(p.Condition.any())
    return query.where(
        p.Condition.all(
            *(model._column(field, qualifier).eq(value) for field, value in zip(fields, values))
        )
    )


def _among(
    model: Model[Any], qualifier: str, fields: tuple[str, ...], keys: list[tuple[Any, ...]]
) -> p.Expr:
    """``fields`` of ``model`` answering to ``qualifier`` among ``keys``."""
    columns = [model._column(field, qualifier) for field in fields]
    if len(columns) == 1:
        return columns[0].is_in([key[0] for key in keys])
    rows = [
        p.tuple_expr(*(column.declaration._value(value) for column, value in zip(columns, key)))
        for key in keys
    ]
    return p.tuple_expr(*columns).is_in(rows)


def _normalize_id(model: Model[Any], raw: Any) -> tuple[Any, ...]:
    pk = model.primary_key
    if len(pk) == 1:
        field = pk[0]
        if isinstance(raw, Mapping):
            if set(raw) != {field}:
                raise p.ConstructionError(
                    "find_by_ids key mapping requires every declared primary-key field and no others"
                )
            value = raw[field]
        else:
            value = raw
        if value is None:
            raise p.ConstructionError(f"primary key field {field!r} cannot be None")
        model.columns[field]._value(value)
        return (value,)

    if isinstance(raw, Mapping):
        if set(raw) != set(pk):
            raise p.ConstructionError(
                "find_by_ids key mapping requires every declared primary-key field and no others"
            )
        values = tuple(raw[field] for field in pk)
    elif isinstance(raw, (tuple, list)):
        if len(raw) != len(pk):
            raise p.ConstructionError(
                f"composite primary key expects {len(pk)} values, got {len(raw)}"
            )
        values = tuple(raw)
    else:
        raise TypeError("composite primary key lookup requires a mapping or sequence of key values")

    for field, value in zip(pk, values):
        if value is None:
            raise p.ConstructionError(f"primary key field {field!r} cannot be None")
        model.columns[field]._value(value)
    return values


# [spec:pgorm:req:n-plus-one.batch-primitives.bindings]
async def find_by_ids(
    model: Model[Any],
    cx: p._ScopeContext | None,
    db: ReadDatabase,
    ids: Sequence[Any],
    *,
    aligned: bool = False,
) -> list[Any]:
    """Batched primary-key lookup supporting unary/composite keys, empty-input
    short-circuit, scope enforcement, and optional input alignment."""
    from .relations import hashable

    if type(aligned) is not bool:
        raise TypeError("aligned must be a bool")
    if not isinstance(ids, (list, tuple)):
        raise TypeError("find_by_ids takes a list or tuple of keys")
    pk = model.primary_key
    if not pk:
        raise p.ConstructionError("model has no declared primary key")

    # Enforce scopes before short-circuiting empty inputs.
    base_query = model._query(cx, ())
    normalized = [_normalize_id(model, item) for item in ids]
    if not normalized:
        return []

    unique_map: dict[Hashable, tuple[Any, ...]] = {}
    for key in normalized:
        h = hashable(key)
        if h not in unique_map:
            unique_map[h] = key
    unique_keys = list(unique_map.values())

    if len(pk) == 1:
        pk_field = pk[0]
        col_decl = model.columns[pk_field]
        raw_values = [key[0] for key in unique_keys]
        if not col_decl.array:
            try:
                predicate = model.col(pk_field).eq(p.any_(raw_values))
            except (TypeError, p.ConstructionError):
                predicate = model.col(pk_field).is_in(raw_values)
        else:
            predicate = model.col(pk_field).is_in(raw_values)
    else:
        columns = [model.col(field) for field in pk]
        rows_expr = [
            p.tuple_expr(*(model.columns[field]._value(val) for field, val in zip(pk, key)))
            for key in unique_keys
        ]
        predicate = p.tuple_expr(*columns).is_in(rows_expr)

    rows = await base_query.where(predicate).all(db)
    if not aligned:
        return rows
    by_key = {hashable(tuple(row[field] for field in pk)): row for row in rows}
    return [by_key.get(hashable(key)) for key in normalized]


def _loader(
    recipe: Recipe, first: Relation, hops: tuple[Relation, ...], keys: list[tuple[Any, ...]]
) -> tuple[p.Select, tuple[Source, Source]]:
    from .clauses import Joined

    root = recipe.model
    joins: list[Joined] = list(recipe.joins)
    taken = {root.qualifier, *(join.qualifier for join in joins)}
    right = root.qualifier
    for relation in reversed(hops):
        left = relation.from_.qualifier
        if left in taken:
            left = "pgorm_loader_via"
        joins.append(_back(relation, left, right, p.Join.Left))
        taken.add(left)
        right = left
    if SOURCE in taken:
        raise p.ConstructionError(f"a loaded query cannot read a table called {SOURCE!r}")
    joins.append(_back(first, SOURCE, right, p.Join.Inner))
    origin = first.from_
    target_names = tuple(p._model_result_names("s0_", [root._sql(field) for field in recipe.fields]))
    source_names = tuple(
        p._model_result_names("s1_", [origin._sql(field) for field in first.from_fields])
    )
    projection = [
        *(
            root._projected(field, root.col(field), name)
            for field, name in zip(recipe.fields, target_names)
        ),
        *(
            origin._projected(field, origin._column(field, SOURCE), name)
            for field, name in zip(first.from_fields, source_names)
        ),
    ]
    query = p.Select(*projection).from_(root.table)
    for join in joins:
        query = query.join(join.table, join.on, kind=join.kind)
    for where in (*recipe.wheres, _among(origin, SOURCE, first.from_fields, keys)):
        query = query.where(where)
    if recipe.orders:
        query = query.order_by(*recipe.orders)
    query = query.limit(recipe.limit).offset(recipe.offset)
    return query, (
        Source(root, recipe.fields, target_names),
        Source(origin, first.from_fields, source_names),
    )


def _lateral_loader(
    recipe: Recipe,
    first: Relation,
    hops: tuple[Relation, ...],
    keys: list[tuple[Any, ...]],
    limit: int | None,
    offset: int | None,
) -> tuple[p.Select, tuple[Source, Source]]:
    """Correlated PostgreSQL ``INNER JOIN LATERAL`` loader matching Rust's
    ``build_lateral_statement``: deduplicates parent keys via ``DISTINCT ON``
    in ``pgorm_loader_src`` and places joins, correlation, ``ORDER BY``,
    ``LIMIT`` and ``OFFSET`` inside the ``LATERAL`` subquery."""
    from .clauses import Joined
    from .relations import joined_on

    root = recipe.model
    joins: list[Joined] = list(recipe.joins)
    taken = {root.qualifier, *(join.qualifier for join in joins)}
    right = root.qualifier
    for relation in reversed(hops):
        left = relation.from_.qualifier
        if left in taken:
            left = "pgorm_loader_via"
        joins.append(_scoped(recipe.cx, _back(relation, left, right, p.Join.Inner)))
        taken.add(left)
        right = left
    if SOURCE in taken:
        raise p.ConstructionError(f"a loaded query cannot read a table called {SOURCE!r}")
    if LATERAL in taken:
        raise p.ConstructionError(f"a loaded query cannot read a table called {LATERAL!r}")

    origin = first.from_
    target_names = tuple(p._model_result_names("s0_", [root._sql(field) for field in recipe.fields]))
    source_names = tuple(
        p._model_result_names("s1_", [origin._sql(field) for field in first.from_fields])
    )
    lateral_proj = [
        root._projected(field, root.col(field), name)
        for field, name in zip(recipe.fields, target_names)
    ]
    lateral_sub = p.Select(*lateral_proj).from_(root.table)
    for join in joins:
        lateral_sub = lateral_sub.join(join.table, join.on, kind=join.kind)
    for where in (*recipe.wheres, joined_on(first, SOURCE, right)):
        lateral_sub = lateral_sub.where(where)
    if recipe.orders:
        lateral_sub = lateral_sub.order_by(*recipe.orders)
    lateral_sub = lateral_sub.limit(limit).offset(offset)

    distinct_cols = [origin._column(field, origin.qualifier) for field in first.from_fields]
    src_sub = (
        p.Select()
        .distinct_on(*distinct_cols)
        .from_(origin.table)
        .where(_among(origin, origin.qualifier, first.from_fields, keys))
    )
    outer_proj = [
        *(p.col(name, table=LATERAL).as_(name) for name in target_names),
        *(
            origin._projected(field, origin._column(field, SOURCE), name)
            for field, name in zip(first.from_fields, source_names)
        ),
    ]
    outer = (
        p.Select(*outer_proj)
        .from_(src_sub.as_(SOURCE))
        .join(lateral_sub.as_(LATERAL), p.literal(True), kind=p.Join.Inner, lateral=True)
    )
    return outer, (
        Source(root, recipe.fields, target_names),
        Source(origin, first.from_fields, source_names),
    )


async def _load(
    db: ReadDatabase,
    rows: Sequence[Mapping[str, Any]],
    first: Relation,
    hops: tuple[Relation, ...],
    query: ModelQuery | None,
    many: bool,
    *,
    limit_per_parent: object = None,
    offset_per_parent: object = None,
) -> list[Any]:
    from .queries import ModelQuery
    from .relations import hashable, same_table

    if not isinstance(rows, (list, tuple)):
        raise TypeError("load takes a list or tuple of records")
    far = (hops[-1] if hops else first).to
    if query is None:
        query = far.find()
    elif not isinstance(query, ModelQuery):
        raise TypeError("load takes a query of the far end's model")
    elif not same_table(query.model, far):
        raise p.ConstructionError(
            f"load reads {far.table.name}, and the query reads {query.model.table.name}"
        )
    has_slice = query.recipe.limit is not None or query.recipe.offset is not None
    per_limit, per_offset = p._model_validate_per_parent(
        limit_per_parent, offset_per_parent, has_slice, many
    )
    keys = [_key_values(first.from_fields, row) for row in rows]
    if per_limit == 0:
        return [[] for _ in keys]
    wanted = {hashable(key): key for key in keys if key is not None}
    buckets: dict[Hashable, list[ModelRecord]] = {key: [] for key in wanted}
    if wanted:
        if per_limit is not None or per_offset is not None:
            statement, sources = _lateral_loader(
                query.recipe, first, hops, list(wanted.values()), per_limit, per_offset
            )
        else:
            statement, sources = _loader(query.recipe, first, hops, list(wanted.values()))
        for target, source in await decode_all(db, statement, sources):
            key = hashable(tuple(source[field] for field in first.from_fields))
            bucket = buckets.get(key)
            if bucket is None:
                raise p.DecodeError(
                    f"a loaded row's key {key!r}, read back from {list(first.from_fields)}, "
                    "equals none of the rows' keys"
                )
            bucket.append(target)
    if many:
        return [[] if key is None else list(buckets[hashable(key)]) for key in keys]
    return [None if key is None else _single(buckets[hashable(key)], key, far) for key in keys]


# [spec:pgorm:req:n-plus-one.batch-primitives.bindings]
# [spec:pgorm:req:n-plus-one.per-parent-limit.bindings]
async def load_linked(
    db: ReadDatabase,
    rows: Sequence[Mapping[str, Any]],
    relations: tuple[Relation, ...],
    query: ModelQuery | None,
    *,
    limit_per_parent: object = None,
    offset_per_parent: object = None,
) -> list[list[ModelRecord]]:
    """Batched ``load_linked`` walking ``relations`` backwards under ``r0``,
    ``r1``, ... hop aliases with intermediate-hop scope enforcement and
    optional correlated ``JOIN LATERAL`` per-parent slicing."""
    from .clauses import Joined
    from .queries import ModelQuery
    from .relations import hashable, joined_on, same_table

    if not isinstance(rows, (list, tuple)):
        raise TypeError("load takes a list or tuple of records")
    far = relations[-1].to
    if query is None:
        query = far.find()
    elif not isinstance(query, ModelQuery):
        raise TypeError("load takes a query of the far end's model")
    elif not same_table(query.model, far):
        raise p.ConstructionError(
            f"load reads {far.table.name}, and the query reads {query.model.table.name}"
        )

    recipe = query.recipe
    has_slice = recipe.limit is not None or recipe.offset is not None
    per_limit, per_offset = p._model_validate_per_parent(
        limit_per_parent, offset_per_parent, has_slice, True
    )
    first = relations[0]
    origin = first.from_
    start_fields = _start_key(origin, first.from_fields)
    keys = [_key_values(start_fields, row) for row in rows]

    # Build hop joins and enforce intermediate-hop scopes before short-circuiting.
    root = recipe.model
    joins: list[Joined] = list(recipe.joins)
    taken = {root.qualifier, *(join.qualifier for join in joins)}
    right = root.qualifier
    last_index = len(relations) - 1
    aliases = p._model_linked_hop_aliases(len(relations))
    last_alias = aliases[last_index]
    is_lateral = per_limit is not None or per_offset is not None
    for index, relation in enumerate(reversed(relations)):
        left = aliases[index]
        if left in taken:
            raise p.ConstructionError(f"a loaded query cannot already read a table called {left!r}")
        if index < last_index:
            joins.append(_scoped(recipe.cx, _back(relation, left, right, p.Join.Inner)))
            taken.add(left)
            right = left
        elif not is_lateral:
            joins.append(_back(relation, left, right, p.Join.Inner))
            taken.add(left)

    if per_limit == 0:
        return [[] for _ in keys]

    wanted = {hashable(key): key for key in keys if key is not None}
    buckets: dict[Hashable, list[ModelRecord]] = {key: [] for key in wanted}
    if wanted:
        target_names = tuple(
            p._model_result_names("s0_", [root._sql(field) for field in recipe.fields])
        )
        source_names = tuple(
            p._model_result_names("s1_", [origin._sql(field) for field in start_fields])
        )
        if is_lateral:
            if LATERAL in taken:
                raise p.ConstructionError(f"a loaded query cannot read a table called {LATERAL!r}")
            lateral_proj = [
                root._projected(field, root.col(field), name)
                for field, name in zip(recipe.fields, target_names)
            ]
            lateral_sub = p.Select(*lateral_proj).from_(root.table)
            for join in joins:
                lateral_sub = lateral_sub.join(join.table, join.on, kind=join.kind)
            for where in (*recipe.wheres, joined_on(first, last_alias, right)):
                lateral_sub = lateral_sub.where(where)
            if recipe.orders:
                lateral_sub = lateral_sub.order_by(*recipe.orders)
            lateral_sub = lateral_sub.limit(per_limit).offset(per_offset)

            distinct_cols = [origin._column(field, origin.qualifier) for field in start_fields]
            src_sub = (
                p.Select()
                .distinct_on(*distinct_cols)
                .from_(origin.table)
                .where(_among(origin, origin.qualifier, start_fields, list(wanted.values())))
            )
            outer_proj = [
                *(p.col(name, table=LATERAL).as_(name) for name in target_names),
                *(
                    origin._projected(field, origin._column(field, last_alias), name)
                    for field, name in zip(start_fields, source_names)
                ),
            ]
            statement = (
                p.Select(*outer_proj)
                .from_(src_sub.as_(last_alias))
                .join(lateral_sub.as_(LATERAL), p.literal(True), kind=p.Join.Inner, lateral=True)
            )
        else:
            projection = [
                *(
                    root._projected(field, root.col(field), name)
                    for field, name in zip(recipe.fields, target_names)
                ),
                *(
                    origin._projected(field, origin._column(field, last_alias), name)
                    for field, name in zip(start_fields, source_names)
                ),
            ]
            statement = p.Select(*projection).from_(root.table)
            for join in joins:
                statement = statement.join(join.table, join.on, kind=join.kind)
            for where in (
                *recipe.wheres,
                _among(origin, last_alias, start_fields, list(wanted.values())),
            ):
                statement = statement.where(where)
            if recipe.orders:
                statement = statement.order_by(*recipe.orders)
            statement = statement.limit(recipe.limit).offset(recipe.offset)
        sources = (
            Source(root, recipe.fields, target_names),
            Source(origin, start_fields, source_names),
        )
        for target, source in await decode_all(db, statement, sources):
            key = hashable(tuple(source[field] for field in start_fields))
            bucket = buckets.get(key)
            if bucket is None:
                raise p.DecodeError(
                    f"a loaded row's key {key!r}, read back from {list(start_fields)}, "
                    "equals none of the rows' keys"
                )
            bucket.append(target)

    return [[] if key is None else list(buckets[hashable(key)]) for key in keys]


def validate_attach_attr(attr: object) -> str:
    if type(attr) is not str:
        raise TypeError("attach attribute name must be a string")
    return p._model_validate_attach_attr(attr)


def attach_loaded(
    rows: Sequence[Mapping[str, Any]], loaded: Sequence[Any], attr: str
) -> list[dict[str, Any]]:
    return [{**row, attr: item} for row, item in zip(rows, loaded)]


def _single(bucket: list[ModelRecord], key: tuple[Any, ...], far: Model[Any]) -> ModelRecord | None:
    from .relations import hashable

    distinct: dict[Hashable, ModelRecord] = {}
    for record in bucket:
        fields = (
            far.primary_key
            if far.primary_key and all(field in record for field in far.primary_key)
            else tuple(record)
        )
        distinct.setdefault(hashable(tuple(record[field] for field in fields)), record)
    if len(distinct) > 1:
        raise p.DecodeError(
            f"{len(distinct)} {far.table.name} rows have the key {key!r}, where one is"
        )
    return next(iter(distinct.values()), None)
