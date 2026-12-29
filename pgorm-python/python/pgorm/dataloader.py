"""Request-scoped ``BatchLoader`` coalescing concurrent ``asyncio`` lookups
across one event-loop turn into chunked batched database queries."""

from __future__ import annotations

import asyncio
from collections.abc import Awaitable, Callable, Hashable, Mapping, Sequence
from typing import TYPE_CHECKING, Any, Generic, TypeVar, cast

from . import _native as p
from .models.batch import _key_values, _start_key
from .models.model import Model, ModelLike, unwrap_model
from .models.relations import Linked, Related, Relation, hashable
from .scopes import Context, held

if TYPE_CHECKING:
    from .models.queries import ModelQuery
    from .models.record import ReadDatabase

K = TypeVar("K")
V = TypeVar("V")

_MISSING = object()


def _key_token(key: Any, key_fields: tuple[str, ...] | None = None) -> Hashable:
    if key_fields is not None:
        if isinstance(key, Mapping):
            vals = _key_values(key_fields, key)
            return (key_fields, None if vals is None else hashable(vals))
        raise TypeError("relation/related/linked BatchLoader expects parent records")
    if isinstance(key, Mapping):
        items = tuple(sorted((str(k), v) for k, v in key.items()))
        return ("map", hashable(tuple(v for _, v in items)), tuple(k for k, _ in items))
    if isinstance(key, (list, tuple)):
        return ("seq", hashable(tuple(key)))
    return ("val", hashable((key,)))


