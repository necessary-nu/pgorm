// Example 2 of guide/30-coming-from-drizzle.md, written by tests/guide.test.ts: edit the
// chapter, then run the test with PGORM_GUIDE_WRITE=1 to write this again.

import assert from "node:assert/strict";
import {
  currentTimestamp,
  fromModel,
  immutable,
  type InsertOf,
  key,
  model,
  nullable,
  numeric,
  redacted,
  type RowOf,
  type UpdateOf,
  varchar,
} from "@necessary/pgorm";

export default async function example(): Promise<void> {
  const MenuItem = model("menu_item", {
    id: key(),
    name: varchar(),
    price: numeric(10, 2),
    glutenFree: "bool",
    notes: nullable("text"),
    internalCostCode: redacted("text"),
    createdAt: immutable("timestamptz", { defaultExpr: currentTimestamp() }),
  });

  type MenuRow = RowOf<typeof MenuItem>;
  type NewMenuItem = InsertOf<typeof MenuItem>;
  type PatchMenuItem = UpdateOf<typeof MenuItem>;

  const fields = MenuItem.describe().fields;
  assert.equal(fields.glutenFree?.column, "gluten_free");
  assert.equal(fields.internalCostCode?.column, "internal_cost_code");
  assert.equal(fields.createdAt?.column, "created_at");

  // TypeScript and runtime both refuse updating an immutable column.
  const patch: PatchMenuItem = { name: "Glazed Lemon" };
  assert.equal(patch.name, "Glazed Lemon");
  assert.throws(
    // @ts-expect-error: createdAt is immutable
    () => MenuItem.update({ createdAt: Temporal.Now.instant() }),
    /immutable|never changed/,
  );

  // `fromModel` builds the CREATE TABLE statement directly from the model.
  const ddl = fromModel(MenuItem).table.inspect().sql;
  assert.match(ddl, /CREATE TABLE "menu_item"/);
  assert.match(ddl, /"gluten_free" bool NOT NULL/);
  const _checkTypes: [MenuRow | null, NewMenuItem | null] = [null, null];
  assert.equal(_checkTypes.length, 2);
}
