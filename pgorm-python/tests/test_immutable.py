"""Immutable model columns: declaration rules and write refusals."""

import os
import unittest
from typing import Annotated

import pgorm as p
import pgorm.schema as ps

SCHEMA = "python_immutable"


class AuditEntry(p.Model, table="audit_entry", schema=SCHEMA):
    id: Annotated[int, p.key(immutable=True)]
    author: Annotated[str, p.immutable]
    origin: str = p.column(immutable=True, name="origin_name")
    note: str


class ImmutableUnitTests(unittest.TestCase):
    def test_declaration_validation(self) -> None:
        # Generated columns written only by the server cannot be marked immutable.
        with self.assertRaises(p.ConstructionError):
            p.Column("i32", generated="always", immutable=True)
        with self.assertRaises(p.ConstructionError):
            p.Column("text", generated_stored=p.col("a"), immutable=True)
        with self.assertRaises(p.ConstructionError):
            p.Column("text", generated_virtual=p.col("a"), immutable=True)

        # Primary keys, identity-by-default and auto-increment columns may be immutable.
        pk = p.Column("i64", primary_key=True, immutable=True)
        self.assertTrue(pk.immutable)
        ident = p.Column("i32", primary_key=True, generated="by_default", immutable=True)
        self.assertTrue(ident.immutable)
        serial = p.Column("i32", primary_key=True, auto_increment=True, immutable=True)
        self.assertTrue(serial.immutable)

        # Wrong flag types raise TypeError.
        with self.assertRaises(TypeError):
            p.Column("text", immutable="yes")  # type: ignore[arg-type]
        with self.assertRaises(TypeError):
            p.column(immutable="yes")  # type: ignore[arg-type]
        with self.assertRaises(TypeError):
            p.key(immutable="yes")  # type: ignore[arg-type]

    def test_schema_ddl_unchanged(self) -> None:
        plain = p.Model(
            "ledger",
            {
                "id": p.Column("i32", primary_key=True),
                "created_by": p.Column("text"),
                "note": p.Column("text"),
            },
            schema=SCHEMA,
        )
        locked = p.Model(
            "ledger",
            {
                "id": p.Column("i32", primary_key=True, immutable=True),
                "created_by": p.Column("text", immutable=True),
                "note": p.Column("text"),
            },
            schema=SCHEMA,
        )
        self.assertEqual(
            ps.from_model(plain).table.inspect().sql,
            ps.from_model(locked).table.inspect().sql,
        )

    def test_update_and_upsert_refusals(self) -> None:
        ledger = p.Model(
            "ledger",
            {
                "id": p.Column("i32", primary_key=True, immutable=True),
                "created_by": p.Column("text", name="author_col", immutable=True),
                "note": p.Column("text"),
            },
            schema=SCHEMA,
        )

        # Model.update refuses immutable columns and names table and SQL column.
        with self.assertRaises(p.ConstructionError) as ctx:
            ledger.update({"created_by": "eve"})
        self.assertIn("`ledger`.`author_col`", str(ctx.exception))
        self.assertIn("written when its row is inserted and never changed", str(ctx.exception))

        # Model.update refuses immutable primary key when set in UPDATE.
        with self.assertRaises(p.ConstructionError) as pk_ctx:
            ledger.update({"id": 99})
        self.assertIn("`ledger`.`id`", str(pk_ctx.exception))

        # Upsert via Conflict.update refuses immutable column.
        with self.assertRaises(p.ConstructionError) as up_ctx:
            ledger.insert({"id": 1, "created_by": "alice", "note": "init"}).on_conflict(
                p.Conflict.on("id").update("author_col")
            )
        self.assertIn("`ledger`.`author_col`", str(up_ctx.exception))

        # Upsert via Conflict.set refuses immutable column.
        with self.assertRaises(p.ConstructionError) as set_ctx:
            ledger.insert({"id": 1, "created_by": "alice", "note": "init"}).on_conflict(
                p.Conflict.on("id").set("author_col", "eve")
            )
        self.assertIn("`ledger`.`author_col`", str(set_ctx.exception))

        # Batch insert_many and try-insert on_conflict also refuse immutable columns.
        with self.assertRaises(p.ConstructionError) as many_ctx:
            ledger.insert_many(
                [{"id": 1, "created_by": "alice", "note": "init"}]
            ).on_conflict(p.Conflict.on("id").update("author_col"))
        self.assertIn("`ledger`.`author_col`", str(many_ctx.exception))

        with self.assertRaises(p.ConstructionError) as try_ctx:
            ledger.insert({"id": 1, "created_by": "alice", "note": "init"}).on_empty_do_nothing().on_conflict(
                p.Conflict.on("id").update("author_col")
            )
        self.assertIn("`ledger`.`author_col`", str(try_ctx.exception))

        # Mutable update and upsert are allowed.
        self.assertIn(
            'SET "note" =',
            ledger.update({"note": "ok"}).where(ledger.col("id") == 1).inspect().sql,
        )
        self.assertIn(
            "DO UPDATE SET",
            ledger.insert({"id": 1, "created_by": "alice", "note": "v2"})
            .on_conflict(p.Conflict.on("id").update("note"))
            .inspect()
            .sql,
        )

    def test_class_model_refusals(self) -> None:
        self.assertTrue(AuditEntry.columns["id"].immutable)
        self.assertTrue(AuditEntry.columns["author"].immutable)
        self.assertTrue(AuditEntry.columns["origin"].immutable)
        self.assertFalse(AuditEntry.columns["note"].immutable)

        with self.assertRaises(p.ConstructionError) as ctx:
            AuditEntry.update({"author": "bob"})
        self.assertIn("`audit_entry`.`author`", str(ctx.exception))

        with self.assertRaises(p.ConstructionError) as origin_ctx:
            AuditEntry.update({"origin": "web"})
        self.assertIn("`audit_entry`.`origin_name`", str(origin_ctx.exception))

        with self.assertRaises(p.ConstructionError) as upsert_ctx:
            AuditEntry.insert(
                {"id": 1, "author": "alice", "origin": "cli", "note": "ok"}
            ).on_conflict(p.Conflict.on("id").update("origin_name"))
        self.assertIn("`audit_entry`.`origin_name`", str(upsert_ctx.exception))

    def test_disjoint_immutable_refusals(self) -> None:
        kind_type = p.TypeName("item_kind", schema=SCHEMA)
        base = p.Model(
            "item_base",
            {
                "id": p.Column("i32", primary_key=True, generated="by_default"),
                "kind": p.Column(kind_type, values=["book", "disc"]),
                "created_by": p.Column("text", immutable=True),
                "title": p.Column("text"),
            },
            schema=SCHEMA,
        )
        book = p.Model(
            "item_book",
            {
                "id": p.Column("i32", primary_key=True),
                "isbn": p.Column("text", immutable=True),
                "pages": p.Column("i32"),
            },
            schema=SCHEMA,
        )
        items = p.Disjoint(
            "item",
            base,
            {"book": book, "disc": None},
            schema_name=SCHEMA,
        )

        # Updating base's immutable column is refused at construction.
        with self.assertRaises(p.ConstructionError) as base_ctx:
            items.update({"id": 1, "created_by": "eve"}, "book")
        self.assertIn("`item_base`.`created_by`", str(base_ctx.exception))

        # Updating kind's immutable column is refused at construction.
        with self.assertRaises(p.ConstructionError) as kind_ctx:
            items.update({"id": 1}, "book", {"isbn": "999"})
        self.assertIn("`item_book`.`isbn`", str(kind_ctx.exception))

        # Mutable disjoint update builds cleanly.
        built = items.update({"id": 1, "title": "new"}, "book", {"pages": 42})
        self.assertIn("UPDATE", built.inspect().sql)

        # An immutable kind column refuses change_kind.
        fixed_base = p.Model(
            "fixed_base",
            {
                "id": p.Column("i32", primary_key=True, generated="by_default"),
                "kind": p.Column(kind_type, values=["book", "disc"], immutable=True),
                "title": p.Column("text"),
            },
            schema=SCHEMA,
        )
        fixed = p.Disjoint(
            "item",
            fixed_base,
            {"book": book, "disc": None},
            schema_name=SCHEMA,
        )
        with self.assertRaises(p.ConstructionError) as change_ctx:
            fixed.change_kind({"id": 1}, "disc")
        self.assertIn("`fixed_base`.`kind`", str(change_ctx.exception))


