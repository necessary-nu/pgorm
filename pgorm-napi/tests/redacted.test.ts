// Redacted values and redacted model columns: decoded to Redacted<T>, masked
// in util.inspect / Deno.inspect / toString, refused by JSON.stringify, and
// scrubbed out of PostgreSQL errors and metrics hooks.

import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { inspect as nodeInspect } from "node:util";

import {
  column,
  ConstructionError,
  DatabaseError,
  Decimal,
  fromModel,
  InstrumentedPool,
  key,
  model,
  NoOpMetrics,
  nullable,
  type PgormError,
  Pool,
  QueryContext,
  Redacted,
  redacted,
  type RowOf,
  UniqueViolationError,
  Uuid,
  Value,
  varchar,
} from "../lib/index.js";
import { scratchDatabase } from "./support.ts";

const Credential = model("credentials", {
  columns: {
    id: key(),
    label: column("text"),
    apiKey: column("text", { name: "api_key", redacted: true }),
    backupKey: nullable(redacted(varchar(128)), { name: "backup_key" }),
    pin: redacted("i32"),
  },
  uniqueKeys: [{ fields: ["apiKey"] }],
});

// Static type assertions checked under `deno check`:
{
  const _checkTypes = (row: RowOf<typeof Credential>) => {
    const k: Redacted<string> = row.apiKey;
    const raw: string = k.expose();
    const b: Redacted<string> | null = row.backupKey;
    const p: Redacted<number> = row.pin;
    // @ts-expect-error redacted text column decodes to Redacted<string>, not string
    const _badKey: string = row.apiKey;
    // @ts-expect-error redacted nullable column decodes to Redacted<string> | null, not string | null
    const _badBackup: string | null = row.backupKey;
    // @ts-expect-error redacted integer column decodes to Redacted<number>, not number
    const _badPin: number = row.pin;

    // Inserts, updates and predicates accept either plain values or Redacted<T>.
    Credential.insert({ label: "a", apiKey: "plain", pin: 1234 });
    Credential.insert({ label: "b", apiKey: new Redacted("wrapped"), backupKey: new Redacted("bk"), pin: new Redacted(5678) });
    Credential.insert({ label: "c", apiKey: "plain", backupKey: null, pin: 9012 });
    Credential.update({ apiKey: "next" });
    Credential.update({ apiKey: new Redacted("next"), backupKey: null });
    Credential.find().where(Credential.col("apiKey").eq("plain"));
    Credential.find().where(Credential.col("apiKey").eq(new Redacted("wrapped")));

    // @ts-expect-error wrong inner type inside Redacted
    Credential.insert({ label: "bad", apiKey: new Redacted(42), pin: 1 });
    // @ts-expect-error wrong inner type inside Redacted on update
    Credential.update({ pin: new Redacted("not-a-number") });

    return [raw, b, p, _badKey, _badBackup, _badPin];
  };
  void _checkTypes;
}

function runtimeInspect(value: unknown): string {
  const deno = (globalThis as { Deno?: { inspect(v: unknown): string } }).Deno;
  return deno ? deno.inspect(value) : nodeInspect(value);
}

let database: { dsn: string; drop(): Promise<void> } | undefined;
let pool: Pool | undefined;

function db(): Pool {
  if (!pool) throw new Error("the scratch database was not created");
  return pool;
}

before(async () => {
  database = await scratchDatabase("pgorm_napi_redacted");
  pool = new Pool(database.dsn, { maxSize: 2 });
  await db().execute(fromModel(Credential).table);
  await db().execute("ALTER TABLE credentials ADD CONSTRAINT credentials_pin_positive CHECK (pin > 0)");
});

after(async () => {
  await pool?.close();
  await database?.drop();
});

