"""Live PostgreSQL 19 verification of FTS and pg_trgm binding helpers."""

import os
import unittest

import pgorm

DSN = os.environ.get("PGORM_TEST_DSN")


# [spec:pgorm:req:fts-trgm.bindings/test]
class FtsTrgmBindingsTests(unittest.IsolatedAsyncioTestCase):
    async def test_fts_and_pg_trgm_helpers_live(self) -> None:
        if not DSN:
            self.skipTest("PGORM_TEST_DSN not set")

        async with await pgorm.connect(DSN) as pool:
            await pool.batch_execute("CREATE EXTENSION IF NOT EXISTS pg_trgm")

            q = pgorm.call("websearch_to_tsquery", "english", "rust postgresql")
            hl_row = await pool.one(
                pgorm.Select().select(
                    pgorm.ts_headline(
                        "Rust and PostgreSQL work well",
                        q,
                        config="english",
                        options="StartSel=[, StopSel=]",
                    ).as_("h")
                )
            )
            self.assertIn("[Rust]", hl_row["h"])
            self.assertIn("[PostgreSQL]", hl_row["h"])

            weighted = await pool.one(
                pgorm.Select().select(
                    pgorm.setweight(
                        pgorm.call("to_tsvector", "english", "invoice ledger"),
                        "A",
                    )
                    .cast(pgorm.TypeName("text"))
                    .as_("w")
                )
            )
            self.assertIn("1A", weighted["w"])

            trgm = await pool.one(
                pgorm.Select().select(
                    pgorm.similarity("acme corp", "acme").as_("s"),
                    pgorm.word_similarity("acme", "acme corp").as_("ws"),
                    pgorm.strict_word_similarity("acme", "acme corp").as_("sws"),
                    pgorm.show_trgm("acme").as_("t"),
                    pgorm.bind("acme corp").similarity("acme corp").as_("m1"),
                    pgorm.bind("acme").word_similarity("acme corp").as_("m2"),
                    pgorm.bind("acme").strict_word_similarity("acme corp").as_("m3"),
                    pgorm.bind("acme corp").similarity_distance("acme corp").as_("d1"),
                )
            )
            self.assertGreater(trgm["s"], 0.0)
            self.assertGreaterEqual(trgm["ws"], 0.9)
            self.assertGreaterEqual(trgm["sws"], 0.9)
            self.assertTrue(len(trgm["t"]) > 0)
            self.assertTrue(trgm["m1"])
            self.assertTrue(trgm["m2"])
            self.assertTrue(trgm["m3"])
            self.assertLessEqual(trgm["d1"], 0.01)

            with self.assertRaises(pgorm.ConstructionError):
                pgorm.setweight(pgorm.call("to_tsvector", "english", "x"), "Z")  # type: ignore[arg-type]
