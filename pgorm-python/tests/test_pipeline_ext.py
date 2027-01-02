"""Live PostgreSQL 19 verification of pipeline extensions in Python bindings."""

import os
import unittest
from dataclasses import dataclass

import pgorm
import pgorm.pipeline as pl

DSN = os.environ.get("PGORM_TEST_DSN")

CompanyId = pgorm.scope("company_id", pgorm.DataType.big_integer())
UserId = pgorm.scope("user_id", pgorm.DataType.big_integer())


@dataclass(frozen=True)
class AccountRow:
    id: int
    company_id: int
    name: str


@dataclass(frozen=True)
class EntryRow:
    id: int
    company_id: int
    account_id: int
    author_id: int
    amount: int
    kind: str


Account = pgorm.model(
    "pl_ext_py_account",
    AccountRow,
    columns={
        "id": pgorm.Column(pgorm.DataType.big_integer(), primary_key=True),
        "company_id": pgorm.Column(pgorm.DataType.big_integer(), scope=CompanyId),
        "name": pgorm.Column(pgorm.DataType.text()),
    },
)

Entry = pgorm.model(
    "pl_ext_py_entry",
    EntryRow,
    columns={
        "id": pgorm.Column(pgorm.DataType.big_integer(), primary_key=True),
        "company_id": pgorm.Column(pgorm.DataType.big_integer(), scope=CompanyId),
        "account_id": pgorm.Column(pgorm.DataType.big_integer()),
        "author_id": pgorm.Column(pgorm.DataType.big_integer(), scope=UserId),
        "amount": pgorm.Column(pgorm.DataType.big_integer()),
        "kind": pgorm.Column(pgorm.DataType.text()),
    },
)


