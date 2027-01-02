# Query ergonomics

This chapter is the Python dialect of the Rust guide's
[Query ergonomics](../../docs/guide/27-query-ergonomics.md) chapter covering
pipeline extensions, ad-hoc scoped joins on `ModelQuery`, and PostgreSQL
full-text search plus `pg_trgm` expression helpers.

## Pipeline extensions

`pgorm.pipeline` provides direct scoped joins (`join_for` / `join_for_with`),
parameterized array membership (`eq_any` / `ne_all`), conditional aggregates
(`filter_agg` / `.filter`), `distinct_on`, subquery predicates (`exists` /
`not_exists` / `in_subquery`), recursive `loop_step` (`WITH RECURSIVE`), and
row-level locking (`lock` / `lock_shared` / `lock_exclusive`), which refuses
read-only pools, connections, and transactions before sending SQL:

```python
import asyncio
import os

import pgorm as p
import pgorm.pipeline as pl
from bakery import Bakery, Cake


async def main() -> None:
    async with p.Pool(os.environ["DATABASE_URL"]) as pool:
        # eq_any (= ANY($1)) and filter_agg (FILTER (WHERE ...))
        filtered = await (
            pl.from_(Cake)
            .filter(pl.col(Cake, "id").eq_any([1, 2, 3]))
            .group(pl.col(Cake, "bakery_id"))
            .aggregate(
                pl.filter_agg(
                    pl.count_rows(),
                    pl.col(Cake, "gluten_free") == True,
                ).as_("gf_count")
            )
            .sort(pl.col(Cake, "bakery_id").asc())
            .all(pool)
        )
        assert [r["gf_count"] for r in filtered] == [1, 0]

        # distinct_on
        top = await (
            pl.from_(Cake)
            .sort(pl.col(Cake, "price").desc())
            .distinct_on(pl.col(Cake, "bakery_id"))
            .select(pl.col(Cake, "bakery_id").as_("bakery_id"), pl.col(Cake, "name").as_("name"))
            .sort(pl.alias("bakery_id").asc())
            .all(pool)
        )
        assert [r["name"] for r in top] == ["Chocolate Torte", "Carrot Cake"]

        # Correlated EXISTS subquery predicate
        sub = pl.from_(Cake).filter(
            (pl.col(Cake, "bakery_id") == pl.col(Bakery, "id"))
            & (pl.col(Cake, "gluten_free") == True)
        )
        bakeries = await (
            pl.from_(Bakery)
            .filter(pl.exists(sub))
            .select(pl.col(Bakery, "name").as_("name"))
            .sort(pl.col(Bakery, "id").asc())
            .all(pool)
        )
        assert [r["name"] for r in bakeries] == ["Sunrise", "Moonlight"]

        # Row locks require a writable handle and refuse ReadOnlyPool
        locked = (
            pl.from_(Bakery)
            .filter(pl.col(Bakery, "id") == 1)
            .lock(p.LockStrength.Update, wait=p.LockWait.SkipLocked)
        )
        async with pool.transaction() as tx:
            rows = await locked.all(tx)
            assert len(rows) == 1

        refused = False
        try:
            await locked.all(pool.read_only())
        except TypeError:
            refused = True
        assert refused


asyncio.run(main())
```

### Direct scoped joins (`join_for`) and recursive `loop_step`

`Pipeline.join_for(cx, model, on)` joins a scoped model directly without
wrapping the right-hand side in a CTE, ANDing scope predicates into `ON`.
`Pipeline.loop_step(fn)` lowers to PostgreSQL `WITH RECURSIVE`:

```python
import asyncio
import os

import pgorm as p
import pgorm.pipeline as pl
from bakery import Bakery, Cake


async def main() -> None:
    async with p.Pool(os.environ["DATABASE_URL"]) as pool:
        await pool.batch_execute(
            "CREATE TEMP TABLE py_qe_node (id integer PRIMARY KEY, parent_id integer);"
            "INSERT INTO py_qe_node VALUES (1, NULL), (2, 1), (3, 2);"
        )
        nodes = p.Table("py_qe_node")
        async with pool.acquire() as conn:
            await conn.batch_execute(
                "CREATE TEMP TABLE py_qe_node (id integer PRIMARY KEY, parent_id integer);"
                "INSERT INTO py_qe_node VALUES (1, NULL), (2, 1), (3, 2);"
            )
            walked = await (
                pl.from_(nodes)
                .filter(pl.col("py_qe_node", "parent_id").is_null())
                .loop_step(
                    lambda step: step.join(
                        nodes, pl.this("id") == pl.that("parent_id")
                    ).select(
                        pl.that("id").as_("id"),
                        pl.that("parent_id").as_("parent_id"),
                    )
                )
                .select(pl.alias("id"))
                .sort(pl.alias("id").asc())
                .all(conn)
            )
            assert [r["id"] for r in walked] == [1, 2, 3]


asyncio.run(main())
```

## Ad-hoc scoped entity joins (`inner_join_entity`)

`ModelQuery.inner_join_entity`, `left_join_entity`, and `right_join_entity`
join any declared `Model` without pre-declaring a `Relation`, enforcing the
joined model's scopes and visibility gates under the query's `ScopeContext`:

```python
import asyncio
import os

import pgorm as p
from bakery import Bakery, Cake


async def main() -> None:
    async with p.Pool(os.environ["DATABASE_URL"]) as pool:
        rows = await (
            Bakery.find()
            .inner_join_entity(Cake, Bakery.col("id") == Cake.col("bakery_id"))
            .order_by(Bakery.col("id").asc(), Cake.col("id").asc())
            .all(pool)
        )
        assert len(rows) == 5


asyncio.run(main())
```

## Full-text search and `pg_trgm` helpers

Top-level `ts_headline`, `setweight`, `similarity`, `word_similarity`,
`strict_word_similarity`, and `show_trgm` compose with `Select` alongside
`Expr.similarity(...)` and `Expr.similarity_distance(...)`:

```python
import asyncio
import os

import pgorm as p


async def main() -> None:
    async with p.Pool(os.environ["DATABASE_URL"]) as pool:
        await pool.batch_execute("CREATE EXTENSION IF NOT EXISTS pg_trgm")
        doc = p.bind("PostgreSQL full text search with Python and pgorm")
        tsq = p.func("websearch_to_tsquery", p.bind("english"), p.bind("python postgresql"))
        stmt = p.select(
            p.ts_headline(doc, tsq, config=p.bind("english"), options=p.bind("StartSel=[, StopSel=]")).as_("excerpt"),
            p.similarity(p.bind("postgresql"), p.bind("postgre")).as_("sim"),
        )
        row = await pool.one(stmt)
        assert "[PostgreSQL]" in row["excerpt"]
        assert float(row["sim"]) > 0.5


asyncio.run(main())
```
