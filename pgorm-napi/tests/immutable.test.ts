// Immutable model columns: written on insert, refused at build time with
// ConstructionError naming table and column on Model.update, ModelActive.update,
// upsert ON CONFLICT DO UPDATE, and Disjoint.update, and rejected statically by
// TypeScript where update fields are typed.

import assert from "node:assert/strict";
import { after, before, test } from "node:test";

import {
  column,
  Conflict,
  ConstructionError,
  createDisjoint,
  disjoint,
  fromModel,
  immutable,
  InstrumentedPool,
  key,
  model,
  NoOpMetrics,
  nullable,
  Pool,
  type QueryContext,
  redacted,
  Redacted,
  scope,
  scoped,
  TypeName,
  varchar,
} from "../lib/index.js";
import { scratchDatabase } from "./support.ts";

const Ledger = model("ledger", {
  columns: {
    id: key("i32", { immutable: true }),
    createdBy: column("text", { name: "created_by", immutable: true }),
    originTag: nullable(immutable(varchar(32)), { name: "origin_tag" }),
    secretSeed: immutable(redacted("text"), { name: "secret_seed" }),
    note: column("text"),
  },
  uniqueKeys: [{ fields: ["createdBy", "note"] }],
});

const Tenant = scope("Tenant");
const ScopedLedger = model("scoped_ledger", {
  id: key(),
  tenantId: scoped(Tenant),
  createdBy: immutable("text"),
  note: "text",
});

const vehicleKind = new TypeName("vehicle_kind", { schema: "public" });

const VehicleBase = model("vehicles", {
  schema: "public",
  columns: {
    id: key(),
    kind: column(vehicleKind, { values: ["car", "bike"] }),
    vin: immutable("text"),
    label: column("text"),
  },
});

const CarKind = model("vehicle_cars", {
  schema: "public",
  columns: {
    id: column("i32", { primaryKey: true }),
    chassisCode: immutable("text", { name: "chassis_code" }),
    color: column("text"),
  },
});

const BikeKind = model("vehicle_bikes", {
  schema: "public",
  columns: {
    id: column("i32", { primaryKey: true }),
    frameSerial: immutable("text", { name: "frame_serial" }),
    gears: column("i32"),
  },
});

const Vehicle = disjoint("vehicle", VehicleBase, { car: CarKind, bike: BikeKind }, { schemaName: "public" });

// Static type checks verified under `deno check`:
{
  const _checkTypes = () => {
    // Inserts accept immutable columns.
    Ledger.insert({ createdBy: "alice", originTag: "web", secretSeed: "seed-1", note: "init" });
    Ledger.insert({ createdBy: "bob", secretSeed: new Redacted("seed-2"), note: "init" });
    Ledger.update({ note: "updated" });

    // @ts-expect-error immutable column cannot be set in Model.update
    Ledger.update({ createdBy: "eve" });
    // @ts-expect-error terse immutable column cannot be set in Model.update
    Ledger.update({ originTag: "cli" });
    // @ts-expect-error immutable redacted column cannot be set in Model.update
    Ledger.update({ secretSeed: "other" });
    // @ts-expect-error immutable primary key column cannot be set in Model.update
    Ledger.update({ id: 99 });

    const cx = Tenant(1n);
    ScopedLedger.insertFor(cx, { createdBy: "alice", note: "init" });
    ScopedLedger.updateFor(cx, { note: "updated" });
    // @ts-expect-error immutable column cannot be set in Model.updateFor
    ScopedLedger.updateFor(cx, { createdBy: "eve" });

    // Disjoint inserts & changeKind accept immutable columns; updates reject them.
    Vehicle.insert({ vin: "VIN-1", label: "sedan" }, "car", { chassisCode: "CH-1", color: "red" });
    Vehicle.update({ id: 1, label: "wagon" }, "car", { color: "blue" });
    Vehicle.changeKind({ id: 1 }, "bike", { frameSerial: "FR-1", gears: 12 });
    // @ts-expect-error immutable base column cannot be set in Disjoint.update
    Vehicle.update({ id: 1, vin: "VIN-2" }, "car", { color: "green" });
    // @ts-expect-error immutable kind column cannot be set in Disjoint.update
    Vehicle.update({ id: 1, label: "wagon" }, "car", { chassisCode: "CH-2" });
  };
  void _checkTypes;
}

