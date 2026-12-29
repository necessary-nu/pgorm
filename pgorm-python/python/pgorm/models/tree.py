"""Declarative nested and multi-branch eager loading (``ModelQuery.include``)
supporting both breadth-first ``"batched"`` execution (pipelining sibling
edges per depth via ``db.batch``) and opt-in single-query PostgreSQL
``"lateral_json"`` execution."""

from __future__ import annotations

from collections.abc import Hashable, Mapping, Sequence
from dataclasses import dataclass, replace
from decimal import Decimal
from typing import TYPE_CHECKING, Any, Literal
from uuid import UUID

from .. import _native as p
from .batch import (
    _among,
    _back,
    _key_values,
    _lateral_loader,
    _loader,
    _scoped,
    _single,
    _start_key,
    load_linked,
)
from .clauses import Joined, Recipe, orderings_of, predicate_of
from .record import ModelRecord, ReadDatabase, Source, decode_all
from .relations import Linked, Related, Relation, hashable, joined_on, same_table

if TYPE_CHECKING:
    from .model import Model
    from .queries import ModelQuery

_BRANCH_OPTIONS = frozenset(
    {
        "relation",
        "related",
        "linked",
        "where",
        "filter",
        "order_by",
        "limit_per_parent",
        "offset_per_parent",
        "include",
        "query",
    }
)


@dataclass(frozen=True, slots=True)
class TreeBranch:
    """Validated declaration of one eager-loaded child branch."""

    name: str
    edge: Relation | Related | Linked
    where: p.Expr | p.Condition | None
    orders: tuple[p.OrderBy, ...]
    limit_per_parent: int | None
    offset_per_parent: int | None
    query: ModelQuery | None
    children: tuple[TreeBranch, ...]

    @property
    def is_many(self) -> bool:
        if isinstance(self.edge, Relation):
            return self.edge.cardinality == "many"
        return True

    @property
    def target_model(self) -> Model[Any]:
        return self.edge.to


def _model_column_specs(model: Model[Any], fields: tuple[str, ...]) -> list[tuple[str, str, bool]]:
    specs: list[tuple[str, str, bool]] = []
    for field_name in fields:
        col = model.columns[field_name]
        kind_str = col.kind if isinstance(col.kind, str) else "custom"
        if col.array:
            kind_str = f"{kind_str}[]"
        masked = bool(col.redacted or col.personal is not None or col.classified is not None)
        specs.append((field_name, kind_str, masked))
    return specs


def _validate_branch_scopes(
    edge: Relation | Related | Linked,
    cx: p._ScopeContext | None,
    explicit_query: ModelQuery | None,
) -> None:
    if explicit_query is None:
        edge.to._held(cx)
    if isinstance(edge, Related):
        edge.relation.from_._held(cx, join=True)
    elif isinstance(edge, Linked):
        for rel in edge.relations[1:]:
            rel.from_._held(cx, join=True)