test("Redacted masks inspect and toString, refuses JSON.stringify, and exposes explicitly", () => {
  const secret = "sk_live_very_secret_987654";
  const wrapped = new Redacted(secret);

  assert.equal(wrapped.expose(), secret);
  assert.equal(wrapped.toString(), "<redacted>");
  assert.equal(`${wrapped}`, "<redacted>");
  assert.equal(nodeInspect(wrapped), "<redacted>");
  assert.equal(runtimeInspect(wrapped), "<redacted>");
  assert.ok(!nodeInspect(wrapped).includes(secret));
  assert.ok(!runtimeInspect(wrapped).includes(secret));
  assert.deepEqual(Object.keys(wrapped), []);
  assert.deepEqual(Object.getOwnPropertyNames(wrapped), []);

  assert.throws(() => JSON.stringify(wrapped), ConstructionError);
  assert.throws(() => JSON.stringify({ token: wrapped }), ConstructionError);
  assert.throws(() => wrapped.toJSON(), ConstructionError);

  assert.equal(wrapped.equals(new Redacted(secret)), true);
  assert.equal(wrapped.equals(new Redacted("other")), false);
  assert.equal(wrapped.equals(secret), false);
  assert.equal(new Redacted(new Uint8Array([1, 2, 3])).equals(new Redacted(new Uint8Array([1, 2, 3]))), true);
  assert.equal(new Redacted(new Uint8Array([1, 2, 3])).equals(new Redacted(new Uint8Array([1, 2, 4]))), false);
  assert.equal(new Redacted(new Decimal("12.34")).equals(new Redacted(new Decimal("12.34"))), true);
  assert.equal(
    new Redacted(new Uuid("550e8400-e29b-41d4-a716-446655440000")).equals(
      new Redacted(new Uuid("550e8400-e29b-41d4-a716-446655440000")),
    ),
    true,
  );
});

test("model redacted columns decode to Redacted, mask inspect, and refuse JSON.stringify", async () => {
  const apiKey = "sk_live_model_secret_alpha";
  const backup = "sk_backup_model_secret_beta";

  const inserted = await Credential.insert({
    label: "primary",
    apiKey,
    backupKey: new Redacted(backup),
    pin: new Redacted(4242),
  }).returning().one(db());

  assert.ok(inserted.apiKey instanceof Redacted);
  assert.equal(inserted.apiKey.expose(), apiKey);
  assert.ok(inserted.backupKey instanceof Redacted);
  assert.equal(inserted.backupKey.expose(), backup);
  assert.ok(inserted.pin instanceof Redacted);
  assert.equal(inserted.pin.expose(), 4242);

  const inspectedNode = nodeInspect(inserted);
  const inspectedRuntime = runtimeInspect(inserted);
  assert.ok(inspectedNode.includes("<redacted>"), `expected <redacted> in ${inspectedNode}`);
  assert.ok(!inspectedNode.includes(apiKey), `leaked apiKey in ${inspectedNode}`);
  assert.ok(!inspectedNode.includes(backup), `leaked backup in ${inspectedNode}`);
  assert.ok(!inspectedNode.includes("4242"), `leaked pin in ${inspectedNode}`);
  assert.ok(inspectedRuntime.includes("<redacted>"), `expected <redacted> in ${inspectedRuntime}`);
  assert.ok(!inspectedRuntime.includes(apiKey), `leaked apiKey in ${inspectedRuntime}`);
  assert.ok(!inspectedRuntime.includes(backup), `leaked backup in ${inspectedRuntime}`);
  assert.throws(() => JSON.stringify(inserted), ConstructionError);

  // Nullable redacted column holding NULL decodes to null and stays JSON-safe once non-null redacted fields aren't included.
  const second = await Credential.insert({
    label: "secondary",
    apiKey: new Redacted("sk_live_second_secret"),
    backupKey: null,
    pin: 1111,
  }).returning().one(db());
  assert.equal(second.backupKey, null);
  assert.ok(second.apiKey instanceof Redacted);
  assert.equal(second.apiKey.expose(), "sk_live_second_secret");

  // Querying by redacted column works with both plain values and Redacted wrappers.
  const foundPlain = await Credential.find().where(Credential.col("apiKey").eq(apiKey)).one(db());
  assert.equal(foundPlain.id, inserted.id);
  assert.ok(foundPlain.apiKey.equals(new Redacted(apiKey)));

  const foundWrapped = await Credential.find().where(Credential.col("apiKey").eq(new Redacted(apiKey))).one(db());
  assert.equal(foundWrapped.id, inserted.id);

  // Inspecting a built statement masks redacted parameter values.
  const inspectedStmt = Credential.find().where(Credential.col("apiKey").eq(apiKey)).inspect();
  assert.ok(!nodeInspect(inspectedStmt.values).includes(apiKey));
  assert.ok(nodeInspect(inspectedStmt.values).includes("<redacted>"));
  assert.ok(!runtimeInspect(inspectedStmt.values).includes(apiKey));
  assert.ok(runtimeInspect(inspectedStmt.values).includes("<redacted>"));
  assert.ok(inspectedStmt.values[0] instanceof Value);
  assert.ok(inspectedStmt.values[0].value instanceof Redacted);
  assert.equal(inspectedStmt.values[0].value.expose(), apiKey);
});

