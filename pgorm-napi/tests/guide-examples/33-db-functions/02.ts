// Example 2 of guide/33-db-functions.md, written by tests/guide.test.ts: edit the
// chapter, then run the test with PGORM_GUIDE_WRITE=1 to write this again.

import assert from "node:assert/strict";
import { functionsFromSql } from "@necessary/pgorm";
import type { GuideContext } from "../../../guide/context.ts";

export default async function example(_ctx: GuideContext): Promise<void> {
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
}
