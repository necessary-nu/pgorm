// Terse model declarations: top-level fields with options in the third
// argument, bare kind strings, key(), numeric(), varchar(), nullable() and
// scoped(), camelCase fields mapped to snake_case columns by default, lowering
// to the same shape, DDL, queries, scopes and refusals as the object form,
// with every TypeScript type still inferred from the single declaration.

import assert from "node:assert/strict";
import { after, before, beforeEach, test } from "node:test";

import {
  call,
  col,
  column,
  ConstructionError,
  CreatedRange,
  currentTimestamp,
  DataType,
  dec,
  Decimal,
  fromModel,
  type InsertForOf,
  type InsertOf,
  key,
  type KeyOf,
  model,
  nullable,
  numeric,
  type Pool,
  Pool as PoolClass,
  Range,
  type RowOf,
  scope,
  scoped,
  TypeName,
  type UpdateOf,
  Uuid,
  varchar,
} from "../lib/index.js";
import { mistyped, scratchDatabase } from "./support.ts";

function refused(pattern: RegExp): (error: unknown) => true {
  return (error: unknown) => {
    assert.ok(error instanceof ConstructionError, `expected a ConstructionError, got ${error}`);
    assert.match(error.message, pattern);
    return true;
  };
}

// ---------------------------------------------------------------------------
// 1. Parity with the object form: DDL, describe(), column naming, helpers
// ---------------------------------------------------------------------------

const CompanyId = scope("CompanyId");
const UserId = scope("UserId");
const Flavor = new TypeName("flavor", { schema: "terse_ddl" });

const BakeryObject = model("bakery", {
  schema: "terse_ddl",
  columns: {
    id: column("i32", { primaryKey: true, autoIncrement: true }),
    name: column("text", { columnType: "varchar" }),
    isOpen: column("bool", { name: "is_open" }),
  },
});

const BakeryTerse = model("bakery", {
  id: key("i32"),
  name: "varchar",
  isOpen: "bool",
}, { schema: "terse_ddl" });

const CakeObject = model("cake", {
  schema: "terse_ddl",
  comment: "one row per cake",
  renameAll: "snake_case",
  uniqueKeys: [{ fields: ["bakeryId", "name"], name: "one_name_per_bakery" }],
  columns: {
    id: column("i32", { primaryKey: true, autoIncrement: true }),
    name: column("text", { columnType: new DataType("varchar", { length: 40 }), indexed: true }),
    flavor: column(Flavor, { values: ["lemon", "plain"], defaultValue: "plain" }),
    price: column("decimal", { columnType: new DataType("numeric", { precision: 10, scale: 2 }), comment: "in euros" }),
    salePrice: column("decimal", { columnType: new DataType("numeric", { precision: 10, scale: 2 }), nullable: true }),
    shortNote: column("text", { columnType: new DataType("varchar", { length: 120 }), nullable: true }),
    bio: column("text", { nullable: true }),
    doubled: column("decimal", {
      columnType: new DataType("numeric", { precision: 10, scale: 2 }),
      generatedStored: col("price").mul(2),
    }),
    code: column("uuid", { defaultExpr: call("uuidv7") }),
    createdAt: column("timestamptz", { defaultExpr: currentTimestamp() }),
    bakeryId: column("i32"),
  },
});

const CakeTerse = model("cake", {
  id: key(),
  name: varchar(40, { indexed: true }),
  flavor: column(Flavor, { values: ["lemon", "plain"], defaultValue: "plain" }),
  price: numeric(10, 2, { comment: "in euros" }),
  salePrice: nullable(numeric(10, 2)),
  shortNote: nullable(varchar(120)),
  bio: nullable("text"),
  doubled: numeric(10, 2, { generatedStored: col("price").mul(2) }),
  code: column("uuid", { defaultExpr: call("uuidv7") }),
  createdAt: column("timestamptz", { defaultExpr: currentTimestamp() }),
  bakeryId: "i32",
}, {
  schema: "terse_ddl",
  comment: "one row per cake",
  uniqueKeys: [{ fields: ["bakeryId", "name"], name: "one_name_per_bakery" }],
});

