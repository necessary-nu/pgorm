"""Streams and cancelled queries must leave no uncertain pooled connection."""

import asyncio
import gc
import os
import unittest

import pgorm as p


class Counted:
    """A native stream whose batch pulls and end reports are counted."""

    def __init__(self, native):
        self.native = native
        self.batches = 0
        self.ends = 0

    def next(self):
        self.batches += 1
        return self.native.next()

    def end(self):
        self.ends += 1
        return self.native.end()

    def __getattr__(self, name):
        return getattr(self.native, name)


def counted(rows):
    rows._native = Counted(rows._native)
    return rows


class Closes:
    """A native connection whose closes, each a wait on the native runtime, are counted."""

    def __init__(self, native):
        self.native = native
        self.closes = 0

    def close(self):
        self.closes += 1
        return self.native.close()

    def __getattr__(self, name):
        return getattr(self.native, name)


class Hooks(p.NoOpMetrics):
    """The hooks a collector is called with, in order."""

    def __init__(self):
        self.hooks = []

    def record_query_success(self, query, duration, rows):
        self.hooks.append("ok")

    def record_connection_acquired(self, duration):
        self.hooks.append("acquired")


class StreamTests(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        self.pool = p.Pool(os.environ["PGORM_TEST_DSN"], max_size=1, acquire_timeout=0.5)

    async def asyncTearDown(self):
        await asyncio.wait_for(self.pool.close(), 2)

    # [spec:pgorm:req:bindings.streams+3/test]
    async def test_stream_exhaustion_releases_pool_lease(self):
        stream = await self.pool.stream(p.RawSQL("SELECT generate_series(1, 20) AS n"))
        with self.assertRaises(p.TimeoutError):
            await self.pool.acquire()
        self.assertEqual([row["n"] async for row in stream], list(range(1, 21)))
        self.assertTrue(stream.closed)
        self.assertTrue(await self.pool.ping())

    # [spec:pgorm:req:bindings.streams+3/test]
    async def test_pool_stream_end_has_returned_its_connection(self):
        pid_sql = p.RawSQL("SELECT pg_backend_pid() AS pid")
        for instrumented in (False, True):
            plain = p.Pool(os.environ["PGORM_TEST_DSN"], max_size=1, acquire_timeout=1)
            hooks = Hooks()
            pool = p.InstrumentedPool(plain, hooks) if instrumented else plain
            try:
                rows = await pool.stream(pid_sql)
                rows._connection._native = Closes(rows._connection._native)
                pid = (await anext(rows))["pid"]
                self.assertEqual(pool.status(), (1, 1, 0, 0))
                with self.assertRaises(StopAsyncIteration):
                    await anext(rows)
                self.assertEqual(pool.status(), (1, 1, 1, 0))
                self.assertEqual(rows._connection._native.closes, 0)
                async with pool.connection() as connection:
                    self.assertEqual((await connection.one(pid_sql))["pid"], pid)

                early = await pool.stream(p.RawSQL("SELECT pg_backend_pid() AS pid FROM generate_series(1, 100000)"))
                discarded = (await anext(early))["pid"]
                await early.aclose()
                self.assertNotEqual((await pool.one(pid_sql))["pid"], discarded)

                last = await pool.stream(pid_sql)
                closing = (await anext(last))["pid"]
                with self.assertRaises(StopAsyncIteration):
                    await anext(last)
                await asyncio.wait_for(pool.close(), 2)
                self.assertEqual(pool.status(), (0, 0, 0, 0))
                gone = p.RawSQL("SELECT count(*)::int4 AS live FROM pg_stat_activity WHERE pid = $1::int4", [closing])
                for _ in range(150):
                    if (await self.pool.one(gone))["live"] == 0:
                        break
                    await asyncio.sleep(0.02)
                else:
                    self.fail("the closed pool's connection is still open")
                if instrumented:
                    self.assertEqual(hooks.hooks, ["acquired", "ok"] * 5)
            finally:
                await plain.close()

    # [spec:pgorm:req:bindings.streams+3/test]
    async def test_connection_stream_reserves_and_releases_owner(self):
        async with self.pool.connection() as connection:
            before = await connection.one(p.RawSQL("SELECT pg_backend_pid() AS pid"))
            stream = await connection.stream(p.RawSQL("SELECT generate_series(1, 3) AS n"))
            with self.assertRaises(p.LifecycleError):
                await connection.ping()
            self.assertEqual(len([row async for row in stream]), 3)
            after = await connection.one(p.RawSQL("SELECT pg_backend_pid() AS pid"))
            self.assertEqual(before["pid"], after["pid"])

    # [spec:pgorm:req:bindings.streams+3/test]
    async def test_early_close_discards_incomplete_query(self):
        async with self.pool.connection() as connection:
            before = (await connection.one(p.RawSQL("SELECT pg_backend_pid() AS pid")))["pid"]
            async with await connection.stream(p.RawSQL("SELECT generate_series(1, 1000000) AS n")) as rows:
                self.assertEqual((await anext(rows))["n"], 1)
            self.assertTrue(connection.closed)
        after = (await self.pool.one(p.RawSQL("SELECT pg_backend_pid() AS pid")))["pid"]
        self.assertNotEqual(before, after)

    # [spec:pgorm:req:bindings.cancellation/test]
    async def test_idle_stream_does_not_block_owner_shutdown(self):
        for close_pool in (False, True):
            pool = p.Pool(os.environ["PGORM_TEST_DSN"], max_size=1)
            try:
                connection = await pool.acquire()
                rows = await connection.stream(p.RawSQL("SELECT generate_series(1, 1000000) AS n"))
                await asyncio.wait_for(pool.close() if close_pool else connection.close(), 1)
                with self.assertRaises(p.LifecycleError):
                    await anext(rows)
                await rows.aclose()
            finally:
                await pool.close()

    # [spec:pgorm:req:bindings.streams+3/test]
    async def test_stream_abandonment_releases_without_async_cleanup(self):
        rows = await self.pool.stream(p.RawSQL("SELECT generate_series(1, 1000000) AS n"))
        self.assertEqual((await anext(rows))["n"], 1)
        del rows
        gc.collect()
        self.assertTrue(await asyncio.wait_for(self.pool.ping(), 1))

    # [spec:pgorm:req:bindings.streams+3/test]
    async def test_decode_failure_is_not_stream_exhaustion(self):
        rows = await self.pool.stream(p.RawSQL("SELECT timetz '12:00+02' AS n"))
        with self.assertRaises(p.DecodeError):
            await anext(rows)
        self.assertTrue(rows.closed)
        self.assertTrue(await self.pool.ping())

    # [spec:pgorm:req:bindings.streams+3/test]
    async def test_database_failure_keeps_sqlstate(self):
        with self.assertRaises(p.DatabaseError) as caught:
            rows = await self.pool.stream(p.RawSQL("SELECT 1/0 AS n"))
            await anext(rows)
        self.assertEqual(caught.exception.sqlstate, "22012")
        self.assertTrue(await self.pool.ping())

    # [spec:pgorm:req:bindings.cancellation/test]
    async def test_cancelled_query_discards_native_connection(self):
        connection = await self.pool.acquire()
        before = (await connection.one(p.RawSQL("SELECT pg_backend_pid() AS pid")))["pid"]
        query = asyncio.create_task(connection.query(p.RawSQL("SELECT pg_sleep(30)")))
        await asyncio.sleep(0.05)
        self.assertFalse(query.done())
        query.cancel()
        with self.assertRaises(asyncio.CancelledError):
            await asyncio.wait_for(query, 1)
        await asyncio.wait_for(connection.close(), 1)
        after = (await self.pool.one(p.RawSQL("SELECT pg_backend_pid() AS pid")))["pid"]
        self.assertNotEqual(before, after)

    # [spec:pgorm:req:bindings.cancellation/test]
    async def test_pool_shutdown_interrupts_active_query(self):
        query = asyncio.create_task(self.pool.query(p.RawSQL("SELECT pg_sleep(30)")))
        await asyncio.sleep(0.05)
        await asyncio.wait_for(self.pool.close(), 1)
        with self.assertRaises(p.LifecycleError):
            await asyncio.wait_for(query, 1)

    # [spec:pgorm:req:bindings.cancellation/test]
    async def test_cancellation_interrupts_a_pending_stream_pull(self):
        # Large rows flush the initial response before a later row sleeps.
        # Consume in one task because PostgreSQL may flush a partial final row.
        query = p.RawSQL(
            "WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM seq WHERE n<4) "
            "SELECT n, repeat('x', 16384) AS padding FROM seq "
            "WHERE CASE WHEN n<3 THEN true ELSE pg_sleep(30) IS NULL END"
        )
        rows = await asyncio.wait_for(self.pool.stream(query), 2)
        seen = []

        async def consume():
            async for row in rows:
                seen.append(row["n"])

        pending = asyncio.create_task(consume())
        await asyncio.sleep(0.05)
        self.assertFalse(pending.done())
        self.assertTrue(seen)
        self.assertEqual(seen[0], 1)
        pending.cancel()
        with self.assertRaises(asyncio.CancelledError):
            await asyncio.wait_for(pending, 1)
        self.assertTrue(rows.closed)
        self.assertTrue(await asyncio.wait_for(self.pool.ping(), 1))

    # [spec:pgorm:req:bindings.streams+3/test]
    async def test_late_database_error_preserves_prior_rows(self):
        query = p.RawSQL("SELECT CASE WHEN n=3 THEN 1/(n-3) ELSE n END AS n FROM generate_series(1, 3) AS n")
        rows = await self.pool.stream(query)
        self.assertEqual((await anext(rows))["n"], 1)
        self.assertEqual((await anext(rows))["n"], 2)
        with self.assertRaises(p.DatabaseError) as caught:
            await anext(rows)
        self.assertEqual(caught.exception.sqlstate, "22012")
        self.assertTrue(await self.pool.ping())

    # [spec:pgorm:req:bindings.streams+3/test]
    async def test_rows_before_a_decode_failure_come_first(self):
        rows = await self.pool.stream(p.RawSQL(
            "SELECT CASE WHEN n < 3 THEN n::numeric ELSE 1e-40 END AS v FROM generate_series(1, 4) AS n"
        ))
        seen = []
        with self.assertRaises(p.DecodeError):
            async for row in rows:
                seen.append(str(row["v"]))
        self.assertEqual(seen, ["1", "2"])
        self.assertTrue(rows.closed)
        self.assertTrue(await self.pool.ping())

    # [spec:pgorm:req:bindings.streams+3/test]
    async def test_owner_close_drops_held_rows(self):
        for close_pool in (False, True):
            pool = p.Pool(os.environ["PGORM_TEST_DSN"], max_size=1)
            try:
                connection = await pool.acquire()
                rows = await connection.stream(p.RawSQL("SELECT generate_series(1, 1000000) AS n"))
                self.assertEqual((await anext(rows))["n"], 1)
                await asyncio.wait_for(pool.close() if close_pool else connection.close(), 1)
                with self.assertRaises(p.LifecycleError):
                    await anext(rows)
                self.assertTrue(rows.closed)
            finally:
                await pool.close()

    # [spec:pgorm:req:bindings.streams+3/test]
    async def test_batch_end_needs_no_further_pull(self):
        async with self.pool.connection() as connection:
            rows = counted(await connection.stream(p.RawSQL("SELECT 7 AS n")))
            self.assertEqual((await anext(rows))["n"], 7)
            with self.assertRaises(p.LifecycleError):
                await connection.ping()
            with self.assertRaises(StopAsyncIteration):
                await anext(rows)
            self.assertEqual((rows._native.batches, rows._native.ends), (1, 1))
            self.assertTrue(rows.closed)
            self.assertFalse(connection.closed)
            self.assertTrue(await connection.ping())
            rows = counted(await connection.stream(p.RawSQL("SELECT generate_series(1, 128) AS n")))
            self.assertEqual([(await anext(rows))["n"] for _ in range(128)], list(range(1, 129)))
            with self.assertRaises(p.LifecycleError):
                await connection.ping()
            pulled = rows._native.batches
            with self.assertRaises(StopAsyncIteration):
                await anext(rows)
            self.assertEqual((rows._native.batches, rows._native.ends), (pulled, 1))
            self.assertTrue(await connection.ping())

    # [spec:pgorm:req:bindings.streams+3/test]
    async def test_batch_failure_follows_rows_without_pull(self):
        rows = counted(await self.pool.stream(p.RawSQL(
            "SELECT CASE WHEN n = 3 THEN 1 / (n - 3) ELSE n END AS n FROM generate_series(1, 3) AS n"
        )))
        seen = []
        with self.assertRaises(p.DatabaseError) as caught:
            async for row in rows:
                seen.append(row["n"])
        self.assertEqual(caught.exception.sqlstate, "22012")
        self.assertEqual(seen, [1, 2])
        self.assertEqual((rows._native.batches, rows._native.ends), (1, 1))
        self.assertTrue(await self.pool.ping())
        rows = counted(await self.pool.stream(p.RawSQL(
            "SELECT CASE WHEN n < 3 THEN n::numeric ELSE 1e-40 END AS v FROM generate_series(1, 4) AS n"
        )))
        decoded = []
        with self.assertRaises(p.DecodeError):
            async for row in rows:
                decoded.append(str(row["v"]))
        self.assertEqual(decoded, ["1", "2"])
        self.assertEqual((rows._native.batches, rows._native.ends), (1, 1))
        self.assertTrue(await self.pool.ping())

    # [spec:pgorm:req:bindings.streams+3/test]
    async def test_close_before_carried_end_reports_close(self):
        for close_pool in (False, True):
            pool = p.Pool(os.environ["PGORM_TEST_DSN"], max_size=1)
            try:
                connection = await pool.acquire()
                rows = counted(await connection.stream(p.RawSQL("SELECT generate_series(1, 3) AS n")))
                self.assertEqual((await anext(rows))["n"], 1)
                await asyncio.wait_for(pool.close() if close_pool else connection.close(), 1)
                with self.assertRaisesRegex(p.LifecycleError, "pool is closed" if close_pool else "connection is closed"):
                    await anext(rows)
                self.assertTrue(rows.closed)
                self.assertEqual((rows._native.batches, rows._native.ends), (1, 1))
                with self.assertRaises(StopAsyncIteration):
                    await anext(rows)
            finally:
                await pool.close()
        rows = None
        with self.assertRaises(p.LifecycleError):
            async with self.pool.connection() as connection:
                async with connection.transaction() as tx:
                    rows = await tx.stream(p.RawSQL("SELECT generate_series(1, 3) AS n"))
                    self.assertEqual((await anext(rows))["n"], 1)
        assert rows is not None
        with self.assertRaisesRegex(p.LifecycleError, "closed"):
            await anext(rows)
        self.assertTrue(rows.closed)

    # [spec:pgorm:req:bindings.streams+3/test]
    async def test_transaction_stream_reserved_until_end_reported(self):
        async with self.pool.connection() as connection:
            async with connection.transaction() as tx:
                rows = counted(await tx.stream(p.RawSQL("SELECT generate_series(1, 2) AS n")))
                self.assertEqual([(await anext(rows))["n"], (await anext(rows))["n"]], [1, 2])
                with self.assertRaises(p.LifecycleError):
                    await tx.one(p.RawSQL("SELECT 1 AS one"))
                with self.assertRaises(StopAsyncIteration):
                    await anext(rows)
                self.assertEqual((rows._native.batches, rows._native.ends), (1, 1))
                self.assertEqual((await tx.one(p.RawSQL("SELECT 18 AS n")))["n"], 18)

    # [spec:pgorm:req:python.runtime+2/test]
    async def test_foreign_loop_does_not_consume_stream(self):
        rows = await self.pool.stream(p.RawSQL("SELECT generate_series(1, 3) AS n"))
        for action in (lambda: anext(rows), rows.aclose):
            def foreign():
                return asyncio.run(action())
            with self.assertRaises(p.LifecycleError):
                await asyncio.wait_for(asyncio.to_thread(foreign), 1)
        self.assertFalse(rows.closed)
        self.assertEqual([row["n"] async for row in rows], [1, 2, 3])

    # [spec:pgorm:req:python.truth-testing+5/test]    a stream's truth would not say whether rows remain
    async def test_result_stream_refuses_truth_testing(self):
        async with await self.pool.stream(p.RawSQL("SELECT 1 AS n")) as rows:
            with self.assertRaises(p.ConstructionError):
                bool(rows)
            self.assertEqual([row["n"] async for row in rows], [1])
        with self.assertRaises(p.ConstructionError):
            bool(rows)


if __name__ == "__main__":
    unittest.main()