# [spec:pgorm:req:n-plus-one.tree.bindings]
def parse_include_branches(
    parent_model: Model[Any],
    cx: p._ScopeContext | None,
    branches: object,
    existing_names: set[str],
    strategy: str,
) -> tuple[TreeBranch, ...]:
    """Validate and normalize an ``include(...)`` branch mapping before any SQL
    runs."""
    from .queries import ModelQuery

    if not isinstance(branches, Mapping):
        raise TypeError("include takes a mapping of branch names to branch specifications")
    if not branches:
        raise p.ConstructionError("include requires at least one branch")

    parsed: list[TreeBranch] = []
    seen = set(existing_names)
    parent_fields = set(parent_model.columns)

    for raw_name, raw_spec in branches.items():
        if type(raw_name) is not str:
            raise TypeError("include branch names must be strings")
        name = p._model_validate_attach_attr(raw_name)
        if name in seen:
            raise p.ConstructionError(f"duplicate include branch name {name!r}")
        if name in parent_fields:
            raise p.ConstructionError(
                f"include branch name {name!r} conflicts with field {name!r} on {parent_model.table.name}"
            )
        seen.add(name)

        edge: Relation | Related | Linked | None = None
        where_expr: p.Expr | p.Condition | None = None
        orders: tuple[p.OrderBy, ...] = ()
        limit_per_parent: object = None
        offset_per_parent: object = None
        nested_raw: object = None
        explicit_query: ModelQuery | None = None

        if isinstance(raw_spec, (Relation, Related, Linked)):
            edge = raw_spec
        elif isinstance(raw_spec, Mapping):
            unknown = sorted(str(k) for k in raw_spec if k not in _BRANCH_OPTIONS)
            if unknown:
                raise TypeError(f"{unknown[0]!r} is not a valid include branch option")
            edge_keys = [k for k in ("relation", "related", "linked") if k in raw_spec and raw_spec[k] is not None]
            if len(edge_keys) != 1:
                raise p.ConstructionError(
                    f"include branch {name!r} must specify exactly one of relation, related, or linked"
                )
            key_kind = edge_keys[0]
            edge_val = raw_spec[key_kind]
            if key_kind == "relation":
                if not isinstance(edge_val, Relation):
                    raise TypeError(f"include branch {name!r} 'relation' must be a Relation")
            elif key_kind == "related":
                if not isinstance(edge_val, Related):
                    raise TypeError(f"include branch {name!r} 'related' must be a Related path")
            else:
                if not isinstance(edge_val, Linked):
                    raise TypeError(f"include branch {name!r} 'linked' must be a Linked chain")
            edge = edge_val

            if "where" in raw_spec and "filter" in raw_spec:
                raise p.ConstructionError(
                    f"include branch {name!r} cannot specify both 'where' and 'filter'"
                )
            raw_where = raw_spec.get("where", raw_spec.get("filter"))
            if raw_where is not None:
                where_expr = predicate_of(raw_where)

            raw_order = raw_spec.get("order_by")
            if raw_order is not None:
                if isinstance(raw_order, p.OrderBy):
                    orders = (raw_order,)
                elif isinstance(raw_order, (list, tuple)):
                    orders = orderings_of(tuple(raw_order))
                else:
                    raise TypeError("order_by must be an OrderBy or a list/tuple of OrderBy")

            limit_per_parent = raw_spec.get("limit_per_parent")
            offset_per_parent = raw_spec.get("offset_per_parent")
            nested_raw = raw_spec.get("include")

            raw_query = raw_spec.get("query")
            if raw_query is not None:
                if not isinstance(raw_query, ModelQuery):
                    raise TypeError("include branch 'query' must be a ModelQuery")
                if not same_table(raw_query.model, edge.to):
                    raise p.ConstructionError(
                        f"include branch {name!r} targets {edge.to.table.name}, "
                        f"not {raw_query.model.table.name}"
                    )
                explicit_query = raw_query
        else:
            raise TypeError(
                f"include branch {name!r} must be a Relation, Related, Linked, or options mapping"
            )

        if not same_table(edge.from_, parent_model):
            raise p.ConstructionError(
                f"include branch {name!r} starts at {edge.from_.table.name}, "
                f"not {parent_model.table.name}"
            )

        is_many = True if not isinstance(edge, Relation) else edge.cardinality == "many"
        has_slice = (
            explicit_query is not None
            and (explicit_query.recipe.limit is not None or explicit_query.recipe.offset is not None)
        )
        per_limit, per_offset = p._model_validate_per_parent(
            limit_per_parent, offset_per_parent, has_slice, is_many
        )

        _validate_branch_scopes(edge, cx, explicit_query)

        if strategy == "lateral_json":
            target_fields = explicit_query.recipe.fields if explicit_query is not None else tuple(edge.to.columns)
            p._model_validate_lateral_json(_model_column_specs(edge.to, target_fields))

        children: tuple[TreeBranch, ...] = ()
        if nested_raw is not None:
            child_cx = explicit_query.recipe.cx if explicit_query is not None else cx
            children = parse_include_branches(edge.to, child_cx, nested_raw, set(), strategy)

        parsed.append(
            TreeBranch(
                name=name,
                edge=edge,
                where=where_expr,
                orders=orders,
                limit_per_parent=per_limit,
                offset_per_parent=per_offset,
                query=explicit_query,
                children=children,
            )
        )
    return tuple(parsed)