class ImmutableLiveTests(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self) -> None:
        self.dsn = os.environ["PGORM_TEST_DSN"]
        self.pool = await p.connect(self.dsn, max_size=2)
        await self.pool.batch_execute(
            f"""
            DROP SCHEMA IF EXISTS {SCHEMA} CASCADE;
            CREATE SCHEMA {SCHEMA};
            CREATE TABLE {SCHEMA}.ledger (
                id integer PRIMARY KEY,
                created_by text NOT NULL,
                note text NOT NULL
            );
            CREATE TABLE {SCHEMA}.audit_entry (
                id bigint PRIMARY KEY,
                author text NOT NULL,
                origin_name text NOT NULL,
                note text NOT NULL
            );
            CREATE TYPE {SCHEMA}.item_kind AS ENUM ('book', 'disc');
            CREATE TABLE {SCHEMA}.item_base (
                id integer GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
                kind {SCHEMA}.item_kind NOT NULL,
                created_by text NOT NULL,
                title text NOT NULL
            );
            CREATE TABLE {SCHEMA}.item_book (
                id integer PRIMARY KEY REFERENCES {SCHEMA}.item_base(id) ON DELETE CASCADE,
                isbn text NOT NULL,
                pages integer NOT NULL
            );
            """
        )

    async def asyncTearDown(self) -> None:
        await self.pool.batch_execute(f"DROP SCHEMA IF EXISTS {SCHEMA} CASCADE")
        await self.pool.close()

    async def test_object_model_writes(self) -> None:
        ledger = p.Model(
            "ledger",
            {
                "id": p.Column("i32", primary_key=True, immutable=True),
                "created_by": p.Column("text", immutable=True),
                "note": p.Column("text"),
            },
            schema=SCHEMA,
        )

        # Insert, insert_many and active insert all write immutable columns.
        await ledger.insert({"id": 1, "created_by": "alice", "note": "first"}).execute(self.pool)
        await ledger.insert_many(
            [{"id": 2, "created_by": "bob", "note": "second"}]
        ).execute(self.pool)
        active_inserted = await ledger.active(
            {"id": 3, "created_by": "carol", "note": "third"}
        ).insert(self.pool)
        self.assertEqual(active_inserted["created_by"], "carol")

        # Mutable bulk update and upsert succeed.
        await ledger.update({"note": "edited"}).where(ledger.col("id") == 1).execute(self.pool)
        await (
            ledger.insert({"id": 1, "created_by": "ignored", "note": "upserted"})
            .on_conflict(p.Conflict.on("id").update("note"))
            .execute(self.pool)
        )
        res = (
            await ledger.insert({"id": 1, "created_by": "ignored", "note": "skip"})
            .on_conflict_do_nothing()
            .execute(self.pool)
        )
        self.assertIsInstance(res, p.TryInsertResult.Conflicted)

        # ActiveModel.update succeeds when immutable PK is only the row key.
        updated = await ledger.active({"id": 1, "note": "active-ok"}).update(self.pool)
        self.assertEqual(updated["created_by"], "alice")
        self.assertEqual(updated["note"], "active-ok")

        # ActiveModel.update refuses setting an immutable non-PK column.
        with self.assertRaises(p.ConstructionError) as ctx:
            await ledger.active(
                {"id": 1, "created_by": "mallory", "note": "bad"}
            ).update(self.pool)
        self.assertIn("`ledger`.`created_by`", str(ctx.exception))

        # Row in PostgreSQL remains untouched.
        row = await ledger.find().where(ledger.col("id") == 1).one(self.pool)
        self.assertEqual(row["created_by"], "alice")
        self.assertEqual(row["note"], "active-ok")

    async def test_before_save_hook_refusal(self) -> None:
        def mutate_author(values: dict[str, object], insert: bool) -> dict[str, object]:
            if not insert:
                return {**values, "created_by": "hook-mutated"}
            return values

        hooked = p.Model(
            "ledger",
            {
                "id": p.Column("i32", primary_key=True, immutable=True),
                "created_by": p.Column("text", immutable=True),
                "note": p.Column("text"),
            },
            schema=SCHEMA,
            hooks={"before_save": mutate_author},
        )
        await hooked.active({"id": 10, "created_by": "alice", "note": "init"}).insert(self.pool)

        with self.assertRaises(p.ConstructionError) as ctx:
            await hooked.active({"id": 10, "note": "changed"}).update(self.pool)
        self.assertIn("`ledger`.`created_by`", str(ctx.exception))

        row = await hooked.find().where(hooked.col("id") == 10).one(self.pool)
        self.assertEqual(row["created_by"], "alice")
        self.assertEqual(row["note"], "init")

    async def test_class_model_and_disjoint_writes(self) -> None:
        await AuditEntry.insert(
            {"id": 1, "author": "alice", "origin": "api", "note": "v1"}
        ).execute(self.pool)
        await (
            AuditEntry.update({"note": "v2"})
            .where(AuditEntry.col("id") == 1)
            .execute(self.pool)
        )
        found = await AuditEntry.find().where(AuditEntry.col("id") == 1).one(self.pool)
        self.assertEqual(found["author"], "alice")
        self.assertEqual(found["origin"], "api")
        self.assertEqual(found["note"], "v2")

        kind_type = p.TypeName("item_kind", schema=SCHEMA)
        base = p.Model(
            "item_base",
            {
                "id": p.Column("i32", primary_key=True, generated="by_default"),
                "kind": p.Column(kind_type, values=["book", "disc"]),
                "created_by": p.Column("text", immutable=True),
                "title": p.Column("text"),
            },
            schema=SCHEMA,
        )
        book = p.Model(
            "item_book",
            {
                "id": p.Column("i32", primary_key=True),
                "isbn": p.Column("text", immutable=True),
                "pages": p.Column("i32"),
            },
            schema=SCHEMA,
        )
        items = p.Disjoint(
            "item",
            base,
            {"book": book, "disc": None},
            schema_name=SCHEMA,
        )

        base_row, kind, kind_row = await items.insert(
            {"created_by": "alice", "title": "Guide"},
            "book",
            {"isbn": "978-0-00-000001-0", "pages": 100},
        ).returning_model(self.pool)
        self.assertEqual(kind, "book")
        item_id = base_row["id"]
        u_base, u_kind, u_row = await items.update(
            {"id": item_id, "title": "Guide 2e"},
            "book",
            {"pages": 120},
        ).returning_model(self.pool)
        self.assertEqual(u_kind, "book")
        self.assertEqual(u_base["created_by"], "alice")
        self.assertEqual(u_base["title"], "Guide 2e")
        assert u_row is not None
        self.assertEqual(u_row["isbn"], "978-0-00-000001-0")
        self.assertEqual(u_row["pages"], 120)


if __name__ == "__main__":
    unittest.main()
