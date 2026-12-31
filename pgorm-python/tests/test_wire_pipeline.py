"""Tests for single-connection pipelined batch(operations) in pgorm-python."""

import asyncio
import os
import unittest

import pgorm as p
from pgorm.models import Column, Model


class WirePipelineTests(unittest.IsolatedAsyncioTestCase):
    def setUp(self) -> None:
        self.dsn = os.environ.get("PGORM_TEST_DSN") or os.environ.get("DATABASE_URL")
        if not self.dsn:
            self.skipTest("PGORM_TEST_DSN / DATABASE_URL not set")
        if self.dsn.rstrip("/").count("/") == 2:
            self.dsn = f"{self.dsn.rstrip('/')}/postgres"

    # [spec:pgorm:req:n-plus-one.wire-pipeline.bindings/test]
    async def test_batch_pipelining_readonly_budget_and_slots(self):
        pool = await p.connect(self.dsn, max_size=2)
        ro_pool = await p.connect_read_only(self.dsn, max_size=2)
        schema = "pgorm_py_pipeline"
        try:
            await pool.batch_execute(
                f"DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema};"
                f"CREATE TABLE {schema}.items (id INT PRIMARY KEY, label TEXT NOT NULL);"
                f"INSERT INTO {schema}.items VALUES (1, 'a'), (2, 'b'), (3, 'c');"
            )
            Item = Model(
                "items",
                {"id": Column("i32", primary_key=True), "label": Column("text")},
                schema=schema,
            )

            # 1. Empty batch short-circuits with zero queries; non-empty counts per statement.
            budget = p.QueryBudget.record(max_queries=20, max_repeated_fingerprint=10)
            async with budget.attach(ro_pool) as ro_db:
                self.assertEqual(await ro_db.batch([]), [])
                self.assertEqual(budget.report().total_queries, 0)

                results = await ro_db.batch(
                    [
                        Item.find().where(Item.col("id").eq(1)),
                        (p.sql(t"SELECT {10}::int AS x"), "one"),
                        (Item.find().where(Item.col("id").eq(999)), "optional"),
                    ]
                )
                self.assertEqual([r["label"] for r in results[0]], ["a"])
                self.assertEqual(results[1]["x"], 10)
                self.assertIsNone(results[2])
                self.assertEqual(budget.report().total_queries, 3)

                # Read-only handles refuse writes before sending any statement.
                before_refusal = budget.report().total_queries
                with self.assertRaises(TypeError):
                    await ro_db.batch(
                        [
                            p.sql(t"SELECT 1 AS ok"),
                            (p.sql(t"SELECT 2 AS ok"), "execute"),
                        ]
                    )
                with self.assertRaises(TypeError):
                    await ro_db.batch(
                        [
                            p.Insert(p.Table("items", schema=schema)).columns("id", "label").values(4, "d"),
                        ]
                    )
                self.assertEqual(budget.report().total_queries, before_refusal)

            # 2. Connection and Transaction single-slot enforcement + primary error precedence.
            async with await pool.acquire() as conn:
                res = await conn.batch(
                    [
                        (p.sql(t"SELECT 1 AS v"), "one"),
                        (p.sql(t"SELECT 2 AS v"), "one"),
                    ]
                )
                self.assertEqual([r["v"] for r in res], [1, 2])

                # Concurrent operation on the same Connection while batch is active -> LifecycleError.
                slow = asyncio.create_task(
                    conn.batch([(p.sql(t"SELECT 1 AS v FROM pg_sleep(0.15)"), "one")])
                )
                await asyncio.sleep(0.02)
                with self.assertRaises(p.LifecycleError):
                    await conn.one(p.sql(t"SELECT 1 AS v"))
                await slow

                # Inside a transaction, primary error is not masked by downstream 25P02.
                with self.assertRaises(p.DatabaseError) as err_ctx:
                    async with conn.transaction() as tx:
                        await tx.batch(
                            [
                                (p.sql(t"SELECT 1 / 0 AS boom"), "one"),
                                (p.sql(t"SELECT 2 AS after_boom"), "one"),
                            ]
                        )
                self.assertEqual(err_ctx.exception.sqlstate, "22012")

            # 3. ReadOnlyConnection & ReadOnlyTransaction also support batch.
            async with await ro_pool.acquire() as ro_conn:
                async with ro_conn.transaction() as ro_tx:
                    tx_res = await ro_tx.batch(
                        [
                            (p.sql(t"SELECT 7 AS a"), "one"),
                            (p.sql(t"SELECT 8 AS b"), "one"),
                        ]
                    )
                    self.assertEqual((tx_res[0]["a"], tx_res[1]["b"]), (7, 8))
        finally:
            await pool.batch_execute(f"DROP SCHEMA IF EXISTS {schema} CASCADE;")
            await ro_pool.close()
            await pool.close()


if __name__ == "__main__":
    unittest.main()