test("a terse model lowers to the exact same description and DDL as the object form", () => {
  assert.deepStrictEqual(BakeryTerse.describe(), BakeryObject.describe());
  assert.equal(fromModel(BakeryTerse).table.inspect().sql, fromModel(BakeryObject).table.inspect().sql);

  const relObj = CakeObject.belongsTo(BakeryObject, { from: "bakeryId", to: "id", onDelete: "cascade" });
  const relTerse = CakeTerse.belongsTo(BakeryTerse, { from: "bakeryId", to: "id", onDelete: "cascade" });
  assert.deepStrictEqual(CakeTerse.describe(), CakeObject.describe());
  assert.equal(
    fromModel(CakeTerse, { relations: [relTerse] }).table.inspect().sql,
    fromModel(CakeObject, { relations: [relObj] }).table.inspect().sql,
  );
  assert.deepStrictEqual(
    fromModel(CakeTerse, { relations: [relTerse] }).enums.map((s) => s.inspect().sql),
    fromModel(CakeObject, { relations: [relObj] }).enums.map((s) => s.inspect().sql),
  );
  assert.deepStrictEqual(
    fromModel(CakeTerse, { relations: [relTerse] }).indexes.map((s) => s.inspect().sql),
    fromModel(CakeObject, { relations: [relObj] }).indexes.map((s) => s.inspect().sql),
  );
  assert.deepStrictEqual(
    fromModel(CakeTerse, { relations: [relTerse] }).comments.map((s) => s.inspect().sql),
    fromModel(CakeObject, { relations: [relObj] }).comments.map((s) => s.inspect().sql),
  );
});

test("camelCase fields map to snake_case columns by default, with overrides and a field named columns", () => {
  const Renamed = model("renamed", {
    id: key("i64"),
    firstName: "text",
    lastName: varchar(50),
    customCol: column("text", { name: "explicit_col" }),
  });
  assert.equal(Renamed.describe().fields.firstName?.column, "first_name");
  assert.equal(Renamed.describe().fields.lastName?.column, "last_name");
  assert.equal(Renamed.describe().fields.customCol?.column, "explicit_col");

  const Verbatim = model("verbatim", {
    id: key("i32"),
    firstName: "text",
  }, { renameAll: null });
  assert.equal(Verbatim.describe().fields.firstName?.column, "firstName");

  const Pascal = model("pascal", {
    id: key("i32"),
    firstName: "text",
  }, { renameAll: "PascalCase" });
  assert.equal(Pascal.describe().fields.firstName?.column, "FirstName");

  // A terse model with a field literally named `columns` does not collide with object form.
  const Grid = model("grid", {
    id: key("i32"),
    columns: "i32",
    rows: "i32",
  });
  assert.deepStrictEqual(Object.keys(Grid.describe().fields), ["id", "columns", "rows"]);
  assert.equal(Grid.describe().fields.columns?.kind, "i32");

  const GridCol = model("grid_col", {
    id: key("i32"),
    columns: column("i32", { nullable: true }),
  });
  assert.equal(GridCol.describe().fields.columns?.nullable, true);
});