# [spec:pgorm:req:pipeline-ext.bindings/test]
class PipelineExtBindingsTests(unittest.IsolatedAsyncioTestCase):
    async def test_pipeline_extensions_and_lock_guards(self) -> None:
        cx = pgorm.ScopeContext(CompanyId(1), UserId(10))

        # join_for joins directly without wrapping RHS in a CTE.
        joined = pl.from_for(cx, Account).join_for(
            cx, Entry, pl.col(Account, "id") == pl.col(Entry, "account_id")
        )
        compiled_join = joined.inspect()
        self.assertIn("JOIN pl_ext_py_entry", compiled_join.sql)
        self.assertNotIn("WITH ", compiled_join.sql)

        # Missing required scope refuses join_for before SQL is sent.
        with self.assertRaises(pgorm.ConstructionError):
            pl.from_for(pgorm.ScopeContext(CompanyId(1)), Account).join_for(
                pgorm.ScopeContext(CompanyId(1)),
                Entry,
                pl.col(Account, "id") == pl.col(Entry, "account_id"),
            )

        if not DSN:
            self.skipTest("PGORM_TEST_DSN not set")

        pool = await pgorm.connect(DSN)
        try:
            await pool.batch_execute(
                """
                DROP TABLE IF EXISTS pl_ext_py_entry, pl_ext_py_account, pl_ext_py_node;
                CREATE TABLE pl_ext_py_account (
                    id bigint PRIMARY KEY,
                    company_id bigint NOT NULL,
                    name text NOT NULL
                );
                CREATE TABLE pl_ext_py_entry (
                    id bigint PRIMARY KEY,
                    company_id bigint NOT NULL,
                    account_id bigint NOT NULL,
                    author_id bigint NOT NULL,
                    amount bigint NOT NULL,
                    kind text NOT NULL
                );
                CREATE TABLE pl_ext_py_node (
                    id integer PRIMARY KEY,
                    parent_id integer
                );
                INSERT INTO pl_ext_py_account VALUES
                    (1, 1, 'Cash'),
                    (2, 1, 'Bank'),
                    (3, 2, 'Other');
                INSERT INTO pl_ext_py_entry VALUES
                    (1, 1, 1, 10, 100, 'credit'),
                    (2, 1, 1, 10, 40, 'debit'),
                    (3, 1, 2, 10, 200, 'credit'),
                    (4, 1, 1, 11, 999, 'credit'),
                    (5, 2, 3, 10, 500, 'credit');
                INSERT INTO pl_ext_py_node VALUES (1, NULL), (2, 1), (3, 2);
                """
            )

            # 1. join_for + eq_any / ne_all (including empty array)
            rows = await (
                pl.from_for(cx, Account)
                .join_for(cx, Entry, pl.col(Account, "id") == pl.col(Entry, "account_id"))
                .filter(pl.col(Entry, "id").eq_any([1, 2, 3]))
                .select(pl.col(Entry, "id").as_("entry_id"))
                .sort(pl.alias("entry_id").asc())
                .all(pool)
            )
            self.assertEqual([r["entry_id"] for r in rows], [1, 2, 3])

            empty = await (
                pl.from_for(cx, Entry)
                .filter(pl.col(Entry, "id").eq_any(pgorm.Value.array("bigint", [])))
                .all(pool)
            )
            self.assertEqual(empty, [])

            ne_rows = await (
                pl.from_for(cx, Entry)
                .filter(pl.col(Entry, "id").ne_all([1, 2]))
                .select(pl.col(Entry, "id").as_("id"))
                .all(pool)
            )
            self.assertEqual([r["id"] for r in ne_rows], [3])

            # 2. filter_agg / .filter(pred)
            agg_rows = await (
                pl.from_for(cx, Entry)
                .group(pl.col(Entry, "account_id"))
                .aggregate(
                    pl.filter_agg(
                        pl.sum(pl.col(Entry, "amount")),
                        pl.col(Entry, "kind") == "credit",
                    ).as_("credits"),
                    pl.sum(pl.col(Entry, "amount"))
                    .filter(pl.col(Entry, "kind") == "debit")
                    .as_("debits"),
                )
                .sort(pl.col(Entry, "account_id").asc())
                .all(pool)
            )
            self.assertEqual(len(agg_rows), 2)
            self.assertEqual(int(agg_rows[0]["credits"]), 100)
            self.assertEqual(int(agg_rows[0]["debits"]), 40)

            # 3. distinct_on
            latest = await (
                pl.from_for(cx, Entry)
                .sort(pl.col(Entry, "amount").desc())
                .distinct_on(pl.col(Entry, "account_id"))
                .select(pl.col(Entry, "account_id").as_("account_id"), pl.col(Entry, "amount").as_("amount"))
                .sort(pl.alias("account_id").asc())
                .all(pool)
            )
            self.assertEqual([(r["account_id"], r["amount"]) for r in latest], [(1, 100), (2, 200)])

            # 4. exists / not_exists / in_subquery / not_in_subquery
            sub = pl.from_for(cx, Entry).filter(
                pl.col(Entry, "account_id") == pl.col(Account, "id")
            )
            with_entries = await (
                pl.from_for(cx, Account)
                .filter(pl.exists(sub))
                .select(pl.col(Account, "id").as_("id"))
                .sort(pl.alias("id").asc())
                .all(pool)
            )
            self.assertEqual([r["id"] for r in with_entries], [1, 2])

            sub_ids = pl.from_for(cx, Entry).filter(pl.col(Entry, "amount") >= 150).select(
                pl.col(Entry, "account_id")
            )
            in_sub = await (
                pl.from_for(cx, Account)
                .filter(pl.col(Account, "id").in_subquery(sub_ids))
                .select(pl.col(Account, "id").as_("id"))
                .all(pool)
            )
            self.assertEqual([r["id"] for r in in_sub], [2])

            # 5. loop_step (WITH RECURSIVE)
            nodes = pgorm.Table("pl_ext_py_node")
            walked = await (
                pl.from_(nodes)
                .filter(pl.col("pl_ext_py_node", "parent_id").is_null())
                .loop_step(
                    lambda step: step.join(
                        nodes,
                        pl.this("id") == pl.that("parent_id"),
                    ).select(
                        pl.that("id").as_("id"),
                        pl.that("parent_id").as_("parent_id"),
                    )
                )
                .select(pl.alias("id"))
                .sort(pl.alias("id").asc())
                .all(pool)
            )
            self.assertEqual([r["id"] for r in walked], [1, 2, 3])

            # 6. lock / lock_shared / lock_exclusive + read-only refusal
            locked = (
                pl.from_for(cx, Account)
                .filter(pl.col(Account, "id") == 1)
                .lock(pgorm.LockStrength.Update, wait=pgorm.LockWait.SkipLocked)
            )
            self.assertIn("FOR UPDATE SKIP LOCKED", locked.inspect().sql)
            async with pool.transaction() as tx:
                got = await locked.all(tx)
                self.assertEqual(len(got), 1)
                got_shared = await (
                    pl.from_for(cx, Account)
                    .filter(pl.col(Account, "id") == 1)
                    .lock_shared()
                    .all(tx)
                )
                self.assertEqual(len(got_shared), 1)

            ro_pool = pool.read_only()
            with self.assertRaises(TypeError):
                await locked.all(ro_pool)
            async with ro_pool.acquire() as ro_conn:
                with self.assertRaises(TypeError):
                    await locked.lock_exclusive().all(ro_conn)
                async with ro_conn.transaction() as ro_tx:
                    with self.assertRaises(TypeError):
                        await locked.all(ro_tx)
        finally:
            await pool.close()


if __name__ == "__main__":
    unittest.main()
