"""A json or jsonb column reaches Python as the server's text parsed once,
and gives exactly the value serde_json's reading of it gives: each object's
keys in the order of their UTF-8 bytes and once each, a repeated key's last
value kept, every number an int or a float as its spelling makes it, and
every refusal as it was. A `Record` reads the text; `tagged(..).value`
still reads the serde_json value, so each document is read both ways."""

import json
import math
import os
import unittest
from typing import Any
from uuid import uuid4

import pgorm as p
import pgorm.pipeline as pl

# Documents both json and jsonb accept, each awkward in its own way.
DOCUMENTS = [
    '{"b": 1, "a": 2}',
    '{"b": 1, "a": 2, "b": 3}',
    '{"\\u0062": 1, "a": 2, "c\\"": 3}',
    '{"é": 1, "z": 2, "": 3, "Z": 4, "aa": 5, "a": 6, "🦀": 7}',
    '{"x": {"b": [], "a": {}}, "x": true, "": false}',
    '{"k": {"z": 1, "y": {"b": 2, "a": 1, "b": 3}}, "j": [{"q": 1, "p": 2}, {}]}',
    "[1, 1.0, 1.5, -0.0, 0.0, 1e2, 1E-7, 10E-1, 0.1, 1.2300, 2.5e-300, 5e-324]",
    "[123456789012345678, 9007199254740993, 18446744073709551615, -9223372036854775808]",
    '"\\ud83e\\udd80 🦀 \\" \\\\ \\/ \\b\\f\\n\\r\\t \\u00e9"',
    "null", "true", "false", "12", "-12.5", '"NaN"', "[]", "{}",
    "[" * 65 + "]" * 65,
]

# Documents only json keeps as written: the text's own whitespace, NUL, and
# a spelling jsonb's numeric would change.
JSON_ONLY = [
    '  {"a" : [ 1 , { "c" : null , "b" : true } ] , "a" : 2 }  ',
    '"\\u0000"',
    "[-0.0, 1E+2, 2.5e+300]",
]

# Documents no Python value holds exactly, or nested past 64 levels.
REFUSED = [
    "18446744073709551616",
    "-9223372036854775809",
    "[0.10000000000000000001]",
    '{"n": 1e-400}',
    "[" * 66 + "]" * 66,
]


def serde_reading(text: str) -> Any:
    """The value serde_json reads `text` as, written back as Python's `json`
    reads it: each object's keys in the order of their UTF-8 bytes, a
    repeated key's last value kept."""

    def ordered(value: Any) -> Any:
        if isinstance(value, dict):
            keys = sorted(value, key=lambda key: key.encode("utf-8", "surrogatepass"))
            return {key: ordered(value[key]) for key in keys}
        if isinstance(value, list):
            return [ordered(item) for item in value]
        return value

    return ordered(json.loads(text))