test("helper variants: key(), numeric(), varchar(), nullable(), scoped() and bare complex kinds", () => {
  const FloatRange = new CreatedRange("floatrange", "f64", { schema: "terse_ddl" });
  const Variants = model("variants", {
    id: key("i64"),
    u: "uuid",
    n0: numeric(),
    n1: numeric(8),
    n2: numeric(12, 4),
    nOpt: numeric({ nullable: true }),
    n1Opt: numeric(8, { nullable: true }),
    v0: varchar(),
    vOpt: varchar({ nullable: true }),
    nVarchar: nullable("varchar"),
    nTextComment: nullable("text", { comment: "optional note" }),
    nComplex: nullable(FloatRange),
    bareRange: FloatRange,
    bareEnum: Flavor,
  });
  assert.equal(Variants.columns.n0.kind, "decimal");
  assert.equal(Variants.columns.nOpt.nullable, true);
  assert.equal(Variants.columns.n1Opt.nullable, true);
  assert.equal(Variants.columns.vOpt.nullable, true);
  assert.equal(Variants.columns.nVarchar.nullable, true);
  assert.equal(Variants.columns.nVarchar.columnType, "varchar");
  assert.equal(Variants.columns.nTextComment.nullable, true);
  assert.equal(Variants.columns.nTextComment.comment, "optional note");
  assert.equal(Variants.columns.nComplex.nullable, true);
  assert.equal(Variants.columns.bareRange.kind, FloatRange);
  assert.equal(Variants.columns.bareEnum.kind, Flavor);

  const Serial64 = model("s64", { id: key("i64"), label: "text" });
  assert.equal(fromModel(Serial64).table.inspect().sql, `CREATE TABLE "s64" ( "id" bigserial NOT NULL, "label" text NOT NULL, PRIMARY KEY ("id") )`);

  const UuidKey = model("uk", { id: key("uuid"), label: "text" });
  assert.equal(UuidKey.columns.id.autoIncrement, false);
  assert.equal(UuidKey.columns.id.primaryKey, true);
  assert.equal(fromModel(UuidKey).table.inspect().sql, `CREATE TABLE "uk" ( "id" uuid NOT NULL, "label" text NOT NULL, PRIMARY KEY ("id") )`);

  const IdentityKey = model("ik", { id: key("i64", { generated: "byDefault" }), label: "text" });
  assert.equal(IdentityKey.columns.id.autoIncrement, false);
  assert.equal(IdentityKey.columns.id.generated, "byDefault");

  const Composite = model("comp", {
    tenantId: scoped(CompanyId, "i32", { primaryKey: true }),
    itemId: key("i32", { autoIncrement: false }),
    title: "varchar",
  });
  assert.deepStrictEqual(Composite.primaryKey, ["tenantId", "itemId"]);
  assert.deepStrictEqual(Composite.scopes, ["CompanyId"]);

  const ScopedDefault = model("scoped_default", {
    id: key("i64"),
    companyId: scoped(CompanyId),
    authorId: scoped(UserId, { name: "author_uid" }),
    body: "text",
  });
  assert.equal(ScopedDefault.columns.companyId.kind, "i64");
  assert.equal(ScopedDefault.describe().fields.companyId?.column, "company_id");
  assert.equal(ScopedDefault.describe().fields.authorId?.column, "author_uid");
  assert.deepStrictEqual(ScopedDefault.scopes, ["CompanyId", "UserId"]);
});

