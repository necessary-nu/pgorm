"""Live PostgreSQL 19 verification of typed DB functions and functions_from_sql in Python."""

import os
import unittest
from dataclasses import dataclass

import pgorm
import pgorm.codegen as codegen

DSN = os.environ.get("PGORM_TEST_DSN")


class CompanyId(pgorm.Scope[int]):
    pass


class UserId(pgorm.Scope[int]):
    pass


@dataclass(frozen=True)
class TenantContext(pgorm.ScopeContext):
    company: CompanyId
    user: UserId | pgorm.Every[UserId]


# [spec:pgorm:req:db-fn.bindings/test]
class DbFunctionsBindingsTests(unittest.IsolatedAsyncioTestCase):
    async def test_db_functions_and_codegen(self) -> None:
        ddl = """
        CREATE OR REPLACE FUNCTION db_fn_py_add(a integer, b integer)
        RETURNS integer
        LANGUAGE sql
        IMMUTABLE
        AS $$ SELECT a + b $$;

        CREATE OR REPLACE FUNCTION db_fn_py_rotate_secret(
            p_company_id bigint,
            p_user_id bigint,
            p_secret text
        )
        RETURNS text
        LANGUAGE plpgsql
        SECURITY DEFINER
        AS $$
        BEGIN
            IF p_secret = 'fail-me-secret-999' THEN
                RAISE EXCEPTION 'rejected token %', p_secret;
            END IF;
            RETURN 'ok:' || p_company_id::text || ':' || COALESCE(p_user_id::text, 'all');
        END;
        $$;

        CREATE OR REPLACE FUNCTION db_fn_py_items(p_company_id bigint)
        RETURNS TABLE(id integer, label text)
        LANGUAGE sql
        STABLE
        AS $$
            SELECT 1::integer AS id, ('item-a-' || p_company_id::text) AS label
            UNION ALL
            SELECT 2::integer AS id, ('item-b-' || p_company_id::text) AS label
        $$;

        CREATE OR REPLACE FUNCTION db_fn_py_touch(p_note text)
        RETURNS void
        LANGUAGE plpgsql
        AS $$
        BEGIN
            PERFORM length(p_note);
        END;
        $$;
        """

        generated = codegen.functions_from_sql(
            ddl,
            param_scopes={
                ("db_fn_py_rotate_secret", "p_company_id"): "CompanyId",
                ("db_fn_py_items", "p_company_id"): "CompanyId",
            },
            redacted_params=[("db_fn_py_rotate_secret", "p_secret")],
        )
        self.assertIn("db_fn_py_add = pgorm.db_function(", generated)
        self.assertIn('access="reads"', generated)
        self.assertIn('scope="CompanyId"', generated)
        self.assertIn("redacted=True", generated)

        add_fn = pgorm.db_function(
            "db_fn_py_add",
            params=[pgorm.DbParam("a"), pgorm.DbParam("b")],
            access="reads",
            returns="scalar",
        )
        rotate_fn = pgorm.db_function(
            "db_fn_py_rotate_secret",
            params=[
                pgorm.DbParam("p_company_id", cast="bigint", scope=CompanyId),
                pgorm.DbParam("p_user_id", cast="bigint", scope=UserId, optional=True),
                pgorm.DbParam("p_secret", redacted=True),
            ],
            returns="scalar",
        )
        items_fn = pgorm.db_function(
            "db_fn_py_items",
            params=[pgorm.DbParam("p_company_id", cast="bigint", scope=CompanyId)],
            access="reads",
            returns="rows",
        )
        touch_fn = pgorm.db_function(
            "db_fn_py_touch",
            params=[pgorm.DbParam("p_note")],
            returns="void",
        )

        # Default access is writes.
        self.assertEqual(rotate_fn.access, "writes")
        self.assertEqual(touch_fn.access, "writes")

        # Scoped functions refuse unscoped call / prepare.
        with self.assertRaises(pgorm.ConstructionError):
            rotate_fn.prepare("abc")
        with self.assertRaises(pgorm.ConstructionError):
            items_fn.prepare_for(pgorm.Every(CompanyId))

        if not DSN:
            self.skipTest("PGORM_TEST_DSN not set")

        pool = await pgorm.connect(DSN)
        try:
            await pool.batch_execute(ddl)

            # Scalar reads work on writable AND read-only pool/connection/tx.
            self.assertEqual(await add_fn.call(pool, 19, 23), 42)
            ro_pool = pool.read_only()
            self.assertEqual(await add_fn.call(ro_pool, 2, 3), 5)

            # Writes function is refused on ReadOnlyPool, ReadOnlyConnection, ReadOnlyTransaction.
            cx = TenantContext(CompanyId(7), UserId(99))
            with self.assertRaises(TypeError):
                await rotate_fn.call_for(ro_pool, cx, "top-secret")
            async with ro_pool.connection() as ro_conn:
                with self.assertRaises(TypeError):
                    await touch_fn.call(ro_conn, "nope")
                async with ro_conn.transaction() as ro_tx:
                    with self.assertRaises(TypeError):
                        await rotate_fn.call_for(ro_tx, cx, "top-secret")

            # Scoped call_for with concrete scope and Every on optional scope.
            self.assertEqual(
                await rotate_fn.call_for(pool, cx, "good-token"),
                "ok:7:99",
            )
            lifted = TenantContext(CompanyId(7), pgorm.Every(UserId))
            self.assertEqual(
                await rotate_fn.call_for(pool, lifted, "good-token"),
                "ok:7:all",
            )

            # Void writes function executes cleanly.
            self.assertIsNone(await touch_fn.call(pool, "hello"))

            # RETURNS TABLE rows decoding.
            rows = await items_fn.call_for(ro_pool, CompanyId(7))
            self.assertEqual([(r["id"], r["label"]) for r in rows], [(1, "item-a-7"), (2, "item-b-7")])

            # Redacted secret is scrubbed from DatabaseError message.
            with self.assertRaises(pgorm.DatabaseError) as err_ctx:
                await rotate_fn.call_for(pool, cx, "fail-me-secret-999")
            self.assertNotIn("fail-me-secret-999", str(err_ctx.exception))

            # Wire-pipelined batch(...) with reads functions on a read-only pool + QueryBudget.
            budget = pgorm.QueryBudget.error(max_queries=5)
            async with budget.attach(ro_pool) as budgeted:
                batched = await budgeted.batch(
                    [
                        add_fn.prepare(10, 5),
                        items_fn.prepare_for(CompanyId(7)),
                    ]
                )
            self.assertEqual(batched[0], 15)
            self.assertEqual(len(batched[1]), 2)
            self.assertGreaterEqual(budget.report().total_queries, 1)
        finally:
            await pool.close()


if __name__ == "__main__":
    unittest.main()