class ErrorRecorder extends NoOpMetrics {
  errors: { sql: string | null; message: string; detail: string | null }[] = [];

  override recordQueryError(query: QueryContext, _duration: number, error: PgormError) {
    this.errors.push({
      sql: query.sql,
      message: error.message,
      detail: error instanceof DatabaseError ? error.detail : null,
    });
  }
}

test("PostgreSQL errors and metrics scrub redacted model columns and Redacted raw parameters", async () => {
  const duplicateKey = "sk_live_unique_collision_secret_xyz";
  const recorder = new ErrorRecorder();
  const observed = new InstrumentedPool(db(), recorder);

  await Credential.insert({
    label: "first",
    apiKey: duplicateKey,
    pin: 777,
  }).returning().one(observed);

  // Trigger a unique violation on the redacted column: PostgreSQL's DETAIL normally includes `Key (api_key)=(sk_live_...)`.
  let caught: unknown;
  try {
    await Credential.insert({
      label: "duplicate",
      apiKey: duplicateKey,
      pin: 888,
    }).returning().one(observed);
  } catch (error) {
    caught = error;
  }
  assert.ok(caught instanceof UniqueViolationError, `expected UniqueViolationError, got ${caught}`);
  assert.ok(!caught.message.includes(duplicateKey), `message leaked secret: ${caught.message}`);
  assert.ok(!(caught.detail ?? "").includes(duplicateKey), `detail leaked secret: ${caught.detail}`);
  assert.ok((caught.detail ?? "").includes("<redacted>"), `expected <redacted> in detail: ${caught.detail}`);

  // Check metrics hook saw the scrubbed error too.
  assert.equal(recorder.errors.length, 1);
  assert.ok(!recorder.errors[0].message.includes(duplicateKey));
  assert.ok(!(recorder.errors[0].detail ?? "").includes(duplicateKey));

  // Raw query with a Redacted parameter: trigger a unique violation and verify scrubbing works without a model!
  const rawSecret = "raw_super_secret_token_abc123";
  await observed.execute(
    "INSERT INTO credentials (label, api_key, pin) VALUES ($1, $2, $3)",
    ["raw-1", new Redacted(rawSecret), 555],
  );
  let rawError: unknown;
  try {
    await observed.execute(
      "INSERT INTO credentials (label, api_key, pin) VALUES ($1, $2, $3)",
      ["raw-2", new Redacted(rawSecret), 555],
    );
  } catch (error) {
    rawError = error;
  }
  assert.ok(rawError instanceof UniqueViolationError, `expected UniqueViolationError, got ${rawError}`);
  assert.ok(!rawError.message.includes(rawSecret), `raw message leaked secret: ${rawError.message}`);
  assert.ok(!(rawError.detail ?? "").includes(rawSecret), `raw detail leaked secret: ${rawError.detail}`);
  assert.ok((rawError.detail ?? "").includes("<redacted>"), `expected <redacted> in raw detail: ${rawError.detail}`);

  assert.equal(recorder.errors.length, 2);
  assert.ok(!recorder.errors[1].message.includes(rawSecret));
  assert.ok(!(recorder.errors[1].detail ?? "").includes(rawSecret));
});

test("model column options reflect redacted flag cleanly", () => {
  assert.equal(Credential.columns.apiKey.redacted, true);
  assert.equal(Credential.columns.backupKey.redacted, true);
  assert.equal(Credential.columns.backupKey.nullable, true);
  assert.equal(Credential.columns.pin.redacted, true);
  assert.equal(Credential.columns.label.redacted, false);
});