class JsonDocumentTests(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self) -> None:
        self.pool = p.Pool(os.environ["PGORM_TEST_DSN"], max_size=2)
        self.name = "python_json_" + uuid4().hex

    async def asyncTearDown(self) -> None:
        await self.pool.execute(p.RawSQL(f'DROP TABLE IF EXISTS "{self.name}"'))
        await self.pool.close()

    def assertSame(self, left: Any, right: Any, where: str) -> None:
        """`left` and `right` hold the same values of the same types, every
        float with its sign, and every object its keys in the same order."""
        self.assertIs(type(left), type(right), where)
        if isinstance(left, dict):
            self.assertEqual(list(left), list(right), where)
            for key in left:
                self.assertSame(left[key], right[key], f"{where}[{key!r}]")
        elif isinstance(left, list):
            self.assertEqual(len(left), len(right), where)
            for index, (one, other) in enumerate(zip(left, right)):
                self.assertSame(one, other, f"{where}[{index}]")
        elif isinstance(left, float):
            self.assertEqual(math.copysign(1, left), math.copysign(1, right), where)
            self.assertEqual(left, right, where)
        else:
            self.assertEqual(left, right, where)

    async def documents(self, kind: str, documents: list[str]) -> list[tuple[Any, str]]:
        """Each document as a `kind` column reads it, beside the server's
        text of it."""
        rows = []
        for document in documents:
            row = await self.pool.one(p.RawSQL(
                f"SELECT $1::text::{kind} AS value, $1::text::{kind}::text AS text", [document]
            ))
            where = f"{kind} {document[:40]!r}"
            self.assertSame(row["value"], serde_reading(row["text"]), where)
            self.assertSame(row.tagged("value").value, row["value"], where)
            self.assertSame(row.values()[0], row["value"], where)
            self.assertSame(dict(row.items())["value"], row["value"], where)
            self.assertEqual(row.tagged("value").kind, "json")
            rows.append((row["value"], document))
        return rows

    # [spec:pgorm:req:bindings.values/test]
    # [spec:pgorm:req:python.values+7/test]
    async def test_a_document_reads_as_serde_json_does(self) -> None:
        await self.documents("json", DOCUMENTS + JSON_ONLY)
        await self.documents("jsonb", DOCUMENTS)
        # Each read is a fresh value: changing one changes no later read.
        row = await self.pool.one(p.RawSQL("""SELECT '{"a": [1]}'::jsonb AS value"""))
        row["value"]["a"].append(2)
        self.assertEqual(row["value"], {"a": [1]})

    # [spec:pgorm:req:bindings.values/test]
    async def test_every_route_reads_a_document_alike(self) -> None:
        await self.pool.execute(p.RawSQL(
            f'CREATE TABLE "{self.name}" (id int PRIMARY KEY, j json, b jsonb, d date)'
        ))
        documents = DOCUMENTS + JSON_ONLY
        for index, document in enumerate(documents):
            plain = p.Value.null("text") if document in JSON_ONLY else document
            await self.pool.execute(p.RawSQL(
                f'INSERT INTO "{self.name}" VALUES ($1, $2::text::json, $3::text::jsonb, NULL)',
                [index, document, plain],
            ))
        await self.pool.execute(p.RawSQL(f'INSERT INTO "{self.name}" VALUES ($1, NULL, NULL, NULL)', [len(documents)]))
        texts = await self.pool.query(p.RawSQL(
            f'SELECT j::text AS j, b::text AS b FROM "{self.name}" ORDER BY id'
        ))
        expected = [
            {name: None if row[name] is None else serde_reading(row[name]) for name in ("j", "b")}
            for row in texts
        ]
        model = p.Model(self.name, {
            "id": p.Column("i32", primary_key=True),
            "j": p.Column("json", nullable=True),
            "b": p.Column("json", nullable=True),
            "d": p.Column("date", nullable=True),
        })
        table = p.Table(self.name)
        select = p.select(table.col("j"), table.col("b")).from_(table).order_by(table.col("id").asc())
        streamed = []
        async with await self.pool.stream(select) as rows:
            async for row in rows:
                streamed.append({"j": row["j"], "b": row["b"]})
        models = await model.find().order_by(model.col("id").asc()).all(self.pool)
        tuples = await (
            pl.from_(model).sort(pl.col(model, "id")).select(pl.col(model, "j"), pl.col(model, "b"))
            .into_tuple().all(self.pool)
        )
        copy = p.CopyTo(p.select(table.star()).from_(table).order_by(table.col("id").asc()), "binary")
        copied = [row async for row in await self.pool.copy_out_rows(copy)]
        copied_models = [record async for record in (await self.pool.copy_out_rows(copy)).models(model)]
        reads = {
            "query": [{"j": row["j"], "b": row["b"]} for row in await self.pool.query(select)],
            "stream": streamed,
            "model": [{"j": row["j"], "b": row["b"]} for row in models],
            "model tagged": [{"j": row.tagged("j").value, "b": row.tagged("b").value} for row in models],
            "tuple": [{"j": j, "b": b} for j, b in tuples],
            "copy": [{"j": row[1], "b": row[2]} for row in copied],
            "copy model": [{"j": row["j"], "b": row["b"]} for row in copied_models],
        }
        for route, read in reads.items():
            self.assertSame(read, expected, route)

    # [spec:pgorm:req:bindings.values/test]
    async def test_documents_python_cannot_hold_are_refused(self) -> None:
        for kind in ("json", "jsonb"):
            for document in REFUSED:
                with self.subTest(kind=kind, document=document[:40]):
                    with self.assertRaises(p.DecodeError) as refused:
                        await self.pool.query(p.RawSQL(f"SELECT $1::text::{kind} AS value", [document]))
                    self.assertEqual(
                        str(refused.exception),
                        "column 0 cannot be decoded without loss; its PostgreSQL type or value is unsupported",
                    )
        # A stream gives the rows before the refused one, then refuses.
        statement = p.RawSQL(
            "SELECT n, CASE WHEN n = 30 THEN '[1e-400]' ELSE '{\"b\": 1, \"a\": [2]}' END::jsonb AS d "
            "FROM generate_series(1, 40) n"
        )
        read = []
        with self.assertRaises(p.DecodeError):
            async with await self.pool.stream(statement) as rows:
                async for row in rows:
                    read.append(row["d"])
        self.assertEqual(read, [{"a": [2], "b": 1}] * 29)

    # [spec:pgorm:req:bindings.values/test]
    async def test_values_python_cannot_hold_keep_their_refusals(self) -> None:
        date = "date is outside Python's years 1–9999"
        for sql, message in [
            ("SELECT DATE '0001-01-01 BC' AS v", f"DecodeError: {date}"),
            ("SELECT TIMESTAMPTZ '0001-01-01 00:00:00+05' AS v", f"DecodeError: {date}"),
            ("SELECT ARRAY[DATE '2000-01-01', DATE '0001-01-01 BC'] AS v", f"DecodeError: DecodeError: {date}"),
            ("SELECT daterange('0001-01-01 BC', '2000-01-01') AS v", f"DecodeError: DecodeError: {date}"),
            ("SELECT ARRAY[tstzrange('0001-01-01 00:00:00+05', NULL)] AS v",
             f"DecodeError: DecodeError: DecodeError: {date}"),
            ("SELECT 1 AS n, DATE '0001-01-01 BC' AS m, 2 AS n", f"DecodeError: {date}"),
            ("SELECT 1 AS n, 2 AS m, 2 AS n", "duplicate result field name; give each projection a unique alias"),
        ]:
            with self.subTest(sql=sql):
                with self.assertRaises(p.DecodeError) as refused:
                    await self.pool.query(p.RawSQL(sql))
                self.assertEqual(str(refused.exception), message)
        # A stream gives the rows before the refused one, then refuses.
        statement = p.RawSQL(
            "SELECT n, CASE WHEN n = 3 THEN DATE '0001-01-01 BC' ELSE DATE '2000-01-01' END AS d "
            "FROM generate_series(1, 40) n"
        )
        read = []
        with self.assertRaises(p.DecodeError) as refused:
            async with await self.pool.stream(statement) as rows:
                async for row in rows:
                    read.append(row["n"])
        self.assertEqual(read, [1, 2])
        self.assertEqual(str(refused.exception), f"DecodeError: {date}")


if __name__ == "__main__":
    unittest.main()
