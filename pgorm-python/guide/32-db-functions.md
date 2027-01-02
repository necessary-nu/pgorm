# Typed PostgreSQL functions and `SECURITY DEFINER` doors

This chapter is the Python dialect of the Rust guide's
[Typed PostgreSQL functions and `SECURITY DEFINER` doors](../../docs/guide/28-db-functions.md)
chapter, covering `pgorm.db_function`, `DbParam`, `reads` vs `writes`
enforcement, `ScopeContext` (`call_for`), `Redacted` argument scrubbing,
`batch(...)` pipelining, and `pgorm.codegen.functions_from_sql`.

## Declaring and calling typed DB functions

`pgorm.db_function` defaults to `access="writes"` so unannotated doors are
refused on `ReadOnlyPool`, `ReadOnlyConnection`, and `ReadOnlyTransaction`
before any SQL is sent. Scoped parameters require `call_for(db, cx, ...)` /
`prepare_for(cx, ...)`, `Redacted` parameters are scrubbed from errors and
metrics, and `reads` calls compose with `db.batch(...)` wire pipelining and
`QueryBudget`:

```python
import asyncio
import os
from dataclasses import dataclass

import pgorm as p


class CompanyId(p.Scope[int]):
    pass


class UserId(p.Scope[int]):
    pass


@dataclass(frozen=True)
class TenantContext(p.ScopeContext):
    company: CompanyId
    user: UserId | p.Every[UserId]


async def main() -> None:
    async with p.Pool(os.environ["DATABASE_URL"]) as pool:
        await pool.batch_execute(
            """
            CREATE OR REPLACE FUNCTION guide_py_add(a integer, b integer)
            RETURNS integer LANGUAGE sql IMMUTABLE AS $$ SELECT a + b $$;

            CREATE OR REPLACE FUNCTION guide_py_rotate(
                p_company_id bigint, p_user_id bigint, p_secret text
            ) RETURNS text LANGUAGE plpgsql SECURITY DEFINER AS $$
            BEGIN
                IF p_secret = 'bad-py-secret' THEN
                    RAISE EXCEPTION 'rejected %', p_secret;
                END IF;
                RETURN p_company_id::text || ':' || COALESCE(p_user_id::text, 'all');
            END;
            $$;

            CREATE OR REPLACE FUNCTION guide_py_items(p_company_id bigint)
            RETURNS TABLE(id integer, label text) LANGUAGE sql STABLE AS $$
                SELECT 1::integer AS id, ('item-' || p_company_id::text) AS label
            $$;
            """
        )

        add_fn = p.db_function(
            "guide_py_add",
            params=[p.DbParam("a"), p.DbParam("b")],
            access="reads",
            returns="scalar",
        )
        rotate_fn = p.db_function(
            "guide_py_rotate",
            params=[
                p.DbParam("p_company_id", cast="bigint", scope=CompanyId),
                p.DbParam("p_user_id", cast="bigint", scope=UserId, optional=True),
                p.DbParam("p_secret", redacted=True),
            ],
            returns="scalar",
        )
        items_fn = p.db_function(
            "guide_py_items",
            params=[p.DbParam("p_company_id", cast="bigint", scope=CompanyId)],
            access="reads",
            returns="rows",
        )

        ro_pool = pool.read_only()
        assert await add_fn.call(ro_pool, 20, 22) == 42

        cx = TenantContext(CompanyId(7), UserId(10))
        refused = False
        try:
            await rotate_fn.call_for(ro_pool, cx, "secret")
        except TypeError:
            refused = True
        assert refused

        assert await rotate_fn.call_for(pool, cx, "good-secret") == "7:10"

        scrubbed = False
        try:
            await rotate_fn.call_for(pool, cx, "bad-py-secret")
        except p.DatabaseError as err:
            scrubbed = "bad-py-secret" not in str(err)
        assert scrubbed

        batched = await ro_pool.batch([add_fn.prepare(3, 4), items_fn.prepare_for(CompanyId(7))])
        assert batched[0] == 7
        assert batched[1][0]["label"] == "item-7"


asyncio.run(main())
```

## Generating descriptors from DDL (`functions_from_sql`)

`pgorm.codegen.functions_from_sql` parses PostgreSQL `CREATE FUNCTION` DDL and
emits ready-to-use `pgorm.db_function(...)` declarations:

```python
import pgorm.codegen as codegen

ddl = """
CREATE FUNCTION fetch_items(p_company_id bigint, p_token text)
RETURNS TABLE(id integer, label text)
LANGUAGE sql
STABLE
AS $$ SELECT 1::integer, 'a'::text $$;
"""

generated = codegen.functions_from_sql(
    ddl,
    param_scopes={("fetch_items", "p_company_id"): "CompanyId"},
    redacted_params=[("fetch_items", "p_token")],
)
assert "pgorm.db_function(" in generated
assert "redacted=True" in generated
```