class QueryCounter extends NoOpMetrics {
  count = 0;

  override recordQuerySuccess(_query: QueryContext) {
    this.count += 1;
  }

  override recordQueryError(_query: QueryContext) {
    this.count += 1;
  }
}

let database: { dsn: string; drop(): Promise<void> } | undefined;
let pool: Pool | undefined;

function db(): Pool {
  if (!pool) throw new Error("the scratch database was not created");
  return pool;
}

before(async () => {
  database = await scratchDatabase("pgorm_napi_immutable");
  pool = new Pool(database.dsn, { maxSize: 2 });
  await db().execute(fromModel(Ledger).table);
  for (const stmt of createDisjoint(Vehicle)) {
    await db().execute(stmt);
  }
});

after(async () => {
  await pool?.close();
  await database?.drop();
});

test("column options and terse immutable() helper record immutable flag", () => {
  assert.equal(Ledger.columns.id.immutable, true);
  assert.equal(Ledger.columns.createdBy.immutable, true);
  assert.equal(Ledger.columns.originTag.immutable, true);
  assert.equal(Ledger.columns.originTag.nullable, true);
  assert.equal(Ledger.columns.secretSeed.immutable, true);
  assert.equal(Ledger.columns.secretSeed.redacted, true);
  assert.equal(Ledger.columns.note.immutable, false);
  assert.throws(() => immutable("text", { immutable: false }), ConstructionError);
});

test("inserts write immutable columns and updates not touching them succeed", async () => {
  const row = await Ledger.insert({
    createdBy: "alice",
    originTag: "api",
    secretSeed: "top-secret-seed",
    note: "v1",
  }).returning().one(db());

  assert.equal(row.createdBy, "alice");
  assert.equal(row.originTag, "api");
  assert.equal(row.secretSeed.expose(), "top-secret-seed");
  assert.equal(row.note, "v1");

  // Updating mutable column succeeds.
  const updated = await Ledger.update({ note: "v2" })
    .where(Ledger.key({ id: row.id }))
    .returning()
    .one(db());
  assert.equal(updated.note, "v2");
  assert.equal(updated.createdBy, "alice");

  // ModelActive.update with an immutable PK succeeds when only mutable non-key fields change.
  const activeUpdated = await Ledger.active({ id: row.id, note: "v3" }).update(db());
  assert.equal(activeUpdated.note, "v3");
  assert.equal(activeUpdated.createdBy, "alice");

  // Upsert updating mutable columns or DO NOTHING succeeds.
  const upserted = await Ledger.insert({
    id: row.id,
    createdBy: "alice",
    originTag: "api",
    secretSeed: "ignored",
    note: "v4",
  })
    .onConflict(Conflict.on("id").update("note"))
    .returning()
    .one(db());
  assert.equal(upserted.note, "v4");
  assert.equal(upserted.createdBy, "alice");

  const skipped = await Ledger.insert({
    id: row.id,
    createdBy: "alice",
    originTag: "api",
    secretSeed: "ignored",
    note: "v5",
  })
    .onConflict(Conflict.on("id").doNothing())
    .execute(db());
  assert.equal(skipped, 0);
});

