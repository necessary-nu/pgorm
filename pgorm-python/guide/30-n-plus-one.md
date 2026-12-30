# Mitigating N+1 queries

pgorm has no lazy-loading relation proxies, so accessing a field on a record
never triggers a hidden SQL query. An application can still produce an N+1 loop
explicitly — when loading top-N children per parent, combining a root `limit`
with nested or multi-branch relations, fetching rows by primary key or a
`Linked` chain inside a loop, fanning out across async resolvers, or awaiting
independent reads one round trip at a time.

This chapter is the Python dialect of the Rust guide's
[Mitigating N+1 queries](../../docs/guide/26-n-plus-one.md) and teaches all six
mitigations.

## Choosing the right pattern

| Situation | Use | Queries / round trips |
| --- | --- | --- |
| Catch regressions in tests, staging, or request handlers | `QueryBudget` (`BudgetPolicy.Warn` / `Error` / `Record`) | Observation / enforcement |
| Batch lookup by primary keys (optional input alignment) | `Model.find_by_ids` / `Model.find_by_ids_for` | 1 query (`= ANY($1)`) |
| Batch load across a multi-hop `Linked` chain or pair/attach results | `Linked.load`, `load_paired`, `attach` | 1 query |
| Top-N children per parent (with per-parent `limit` / `offset`) | `limit_per_parent` / `offset_per_parent` on `load` | 1 correlated `JOIN LATERAL` query |
| Nested or multi-branch tree with root `limit` / `offset` | `ModelQuery.include(..., strategy="batched" \| "lateral_json")` | `<= 1 + E` queries (pipelined) or 1 query |
| Fan-out across decoupled `asyncio` tasks in one request | `BatchLoader` | 1 query per `max_batch_size` chunk |
| Independent reads that would pay sequential round trips | `pool.batch(...)` / `conn.batch(...)` / `tx.batch(...)` | 1 round trip on PostgreSQL |

## Query budgets and N+1 detection

`QueryBudget` tracks total query count and repeated query shapes (grouped by
`QueryFingerprint`) for a scoped unit of work without mutating the underlying
pool for other callers. Attach it with `async with budget.attach(pool) as db:`
and use `with budget.allow_repeated(n):` for verified bounded loops:

```python
import asyncio
import os

import pgorm as p
from bakery import Cake


async def main() -> None:
    async with p.Pool(os.environ["DATABASE_URL"]) as pool:
        budget = p.QueryBudget.error(max_queries=10, max_repeated_fingerprint=2)
        async with budget.attach(pool) as db:
            await Cake.find_by_key({"id": 1}).one(db)
            await Cake.find_by_key({"id": 2}).one(db)

            refused = False
            try:
                await Cake.find_by_key({"id": 3}).one(db)
            except p.QueryBudgetError as err:
                refused = err.kind == "repeated_fingerprint"
            assert refused

            with budget.allow_repeated(4):
                third = await Cake.find_by_key({"id": 3}).one(db)
                assert third["name"] == "Carrot Cake"

        report = budget.report()
        assert report.total_queries == 3
        report.assert_within(max_queries=5, max_repeated_fingerprint=3)


asyncio.run(main())
```

## Batch primitives: `find_by_ids`, `Linked.load`, `load_paired` and `attach`

`Model.find_by_ids` fetches multiple primary keys in one parameterized
`= ANY($1)` query, short-circuits empty inputs with zero queries, and accepts
`aligned=True` to preserve input order, duplicates, and `None` for missing
keys. `Linked.load` batches a multi-hop chain in one query, and `load_paired`
/ `attach` return `(parent, loaded)` tuples or shallow-copied dicts without
mutating the caller's input records:

```python
import asyncio
import os

import pgorm as p
from bakery import Bakery, Cake, Customer, OrderLine, bakery_cakes, customer_orders, order_lines


async def main() -> None:
    async with p.Pool(os.environ["DATABASE_URL"]) as pool:
        aligned = await Cake.find_by_ids(pool, [2, 999, 1, 2], aligned=True)
        assert [c["name"] if c is not None else None for c in aligned] == [
            "Lemon Drizzle",
            None,
            "Chocolate Fudge",
            "Lemon Drizzle",
        ]

        bakeries = await Bakery.find().order_by(Bakery.col("id").asc()).all(pool)
        attached = await bakery_cakes.attach(
            pool, bakeries, "cakes", Cake.find().order_by(Cake.col("id").asc())
        )
        assert [len(b["cakes"]) for b in attached] == [3, 2]
        assert all("cakes" not in b for b in bakeries)

        customer_lines = Customer.linked(customer_orders, order_lines)
        customers = await Customer.find().order_by(Customer.col("id").asc()).all(pool)
        paired = await customer_lines.load_paired(
            pool, customers, OrderLine.find().order_by(OrderLine.col("id").asc())
        )
        assert [(c["name"], len(ls)) for c, ls in paired] == [("Kim", 2), ("Lee", 1)]


asyncio.run(main())
```

