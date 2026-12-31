"""QueryBudget, BudgetPolicy, BudgetReport, and QueryBudgetError across
Pool, ReadOnlyPool, Connection, and Transaction."""

import asyncio
import os
import unittest

import pgorm as p


class BudgetValidationTests(unittest.TestCase):
    # [spec:pgorm:req:n-plus-one.budget.bindings/test]
    def test_invalid_arguments_refused_before_query(self):
        self.assertTrue(issubclass(p.QueryBudgetError, p.PgormError))

        with self.assertRaises(TypeError):
            p.QueryBudget(policy=123)  # type: ignore[arg-type]
        with self.assertRaises(p.ConstructionError):
            p.QueryBudget(policy="ignore")
        with self.assertRaises(TypeError):
            p.QueryBudget(max_queries=True)
        with self.assertRaises(TypeError):
            p.QueryBudget(max_queries="3")  # type: ignore[arg-type]
        with self.assertRaises(p.ConstructionError):
            p.QueryBudget(max_queries=0)
        with self.assertRaises(p.ConstructionError):
            p.QueryBudget(max_repeated_fingerprint=-1)

        budget = p.QueryBudget.record(max_queries=5, max_repeated_fingerprint=2)
        with self.assertRaises(TypeError):
            budget.attach("not-a-pool")  # type: ignore[arg-type]
        with self.assertRaises(TypeError):
            budget.allow_repeated(True)
        with self.assertRaises(p.ConstructionError):
            budget.allow_repeated(0)


class BudgetLiveTests(unittest.IsolatedAsyncioTestCase):
    def setUp(self) -> None:
        self.dsn = os.environ.get("PGORM_TEST_DSN") or os.environ.get("DATABASE_URL")
        if not self.dsn:
            self.skipTest("PGORM_TEST_DSN / DATABASE_URL not set")
        if self.dsn.rstrip("/").count("/") == 2:
            self.dsn = f"{self.dsn.rstrip('/')}/postgres"

    # [spec:pgorm:req:n-plus-one.budget.bindings/test]
    async def test_budget_scoping_fingerprint_grouping_and_exemptions(self):
        pool = await p.connect(self.dsn, max_size=2)
        ro_pool = await p.connect_read_only(self.dsn, max_size=2)
        try:
            # Error policy refuses repeated fingerprint before server without corrupting connection.
            err_budget = p.QueryBudget.error(max_queries=10, max_repeated_fingerprint=2)
            async with err_budget.attach(pool) as db:
                await db.one(p.sql(t"SELECT {1}::int AS n"))
                await db.one(p.sql(t"SELECT {2}::int AS n"))
                with self.assertRaises(p.QueryBudgetError) as ctx:
                    await db.one(p.sql(t"SELECT {3}::int AS n"))
                self.assertEqual(ctx.exception.kind, "repeated_fingerprint")
                self.assertEqual(ctx.exception.observed, 3)
                self.assertEqual(ctx.exception.limit, 2)
                self.assertIsInstance(ctx.exception.fingerprint, p.QueryFingerprint)

                # Scoped allow_repeated temporarily raises the repeat bound and restores it.
                with err_budget.allow_repeated(5):
                    row = await db.one(p.sql(t"SELECT {4}::int AS n"))
                    self.assertEqual(row["n"], 4)

                # After scope exit, prior limit (2) is restored.
                with self.assertRaises(p.QueryBudgetError):
                    await db.one(p.sql(t"SELECT {5}::int AS n"))

            # Detached scoped pool refuses further use, while underlying pool stays open & unbudgeted.
            with self.assertRaises(p.LifecycleError):
                await db.one(p.sql(t"SELECT 1"))
            unbudgeted = await pool.one(p.sql(t"SELECT 42 AS v"))
            self.assertEqual(unbudgeted["v"], 42)
            self.assertEqual(err_budget.report().total_queries, 3)

            # ReadOnlyPool preserves read-only typing and counts queries in budget.
            ro_budget = p.QueryBudget.record(max_queries=3, max_repeated_fingerprint=1)
            async with ro_budget.attach(ro_pool) as ro_db:
                await ro_db.one(p.sql(t"SELECT {10}::int AS v"))
                await ro_db.one(p.sql(t"SELECT {20}::int AS v"))
                self.assertFalse(hasattr(ro_db, "execute"))
                with self.assertRaises(TypeError):
                    await ro_db.one("SELECT 1")  # type: ignore[arg-type]
            ro_report = ro_budget.report()
            self.assertEqual(ro_report.total_queries, 2)
            self.assertEqual(len(ro_report.fingerprints), 1)
            self.assertEqual(ro_report.fingerprints[0]["count"], 2)
            self.assertIsInstance(ro_report.fingerprints[0]["fingerprint"], p.QueryFingerprint)
            self.assertEqual(len(ro_report.violations), 1)
            with self.assertRaises(p.QueryBudgetError) as assert_ctx:
                ro_report.assert_within(max_queries=3, max_repeated_fingerprint=1)
            self.assertIn("count=2", str(assert_ctx.exception))

            # Connection and Transaction scoping + budget.scope(...) helper.
            tx_budget = p.QueryBudget.error(max_queries=4, max_repeated_fingerprint=2)
            async with await pool.acquire() as conn:
                val = await tx_budget.scope(
                    conn, lambda c: c.one(p.sql(t"SELECT 7 AS v FROM (VALUES (1)) AS t(k)"))
                )
                self.assertEqual(val["v"], 7)
                async with conn.transaction() as tx:
                    async with tx_budget.attach(tx) as btx:
                        await btx.one(p.sql(t"SELECT {1}::int AS x"))
                        await btx.one(p.sql(t"SELECT {2}::int AS x"))
                        with self.assertRaises(p.QueryBudgetError):
                            await btx.one(p.sql(t"SELECT {3}::int AS x"))
                    # Transaction stays healthy after pre-dispatch budget refusal.
                    still_ok = await tx.one(p.sql(t"SELECT 99 AS y"))
                    self.assertEqual(still_ok["y"], 99)
            tx_budget.assert_within(max_queries=4, max_repeated_fingerprint=2)
        finally:
            await ro_pool.close()
            await pool.close()


if __name__ == "__main__":
    unittest.main()