def _branch_query(branch: TreeBranch, cx: p._ScopeContext | None) -> ModelQuery:
    q = branch.query if branch.query is not None else branch.target_model._query(cx, ())
    if branch.where is not None:
        q = q.where(branch.where)
    if branch.orders:
        q = q.order_by(*branch.orders)
    return q


def _plan_batched_branch(
    branch: TreeBranch,
    parents: list[dict[str, Any]],
    cx: p._ScopeContext | None,
) -> tuple[p.Select | None, tuple[Source, Source] | None, list[tuple[Any, ...] | None], tuple[str, ...]]:
    edge = branch.edge
    q = _branch_query(branch, cx)
    recipe = q.recipe
    if isinstance(edge, Linked):
        first = edge.relations[0]
        origin = first.from_
        start_fields = _start_key(origin, first.from_fields)
        keys = [_key_values(start_fields, row) for row in parents]
        if branch.limit_per_parent == 0 or not any(k is not None for k in keys):
            return None, None, keys, start_fields
        # Linked branches execute cleanly through load_linked.
        return None, None, keys, start_fields

    first_rel = edge.via if isinstance(edge, Related) else edge
    hops: tuple[Relation, ...] = (edge.relation,) if isinstance(edge, Related) else ()
    keys = [_key_values(first_rel.from_fields, row) for row in parents]
    if branch.limit_per_parent == 0:
        return None, None, keys, first_rel.from_fields
    wanted = {hashable(k): k for k in keys if k is not None}
    if not wanted:
        return None, None, keys, first_rel.from_fields
    if branch.limit_per_parent is not None or branch.offset_per_parent is not None:
        stmt, sources = _lateral_loader(
            recipe,
            first_rel,
            hops,
            list(wanted.values()),
            branch.limit_per_parent,
            branch.offset_per_parent,
        )
    else:
        stmt, sources = _loader(recipe, first_rel, hops, list(wanted.values()))
    return stmt, sources, keys, first_rel.from_fields


def _decode_branch_records(
    raw_rows: Sequence[p.Record],
    sources: tuple[Source, Source],
    keys: list[tuple[Any, ...] | None],
    key_fields: tuple[str, ...],
    branch: TreeBranch,
) -> list[Any]:
    target_src, source_src = sources
    wanted = {hashable(k): k for k in keys if k is not None}
    buckets: dict[Hashable, list[ModelRecord]] = {k: [] for k in wanted}
    for row in raw_rows:
        target = ModelRecord(target_src.model, row, target_src.fields, target_src.names)
        source = ModelRecord(source_src.model, row, source_src.fields, source_src.names)
        key = hashable(tuple(source[f] for f in key_fields))
        bucket = buckets.get(key)
        if bucket is None:
            raise p.DecodeError(
                f"a loaded row's key {key!r}, read back from {list(key_fields)}, equals none of the parent keys"
            )
        bucket.append(target)
    if branch.is_many:
        return [[] if k is None else [dict(r) for r in buckets[hashable(k)]] for k in keys]
    return [
        None if k is None else (
            dict(one) if (one := _single(buckets[hashable(k)], k, branch.target_model)) is not None else None
        )
        for k in keys
    ]


