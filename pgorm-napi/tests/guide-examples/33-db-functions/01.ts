// Example 1 of guide/33-db-functions.md, written by tests/guide.test.ts: edit the
// chapter, then run the test with PGORM_GUIDE_WRITE=1 to write this again.

import assert from "node:assert/strict";
import { DatabaseError, dbFunction, scope } from "@necessary/pgorm";
import type { GuideContext } from "../../../guide/context.ts";

export default async function example({ pool }: GuideContext): Promise<void> {
  const CompanyId = scope("CompanyId");
  const UserId = scope("UserId");

  await pool.batchExecute(`
    CREATE OR REPLACE FUNCTION guide_js_add(a integer, b integer)
    RETURNS integer LANGUAGE sql IMMUTABLE AS $$ SELECT a + b $$;

    CREATE OR REPLACE FUNCTION guide_js_rotate(
      p_company_id bigint, p_user_id bigint, p_secret text
    ) RETURNS text LANGUAGE plpgsql SECURITY DEFINER AS $$
    BEGIN
      IF p_secret = 'bad-js-secret' THEN
        RAISE EXCEPTION 'rejected %', p_secret;
      END IF;
      RETURN p_company_id::text || ':' || COALESCE(p_user_id::text, 'all');
    END;
    $$;

    CREATE OR REPLACE FUNCTION guide_js_items(p_company_id bigint)
    RETURNS TABLE(id integer, label text) LANGUAGE sql STABLE AS $$
      SELECT 1::integer AS id, ('item-' || p_company_id::text) AS label
    $$;
  `);

  const addFn = dbFunction<number>({
    name: "guide_js_add",
    params: [{ name: "a" }, { name: "b" }],
    access: "reads",
    returns: "scalar",
  });
  const rotateFn = dbFunction<string>({
    name: "guide_js_rotate",
    params: [
      { name: "p_company_id", cast: "bigint", scope: CompanyId },
      { name: "p_user_id", cast: "bigint", scope: UserId, optional: true },
      { name: "p_secret", redacted: true },
    ],
    returns: "scalar",
  });
  const itemsFn = dbFunction<{ id: number; label: string }[]>({
    name: "guide_js_items",
    params: [{ name: "p_company_id", cast: "bigint", scope: CompanyId }],
    access: "reads",
    returns: "rows",
  });

  const roPool = pool.readOnly();
  assert.equal(await addFn.call(roPool, 20, 22), 42);

  const cx = { company: CompanyId(7n), user: UserId(10n) };
  await assert.rejects(() => rotateFn.callFor(roPool as never, cx, "secret"), TypeError);
  assert.equal(await rotateFn.callFor(pool, cx, "good-secret"), "7:10");

  await assert.rejects(
    () => rotateFn.callFor(pool, cx, "bad-js-secret"),
    (err: unknown) => err instanceof DatabaseError && !String(err).includes("bad-js-secret"),
  );

  const batched = await roPool.batch([addFn.prepare(3, 4), itemsFn.prepareFor(CompanyId(7n))]);
  assert.equal(batched[0], 7);
  assert.equal((batched[1] as { label: string }[])[0].label, "item-7");
}
