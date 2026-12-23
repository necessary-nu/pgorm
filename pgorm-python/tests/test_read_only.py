"""Read-only pools, connections, transactions and downgrade views: static and
runtime refusal of writes while allowing reads."""

import gc
import os
import unittest

import pgorm as p
import pgorm.pipeline as pl
import pgorm.schema as s

SCHEMA = "python_read_only"


class Recorder(p.NoOpMetrics):
    def __init__(self) -> None:
        self.events: list[tuple[object, ...]] = []

    def record_query_success(self, query, duration, rows):
        self.events.append(("ok", query.operation, query.sql, rows))

    def record_query_error(self, query, duration, error):
        self.events.append(("error", query.operation, query.sql, type(error)))

    def record_connection_acquired(self, duration):
        self.events.append(("acquired",))

    def record_transaction_begin(self, duration):
        self.events.append(("begin",))

    def record_transaction_commit(self, duration):
        self.events.append(("commit",))

    def record_transaction_rollback(self, duration):
        self.events.append(("rollback",))


class ReadOnlyTests(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self) -> None:
        self.dsn = os.environ["PGORM_TEST_DSN"]
        self.pool = await p.connect(self.dsn, max_size=2)
        await self.pool.batch_execute(
            f"""
            DROP SCHEMA IF EXISTS {SCHEMA} CASCADE;
            CREATE SCHEMA {SCHEMA};
            CREATE TABLE {SCHEMA}.item (
                id integer PRIMARY KEY,
                name text NOT NULL
            );
            INSERT INTO {SCHEMA}.item VALUES (1, 'bread'), (2, 'cake');
            CREATE FUNCTION {SCHEMA}.sneaky_write() RETURNS integer
            LANGUAGE plpgsql AS $$
            BEGIN
                INSERT INTO {SCHEMA}.item VALUES (99, 'sneaky');
                RETURN 99;
            END;
            $$;
            """
        )
        self.ro_pool = await p.connect_read_only(self.dsn, max_size=2, tag="ro-test")
        self.table = p.Table("item", schema=SCHEMA)
        self.model = p.Model(
            "item",
            {
                "id": p.Column("i32", primary_key=True),
                "name": p.Column("text"),
            },
            schema=SCHEMA,
        )

    async def asyncTearDown(self) -> None:
        await self.ro_pool.close()
        await self.pool.batch_execute(f"DROP SCHEMA IF EXISTS {SCHEMA} CASCADE")
        await self.pool.close()

    async def test_session_starts_read_only(self) -> None:
        self.assertEqual(self.ro_pool.tag, "ro-test")
        self.assertTrue(await self.ro_pool.ping())
        row = await self.ro_pool.one(p.sql(t"SHOW default_transaction_read_only"))
        self.assertEqual(row["default_transaction_read_only"], "on")
        # A SELECT calling a volatile function that writes is refused by PostgreSQL with 25006.
        with self.assertRaises(p.DatabaseError) as err:
            await self.ro_pool.one(p.sql(t"SELECT python_read_only.sneaky_write() AS v"))
        self.assertEqual(err.exception.sqlstate, "25006")
        self.assertEqual(await self.model.find().count(self.ro_pool), 2)

    async def test_reads_succeed_across_handles_and_views(self) -> None:
        select_q = p.select(p.col("id"), p.col("name")).from_(self.table).order_by(p.col("id").asc())
        checked_sql = p.sql(t"SELECT id, name FROM python_read_only.item WHERE id = {1}")
        prql_q = p.prql(f"from {SCHEMA}.item | filter id == 1 | select {{id, name}}")
        pipe_q = pl.from_(self.model).sort(pl.col("item", "id")).into_model(self.model)

        async def check_reads(handle) -> None:
            rows = await handle.query(select_q)
            self.assertEqual([r["name"] for r in rows], ["bread", "cake"])
            one = await handle.one(checked_sql)
            self.assertEqual(one["name"], "bread")
            opt = await handle.optional(prql_q)
            self.assertIsNotNone(opt)
            self.assertEqual(opt["name"], "bread")
            stream = await handle.stream(select_q)
            self.assertEqual([r["id"] async for r in stream], [1, 2])

            m_rows = await self.model.find().order_by(self.model.col("id").asc()).all(handle)
            self.assertEqual([r["name"] for r in m_rows], ["bread", "cake"])
            self.assertEqual(await self.model.find().count(handle), 2)
            m_stream = await self.model.find().order_by(self.model.col("id").asc()).stream(handle)
            self.assertEqual([r["id"] async for r in m_stream], [1, 2])
            p_rows = await pipe_q.all(handle)
            self.assertEqual([r["name"] for r in p_rows], ["bread", "cake"])
            by_stmt = await self.model.find_by_statement(checked_sql).one(handle)
            self.assertEqual(by_stmt["name"], "bread")
            await handle.verify(checked_sql, self.model)
            copy_out = await handle.copy_out(p.CopyTo(self.table, "csv"))
            data = b"".join([chunk async for chunk in copy_out])
            self.assertIn(b"bread", data)
            cols = await handle.copy_out_columns(p.CopyTo(self.table, "csv"))
            self.assertEqual([c.name for c in cols], ["id", "name"])
            migrations = s.Migrations([s.SqlMigration("m1", "SELECT 1")])
            self.assertEqual(len(await migrations.get_pending_migrations(handle)), 1)

        await check_reads(self.ro_pool)
        async with self.ro_pool.connection() as ro_conn:
            await check_reads(ro_conn)
            async with ro_conn.transaction() as ro_tx:
                await check_reads(ro_tx)
                async with ro_tx.transaction() as sp:
                    await check_reads(sp)
            async with ro_conn.read_only_transaction(isolation="repeatable_read") as ro_tx:
                await check_reads(ro_tx)
            async with ro_conn.snapshot() as snap:
                await check_reads(snap)

        # Downgraded views from writable Pool / Connection / Transaction
        await check_reads(self.pool.read_only())
        async with self.pool.connection() as conn:
            ro_view = conn.read_only()
            await check_reads(ro_view)
            del ro_view
            gc.collect()
            # Dropping the downgraded view must NOT close the underlying connection!
            self.assertFalse(conn.closed)
            self.assertTrue(await conn.ping())
            async with conn.read_only_transaction() as ro_tx:
                await check_reads(ro_tx)
            async with conn.snapshot() as snap:
                await check_reads(snap)
            async with conn.transaction() as tx:
                tx_view = tx.read_only()
                await check_reads(tx_view)
                del tx_view
                gc.collect()
                self.assertFalse(tx.closed)
                await tx.query(select_q)

    async def test_writes_raise_type_error_before_sql(self) -> None:
        recorder = Recorder()
        ro_inst = p.InstrumentedReadOnlyPool(self.ro_pool, recorder)
        # First verify InstrumentedReadOnlyPool records a read
        self.assertEqual(await self.model.find().count(ro_inst), 2)
        recorder.events.clear()

        async def check_refused(handle) -> None:
            # Direct query/stream of write / locking / unclassified statements
            write_stmts = [
                p.insert(self.table).columns("id", "name").values(3, "x"),
                p.update(self.table).set("name", "x").all_rows(),
                p.delete(self.table).all_rows(),
                p.RawSQL("SELECT 1"),
                p.sql(t"INSERT INTO python_read_only.item VALUES ({3}, {'x'})"),
                p.sql(t"SELECT id FROM python_read_only.item FOR UPDATE"),
                p.select(p.col("id")).from_(self.table).lock(p.LockStrength.Update),
                p.select(p.col("id")).from_(self.table).lock(p.LockStrength.Share),
                p.select(p.col("id")).from_(p.Table("w")).with_(
                    p.With("w", p.delete(self.table).all_rows().returning(p.col("id")))
                ),
                p.insert(self.table).columns("id", "name").values(3, "x").inspect(),
                p.RawSQL("SELECT 1").inspect(),
            ]
            for stmt in write_stmts:
                with self.subTest(handle=type(handle).__name__, stmt=stmt):
                    with self.assertRaises(TypeError):
                        await handle.query(stmt)  # type: ignore[arg-type]
                    with self.assertRaises(TypeError):
                        await handle.one(stmt)  # type: ignore[arg-type]
                    with self.assertRaises(TypeError):
                        await handle.optional(stmt)  # type: ignore[arg-type]
                    with self.assertRaises(TypeError):
                        await handle.stream(stmt)  # type: ignore[arg-type]

            # Model writes & locking queries & unclassified raw reads
            with self.assertRaises(TypeError):
                await self.model.insert({"id": 3, "name": "x"}).execute(handle)  # type: ignore[arg-type]
            with self.assertRaises(TypeError):
                await self.model.insert({"id": 3, "name": "x"}).returning().one(handle)  # type: ignore[arg-type]
            with self.assertRaises(TypeError):
                await self.model.insert({"id": 3, "name": "x"}).returning_upsert(handle)  # type: ignore[arg-type]
            with self.assertRaises(TypeError):
                await self.model.insert({"id": 3, "name": "x"}).on_conflict_do_nothing().execute(handle)  # type: ignore[arg-type]
            with self.assertRaises(TypeError):
                await self.model.insert_many([]).execute(handle)  # type: ignore[arg-type]
            with self.assertRaises(TypeError):
                await self.model.update({"name": "x"}).all_rows().execute(handle)  # type: ignore[arg-type]
            with self.assertRaises(TypeError):
                await self.model.update({"name": "x"}).all_rows().returning_changes(handle)  # type: ignore[arg-type]
            with self.assertRaises(TypeError):
                await self.model.delete().all_rows().execute(handle)  # type: ignore[arg-type]
            with self.assertRaises(TypeError):
                await self.model.active({"id": 3, "name": "x"}).insert(handle)  # type: ignore[arg-type]
            with self.assertRaises(TypeError):
                await self.model.active({"id": 1, "name": "x"}).update(handle)  # type: ignore[arg-type]
            with self.assertRaises(TypeError):
                await self.model.active({"id": 1}).delete(handle)  # type: ignore[arg-type]
            with self.assertRaises(TypeError):
                await self.model.find().lock(p.LockStrength.Update).all(handle)
            with self.assertRaises(TypeError):
                await self.model.find_by_statement(p.RawSQL("SELECT id, name FROM python_read_only.item")).all(handle)

            # Native write helpers refused directly too
            with self.assertRaises(TypeError):
                await p._native._batch_execute(handle, "SELECT 1")
            with self.assertRaises(TypeError):
                await s.Migrations([]).install(handle)  # type: ignore[arg-type]

        await check_refused(ro_inst)
        with self.assertRaises(TypeError):
            async with ro_inst.transaction(mode="read_write"):  # type: ignore[arg-type]
                pass
        with self.assertRaises(TypeError):
            await s.Migrations([]).up(ro_inst)  # type: ignore[arg-type]
        with self.assertRaises(TypeError):
            p.InstrumentedPool(ro_inst, recorder)  # type: ignore[arg-type]

        # Zero queries were sent to PostgreSQL for any of the refused operations on ro_inst!
        query_events = [e for e in recorder.events if e[0] in ("ok", "error")]
        self.assertEqual(query_events, [])

        async with self.ro_pool.connection() as ro_conn:
            await check_refused(ro_conn)
            with self.assertRaises(TypeError):
                await ro_conn._native.execute(p.RawSQL("DELETE FROM python_read_only.item"))
            with self.assertRaises(TypeError):
                await ro_conn._native.notify("ch", "msg")
            with self.assertRaises(TypeError):
                await p._native._copy_in(ro_conn._native, p.CopyFrom(self.table, "text"))
            with self.assertRaises(TypeError):
                await p._native._copy_columns(ro_conn._native, p.CopyFrom(self.table, "text"), False)
            with self.assertRaises(TypeError):
                async with ro_conn.transaction(mode="read_write"):  # type: ignore[arg-type]
                    pass
            async with ro_conn.transaction() as ro_tx:
                await check_refused(ro_tx)
                with self.assertRaises(TypeError):
                    await ro_tx._native.execute(p.RawSQL("DELETE FROM python_read_only.item"))
                with self.assertRaises(TypeError):
                    await ro_tx._native.notify("ch", "msg")

        # Confirm the table was completely untouched
        self.assertEqual(await self.model.find().count(self.pool), 2)


if __name__ == "__main__":
    unittest.main()
