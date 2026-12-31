"""Tests for request-scoped BatchLoader coalescing, chunking, memoization,
cancellation isolation, and lifecycle in pgorm-python."""

import asyncio
import os
import unittest

import pgorm as p
from pgorm.models import Column, Model


class TenantId(p.Scope[int]):
    pass


class BatchLoaderTests(unittest.IsolatedAsyncioTestCase):
    def setUp(self) -> None:
        self.dsn = os.environ.get("PGORM_TEST_DSN") or os.environ.get("DATABASE_URL")
        if not self.dsn:
            self.skipTest("PGORM_TEST_DSN / DATABASE_URL not set")
        if self.dsn.rstrip("/").count("/") == 2:
            self.dsn = f"{self.dsn.rstrip('/')}/postgres"

    # [spec:pgorm:req:n-plus-one.dataloader.bindings/test]
    async def test_batch_loader_coalescing_isolation_and_lifecycle(self):
        pool = await p.connect(self.dsn, max_size=4)
        ro_pool = await p.connect_read_only(self.dsn, max_size=4)
        schema = "pgorm_py_loader"
        try:
            await pool.batch_execute(
                f"DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema};"
                f"CREATE TABLE {schema}.orgs (id INT PRIMARY KEY, tenant_id INT NOT NULL, name TEXT NOT NULL);"
                f"CREATE TABLE {schema}.posts (id INT PRIMARY KEY, org_id INT NOT NULL, title TEXT NOT NULL);"
                f"INSERT INTO {schema}.orgs VALUES (1, 10, 'Alpha'), (2, 10, 'Beta'), (3, 10, 'Gamma'), (4, 20, 'Other');"
                f"INSERT INTO {schema}.posts VALUES (10, 1, 'p1'), (11, 1, 'p2'), (12, 2, 'p3');"
            )

            Org = Model(
                "orgs",
                {
                    "id": Column("i32", primary_key=True),
                    "tenant_id": Column("i32", scope=TenantId),
                    "name": Column("text"),
                },
                schema=schema,
            )
            Post = Model(
                "posts",
                {
                    "id": Column("i32", primary_key=True),
                    "org_id": Column("i32"),
                    "title": Column("text"),
                },
                schema=schema,
            )
            org_posts = Org.has_many(Post, from_="id", to="org_id")

            # Config validation before any query.
            with self.assertRaises(TypeError):
                p.BatchLoader.custom(lambda ks: ks, max_batch_size="4")  # type: ignore[arg-type]
            with self.assertRaises(p.ConstructionError):
                p.BatchLoader.custom(lambda ks: ks, max_batch_size=0)  # type: ignore[arg-type]
            with self.assertRaises(p.ConstructionError):
                p.BatchLoader.by_id(ro_pool, Org)

            # 1. Coalescing + chunking + memoization + prime/clear/clear_all on ReadOnlyPool + QueryBudget.
            cx10 = TenantId(10)
            budget = p.QueryBudget.record(max_queries=20, max_repeated_fingerprint=10)
            async with budget.attach(ro_pool) as db:
                async with p.BatchLoader.by_id_for(db, Org, cx10, max_batch_size=2) as loader:
                    # 3 distinct keys (1, 2, 3) + 1 out-of-scope key (4) + 1 dupe (1) -> 2 chunks of 2!
                    res = await asyncio.gather(
                        loader.load(1),
                        loader.load(2),
                        loader.load(1),
                        loader.load(3),
                        loader.load(4),
                    )
                    self.assertEqual([r["name"] if r is not None else None for r in res], ["Alpha", "Beta", "Alpha", "Gamma", None])
                    self.assertEqual(budget.report().total_queries, 2)

                    # Subsequent calls hit instance cache (0 additional DB queries).
                    cached = await loader.load_many([2, 1])
                    self.assertEqual([r["name"] for r in cached], ["Beta", "Alpha"])
                    self.assertEqual(budget.report().total_queries, 2)

                    # prime / clear / clear_all behave per instance.
                    loader.prime(99, {"id": 99, "name": "Primed"})
                    self.assertEqual((await loader.load(99))["name"], "Primed")
                    loader.clear(1)
                    await loader.load(1)
                    self.assertEqual(budget.report().total_queries, 3)
                    loader.clear_all()
                    await loader.load(2)
                    self.assertEqual(budget.report().total_queries, 4)

                # Closed loader refuses further calls with LifecycleError.
                with self.assertRaises(p.LifecycleError):
                    await loader.load(1)
                with self.assertRaises(p.LifecycleError):
                    loader.prime(1, None)

                # 2. for_relation coalescing + request isolation (no global state).
                orgs = await Org.find_for(cx10).order_by(Org.col("id").asc()).all(db)
                q_before = budget.report().total_queries
                async with p.BatchLoader.for_relation(
                    db, org_posts, query=Post.find().order_by(Post.col("id").asc())
                ) as rel_loader:
                    loaded = await asyncio.gather(*(rel_loader.load(o) for o in orgs))
                    self.assertEqual(
                        [[r["title"] for r in bucket] for bucket in loaded],
                        [["p1", "p2"], ["p3"], []],
                    )
                self.assertEqual(budget.report().total_queries, q_before + 1)

            # 3. Waiter cancellation isolation & non-poisoning error handling in custom loader.
            calls: list[list[int]] = []

            async def flaky(keys: list[int]) -> list[int]:
                calls.append(list(keys))
                await asyncio.sleep(0.05)
                if 999 in keys:
                    raise RuntimeError("transient batch failure")
                return [k * 10 for k in keys]

            async with p.BatchLoader.custom(flaky) as custom:
                t1 = asyncio.create_task(custom.load(1))
                t2 = asyncio.create_task(custom.load(2))
                await asyncio.sleep(0.01)
                t1.cancel()
                with self.assertRaises(asyncio.CancelledError):
                    await t1
                # Sibling waiter in the same batch still resolves cleanly!
                self.assertEqual(await t2, 20)

                # Failed batch does not poison subsequent batches.
                with self.assertRaises(RuntimeError):
                    await custom.load(999)
                self.assertEqual(await custom.load(3), 30)

            # Mismatched custom output length raises DecodeError cleanly.
            async with p.BatchLoader.custom(lambda ks: asyncio.sleep(0, result=[])) as bad:
                with self.assertRaises(p.DecodeError):
                    await bad.load(1)
        finally:
            await pool.batch_execute(f"DROP SCHEMA IF EXISTS {schema} CASCADE;")
            await ro_pool.close()
            await pool.close()


if __name__ == "__main__":
    unittest.main()