test("Model.update, ModelActive.update and upserts refuse immutable columns at build time", async () => {
  const counter = new QueryCounter();
  const observed = new InstrumentedPool(db(), counter);

  const row = await Ledger.insert({
    createdBy: "bob",
    originTag: null,
    secretSeed: "bob-seed",
    note: "initial",
  }).returning().one(observed);
  const queriesAfterInsert = counter.count;

  const expectImmutable = (table: string, col: string) => (error: unknown) => {
    assert.ok(error instanceof ConstructionError, `expected ConstructionError, got ${error}`);
    assert.ok(error.message.includes(`\`${table}\`.\`${col}\``), `expected table and column in: ${error.message}`);
    assert.match(error.message, /written when its row is inserted and never changed/);
    return true;
  };

  // Model.update refuses immutable columns before building a statement.
  assert.throws(
    () => Ledger.update({ createdBy: "eve" } as Record<string, unknown>),
    expectImmutable("ledger", "created_by"),
  );
  assert.throws(
    () => Ledger.update({ note: "ok", originTag: "spoofed" } as Record<string, unknown>),
    expectImmutable("ledger", "origin_tag"),
  );
  assert.throws(
    () => Ledger.update({ secretSeed: "changed" } as Record<string, unknown>),
    expectImmutable("ledger", "secret_seed"),
  );

  // ModelActive.update refuses setting any non-key immutable column before sending SQL.
  await assert.rejects(
    () => Ledger.active({ id: row.id, createdBy: "eve", note: "changed" }).update(observed),
    expectImmutable("ledger", "created_by"),
  );

  // Upsert ON CONFLICT DO UPDATE refuses assigning any immutable column (both update and set).
  const baseInsert = Ledger.insert({
    id: row.id,
    createdBy: "bob",
    originTag: null,
    secretSeed: "bob-seed",
    note: "upsert",
  });
  assert.throws(
    () => baseInsert.onConflict(Conflict.on("id").update("created_by")),
    expectImmutable("ledger", "created_by"),
  );
  assert.throws(
    () => baseInsert.onConflict(Conflict.on("id").set("origin_tag", "changed")),
    expectImmutable("ledger", "origin_tag"),
  );
  assert.throws(
    () => baseInsert.onConflict(Conflict.on("id").update("note", "secret_seed")),
    expectImmutable("ledger", "secret_seed"),
  );
  assert.throws(
    () => Ledger.insertMany([]).onConflict(Conflict.on("id").update("created_by")),
    expectImmutable("ledger", "created_by"),
  );

  // Confirm zero SQL queries were sent for any of the refused operations.
  assert.equal(counter.count, queriesAfterInsert);
});

test("Disjoint.update refuses immutable columns on base and kind tables while insert and changeKind allow them", async () => {
  const counter = new QueryCounter();
  const observed = new InstrumentedPool(db(), counter);

  const [base, kind, car] = await Vehicle.insert(
    { vin: "1HGCM82633A004352", label: "commuter" },
    "car",
    { chassisCode: "CH-900", color: "silver" },
  ).returningModel(observed);
  assert.equal(kind, "car");
  assert.equal(base.vin, "1HGCM82633A004352");
  assert.equal(car?.chassisCode, "CH-900");

  // Updating mutable columns on base and kind succeeds.
  const [updatedBase, updatedKind, updatedCar] = await Vehicle.update(
    { id: base.id, label: "tourer" },
    "car",
    { color: "midnight" },
  ).returningModel(observed);
  assert.equal(updatedKind, "car");
  assert.equal(updatedBase.label, "tourer");
  assert.equal(updatedBase.vin, "1HGCM82633A004352");
  assert.equal(updatedCar.color, "midnight");
  assert.equal(updatedCar.chassisCode, "CH-900");

  const queriesBeforeRefusals = counter.count;

  // Base immutable column refused at build time.
  assert.throws(
    () => Vehicle.update({ id: base.id, vin: "TAMPERED" } as Record<string, unknown>, "car", { color: "red" }),
    (error: unknown) => {
      assert.ok(error instanceof ConstructionError, `expected ConstructionError, got ${error}`);
      assert.ok(error.message.includes("vin"), `expected column name in: ${error.message}`);
      return true;
    },
  );

  // Kind immutable column refused at build time.
  assert.throws(
    () => Vehicle.update({ id: base.id, label: "ok" }, "car", { chassisCode: "TAMPERED" } as Record<string, unknown>),
    (error: unknown) => {
      assert.ok(error instanceof ConstructionError, `expected ConstructionError, got ${error}`);
      assert.ok(error.message.includes("chassis_code"), `expected column name in: ${error.message}`);
      return true;
    },
  );

  // Zero SQL sent for refused disjoint updates.
  assert.equal(counter.count, queriesBeforeRefusals);

  // Disjoint.changeKind writes immutable columns on the newly inserted kind row.
  const [changedBase, changedKind, bike] = await Vehicle.changeKind(
    { id: base.id },
    "bike",
    { frameSerial: "FR-42", gears: 21 },
  ).returningModel(observed);
  assert.equal(changedKind, "bike");
  assert.equal(changedBase.vin, "1HGCM82633A004352");
  assert.equal(bike?.frameSerial, "FR-42");
  assert.equal(bike?.gears, 21);
});