async def _execute_batched_level(
    db: ReadDatabase,
    tasks: list[tuple[list[dict[str, Any]], TreeBranch, p._ScopeContext | None]],
) -> list[tuple[list[dict[str, Any]], TreeBranch, p._ScopeContext | None]]:
    """Execute every active branch at one tree depth, pipelining multiple
    sibling relation/related branches in a single ``db.batch(...)`` round trip."""
    next_tasks: list[tuple[list[dict[str, Any]], TreeBranch, p._ScopeContext | None]] = []
    pipelined: list[
        tuple[
            list[dict[str, Any]],
            TreeBranch,
            p._ScopeContext | None,
            p.Select,
            tuple[Source, Source],
            list[tuple[Any, ...] | None],
            tuple[str, ...],
        ]
    ] = []
    linked_items: list[tuple[list[dict[str, Any]], TreeBranch, p._ScopeContext | None]] = []

    for parents, branch, cx in tasks:
        if not parents:
            continue
        if isinstance(branch.edge, Linked):
            linked_items.append((parents, branch, cx))
            continue
        stmt, sources, keys, key_fields = _plan_batched_branch(branch, parents, cx)
        if stmt is None or sources is None:
            for parent in parents:
                parent[branch.name] = [] if branch.is_many else None
            continue
        pipelined.append((parents, branch, cx, stmt, sources, keys, key_fields))

    # Dispatch all pipelined sibling branches at this depth over one connection.
    if len(pipelined) == 1:
        parents, branch, cx, stmt, sources, keys, key_fields = pipelined[0]
        raw_pairs = await decode_all(db, stmt, sources)
        wanted = {hashable(k): k for k in keys if k is not None}
        buckets: dict[Hashable, list[ModelRecord]] = {k: [] for k in wanted}
        for target, source in raw_pairs:
            key = hashable(tuple(source[f] for f in key_fields))
            bucket = buckets.get(key)
            if bucket is None:
                raise p.DecodeError("loaded row key equals none of the parent keys")
            bucket.append(target)
        if branch.is_many:
            values: list[Any] = [[] if k is None else [dict(r) for r in buckets[hashable(k)]] for k in keys]
        else:
            values = [
                None
                if k is None
                else (
                    dict(one)
                    if (one := _single(buckets[hashable(k)], k, branch.target_model)) is not None
                    else None
                )
                for k in keys
            ]
        _attach_and_enqueue(parents, branch, cx, values, next_tasks)
    elif len(pipelined) > 1:
        raw_batches = await db.batch([item[3] for item in pipelined])
        for (parents, branch, cx, _stmt, sources, keys, key_fields), raw_rows in zip(
            pipelined, raw_batches
        ):
            values = _decode_branch_records(raw_rows, sources, keys, key_fields, branch)
            _attach_and_enqueue(parents, branch, cx, values, next_tasks)

    for parents, branch, cx in linked_items:
        assert isinstance(branch.edge, Linked)
        q = _branch_query(branch, cx)
        loaded = await load_linked(
            db,
            parents,
            branch.edge.relations,
            q,
            limit_per_parent=branch.limit_per_parent,
            offset_per_parent=branch.offset_per_parent,
        )
        values = [[dict(r) for r in bucket] for bucket in loaded]
        _attach_and_enqueue(parents, branch, cx, values, next_tasks)

    return next_tasks


def _attach_and_enqueue(
    parents: list[dict[str, Any]],
    branch: TreeBranch,
    cx: p._ScopeContext | None,
    values: list[Any],
    next_tasks: list[tuple[list[dict[str, Any]], TreeBranch, p._ScopeContext | None]],
) -> None:
    child_nodes: list[dict[str, Any]] = []
    for parent, val in zip(parents, values):
        parent[branch.name] = val
        if branch.children:
            if isinstance(val, list):
                child_nodes.extend(val)
            elif val is not None:
                child_nodes.append(val)
    if branch.children and child_nodes:
        child_cx = branch.query.recipe.cx if branch.query is not None else cx
        for child in branch.children:
            next_tasks.append((child_nodes, child, child_cx))


def _coerce_json_field(model: Model[Any], field_name: str, value: Any) -> Any:
    if value is None:
        return None
    col = model.columns[field_name]
    if col.array and isinstance(value, list):
        return [_coerce_json_scalar(col.kind, item) for item in value]
    return _coerce_json_scalar(col.kind, value)


def _coerce_json_scalar(kind: object, value: Any) -> Any:
    if value is None:
        return None
    if kind == "decimal":
        return Decimal(str(value))
    if kind == "uuid" and isinstance(value, str):
        return UUID(value)
    return value


