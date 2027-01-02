import assert from "node:assert/strict";
import { describe, it } from "node:test";
import * as pgorm from "../lib/index.js";
import { dsn } from "./support.ts";

const DSN = process.env.PGORM_TEST_DSN || process.env.DATABASE_URL ? dsn() : undefined;

const CompanyId = pgorm.scope("CompanyId");
const UserId = pgorm.scope("UserId");

// [spec:pgorm:req:db-fn.bindings/test]
describe("Typed DB functions and functionsFromSql in JavaScript", () => {
  it("enforces reads/writes, scopes, redaction, batch pipelining, budgets, and codegen", async (t) => {
    const ddl = `
      CREATE OR REPLACE FUNCTION db_fn_js_add(a integer, b integer)
      RETURNS integer
      LANGUAGE sql
      IMMUTABLE
      AS $$ SELECT a + b $$;

      CREATE OR REPLACE FUNCTION db_fn_js_rotate_secret(
        p_company_id bigint,
        p_user_id bigint,
        p_secret text
      )
      RETURNS text
      LANGUAGE plpgsql
      SECURITY DEFINER
      AS $$
      BEGIN
        IF p_secret = 'js-fail-secret-999' THEN
          RAISE EXCEPTION 'rejected token %', p_secret;
        END IF;
        RETURN 'ok:' || p_company_id::text || ':' || COALESCE(p_user_id::text, 'all');
      END;
      $$;

      CREATE OR REPLACE FUNCTION db_fn_js_items(p_company_id bigint)
      RETURNS TABLE(id integer, label text)
      LANGUAGE sql
      STABLE
      AS $$
        SELECT 1::integer AS id, ('item-a-' || p_company_id::text) AS label
        UNION ALL
        SELECT 2::integer AS id, ('item-b-' || p_company_id::text) AS label
      $$;

      CREATE OR REPLACE FUNCTION db_fn_js_touch(p_note text)
      RETURNS void
      LANGUAGE plpgsql
      AS $$
      BEGIN
        PERFORM length(p_note);
      END;
      $$;
    `;

    const generated = pgorm.functionsFromSql(ddl, {
      paramScopes: [
        ["db_fn_js_rotate_secret", "p_company_id", "CompanyId"],
        ["db_fn_js_items", "p_company_id", "CompanyId"],
      ],
      redactedParams: [["db_fn_js_rotate_secret", "p_secret"]],
    });
    assert.match(generated, /export const dbFnJsAdd = dbFunction\(/);
    assert.match(generated, /access: "reads"/);
    assert.match(generated, /scope: "CompanyId"/);
    assert.match(generated, /redacted: true/);

    const addFn = pgorm.dbFunction({
      name: "db_fn_js_add",
      params: [{ name: "a" }, { name: "b" }],
      access: "reads",
      returns: "scalar",
    });
    const rotateFn = pgorm.dbFunction({
      name: "db_fn_js_rotate_secret",
      params: [
        { name: "p_company_id", cast: "bigint", scope: CompanyId },
        { name: "p_user_id", cast: "bigint", scope: UserId, optional: true },
        { name: "p_secret", redacted: true },
      ],
      returns: "scalar",
    });
    const itemsFn = pgorm.dbFunction({
      name: "db_fn_js_items",
      params: [{ name: "p_company_id", cast: "bigint", scope: CompanyId }],
      access: "reads",
      returns: "rows",
    });
    const touchFn = pgorm.dbFunction({
      name: "db_fn_js_touch",
      params: [{ name: "p_note" }],
      returns: "void",
    });

    assert.equal(rotateFn.access, "writes");
    assert.equal(touchFn.access, "writes");

    assert.throws(() => rotateFn.prepare("abc"), pgorm.ConstructionError);
    assert.throws(() => itemsFn.prepareFor(pgorm.every(CompanyId)), pgorm.ConstructionError);

    if (!DSN) {
      t.skip("PGORM_TEST_DSN not set");
      return;
    }

    const pool = await pgorm.connect(DSN);
    try {
      await pool.batchExecute(ddl);

      assert.equal(await addFn.call(pool, 19, 23), 42);
      const roPool = pool.readOnly();
      assert.equal(await addFn.call(roPool, 2, 3), 5);

      const cx = { company: CompanyId(7n), user: UserId(99n) };
      // @ts-expect-error writes function refuses ReadOnlyPool statically and at runtime
      await assert.rejects(() => rotateFn.callFor(roPool, cx, "top-secret"), TypeError);
      await roPool.connection(async (roConn) => {
        // @ts-expect-error writes function refuses ReadOnlyConnection statically and at runtime
        await assert.rejects(() => touchFn.call(roConn, "nope"), TypeError);
        await roConn.transaction(async (roTx) => {
          // @ts-expect-error writes function refuses ReadOnlyTransaction statically and at runtime
          await assert.rejects(() => rotateFn.callFor(roTx, cx, "top-secret"), TypeError);
        });
      });

      assert.equal(await rotateFn.callFor(pool, cx, "good-token"), "ok:7:99");
      const lifted = { company: CompanyId(7n), user: pgorm.every(UserId) };
      assert.equal(await rotateFn.callFor(pool, lifted, "good-token"), "ok:7:all");

      assert.equal(await touchFn.call(pool, "hello"), undefined);

      const rows = /** @type {Array<{ id: number; label: string }>} */ (
        await itemsFn.callFor(roPool, CompanyId(7n))
      );
      assert.deepEqual(
        rows.map((r) => [r.id, r.label]),
        [
          [1, "item-a-7"],
          [2, "item-b-7"],
        ],
      );

      await assert.rejects(
        () => rotateFn.callFor(pool, cx, "js-fail-secret-999"),
        (err) => {
          assert.ok(err instanceof pgorm.DatabaseError);
          assert.ok(!String(err).includes("js-fail-secret-999"));
          return true;
        },
      );

      const budget = new pgorm.QueryBudget({ maxQueries: 5, policy: pgorm.BudgetPolicy.error });
      const batched = await budget.scope(roPool, async (budgeted) =>
        budgeted.batch([
          addFn.prepare(10, 5),
          itemsFn.prepareFor(CompanyId(7n)),
        ]),
      );
      assert.equal(batched[0], 15);
      assert.equal(/** @type {unknown[]} */ (batched[1]).length, 2);
      assert.ok(budget.report().totalQueries >= 1);
    } finally {
      await pool.close();
    }
  });
});
