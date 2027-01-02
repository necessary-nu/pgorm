# Typed PostgreSQL functions and `SECURITY DEFINER` doors

This chapter is the JavaScript dialect of the Rust guide's
[Typed PostgreSQL functions and `SECURITY DEFINER` doors](../../docs/guide/28-db-functions.md)
chapter, covering `dbFunction`, `reads` vs `writes` enforcement, `scope` /
`callFor`, `Redacted` argument scrubbing, `batch(...)` pipelining, and
`functionsFromSql`.

## Declaring and calling typed DB functions

`dbFunction` defaults to `access: "writes"` so unannotated doors are refused on
`ReadOnlyPool`, `ReadOnlyConnection`, and `ReadOnlyTransaction` before any SQL
is sent. Scoped parameters require `callFor(db, cx, ...)` / `prepareFor(cx, ...)`,
`redacted: true` arguments are scrubbed from errors and metrics, and `reads`
calls compose with `db.batch(...)` wire pipelining and `QueryBudget`:

```ts
import assert from "node:assert/strict";
import { DatabaseError, dbFunction, scope } from "@necessary/pgorm";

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
```

## Generating descriptors from DDL (`functionsFromSql`)

`functionsFromSql` parses PostgreSQL `CREATE FUNCTION` DDL and emits typed
TypeScript `dbFunction(...)` declarations:

```ts
import assert from "node:assert/strict";
import { functionsFromSql } from "@necessary/pgorm";

const ddl = `
CREATE FUNCTION fetch_items(p_company_id bigint, p_token text)
RETURNS TABLE(id integer, label text)
LANGUAGE sql
STABLE
AS $$ SELECT 1::integer, 'a'::text $$;
`;

const generated = functionsFromSql(ddl, {
  paramScopes: [["fetch_items", "p_company_id", "CompanyId"]],
  redactedParams: [["fetch_items", "p_token"]],
});
assert.match(generated, /export const fetchItems = dbFunction\(/);
assert.match(generated, /redacted: true/);
```