def _decode_json_branch(branch: TreeBranch, raw_val: Any) -> Any:
    if raw_val is None:
        return [] if branch.is_many else None
    if not isinstance(raw_val, list):
        raise p.DecodeError(f"lateral_json branch {branch.name!r} expected JSON array")
    target = branch.target_model
    fields = branch.query.recipe.fields if branch.query is not None else tuple(target.columns)
    records: list[dict[str, Any]] = []
    for item in raw_val:
        if not isinstance(item, Mapping):
            raise p.DecodeError(f"lateral_json branch {branch.name!r} item must be a JSON object")
        rec: dict[str, Any] = {
            f: _coerce_json_field(target, f, item.get(f)) for f in fields
        }
        for child in branch.children:
            rec[child.name] = _decode_json_branch(child, item.get(child.name))
        records.append(rec)
    if branch.is_many:
        return records
    if len(records) > 1:
        raise p.DecodeError(
            f"{len(records)} {target.table.name} rows matched to-one branch {branch.name!r}"
        )
    return records[0] if records else None


def _compile_lateral_branch(
    branch: TreeBranch,
    parent_alias: str,
    cx: p._ScopeContext | None,
    counter: list[int],
) -> p.Select:
    """Compile one branch into ``SELECT COALESCE(jsonb_agg(...), '[]'::jsonb) AS val``
    correlated against ``parent_alias``."""
    counter[0] += 1
    tag = counter[0]
    q = _branch_query(branch, cx)
    recipe = q.recipe
    target = branch.target_model
    child_cx = recipe.cx

    joins: list[Joined] = list(recipe.joins)
    right = target.qualifier
    edge = branch.edge
    if isinstance(edge, Relation):
        corr_cond = joined_on(edge, parent_alias, right)
    elif isinstance(edge, Related):
        j_alias = f"pgorm_tj_{tag}"
        joins.append(_scoped(child_cx, _back(edge.relation, j_alias, right, p.Join.Inner)))
        corr_cond = joined_on(edge.via, parent_alias, j_alias)
    else:
        aliases = p._model_linked_hop_aliases(len(edge.relations))
        for idx, rel in enumerate(reversed(edge.relations[1:])):
            left = f"{aliases[idx]}_{tag}"
            joins.append(_scoped(child_cx, _back(rel, left, right, p.Join.Inner)))
            right = left
        corr_cond = joined_on(edge.relations[0], parent_alias, right)

    inner_proj: list[p.Expr | p.Aliased] = [
        target._projected(f, target.col(f), f) for f in recipe.fields
    ]
    item_sub = p.Select(*inner_proj).from_(target.table)
    for join in joins:
        item_sub = item_sub.join(join.table, join.on, kind=join.kind)
    for where in (*recipe.wheres, corr_cond):
        item_sub = item_sub.where(where)
    if recipe.orders:
        item_sub = item_sub.order_by(*recipe.orders)
    if branch.limit_per_parent is not None:
        item_sub = item_sub.limit(branch.limit_per_parent)
    if branch.offset_per_parent is not None:
        item_sub = item_sub.offset(branch.offset_per_parent)

    item_alias = f"pgorm_ti_{tag}"
    obj_args: list[p.Expr] = []
    for f in recipe.fields:
        obj_args.append(p.literal(f).cast(p.TypeName("text")))
        obj_args.append(p.col(f, table=item_alias))

    child_joins: list[tuple[p.Select, str]] = []
    for idx, child in enumerate(branch.children):
        child_lat_alias = f"pgorm_tl_{tag}_{idx}"
        child_sub = _compile_lateral_branch(child, item_alias, child_cx, counter)
        child_joins.append((child_sub, child_lat_alias))
        obj_args.append(p.literal(child.name).cast(p.TypeName("text")))
        obj_args.append(p.col("val", table=child_lat_alias))

    row_json = p.func("jsonb_build_object", *obj_args)
    agg_expr = p.func(
        "coalesce", p.func("jsonb_agg", row_json), p.literal("[]").cast(p.TypeName("jsonb"))
    ).as_("val")
    agg_select = p.Select(agg_expr).from_(item_sub.as_(item_alias))
    for child_sub, child_lat_alias in child_joins:
        agg_select = agg_select.join(
            child_sub.as_(child_lat_alias), p.literal(True), kind=p.Join.Left, lateral=True
        )
    return agg_select