test("terse model and helper refusals match the object form", () => {
  assert.throws(() => model("empty", {}), refused(/at least one column/));
  assert.throws(() => model("bad_field", { a: 42 as never }), mistyped(/no column declaration or kind/));
  assert.throws(() => model("bad_opt", { id: key("i32") }, { table: "x" } as never), mistyped(/"table" is no model option/));
  assert.throws(() => model("bad_opt2", { id: key("i32") }, "not-an-object" as never), mistyped(/options are an object/));
  assert.throws(() => model("dup", { firstName: "text", first_name: "text" }), refused(/two fields of a model name one column/));

  assert.throws(() => nullable(key("i32")), refused(/primary-key column is not nullable/));
  assert.throws(() => nullable(scoped(CompanyId)), refused(/never NULL/));
  assert.throws(() => nullable("text", { nullable: false }), refused(/makes a column nullable/));
  assert.throws(() => key("i32", { primaryKey: false }), refused(/declares a primary-key column/));
  assert.throws(() => key("i32", { nullable: true }), refused(/primary-key column is not nullable/));
  assert.throws(() => varchar("40" as never), mistyped(/length is a number/));
  assert.throws(() => varchar(40, { columnType: "text" }), refused(/already sets columnType/));
  assert.throws(() => numeric("10" as never), mistyped(/precision is a number/));
  assert.throws(() => numeric(10, "2" as never), mistyped(/scale is a number/));
  assert.throws(() => numeric(10, 2, { columnType: "numeric" }), refused(/already sets columnType/));
  assert.throws(() => scoped("CompanyId" as never), mistyped(/takes a scope/));
  assert.throws(() => scoped(CompanyId, "i64", { nullable: true }), refused(/never NULL/));
  assert.throws(() => scoped(CompanyId, "i64", { scope: UserId }), refused(/already sets the column's scope/));
});

// ---------------------------------------------------------------------------
// 2. TypeScript type inference from terse declarations (checked by deno check)
// ---------------------------------------------------------------------------

const ScopedItem = model("scoped_item", {
  id: key("i64"),
  companyId: scoped(CompanyId),
  skuCode: varchar(24),
  unitPrice: numeric(10, 2),
  discountPrice: nullable(numeric(10, 2)),
  displayTitle: "varchar",
  isActive: "bool",
  notes: nullable("text"),
  createdAt: "timestamptz",
  computedSeq: column("i32", { generated: "always" }),
}, {
  schema: "terse_live",
  uniqueKeys: [{ fields: ["companyId", "skuCode"] }],
  hooks: {
    beforeSave(values) {
      return values;
    },
    afterSave(record) {
      const _id: bigint = record.id;
      const _price: Decimal = record.unitPrice;
      const _disc: Decimal | null = record.discountPrice;
      void [_id, _price, _disc];
      return record;
    },
  },
});

const UnscopedDoc = model("unscoped_doc", {
  id: key("uuid"),
  title: "varchar",
  body: nullable("text"),
  published: "bool",
}, { schema: "terse_live" });

function checkTerseTypes(pool: Pool): unknown[] {
  const row = null as unknown as RowOf<typeof ScopedItem>;
  const id: bigint = row.id;
  const companyId: bigint = row.companyId;
  const sku: string = row.skuCode;
  const price: Decimal = row.unitPrice;
  const discount: Decimal | null = row.discountPrice;
  const title: string = row.displayTitle;
  const active: boolean = row.isActive;
  const notes: string | null = row.notes;
  const created: Temporal.Instant = row.createdAt;
  const seq: number = row.computedSeq;

  // InsertForOf: autoIncrement id, nullable fields, and scope field are optional; required fields are required.
  const validInsert: InsertForOf<typeof ScopedItem> = {
    skuCode: "SKU-1",
    unitPrice: dec`19.99`,
    displayTitle: "Widget",
    isActive: true,
    createdAt: Temporal.Now.instant().round("microsecond"),
  };

  // @ts-expect-error: missing required field `isActive`
  const missingField: InsertForOf<typeof ScopedItem> = {
    skuCode: "SKU-1",
    unitPrice: dec`19.99`,
    displayTitle: "Widget",
    createdAt: Temporal.Now.instant().round("microsecond"),
  };

  // @ts-expect-error: generated always column cannot be inserted
  const badGen: InsertForOf<typeof ScopedItem> = { ...validInsert, computedSeq: 1 };

  // @ts-expect-error: scoped model refuses find() without context
  ScopedItem.find();

  // @ts-expect-error: scope column cannot be updated
  const badUpdate: UpdateOf<typeof ScopedItem> = { companyId: 2n };

  // @ts-expect-error: wrong context scope
  ScopedItem.findFor(UserId(1n));

  const q1 = ScopedItem.findFor(CompanyId(7n)).where(ScopedItem.col("skuCode").eq("SKU-1"));
  const q2 = ScopedItem.insertFor(CompanyId(7n), validInsert);

  const sampleUuid = new Uuid("01900000-0000-7000-8000-000000000001");
  const validDoc: InsertOf<typeof UnscopedDoc> = { id: sampleUuid, title: "Hello", published: true };
  // @ts-expect-error: uuid key without default is required
  const missingUuid: InsertOf<typeof UnscopedDoc> = { title: "Hello", published: true };
  const docKey: KeyOf<typeof UnscopedDoc> = { id: sampleUuid };

  // @ts-expect-error: uniqueKeys refuses unknown field names
  model("bad_uk", { id: key("i32"), name: "text" }, { uniqueKeys: [{ fields: "missing" }] });

  void pool;
  return [id, companyId, sku, price, discount, title, active, notes, created, seq, missingField, badGen, badUpdate, q1, q2, validDoc, missingUuid, docKey];
}

test("TypeScript infers every terse model type and enforces scopes, keys and nullability", () => {
  assert.equal(typeof checkTerseTypes, "function");
});

// ---------------------------------------------------------------------------
// 3. Live PostgreSQL 19 end-to-end tests (CRUD, projections, relations, scopes)
// ---------------------------------------------------------------------------

let database: { pool: Pool; drop(): Promise<void> } | undefined;

function pool(): Pool {
  if (!database) throw new Error("scratch database not initialized");
  return database.pool;
}

const LiveTenant = model("tenant", {
  id: key("i64"),
  displayName: varchar(60),
}, { schema: "terse_live" });

const LiveOrder = model("customer_order", {
  id: key("i64"),
  companyId: scoped(CompanyId),
  tenantId: "i64",
  orderCode: varchar(32, { indexed: true }),
  totalAmount: numeric(10, 2),
  couponNote: nullable("text"),
  isPaid: "bool",
  placedAt: "timestamptz",
}, {
  schema: "terse_live",
  uniqueKeys: [{ fields: ["companyId", "orderCode"], name: "uq_company_order_code" }],
});

const orderTenant = LiveOrder.belongsTo(LiveTenant, { from: "tenantId", to: "id", onDelete: "cascade" });

before(async () => {
  const scratch = await scratchDatabase("pgorm_napi_terse_models");
  const p = new PoolClass(scratch.dsn, { maxSize: 2 });
  await p.execute("CREATE SCHEMA terse_live");
  await p.execute(fromModel(LiveTenant).table.inspect().sql);
  const orderSchema = fromModel(LiveOrder, { relations: [orderTenant] });
  await p.execute(orderSchema.table.inspect().sql);
  for (const idx of orderSchema.indexes) await p.execute(idx.inspect().sql);
  database = {
    pool: p,
    async drop() {
      await p.close();
      await scratch.drop();
    },
  };
});

beforeEach(async () => {
  await pool().execute("TRUNCATE terse_live.customer_order, terse_live.tenant RESTART IDENTITY CASCADE");
});

after(async () => {
  await database?.drop();
});

test("terse models round-trip CRUD, projections, relations and scopes against live PostgreSQL", async () => {
  const tenant = await LiveTenant.insert({ displayName: "North Bakery" }).returning().one(pool());
  assert.equal(tenant.id, 1n);
  assert.equal(tenant.displayName, "North Bakery");

  const now = Temporal.Instant.from("2026-06-01T12:00:00Z");
  const acme = CompanyId(7n);
  const other = CompanyId(8n);

  const created = await LiveOrder.insertFor(acme, {
    tenantId: tenant.id,
    orderCode: "ORD-001",
    totalAmount: dec`42.50`,
    isPaid: false,
    placedAt: now,
  }).returning().one(pool());

  assert.equal(created.id, 1n);
  assert.equal(created.companyId, 7n);
  assert.equal(created.tenantId, 1n);
  assert.equal(created.orderCode, "ORD-001");
  assert.equal(created.totalAmount.toString(), "42.50");
  assert.equal(created.couponNote, null);
  assert.equal(created.isPaid, false);
  assert.equal(created.placedAt.toString(), "2026-06-01T12:00:00Z");

  assert.deepStrictEqual(await LiveOrder.findFor(other).all(pool()), []);
  assert.equal((await LiveOrder.findFor(acme).all(pool())).length, 1);

  const projected = await LiveOrder.findFor(acme)
    .selectOnly()
    .columns(LiveOrder.col("orderCode"), LiveOrder.col("totalAmount"))
    .intoModel()
    .one(pool());
  assert.equal(projected.orderCode, "ORD-001");
  assert.equal(projected.totalAmount.toString(), "42.50");

  const [ord, joinedTenant] = await LiveOrder.graphFor(acme).joinOne(orderTenant).one(pool());
  assert.equal(ord.orderCode, "ORD-001");
  assert.equal(joinedTenant.displayName, "North Bakery");

  const updated = await LiveOrder.active({ id: created.id, isPaid: true, couponNote: "SUMMER10" })
    .updateFor(acme, pool());
  assert.equal(updated.isPaid, true);
  assert.equal(updated.couponNote, "SUMMER10");
});