## Per-parent `limit_per_parent` and `offset_per_parent`

Passing `limit_per_parent` or `offset_per_parent` to `Relation.load`,
`Related.load`, or `Linked.load` (and their `load_paired` / `attach` variants)
compiles to a correlated PostgreSQL `INNER JOIN LATERAL` subquery so each
parent receives its own ordered top-N slice in one query:

```python
import asyncio
import os

import pgorm as p
from bakery import Bakery, Cake, bakery_cakes


async def main() -> None:
    async with p.Pool(os.environ["DATABASE_URL"]) as pool:
        bakeries = await Bakery.find().order_by(Bakery.col("id").asc()).all(pool)
        top_two = await bakery_cakes.load(
            pool,
            bakeries,
            Cake.find().order_by(Cake.col("price").asc()),
            limit_per_parent=2,
        )
        assert [[c["name"] for c in bucket] for bucket in top_two] == [
            ["Lemon Drizzle", "Chocolate Fudge"],
            ["Vanilla Sponge", "Carrot Cake"],
        ]


asyncio.run(main())
```

## Declarative eager-load trees (`ModelQuery.include`)

`ModelQuery.include(...)` combines a root `limit` / `offset` with multiple
sibling and nested child branches without Cartesian multiplication. Default
`strategy="batched"` pipelines sibling edges per depth in `<= 1 + E` queries;
`strategy="lateral_json"` compiles the entire tree into one PostgreSQL `SELECT`
using `LEFT JOIN LATERAL` and `jsonb_agg`:

```python
import asyncio
import os

import pgorm as p
from bakery import Baker, Bakery, Cake, bakery_bakers, bakery_cakes


async def main() -> None:
    async with p.Pool(os.environ["DATABASE_URL"]) as pool:
        def tree(strategy: str) -> p.ModelQuery:
            return (
                Bakery.find()
                .order_by(Bakery.col("id").asc())
                .limit(2)
                .include(
                    {
                        "cakes": {
                            "relation": bakery_cakes,
                            "query": Cake.select("id", "name", "price", "bakery_id"),
                            "order_by": Cake.col("price").asc(),
                            "limit_per_parent": 2,
                        },
                        "bakers": {
                            "relation": bakery_bakers,
                            "query": Baker.select("id", "name", "bakery_id"),
                            "order_by": Baker.col("name").asc(),
                        },
                    },
                    strategy=strategy,
                )
            )

        batched = await tree("batched").all(pool)
        budget = p.QueryBudget.record(max_queries=2, max_repeated_fingerprint=2)
        async with budget.attach(pool) as db:
            lateral = await tree("lateral_json").all(db)
        assert budget.report().total_queries == 1
        assert lateral == batched
        assert [c["name"] for c in lateral[0]["cakes"]] == ["Lemon Drizzle", "Chocolate Fudge"]


asyncio.run(main())
```

## Request-scoped batch coalescing (`BatchLoader`)

`BatchLoader` coalesces concurrent `asyncio.gather(...)` lookups within one
event-loop turn into chunked batched queries, caches results strictly for the
loader's lifetime, and closes cleanly with `async with`:

```python
import asyncio
import os

import pgorm as p
from bakery import Cake


async def main() -> None:
    async with p.Pool(os.environ["DATABASE_URL"]) as pool:
        budget = p.QueryBudget.record(max_queries=5, max_repeated_fingerprint=5)
        async with budget.attach(pool) as db:
            async with p.BatchLoader.by_id(db, Cake) as loader:
                c1, c2, c1_again = await asyncio.gather(
                    loader.load(1),
                    loader.load(2),
                    loader.load(1),
                )
                assert c1["name"] == "Chocolate Fudge"
                assert c2["name"] == "Lemon Drizzle"
                assert c1_again["name"] == "Chocolate Fudge"
        assert budget.report().total_queries == 1


asyncio.run(main())
```

## Wire pipelining (`batch`)

`batch(operations)` runs multiple independent statements over a single
connection or transaction via pgorm's wire pipelining, returning results in
submission order without checking out extra pool connections:

```python
import asyncio
import os

import pgorm as p
from bakery import Baker, Bakery


async def main() -> None:
    async with p.Pool(os.environ["DATABASE_URL"]) as pool:
        bakeries, cake_count, bakers = await pool.batch(
            [
                Bakery.find().order_by(Bakery.col("id").asc()),
                (p.sql(t"SELECT COUNT(*)::int AS total FROM cake"), "one"),
                Baker.find().order_by(Baker.col("name").asc()),
            ]
        )
        assert len(bakeries) == 2
        assert cake_count["total"] == 5
        assert len(bakers) == 3


asyncio.run(main())
```
