"""pgorm.Redacted wrapper, redacted model columns, JSON refusal and PG error scrubbing."""

import json
import os
import unittest
from typing import Annotated

import pgorm as p

SCHEMA = "python_redact"


class Credential(p.Model, table="credential", schema=SCHEMA):
    id: Annotated[int, p.key(auto_increment=True)]
    label: str
    api_key: p.Redacted[str] = p.column(unique=True)
    token: Annotated[str, p.redacted]
    pin: str = p.column(redacted=True)
    backup_key: p.Redacted[str] | None = None


class RedactedUnitTests(unittest.TestCase):
    def test_wrapper_masking_json_and_equality(self) -> None:
        secret = "sk_live_super_secret_987654"
        wrapped = p.Redacted(secret)
        self.assertEqual(wrapped.expose(), secret)
        self.assertEqual(repr(wrapped), "<redacted>")
        self.assertEqual(str(wrapped), "<redacted>")
        self.assertEqual(f"{wrapped}", "<redacted>")
        self.assertEqual(f"{wrapped!r}", "<redacted>")
        self.assertEqual(f"{wrapped!s}", "<redacted>")
        self.assertNotIn(secret, repr(wrapped))
        self.assertNotIn(secret, str(wrapped))

        # Equality and hashing delegate to the inner value; never equal to plain str.
        self.assertEqual(wrapped, p.Redacted(secret))
        self.assertNotEqual(wrapped, p.Redacted("other"))
        self.assertNotEqual(wrapped, secret)
        self.assertEqual(hash(wrapped), hash(secret))
        self.assertEqual({wrapped: 1}[p.Redacted(secret)], 1)

        # Frozen
        with self.assertRaises(AttributeError):
            wrapped.inner = "x"  # type: ignore[attr-defined]

        # Refused by json.dumps
        with self.assertRaises(TypeError):
            json.dumps(wrapped)
        with self.assertRaises(TypeError):
            json.dumps({"api_key": wrapped})

        # Generic runtime subscripting
        self.assertIs(p.Redacted[str].__origin__, p.Redacted)

    def test_value_and_inline_sql_masking(self) -> None:
        secret = "sk_live_inline_secret_123"
        val = p.Value(p.Redacted(secret))
        self.assertTrue(val.is_redacted)
        self.assertEqual(val.kind, "text")
        self.assertFalse(val.is_null)
        self.assertNotIn(secret, repr(val))

        raw = p.RawSQL("SELECT $1", [p.Redacted(secret)])
        inlined = raw.inline_sql()
        self.assertIn("<redacted>", inlined)
        self.assertNotIn(secret, inlined)

        t_raw = p.sql(t"SELECT {p.Redacted(secret)}")
        self.assertIn("<redacted>", t_raw.inline_sql())
        self.assertNotIn(secret, t_raw.inline_sql())

    def test_redacted_column_refuses_literal_default(self) -> None:
        with self.assertRaises(p.ConstructionError):
            p.Column("text", redacted=True, default_value="sk_default")
        with self.assertRaises(p.ConstructionError):
            p.Column("text", default_value=p.Redacted("sk_default"))
        with self.assertRaises(TypeError):
            p.Column("text", redacted="yes")  # type: ignore[arg-type]


