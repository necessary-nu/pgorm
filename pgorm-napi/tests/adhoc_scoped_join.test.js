import assert from "node:assert/strict";
import { describe, it } from "node:test";
import * as pgorm from "../lib/index.js";
import { dsn } from "./support.ts";

const DSN = process.env.PGORM_TEST_DSN || process.env.DATABASE_URL ? dsn() : undefined;

const CompanyId = pgorm.scope("CompanyId");
const UserId = pgorm.scope("UserId");

const Company = pgorm.model("adhoc_js_company", {
  columns: {
    id: pgorm.column("i64", { primaryKey: true, scope: CompanyId }),
    name: pgorm.column("text"),
  },
});

const Note = pgorm.model("adhoc_js_note", {
  renameAll: "snake_case",
  columns: {
    id: pgorm.column("i64", { primaryKey: true }),
    companyId: pgorm.column("i64", { scope: CompanyId }),
    authorId: pgorm.column("i64", { scope: UserId }),
    body: pgorm.column("text"),
  },
});

const UnscopedTag = pgorm.model("adhoc_js_tag", {
  columns: {
    id: pgorm.column("i64", { primaryKey: true }),
    name: pgorm.column("text"),
  },
});

// [spec:pgorm:req:adhoc-scoped-join.bindings/test]
describe("Ad-hoc scoped ModelQuery entity joins", () => {
  it("enforces scopes and refuses unscoped joins of scoped models", async (t) => {
    assert.throws(
      () =>
        UnscopedTag.find().innerJoinEntity(
          Note,
          UnscopedTag.col("id").eq(Note.col("companyId")),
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
        DROP TABLE IF EXISTS adhoc_js_note, adhoc_js_company, adhoc_js_tag;
        CREATE TABLE adhoc_js_company (id bigint PRIMARY KEY, name text NOT NULL);
        CREATE TABLE adhoc_js_note (
          id bigint PRIMARY KEY,
          company_id bigint NOT NULL,
          author_id bigint NOT NULL,
          body text NOT NULL
        );
        INSERT INTO adhoc_js_company VALUES (1, 'Acme'), (2, 'Globex');
        INSERT INTO adhoc_js_note VALUES
          (1, 1, 10, 'mine'),
          (2, 1, 11, 'colleague'),
          (3, 2, 20, 'other');
      `);

      const member = { company: CompanyId(1n), user: UserId(10n) };
      const admin = { company: CompanyId(1n), user: pgorm.every(UserId) };

      const memberRows = await Company.findFor(member)
        .innerJoinEntity(Note, Company.col("id").eq(Note.col("companyId")))
        .all(pool);
      assert.equal(memberRows.length, 1);

      const adminRows = await Company.findFor(admin)
        .innerJoinEntity(Note, Company.col("id").eq(pgorm.col("company_id", { table: "n" })), {
          alias: "n",
        })
        .all(pool);
      assert.equal(adminRows.length, 2);

      const leftRows = await Company.findFor({ company: CompanyId(1n), user: UserId(999n) })
        .leftJoinEntity(Note, Company.col("id").eq(Note.col("companyId")))
        .all(pool);
      assert.deepEqual(
        leftRows.map((r) => r.name),
        ["Acme"],
      );
    } finally {
      await pool.close();
    }
  });
});