# [spec:pgorm:req:n-plus-one.tree.bindings]
def compile_lateral_json_tree(root_query: ModelQuery) -> tuple[p.Select, tuple[str, ...]]:
    """Compile a root ``ModelQuery`` and all its ``include`` branches into one
    single PostgreSQL ``SELECT`` using correlated ``LEFT JOIN LATERAL`` +
    ``jsonb_agg``."""
    recipe = root_query.recipe
    root_alias = "pgorm_tree_root"
    root_sub = root_query.statement
    counter = [0]
    branch_aliases: list[str] = []
    branch_subs: list[tuple[p.Select, str, str]] = []
    for idx, branch in enumerate(recipe.includes):
        lat_alias = f"pgorm_tl_r_{idx}"
        out_col = f"__pgorm_b_{idx}"
        sub = _compile_lateral_branch(branch, root_alias, recipe.cx, counter)
        branch_subs.append((sub, lat_alias, out_col))
        branch_aliases.append(out_col)

    proj: list[p.Expr | p.Aliased] = [
        *(p.col(f, table=root_alias).as_(f) for f in recipe.fields),
        *(p.col("val", table=lat_alias).as_(out_col) for _, lat_alias, out_col in branch_subs),
    ]
    outer = p.Select(*proj).from_(root_sub.as_(root_alias))
    for sub, lat_alias, _ in branch_subs:
        outer = outer.join(sub.as_(lat_alias), p.literal(True), kind=p.Join.Left, lateral=True)
    return outer, tuple(branch_aliases)


# [spec:pgorm:req:n-plus-one.tree.bindings]
async def execute_tree(
    db: ReadDatabase,
    root_query: ModelQuery,
    terminal: Literal["all", "one", "optional"],
) -> Any:
    """Execute a ``ModelQuery`` with declarative ``include(...)`` branches under
    either ``"batched"`` or ``"lateral_json"`` strategy."""
    recipe = root_query.recipe
    strategy = recipe.include_strategy

    if strategy == "lateral_json":
        stmt, branch_cols = compile_lateral_json_tree(root_query)
        raw_rows = await db.query(stmt)
        if terminal == "one" and len(raw_rows) != 1:
            raise p.DecodeError(f"expected exactly one row, received {len(raw_rows)}")
        if terminal == "optional" and len(raw_rows) > 1:
            raise p.DecodeError(f"expected at most one row, received {len(raw_rows)}")
        out: list[dict[str, Any]] = []
        for row in raw_rows:
            root_rec = ModelRecord(recipe.model, row, recipe.fields, recipe.fields)
            entry = dict(root_rec)
            for branch, out_col in zip(recipe.includes, branch_cols):
                entry[branch.name] = _decode_json_branch(branch, row[out_col])
            out.append(entry)
        if terminal == "all":
            return out
        return out[0] if out else None

    # Default "batched" breadth-first strategy.
    plain_root = replace(recipe, includes=(), include_strategy="batched")
    from .queries import ModelQuery

    base_query = ModelQuery(plain_root)
    root_records = await base_query.all(db)
    if terminal == "one" and len(root_records) != 1:
        raise p.DecodeError(f"expected exactly one row, received {len(root_records)}")
    if terminal == "optional" and len(root_records) > 1:
        raise p.DecodeError(f"expected at most one row, received {len(root_records)}")
    if not root_records:
        return [] if terminal == "all" else None

    nodes: list[dict[str, Any]] = [dict(rec) for rec in root_records]
    level: list[tuple[list[dict[str, Any]], TreeBranch, p._ScopeContext | None]] = [
        (nodes, branch, recipe.cx) for branch in recipe.includes
    ]
    while level:
        level = await _execute_batched_level(db, level)

    if terminal == "all":
        return nodes
    return nodes[0]