class RedactedLiveTests(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self) -> None:
        self.dsn = os.environ["PGORM_TEST_DSN"]
        self.pool = await p.connect(self.dsn, max_size=2)
        await self.pool.batch_execute(
            f"""
            DROP SCHEMA IF EXISTS {SCHEMA} CASCADE;
            CREATE SCHEMA {SCHEMA};
            CREATE TABLE {SCHEMA}.secret_item (
                id integer PRIMARY KEY,
                label text NOT NULL,
                api_key text NOT NULL UNIQUE,
                backup_key text
            );
            CREATE TABLE {SCHEMA}.credential (
                id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
                label text NOT NULL,
                api_key text NOT NULL UNIQUE,
                backup_key text,
                token text NOT NULL,
                pin text NOT NULL
            );
            """
        )
        self.model = p.Model(
            "secret_item",
            {
                "id": p.Column("i32", primary_key=True),
                "label": p.Column("text"),
                "api_key": p.Column("text", redacted=True),
                "backup_key": p.Column("text", nullable=True, redacted=True),
            },
            schema=SCHEMA,
            unique_keys=[{"fields": "api_key"}],
        )

    async def asyncTearDown(self) -> None:
        await self.pool.batch_execute(f"DROP SCHEMA IF EXISTS {SCHEMA} CASCADE")
        await self.pool.close()

    async def test_model_decode_repr_json_and_rebind(self) -> None:
        key1 = "sk_live_alpha_0001"
        key2 = "sk_live_beta_0002"
        backup = "sk_backup_9999"

        inserted = (
            await self.model.insert(
                {
                    "id": 1,
                    "label": "primary",
                    "api_key": p.Redacted(key1),
                    "backup_key": None,
                }
            )
            .returning()
            .one(self.pool)
        )
        self.assertIsInstance(inserted["api_key"], p.Redacted)
        self.assertEqual(inserted["api_key"].expose(), key1)
        self.assertIsNone(inserted["backup_key"])
        self.assertIn("<redacted>", repr(inserted))
        self.assertNotIn(key1, repr(inserted))

        # Both ModelRecord and dict(record) are refused by json.dumps.
        with self.assertRaises(TypeError):
            json.dumps(inserted)  # type: ignore[arg-type]
        with self.assertRaises(TypeError):
            json.dumps(dict(inserted))

        # Plain string write to a redacted column still decodes to Redacted.
        await self.model.insert(
            {"id": 2, "label": "secondary", "api_key": key2, "backup_key": backup}
        ).execute(self.pool)

        found = (
            await self.model.find()
            .where(self.model.col("api_key") == inserted["api_key"])
            .one(self.pool)
        )
        self.assertEqual(found["id"], 1)
        self.assertEqual(found["api_key"], p.Redacted(key1))

        second = await self.model.find().where(self.model.col("id") == 2).one(self.pool)
        self.assertIsInstance(second["api_key"], p.Redacted)
        self.assertEqual(second["api_key"].expose(), key2)
        self.assertIsInstance(second["backup_key"], p.Redacted)
        self.assertEqual(second["backup_key"].expose(), backup)
        self.assertNotIn(key2, repr(second))
        self.assertNotIn(backup, repr(second))

        # Projection into_tuple also decodes redacted columns to Redacted.
        tup = (
            await self.model.find()
            .where(self.model.col("id") == 2)
            .select_only()
            .column(self.model.col("api_key"))
            .into_tuple()
            .one(self.pool)
        )
        self.assertIsInstance(tup[0], p.Redacted)
        self.assertEqual(tup[0].expose(), key2)

        # Streaming also decodes redacted columns to Redacted.
        stream = await self.model.find().order_by(self.model.col("id").asc()).stream(self.pool)
        rows = [row async for row in stream]
        self.assertEqual([r["api_key"].expose() for r in rows], [key1, key2])

    async def test_error_and_metrics_scrubbing(self) -> None:
        secret = "sk_live_duplicate_secret_xyz"
        await self.model.insert(
            {"id": 10, "label": "first", "api_key": p.Redacted(secret), "backup_key": None}
        ).execute(self.pool)

        recorded_errors: list[str] = []

        class ErrorCapture(p.NoOpMetrics):
            def record_query_error(self, query, duration, error):
                recorded_errors.append(f"{error} | detail={getattr(error, 'detail', None)}")

        metered = p.InstrumentedPool(self.pool, ErrorCapture())

        # Model insert unique violation scrubs the secret from error and detail.
        with self.assertRaises(p.UniqueViolationError) as err:
            await self.model.insert(
                {"id": 11, "label": "dup", "api_key": secret, "backup_key": None}
            ).execute(metered)
        self.assertNotIn(secret, str(err.exception))
        self.assertNotIn(secret, str(err.exception.detail or ""))
        self.assertIn("<redacted>", str(err.exception.detail or ""))
        self.assertEqual(len(recorded_errors), 1)
        self.assertNotIn(secret, recorded_errors[0])

        # RawSQL with Redacted parameter also scrubs PostgreSQL errors.
        with self.assertRaises(p.UniqueViolationError) as raw_err:
            await metered.execute(
                p.RawSQL(
                    f"INSERT INTO {SCHEMA}.secret_item (id, label, api_key) VALUES ($1, $2, $3)",
                    [12, "raw-dup", p.Redacted(secret)],
                )
            )
        self.assertNotIn(secret, str(raw_err.exception))
        self.assertNotIn(secret, str(raw_err.exception.detail or ""))
        self.assertIn("<redacted>", str(raw_err.exception.detail or ""))
        self.assertEqual(len(recorded_errors), 2)
        self.assertNotIn(secret, recorded_errors[1])

    async def test_class_model_redacted_forms(self) -> None:
        self.assertTrue(Credential.columns["api_key"].redacted)
        self.assertTrue(Credential.columns["backup_key"].redacted)
        self.assertTrue(Credential.columns["backup_key"].nullable)
        self.assertTrue(Credential.columns["token"].redacted)
        self.assertTrue(Credential.columns["pin"].redacted)
        self.assertFalse(Credential.columns["label"].redacted)

        api = "sk_class_api_secret"
        tok = "tok_class_secret"
        pin = "987654"
        row = (
            await Credential.insert(
                {
                    "label": "svc",
                    "api_key": p.Redacted(api),
                    "backup_key": None,
                    "token": tok,
                    "pin": pin,
                }
            )
            .returning()
            .one(self.pool)
        )
        self.assertIsInstance(row["api_key"], p.Redacted)
        self.assertEqual(row["api_key"].expose(), api)
        self.assertIsNone(row["backup_key"])
        self.assertIsInstance(row["token"], p.Redacted)
        self.assertEqual(row["token"].expose(), tok)
        self.assertIsInstance(row["pin"], p.Redacted)
        self.assertEqual(row["pin"].expose(), pin)
        text = repr(row)
        for s in (api, tok, pin):
            self.assertNotIn(s, text)
        with self.assertRaises(TypeError):
            json.dumps(dict(row))

        # Class-model row instance repr also masks redacted fields.
        inst = Credential(
            id=1,
            label="svc",
            api_key=p.Redacted(api),
            token=tok,
            pin=pin,
            backup_key=None,
        )
        inst_repr = repr(inst)
        for s in (api, tok, pin):
            self.assertNotIn(s, inst_repr)
        self.assertIn("<redacted>", inst_repr)


if __name__ == "__main__":
    unittest.main()