# [spec:pgorm:req:n-plus-one.dataloader.bindings]
class BatchLoader(Generic[K, V]):
    """Request-scoped batch coalescer that groups concurrent ``load`` /
    ``load_many`` calls arriving in one event-loop turn into chunked batched
    queries. Holds zero process-global state and must be explicitly closed."""

    __slots__ = (
        "_batch_fn",
        "_max_batch_size",
        "_cache_enabled",
        "_key_fields",
        "_cache",
        "_in_flight",
        "_pending",
        "_flush_scheduled",
        "_closed",
        "_tasks",
    )

    def __init__(
        self,
        batch_fn: Callable[[list[K]], Awaitable[Sequence[V] | Mapping[K, V]]],
        *,
        max_batch_size: int | None = None,
        cache_enabled: bool = True,
        _key_fields: tuple[str, ...] | None = None,
    ) -> None:
        if not callable(batch_fn):
            raise TypeError("BatchLoader requires a callable batch function")
        if type(cache_enabled) is not bool:
            raise TypeError("cache_enabled must be a bool")
        self._batch_fn = batch_fn
        self._max_batch_size: int = p._validate_batch_loader_size(max_batch_size)
        self._cache_enabled = cache_enabled
        self._key_fields = _key_fields
        self._cache: dict[Hashable, Any] = {}
        self._in_flight: dict[Hashable, list[asyncio.Future[Any]]] = {}
        self._pending: list[tuple[Hashable, K, asyncio.Future[Any]]] = []
        self._flush_scheduled = False
        self._closed = False
        self._tasks: set[asyncio.Task[None]] = set()

    @classmethod
    def custom(
        cls,
        batch_fn: Callable[[list[K]], Awaitable[Sequence[V] | Mapping[K, V]]],
        *,
        max_batch_size: int | None = None,
        cache_enabled: bool = True,
    ) -> BatchLoader[K, V]:
        """Construct a custom request-scoped ``BatchLoader`` over ``batch_fn``."""
        return cls(
            batch_fn,
            max_batch_size=max_batch_size,
            cache_enabled=cache_enabled,
        )

    @classmethod
    def by_id(
        cls,
        db: ReadDatabase,
        model: ModelLike[Any],
        *,
        max_batch_size: int | None = None,
        cache_enabled: bool = True,
    ) -> BatchLoader[Any, Any]:
        """Batched primary-key loader backed by ``model.find_by_ids(..., aligned=True)``."""
        resolved = unwrap_model(model)
        if resolved is None:
            raise TypeError("BatchLoader.by_id requires a Model")
        if not resolved.primary_key:
            raise p.ConstructionError("model has no declared primary key")
        resolved._held(None)

        async def _run(keys: list[Any]) -> list[Any]:
            return await resolved.find_by_ids(db, keys, aligned=True)

        return cls(_run, max_batch_size=max_batch_size, cache_enabled=cache_enabled)

    @classmethod
    def by_id_for(
        cls,
        db: ReadDatabase,
        model: ModelLike[Any],
        cx: Context,
        *,
        max_batch_size: int | None = None,
        cache_enabled: bool = True,
    ) -> BatchLoader[Any, Any]:
        """Scoped batched primary-key loader bound to fixed ``ScopeContext`` ``cx``."""
        resolved = unwrap_model(model)
        if resolved is None:
            raise TypeError("BatchLoader.by_id_for requires a Model")
        if not resolved.primary_key:
            raise p.ConstructionError("model has no declared primary key")
        resolved._held(held(cx))

        async def _run(keys: list[Any]) -> list[Any]:
            return await resolved.find_by_ids_for(cx, db, keys, aligned=True)

        return cls(_run, max_batch_size=max_batch_size, cache_enabled=cache_enabled)

    @classmethod
    def for_relation(
        cls,
        db: ReadDatabase,
        relation: Relation,
        *,
        query: ModelQuery | None = None,
        limit_per_parent: int | None = None,
        offset_per_parent: int | None = None,
        max_batch_size: int | None = None,
        cache_enabled: bool = True,
    ) -> BatchLoader[Mapping[str, Any], Any]:
        """Batched relation loader delegating to ``relation.load``."""
        if not isinstance(relation, Relation):
            raise TypeError("BatchLoader.for_relation requires a Relation")

        async def _run(parents: list[Mapping[str, Any]]) -> list[Any]:
            return await relation.load(
                db,
                parents,
                query,
                limit_per_parent=limit_per_parent,
                offset_per_parent=offset_per_parent,
            )

        return BatchLoader(
            _run,
            max_batch_size=max_batch_size,
            cache_enabled=cache_enabled,
            _key_fields=relation.from_fields,
        )

    @classmethod
    def for_related(
        cls,
        db: ReadDatabase,
        related: Related,
        *,
        query: ModelQuery | None = None,
        limit_per_parent: int | None = None,
        offset_per_parent: int | None = None,
        max_batch_size: int | None = None,
        cache_enabled: bool = True,
    ) -> BatchLoader[Mapping[str, Any], Any]:
        """Batched junction loader delegating to ``related.load``."""
        if not isinstance(related, Related):
            raise TypeError("BatchLoader.for_related requires a Related path")

        async def _run(parents: list[Mapping[str, Any]]) -> list[Any]:
            return await related.load(
                db,
                parents,
                query,
                limit_per_parent=limit_per_parent,
                offset_per_parent=offset_per_parent,
            )

        return BatchLoader(
            _run,
            max_batch_size=max_batch_size,
            cache_enabled=cache_enabled,
            _key_fields=related.via.from_fields,
        )

    @classmethod
    def for_linked(
        cls,
        db: ReadDatabase,
        linked: Linked,
        *,
        query: ModelQuery | None = None,
        limit_per_parent: int | None = None,
        offset_per_parent: int | None = None,
        max_batch_size: int | None = None,
        cache_enabled: bool = True,
    ) -> BatchLoader[Mapping[str, Any], Any]:
        """Batched linked-chain loader delegating to ``linked.load``."""
        if not isinstance(linked, Linked):
            raise TypeError("BatchLoader.for_linked requires a Linked chain")
        start_fields = _start_key(linked.from_, linked.relations[0].from_fields)

        async def _run(parents: list[Mapping[str, Any]]) -> list[Any]:
            return await linked.load(
                db,
                parents,
                query,
                limit_per_parent=limit_per_parent,
                offset_per_parent=offset_per_parent,
            )

        return BatchLoader(
            _run,
            max_batch_size=max_batch_size,
            cache_enabled=cache_enabled,
            _key_fields=start_fields,
        )

    def _ensure_open(self) -> None:
        if self._closed:
            raise p.LifecycleError("BatchLoader is closed")

    def prime(self, key: K, value: V) -> BatchLoader[K, V]:
        """Seed the request-scoped cache with ``(key, value)``."""
        self._ensure_open()
        if self._cache_enabled:
            self._cache[_key_token(key, self._key_fields)] = value
        return self

    def clear(self, key: K) -> BatchLoader[K, V]:
        """Evict a single key from the request-scoped cache."""
        self._ensure_open()
        self._cache.pop(_key_token(key, self._key_fields), None)
        return self

    def clear_all(self) -> BatchLoader[K, V]:
        """Clear every cached entry on this ``BatchLoader`` instance."""
        self._ensure_open()
        self._cache.clear()
        return self

    def close(self) -> None:
        """Close this ``BatchLoader``, clearing cached entries and refusing
        any pending or subsequent lookups with ``LifecycleError``."""
        if self._closed:
            return
        self._closed = True
        self._cache.clear()
        pending = self._pending
        self._pending = []
        self._flush_scheduled = False
        for _, _, fut in pending:
            if not fut.done():
                fut.set_exception(p.LifecycleError("BatchLoader is closed"))

    async def __aenter__(self) -> BatchLoader[K, V]:
        self._ensure_open()
        return self

    async def __aexit__(self, *_exc: object) -> None:
        self.close()

    async def load(self, key: K) -> V:
        """Queue ``key`` to coalesce with sibling lookups in the current
        event-loop turn. Cancelling this waiter does not cancel siblings."""
        self._ensure_open()
        token = _key_token(key, self._key_fields)
        if self._cache_enabled:
            cached = self._cache.get(token, _MISSING)
            if cached is not _MISSING:
                return cast(V, cached)

        loop = asyncio.get_running_loop()
        waiter: asyncio.Future[Any] = loop.create_future()

        if self._cache_enabled and token in self._in_flight:
            self._in_flight[token].append(waiter)
        else:
            self._pending.append((token, key, waiter))
            if self._cache_enabled:
                self._in_flight[token] = [waiter]
            if not self._flush_scheduled:
                self._flush_scheduled = True
                loop.call_soon(self._flush)

        return cast(V, await waiter)

    async def load_many(self, keys: Sequence[K]) -> list[V]:
        """Load every key in ``keys`` concurrently, preserving order."""
        self._ensure_open()
        if not isinstance(keys, (list, tuple)):
            raise TypeError("load_many takes a list or tuple of keys")
        if not keys:
            return []
        return list(await asyncio.gather(*(self.load(k) for k in keys)))

    def _flush(self) -> None:
        self._flush_scheduled = False
        if self._closed or not self._pending:
            return
        batch = self._pending
        self._pending = []

        # Deduplicate distinct tokens within the turn while collecting all waiters.
        unique_tokens: list[Hashable] = []
        unique_keys: list[K] = []
        waiters_by_token: dict[Hashable, list[asyncio.Future[Any]]] = {}
        for token, key, fut in batch:
            if token not in waiters_by_token:
                unique_tokens.append(token)
                unique_keys.append(key)
                if self._cache_enabled and token in self._in_flight:
                    waiters_by_token[token] = self._in_flight[token]
                else:
                    waiters_by_token[token] = [fut]
            elif fut not in waiters_by_token[token]:
                waiters_by_token[token].append(fut)

        size = self._max_batch_size
        loop = asyncio.get_running_loop()
        for start in range(0, len(unique_keys), size):
            chunk_tokens = unique_tokens[start : start + size]
            chunk_keys = unique_keys[start : start + size]
            chunk_waiters = [waiters_by_token[t] for t in chunk_tokens]
            task = loop.create_task(
                self._dispatch_chunk(chunk_tokens, chunk_keys, chunk_waiters)
            )
            self._tasks.add(task)
            task.add_done_callback(self._tasks.discard)

    async def _dispatch_chunk(
        self,
        tokens: list[Hashable],
        keys: list[K],
        waiter_lists: list[list[asyncio.Future[Any]]],
    ) -> None:
        try:
            raw = await self._batch_fn(keys)
            resolved: list[Any]
            if isinstance(raw, Mapping):
                resolved = []
                for key in keys:
                    if key not in raw:
                        raise p.DecodeError(
                            f"BatchLoader.custom mapping did not contain key {key!r}"
                        )
                    resolved.append(raw[key])
            elif isinstance(raw, (list, tuple)):
                if len(raw) != len(keys):
                    raise p.DecodeError(
                        f"BatchLoader.custom returned {len(raw)} values for {len(keys)} keys"
                    )
                resolved = list(raw)
            else:
                raise p.DecodeError(
                    "BatchLoader.custom must return a list, tuple, or mapping aligned to keys"
                )
        except BaseException as exc:
            for token, waiters in zip(tokens, waiter_lists):
                self._in_flight.pop(token, None)
                for waiter in waiters:
                    if not waiter.done():
                        waiter.set_exception(exc)
            return

        for token, value, waiters in zip(tokens, resolved, waiter_lists):
            self._in_flight.pop(token, None)
            if self._cache_enabled and not self._closed:
                self._cache[token] = value
            for waiter in waiters:
                if not waiter.done():
                    waiter.set_result(value)
