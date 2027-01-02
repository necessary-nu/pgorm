import assert from "node:assert/strict";
import { describe, it } from "node:test";
import * as pgorm from "../lib/index.js";
import * as pl from "../lib/pipeline.js";
import { dsn } from "./support.ts";

const DSN = process.env.PGORM_TEST_DSN || process.env.DATABASE_URL ? dsn() : undefined;

const CompanyId = pgorm.scope("CompanyId");
const UserId = pgorm.scope("UserId");

const Account = pgorm.model("pl_ext_js_account", {
  renameAll: "snake_case",
  columns: {
    id: pgorm.column("i64", { primaryKey: true }),
    companyId: pgorm.column("i64", { scope: CompanyId }),
    name: pgorm.column("text"),
  },
});

const Entry = pgorm.model("pl_ext_js_entry", {
  renameAll: "snake_case",
  columns: {
    id: pgorm.column("i64", { primaryKey: true }),
    companyId: pgorm.column("i64", { scope: CompanyId }),
    accountId: pgorm.column("i64"),
    authorId: pgorm.column("i64", { scope: UserId }),
    amount: pgorm.column("i64"),
    kind: pgorm.column("text"),
  },
});

// [spec:pgorm:req:pipeline-ext.bindings/test]
describe("Pipeline extensions in JavaScript bindings", () => {
  it("supports joinFor, eqAny, aggFilter, distinctOn, subqueries, loopStep, and row locks", async (t) => {
    const cx = { company: CompanyId(1n), user: UserId(10n) };

    const joined = pl
      .fromFor(cx, Account)
      .joinFor(cx, Entry, pl.col(Account, "id").eq(pl.col(Entry, "accountId")));
    const compiledJoin = joined.inspect();
    assert.match(compiledJoin.sql, /JOIN pl_ext_js_entry ON/);
    assert.doesNotMatch(compiledJoin.sql, /AS \(SELECT \* FROM pl_ext_js_entry/);

    assert.throws(
      () =>
        pl
          .fromFor(CompanyId(1n), Account)
          .joinFor(
            CompanyId(1n),
            Entry,
            pl.col(Account, "id").eq(pl.col(Entry, "accountId")),
          ),
      pgorm.ConstructionError,
    );

    if (!DSN) {
      t.skip("PGORM_TEST_DSN not set");
      return;
    }

    const pool = await pgorm.connect(DSN);
    try {
      await pool.batchExecute(`
        DROP TABLE IF EXISTS pl_ext_js_entry, pl_ext_js_account, pl_ext_js_node;
        CREATE TABLE pl_ext_js_account (
          id bigint PRIMARY KEY,
          company_id bigint NOT NULL,
          name text NOT NULL
        );
        CREATE TABLE pl_ext_js_entry (
          id bigint PRIMARY KEY,
          company_id bigint NOT NULL,
          account_id bigint NOT NULL,
          author_id bigint NOT NULL,
          amount bigint NOT NULL,
          kind text NOT NULL
        );
        CREATE TABLE pl_ext_js_node (
          id integer PRIMARY KEY,
          parent_id integer
        );
        INSERT INTO pl_ext_js_account VALUES
          (1, 1, 'Cash'),
          (2, 1, 'Bank'),
          (3, 2, 'Other');
        INSERT INTO pl_ext_js_entry VALUES
          (1, 1, 1, 10, 100, 'credit'),
          (2, 1, 1, 10, 40, 'debit'),
          (3, 1, 2, 10, 200, 'credit'),
          (4, 1, 1, 11, 999, 'credit'),
          (5, 2, 3, 10, 500, 'credit');
        INSERT INTO pl_ext_js_node VALUES (1, NULL), (2, 1), (3, 2);
      `);

      // 1. joinFor + eqAny / neAll (including empty array)
      const joinedRows = await pl
        .fromFor(cx, Account)
        .joinFor(cx, Entry, pl.col(Account, "id").eq(pl.col(Entry, "accountId")))
        .filter(pl.col(Entry, "id").eqAny([1n, 2n, 3n]))
        .select(pl.col(Entry, "id").as("entry_id"))
        .sort(pl.alias("entry_id").asc())
        .all(pool);
      assert.deepEqual(
        joinedRows.map((/** @type {Record<string, unknown>} */ r) => r.entry_id),
        [1n, 2n, 3n],
      );

      const emptyRows = await pl
        .fromFor(cx, Entry)
        .filter(pl.col(Entry, "id").eqAny(pgorm.Value.array("i64", [])))
        .all(pool);
      assert.deepEqual(emptyRows, []);

      const neRows = await pl
        .fromFor(cx, Entry)
        .filter(pl.col(Entry, "id").neAll([1n, 2n]))
        .select(pl.col(Entry, "id").as("id"))
        .all(pool);
      assert.deepEqual(
        neRows.map((r) => r.id),
        [3n],
      );

      // 2. aggFilter / .filter(pred)
      const aggRows = await pl
        .fromFor(cx, Entry)
        .group(pl.col(Entry, "accountId"))
        .aggregate(
          pl.aggFilter(pl.sum(pl.col(Entry, "amount")), pl.col(Entry, "kind").eq("credit")).as("credits"),
          pl.sum(pl.col(Entry, "amount")).filter(pl.col(Entry, "kind").eq("debit")).as("debits"),
        )
        .sort(pl.col(Entry, "accountId").asc())
        .all(pool);
      assert.equal(aggRows.length, 2);
      assert.equal(String(aggRows[0].credits), "100");
      assert.equal(String(aggRows[0].debits), "40");

      // 3. distinctOn
      const latest = await pl
        .fromFor(cx, Entry)
        .sort(pl.col(Entry, "amount").desc())
        .distinctOn(pl.col(Entry, "accountId"))
        .select(pl.col(Entry, "accountId").as("account_id"), pl.col(Entry, "amount").as("amount"))
        .sort(pl.alias("account_id").asc())
        .all(pool);
      assert.deepEqual(
        latest.map((r) => [r.account_id, r.amount]),
        [
          [1n, 100n],
          [2n, 200n],
        ],
      );

      // 4. exists / notExists / inSubquery / notInSubquery
      const sub = pl.fromFor(cx, Entry).filter(pl.col(Entry, "accountId").eq(pl.col(Account, "id")));
      const withEntries = await pl
        .fromFor(cx, Account)
        .filter(pl.exists(sub))
        .select(pl.col(Account, "id").as("id"))
        .sort(pl.alias("id").asc())
        .all(pool);
      assert.deepEqual(
        withEntries.map((r) => r.id),
        [1n, 2n],
      );

      const subIds = pl
        .fromFor(cx, Entry)
        .filter(pl.col(Entry, "amount").gte(150n))
        .select(pl.col(Entry, "accountId"));
      const inSub = await pl
        .fromFor(cx, Account)
        .filter(pl.col(Account, "id").inSubquery(subIds))
        .select(pl.col(Account, "id").as("id"))
        .all(pool);
      assert.deepEqual(
        inSub.map((r) => r.id),
        [2n],
      );

      // 5. loopStep (WITH RECURSIVE)
      const nodes = new pgorm.Table("pl_ext_js_node");
      const walked = await pl
        .from(nodes)
        .filter(pl.col("pl_ext_js_node", "parent_id").isNull())
        .select(pl.col("pl_ext_js_node", "id"), pl.col("pl_ext_js_node", "parent_id"))
        .loopStep((step) =>
          step
            .join(
              pl.source(nodes).named("next_node"),
              pl.thisColumn("id").eq(pl.col("next_node", "parent_id")),
            )
            .select(pl.col("next_node", "id"), pl.col("next_node", "parent_id")),
        )
        .select(pl.alias("id"))
        .sort(pl.alias("id").asc())
        .all(pool);
      assert.deepEqual(
        walked.map((r) => r.id),
        [1, 2, 3],
      );

      // 6. lock / lockShared / lockExclusive + read-only refusal
      const locked = pl
        .fromFor(cx, Account)
        .filter(pl.col(Account, "id").eq(1n))
        .lock("update", { wait: "skipLocked" });
      assert.match(locked.inspect().sql, /FOR UPDATE SKIP LOCKED/);

      await pool.transaction(async (tx) => {
        const got = await locked.all(tx);
        assert.equal(got.length, 1);
        const gotShared = await pl
          .fromFor(cx, Account)
          .filter(pl.col(Account, "id").eq(1n))
          .lockShared()
          .all(tx);
        assert.equal(gotShared.length, 1);
      });

      const roPool = pool.readOnly();
      await assert.rejects(() => locked.all(roPool), TypeError);
      await roPool.connection(async (roConn) => {
        await assert.rejects(() => locked.lockExclusive().all(roConn), TypeError);
        await roConn.transaction(async (roTx) => {
          await assert.rejects(() => locked.all(roTx), TypeError);
        });
      });
    } finally {
      await pool.close();
    }
  });
});
