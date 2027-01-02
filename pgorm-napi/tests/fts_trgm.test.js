import assert from "node:assert/strict";
import { describe, it } from "node:test";
import * as pgorm from "../lib/index.js";
import { dsn } from "./support.ts";

const DSN = process.env.PGORM_TEST_DSN || process.env.DATABASE_URL ? dsn() : undefined;

// [spec:pgorm:req:fts-trgm.bindings/test]
describe("FTS and pg_trgm bindings", () => {
  it("builds and executes tsHeadline, setweight, named-config FTS and pg_trgm helpers", async (t) => {
    if (!DSN) {
      t.skip("PGORM_TEST_DSN not set");
      return;
    }
    const pool = await pgorm.connect(DSN);
    try {
      await pool.batchExecute("CREATE EXTENSION IF NOT EXISTS pg_trgm");

      const q = pgorm.call("websearch_to_tsquery", "english", "rust postgresql");
      const hl = await pool.one(
        pgorm.select(
          pgorm
            .tsHeadline("Rust and PostgreSQL work well", q, {
              config: "english",
              options: "StartSel=[, StopSel=]",
            })
            .as("h"),
        ),
      );
      assert.ok(String(hl.h).includes("[Rust]"));
      assert.ok(String(hl.h).includes("[PostgreSQL]"));

      const weighted = await pool.one(
        pgorm.select(
          pgorm
            .setweight(pgorm.call("to_tsvector", "english", "invoice ledger"), "A")
            .cast("text")
            .as("w"),
        ),
      );
      assert.ok(String(weighted.w).includes("1A"));

      const trgm = await pool.one(
        pgorm.select(
          pgorm.similarity("acme corp", "acme").as("s"),
          pgorm.wordSimilarity("acme", "acme corp").as("ws"),
          pgorm.strictWordSimilarity("acme", "acme corp").as("sws"),
          pgorm.showTrgm("acme").as("t"),
          pgorm.bind("acme corp").similarity("acme corp").as("m1"),
          pgorm.bind("acme").wordSimilarity("acme corp").as("m2"),
          pgorm.bind("acme").strictWordSimilarity("acme corp").as("m3"),
          pgorm.bind("acme corp").similarityDistance("acme corp").as("d1"),
        ),
      );
      assert.ok(Number(trgm.s) > 0);
      assert.ok(Number(trgm.ws) >= 0.9);
      assert.ok(Number(trgm.sws) >= 0.9);
      assert.ok(Array.isArray(trgm.t) && trgm.t.length > 0);
      assert.equal(trgm.m1, true);
      assert.equal(trgm.m2, true);
      assert.equal(trgm.m3, true);
      assert.ok(Number(trgm.d1) <= 0.01);

      assert.throws(
        () => pgorm.setweight(pgorm.call("to_tsvector", "english", "x"), /** @type {any} */ ("Z")),
        pgorm.ConstructionError,
      );
    } finally {
      await pool.close();
    }
  });
});
