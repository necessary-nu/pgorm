// Read-only pools, connections and transactions: statically typed so TypeScript
// refuses writes on them, and refusing writes at run time with TypeError before
// sending SQL to PostgreSQL, while opening sessions read-only on the server.

import assert from "node:assert/strict";
import { copyFileSync, mkdtempSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, test } from "node:test";

import {
  col,
  column,
  connect,
  ConnectionError,
  connectReadOnly,
  copyFrom,
  copyTo,
  DatabaseError,
  deleteFrom,
  features,
  fromStatement,
  insert,
  InstrumentedPool,
  InstrumentedReadOnlyPool,
  migrations,
  model,
  NoOpMetrics,
  type PgormError,
  pipeline as pl,
  Pool,
  prql,
  QueryContext,
  Queryable,
  ReadOnlyConnection,
  ReadOnlyPool,
  ReadOnlyQueryable,
  ReadOnlyTransaction,
  select,
  sql,
  sqlMigration,
  Table,
  update,
  With,
} from "../lib/index.js";
import { scratchDatabase } from "./support.ts";

const Item = model("items", {
  columns: {
    id: column("i32", { primaryKey: true }),
    name: column("text"),
  },
});

const itemsTable = new Table("items");

let database: { dsn: string; drop(): Promise<void> } | undefined;
let writable: Pool | undefined;
let reader: ReadOnlyPool | undefined;

function rw(): Pool {
  if (!writable) throw new Error("the scratch database was not created");
  return writable;
}

function ro(): ReadOnlyPool {
  if (!reader) throw new Error("the read-only pool was not created");
  return reader;
}

before(async () => {
  database = await scratchDatabase("pgorm_napi_read_only");
  writable = new Pool(database.dsn, { maxSize: 2 });
  await rw().execute("CREATE TABLE items (id integer PRIMARY KEY, name text NOT NULL)");
  await rw().execute("INSERT INTO items VALUES (1, 'alpha'), (2, 'beta')");
  await rw().execute(
    "CREATE FUNCTION write_item(i integer, n text) RETURNS integer LANGUAGE plpgsql AS $$ " +
      "BEGIN INSERT INTO items VALUES (i, n); RETURN i; END; $$",
  );
  reader = await connectReadOnly(database.dsn, { maxSize: 2, tag: "ro-main" });
});

after(async () => {
  await reader?.close();
  await writable?.close();
  await database?.drop();
});

class Recorder extends NoOpMetrics {
  events: [string, ...unknown[]][] = [];

  override recordQuerySuccess(query: QueryContext, _duration: number, rows: number | null) {
    this.events.push(["ok", query.operation, query.sql, rows]);
  }

  override recordQueryError(query: QueryContext, _duration: number, error: PgormError) {
    this.events.push(["error", query.operation, query.sql, error.constructor.name]);
  }

  override recordConnectionAcquired() {
    this.events.push(["acquired"]);
  }

  override recordTransactionBegin() {
    this.events.push(["begin"]);
  }

  override recordTransactionCommit() {
    this.events.push(["commit"]);
  }

  override recordTransactionRollback() {
    this.events.push(["rollback"]);
  }
}

// Type-only compile-time verification under `deno check`: TypeScript must
// reject every write given a ReadOnlyPool, ReadOnlyConnection, ReadOnlyTransaction
// or InstrumentedReadOnlyPool, while accepting reads on all of them.
function _staticTypeChecks(
  roPool: ReadOnlyPool,
  roConn: ReadOnlyConnection,
  roTx: ReadOnlyTransaction,
  instRo: InstrumentedReadOnlyPool,
  rwPool: Pool,
) {
  const _asRo1: ReadOnlyQueryable = roPool;
  const _asRo2: ReadOnlyQueryable = roConn;
  const _asRo3: ReadOnlyQueryable = roTx;
  const _asRo4: ReadOnlyQueryable = instRo;
  const _asRo5: ReadOnlyQueryable = rwPool;
  void [_asRo1, _asRo2, _asRo3, _asRo4, _asRo5];

  // Valid reads compile on all read-only handles:
  void roPool.query(select(col("id")).from(itemsTable));
  void roConn.one(sql`SELECT id FROM items WHERE id = ${1}`);
  void roTx.optional(pl.from(Item));
  void roPool.stream(select(col("id")).from(itemsTable));
  void roPool.copyOut(copyTo("items", "text"));
  void roPool.copyOutColumns(copyTo("items", "text"));
  void roPool.copyOutRows(copyTo("items", "binary"));
  void roPool.verify(sql`SELECT id, name FROM items`, Item);
  void Item.find().all(roPool);
  void Item.find().one(roConn);
  void Item.find().optional(roTx);
  void Item.find().count(instRo);
  void Item.find().paginate(10).fetchPage(roPool, 0);
  void Item.find().cursor("id").all(roPool);
  void pl.from(Item).all(roPool);
  void fromStatement(sql`SELECT 1`).all(roPool);
  void Item.findByStatement(sql`SELECT id, name FROM items`).all(roPool);
  const migs = migrations([sqlMigration("001", "SELECT 1")]);
  void migs.status(roPool);
  void migs.getMigrationWithStatus(roConn);
  void migs.getPendingMigrations(roTx);
  void migs.getAppliedMigrations(instRo);

  // Read-only handles are not assignable to writable Queryable / Pool:
  // @ts-expect-error ReadOnlyPool is not Queryable
  const _badQ1: Queryable = roPool;
  // @ts-expect-error ReadOnlyConnection is not Queryable
  const _badQ2: Queryable = roConn;
  // @ts-expect-error ReadOnlyTransaction is not Queryable
  const _badQ3: Queryable = roTx;
  // @ts-expect-error InstrumentedReadOnlyPool is not Pool
  const _badPool: Pool = instRo;
  void [_badQ1, _badQ2, _badQ3, _badPool];

  // Write methods do not exist on read-only handles:
  // @ts-expect-error ReadOnlyPool has no execute()
  void roPool.execute("DELETE FROM items");
  // @ts-expect-error ReadOnlyPool has no batchExecute()
  void roPool.batchExecute("DELETE FROM items");
  // @ts-expect-error ReadOnlyPool has no notify()
  void roPool.notify("ch", "msg");
  // @ts-expect-error ReadOnlyPool has no copyIn()
  void roPool.copyIn(copyFrom("items", "text"), new Uint8Array());
  // @ts-expect-error ReadOnlyPool has no copyInRows()
  void roPool.copyInRows(copyFrom("items", "binary"), []);
  // @ts-expect-error ReadOnlyPool has no copyInColumns()
  void roPool.copyInColumns(copyFrom("items", "text"));
  // @ts-expect-error ReadOnlyConnection has no execute()
  void roConn.execute("DELETE FROM items");
  // @ts-expect-error ReadOnlyTransaction has no execute()
  void roTx.execute("DELETE FROM items");

  // Raw SQL strings and write/locking statements rejected on read-only handles:
  // @ts-expect-error raw SQL string refused on ReadOnlyPool
  void roPool.query("SELECT 1");
  // @ts-expect-error INSERT statement refused on ReadOnlyPool
  void roPool.query(insert(itemsTable).columns("id", "name").values(3, "x").returning([col("id")]));
  // @ts-expect-error UPDATE statement refused on ReadOnlyPool
  void roPool.query(update(itemsTable).set("name", "x").allRows().returning([col("id")]));
  // @ts-expect-error DELETE statement refused on ReadOnlyPool
  void roPool.query(deleteFrom(itemsTable).allRows().returning([col("id")]));
  // @ts-expect-error locked SELECT refused on ReadOnlyPool
  void roPool.query(select(col("id")).from(itemsTable).lock("update"));
  // @ts-expect-error locked SELECT refused on ReadOnlyConnection
  void roConn.one(select(col("id")).from(itemsTable).lock("share"));
  // @ts-expect-error locked ModelQuery refused on ReadOnlyPool
  void Item.find().lock("update").all(roPool);
  // @ts-expect-error locked ModelQuery paginator refused on ReadOnlyPool
  void Item.find().lock("share").paginate(10).fetchPage(roPool, 0);
  // @ts-expect-error raw string SelectorRaw refused on ReadOnlyPool
  void fromStatement("SELECT 1").all(roPool);
  // @ts-expect-error raw string findByStatement refused on ReadOnlyPool
  void Item.findByStatement("SELECT id, name FROM items").all(roPool);

  // Model writes & active model writes rejected on read-only handles:
  // @ts-expect-error ModelInsert.execute refuses ReadOnlyPool
  void Item.insert({ id: 3, name: "c" }).execute(roPool);
  // @ts-expect-error ModelInsert.returning().one refuses ReadOnlyPool
  void Item.insert({ id: 3, name: "c" }).returning().one(roPool);
  // @ts-expect-error ModelInsertMany.execute refuses ReadOnlyConnection
  void Item.insertMany([{ id: 3, name: "c" }]).execute(roConn);
  // @ts-expect-error ModelUpdate.execute refuses ReadOnlyTransaction
  void Item.update({ name: "c" }).where(Item.col("id").eq(1)).execute(roTx);
  // @ts-expect-error ModelUpdate.returningChange refuses ReadOnlyPool
  void Item.update({ name: "c" }).where(Item.col("id").eq(1)).returningChange(roPool);
  // @ts-expect-error ModelDelete.execute refuses ReadOnlyPool
  void Item.delete().where(Item.col("id").eq(1)).execute(roPool);
  // @ts-expect-error ModelActive.insert refuses ReadOnlyPool
  void Item.active({ id: 3, name: "c" }).insert(roPool);
  // @ts-expect-error ModelActive.update refuses ReadOnlyConnection
  void Item.active({ id: 1, name: "c" }).update(roConn);
  // @ts-expect-error ModelActive.delete refuses ReadOnlyTransaction
  void Item.active({ id: 1 }).delete(roTx);

  // Read-write transaction mode rejected on read-only pools/connections:
  // @ts-expect-error readWrite mode refused on ReadOnlyPool
  void roPool.transaction(async () => {}, { mode: "readWrite" });
  // @ts-expect-error readWrite mode refused on ReadOnlyConnection
  void roConn.transaction(async () => {}, { mode: "readWrite" });

  // Migrations writes rejected on ReadOnlyPool:
  // @ts-expect-error Migrations.up refuses ReadOnlyPool
  void migs.up(roPool);
  // @ts-expect-error Migrations.install refuses ReadOnlyPool
  void migs.install(roPool);

  // InstrumentedPool refuses ReadOnlyPool; InstrumentedReadOnlyPool refuses Pool:
  // @ts-expect-error InstrumentedPool requires writable Pool
  void new InstrumentedPool(roPool, new NoOpMetrics());
  // @ts-expect-error InstrumentedReadOnlyPool requires ReadOnlyPool
  void new InstrumentedReadOnlyPool(rwPool, new NoOpMetrics());
}
void _staticTypeChecks;

test("ReadOnlyPool opens sessions read-only on PostgreSQL and runs all read paths", async () => {
  assert.ok(ro() instanceof ReadOnlyPool);
  assert.ok(ro() instanceof ReadOnlyQueryable);
  assert.ok(!(ro() instanceof Pool));
  assert.ok(!(ro() instanceof Queryable));
  assert.equal(ro().tag, "ro-main");
  assert.equal(ro().readOnly(), ro());
  assert.equal(await ro().ping(), true);

  // Startup option default_transaction_read_only=on overrides caller options.
  const overriddenDsn = `${database!.dsn}&options=-c%20default_transaction_read_only=off`;
  await using overridden = await connectReadOnly(overriddenDsn, { maxSize: 1 });
  assert.deepEqual(await overridden.one(sql`SHOW default_transaction_read_only`), {
    default_transaction_read_only: "on",
  });

  // query / one / optional / stream with Select, sql``, prql``, Pipeline
  const selected = await ro().query(select(col("id"), col("name")).from(itemsTable).orderBy(col("id").asc()));
  assert.deepEqual(selected, [{ id: 1, name: "alpha" }, { id: 2, name: "beta" }]);
  assert.deepEqual(await ro().one(sql`SELECT id, name FROM items WHERE id = ${1}`), { id: 1, name: "alpha" });
  assert.equal(await ro().optional(sql`SELECT id FROM items WHERE id = ${999}`), null);
  assert.deepEqual(await ro().query(prql`from items | filter id == ${2} | select {id, name}`), [
    { id: 2, name: "beta" },
  ]);

  const streamed: unknown[] = [];
  await using rowStream = ro().stream(select(col("id")).from(itemsTable).orderBy(col("id").asc()));
  for await (const row of rowStream) streamed.push(row);
  assert.deepEqual(streamed, [{ id: 1 }, { id: 2 }]);

  // verify & COPY TO
  await ro().verify(sql`SELECT id, name FROM items`, Item);
  const cols = await ro().copyOutColumns(copyTo("items", "text"));
  assert.deepEqual(cols.map((c) => c.name), ["id", "name"]);
  let copyText = "";
  const decoder = new TextDecoder();
  await using out = await ro().copyOut(copyTo(select(col("id")).from(itemsTable).orderBy(col("id").asc()), "text"));
  for await (const chunk of out) copyText += decoder.decode(chunk, { stream: true });
  assert.equal(copyText, "1\n2\n");
  const binaryRows: unknown[][] = [];
  await using outRows = await ro().copyOutRows(copyTo(select(col("id")).from(itemsTable).orderBy(col("id").asc()), "binary"));
  for await (const r of outRows) binaryRows.push(r);
  assert.deepEqual(binaryRows, [[1], [2]]);

  // Model reads, pagination, cursor, pipeline, SelectorRaw
  assert.deepEqual(await Item.find().orderBy(Item.col("id").asc()).all(ro()), [
    { id: 1, name: "alpha" },
    { id: 2, name: "beta" },
  ]);
  assert.equal(await Item.find().count(ro()), 2);
  assert.deepEqual(await Item.find().orderBy(Item.col("id").asc()).paginate(1).fetchPage(ro(), 1), [
    { id: 2, name: "beta" },
  ]);
  assert.deepEqual(await Item.find().cursor("id").after(1).all(ro()), [{ id: 2, name: "beta" }]);
  assert.deepEqual(await pl.from(Item).sort(pl.col("items", "id")).all(ro()), [
    { id: 1, name: "alpha" },
    { id: 2, name: "beta" },
  ]);
  assert.deepEqual(await fromStatement(sql`SELECT id FROM items ORDER BY id`).all(ro()), [{ id: 1 }, { id: 2 }]);
  assert.equal(await fromStatement(sql`SELECT id FROM items`).count(ro()), 2);
  assert.deepEqual(await fromStatement(sql`SELECT id FROM items ORDER BY id`).paginate(1).fetchPage(ro(), 0), [{ id: 1 }]);
  assert.deepEqual(await Item.findByStatement(sql`SELECT id, name FROM items WHERE id = ${1}`).one(ro()), {
    id: 1,
    name: "alpha",
  });

  // Read-only connection, transaction, savepoint, deferrable snapshot, downgrade
  await ro().connection(async (conn) => {
    assert.ok(conn instanceof ReadOnlyConnection);
    assert.ok(!(conn instanceof Queryable));
    assert.equal(conn.readOnly(), conn);
    assert.equal(await conn.ping(), true);
    await conn.transaction(async (tx) => {
      assert.ok(tx instanceof ReadOnlyTransaction);
      assert.ok(!(tx instanceof Queryable));
      assert.equal(tx.readOnly(), tx);
      assert.equal(tx.parent, conn);
      assert.deepEqual(await tx.one(sql`SELECT current_setting('transaction_read_only') AS ro`), { ro: "on" });
      await tx.transaction(async (sp) => {
        assert.ok(sp instanceof ReadOnlyTransaction);
        assert.equal(sp.parent, tx);
        assert.equal(await Item.find().count(sp), 2);
      });
    }, { mode: "readOnly", isolation: "repeatableRead" });
    await conn.transaction(async (tx) => {
      assert.deepEqual(await tx.one(sql`SELECT current_setting('transaction_deferrable') AS def`), { def: "on" });
    }, { mode: "deferrable" });
  });

  // Downgrading writable handles produces strictly read-only views
  const downgradedPool = rw().readOnly();
  assert.ok(downgradedPool instanceof ReadOnlyPool);
  assert.ok(!(downgradedPool instanceof Pool));
  assert.equal(await Item.find().count(downgradedPool), 2);
  await rw().connection(async (conn) => {
    const dConn = conn.readOnly();
    assert.ok(dConn instanceof ReadOnlyConnection);
    assert.ok(!(dConn instanceof Queryable));
    assert.equal(await Item.find().count(dConn), 2);
    await conn.transaction(async (tx) => {
      const dTx = tx.readOnly();
      assert.ok(dTx instanceof ReadOnlyTransaction);
      assert.ok(!(dTx instanceof Queryable));
      assert.equal(await Item.find().count(dTx), 2);
    });
  });

  // Migrations read methods work on ReadOnlyPool
  const migs = migrations([sqlMigration("001_init", "SELECT 1")]);
  await migs.install(rw());
  const statuses = await migs.getMigrationWithStatus(ro());
  assert.deepEqual(statuses, [{ name: "001_init", status: "pending" }]);
  assert.equal((await migs.getPendingMigrations(ro())).length, 1);
  assert.equal((await migs.getAppliedMigrations(ro())).length, 0);
  const logs: string[] = [];
  await migs.status(ro(), { logger: { info: (m) => logs.push(m) } });
  assert.ok(logs.some((l) => l.includes("001_init")));
});

test("ReadOnlyPool, ReadOnlyConnection and ReadOnlyTransaction refuse writes at runtime with TypeError before sending SQL", async () => {
  const recorder = new Recorder();
  const inst = new InstrumentedReadOnlyPool(ro(), recorder);
  assert.ok(inst instanceof ReadOnlyPool);
  assert.ok(!(inst instanceof Pool));
  assert.ok(!(inst instanceof Queryable));
  assert.equal(inst.inner, ro());
  assert.equal(inst.metrics, recorder);

  let hookRan = false;
  const HookedItem = model("items", {
    columns: {
      id: column("i32", { primaryKey: true }),
      name: column("text"),
    },
    hooks: {
      beforeSave: (v) => {
        hookRan = true;
        return v;
      },
      beforeDelete: (v) => {
        hookRan = true;
        return v;
      },
    },
  });

  const migs = migrations([sqlMigration("001_init", "SELECT 1")]);
  const writeCte = new With("w", insert(itemsTable).columns("id", "name").values(99, "cte").returning([col("id")]));

  // Every client-side refusal rejects with TypeError before hitting PostgreSQL
  const refusals: (() => Promise<unknown>)[] = [
    () => (inst as unknown as Queryable).query("SELECT 1"),
    () => (inst as unknown as Queryable).one("INSERT INTO items VALUES (99, 'x') RETURNING id"),
    () => (inst as unknown as Queryable).query(insert(itemsTable).columns("id", "name").values(99, "x").returning([col("id")])),
    () => (inst as unknown as Queryable).query(update(itemsTable).set("name", "x").allRows().returning([col("id")])),
    () => (inst as unknown as Queryable).query(deleteFrom(itemsTable).allRows().returning([col("id")])),
    () => (inst as unknown as Queryable).query(select(col("id")).from(itemsTable).lock("update")),
    () => (inst as unknown as Queryable).query(select(col("id")).from(itemsTable).lock("share")),
    () => (inst as unknown as Queryable).query(select(col("id")).from(new Table("w")).with(writeCte)),
    () => inst.query(sql`INSERT INTO items VALUES (${99}, ${"tpl"}) RETURNING id`),
    () => inst.one(sql`SELECT id FROM items FOR UPDATE`),
    () => inst.optional(sql`SELECT id FROM items FOR SHARE`),
    () => Item.find().lock("update").all(inst as unknown as Queryable),
    () => Item.find().lock("share").one(inst as unknown as Queryable),
    () => Item.find().lock("update").paginate(10).fetchPage(inst as unknown as Queryable, 0),
    () => Item.insert({ id: 99, name: "x" }).execute(inst as unknown as Queryable),
    () => Item.insert({ id: 99, name: "x" }).returning().one(inst as unknown as Queryable),
    () => Item.insert({ id: 99, name: "x" }).returningUpsert(inst as unknown as Queryable),
    () => Item.insertMany([]).execute(inst as unknown as Queryable),
    () => Item.insertMany([]).returning().all(inst as unknown as Queryable),
    () => Item.insert({ id: 99, name: "x" }).onConflictDoNothing().execute(inst as unknown as Queryable),
    () => Item.insertMany([]).onEmptyDoNothing().execute(inst as unknown as Queryable),
    () => Item.update({ name: "x" }).where(Item.col("id").eq(1)).execute(inst as unknown as Queryable),
    () => Item.update({ name: "x" }).where(Item.col("id").eq(1)).returning().all(inst as unknown as Queryable),
    () => Item.update({ name: "x" }).where(Item.col("id").eq(1)).returningChange(inst as unknown as Queryable),
    () => Item.delete().where(Item.col("id").eq(1)).execute(inst as unknown as Queryable),
    () => HookedItem.active({ id: 99, name: "x" }).insert(inst as unknown as Queryable),
    () => HookedItem.active({ id: 1, name: "x" }).update(inst as unknown as Queryable),
    () => HookedItem.active({ id: 1 }).delete(inst as unknown as Queryable),
    () => fromStatement("SELECT 1").all(inst as unknown as Queryable),
    () => fromStatement(sql`INSERT INTO items VALUES (99, 'r') RETURNING id`).all(inst),
    () => Item.findByStatement("SELECT id, name FROM items").all(inst as unknown as Queryable),
    () => inst.transaction(async () => {}, { mode: "readWrite" } as never),
    () => inst.transactionWithRetry(async () => {}, { retries: 1, mode: "readWrite" } as never),
    () => migs.up(inst as unknown as Pool),
    () => migs.install(inst as unknown as Queryable),
  ];

  for (const attempt of refusals) {
    await assert.rejects(attempt, TypeError);
  }

  // Synchronous refusals (stream, missing write methods, wrong InstrumentedPool wrapper)
  assert.throws(() => (inst as unknown as Pool).stream("SELECT 1"), TypeError);
  assert.throws(() => inst.stream(select(col("id")).from(itemsTable).lock("update") as never), TypeError);
  assert.throws(() => inst.stream(sql`INSERT INTO items VALUES (99, 's') RETURNING id`), TypeError);
  assert.throws(() => (inst as unknown as Queryable).execute("SELECT 1"), TypeError);
  assert.throws(() => (inst as unknown as Queryable).batchExecute("SELECT 1"), TypeError);
  assert.throws(() => (inst as unknown as Queryable).notify("ch", "p"), TypeError);
  assert.throws(() => (inst as unknown as Queryable).copyIn(copyFrom("items", "text"), new Uint8Array()), TypeError);
  assert.throws(() => new InstrumentedPool(ro() as unknown as Pool, recorder), TypeError);
  assert.throws(() => new InstrumentedReadOnlyPool(rw() as unknown as ReadOnlyPool, recorder), TypeError);

  assert.equal(hookRan, false, "model write hooks must not fire on read-only refusal");
  assert.deepEqual(recorder.events, [], "no SQL or connection acquisition should occur on client-side refusal");

  // Downgraded connection and transaction refuse writes with TypeError too
  await rw().connection(async (conn) => {
    const dConn = conn.readOnly();
    await assert.rejects(() => Item.insert({ id: 99, name: "c" }).execute(dConn as unknown as Queryable), TypeError);
    await assert.rejects(() => dConn.transaction(async () => {}, { mode: "readWrite" } as never), TypeError);
    await conn.transaction(async (tx) => {
      const dTx = tx.readOnly();
      await assert.rejects(() => Item.delete().where(Item.col("id").eq(1)).execute(dTx as unknown as Queryable), TypeError);
    });
  });

  // InstrumentedReadOnlyPool reports actual reads and transactions
  assert.equal(await Item.find().count(inst), 2);
  await inst.transaction(async (tx) => {
    assert.equal(await Item.find().count(tx), 2);
  });
  const hooks: string[] = recorder.events.map((e) => e[0]);
  assert.ok(hooks.includes("acquired"));
  assert.ok(hooks.includes("ok"));
  assert.ok(hooks.includes("begin"));
  assert.ok(hooks.includes("commit"));
});

test("server enforces read-only session (SQLSTATE 25006) for writes hidden inside reads", async () => {
  await assert.rejects(
    ro().one(sql`SELECT write_item(${99}, ${"hidden"})`),
    (error: unknown) => error instanceof DatabaseError && error.sqlstate === "25006",
  );
  await assert.rejects(
    ro().copyOut(copyTo(insert(itemsTable).columns("id", "name").values(99, "copy").returning([col("id")]), "text")),
    (error: unknown) => error instanceof DatabaseError && error.sqlstate === "25006",
  );
  assert.equal(await Item.find().count(rw()), 2, "nothing was written");
});

const hasTurso = features.includes("turso");

test("native Turso ReadOnlyPool and read-only transaction refusal with metrics", { skip: !hasTurso }, async () => {
  // :memory: cannot be opened read-only
  assert.throws(() => new ReadOnlyPool(":memory:"), ConnectionError);
  await assert.rejects(connectReadOnly(":memory:"), ConnectionError);

  // Native Turso read-only transaction mode is refused, and InstrumentedPool
  // reports a query error under operation "begin" (no transactionBegin).
  await using memPool = await connect(":memory:", { maxSize: 1 });
  const recorder = new Recorder();
  const metered = new InstrumentedPool(memPool, recorder);
  await assert.rejects(
    memPool.transaction(async () => {}, { mode: "readOnly" }),
    (error: unknown) => error instanceof ConnectionError && /does not support/.test(error.message),
  );
  await assert.rejects(
    metered.transaction(async () => {}, { mode: "readOnly" }),
    (error: unknown) => error instanceof ConnectionError && /does not support/.test(error.message),
  );
  assert.ok(
    recorder.events.some((e) => e[0] === "error" && e[1] === "begin" && e[2] === null && e[3] === "ConnectionError"),
    `expected begin error in metrics, got ${JSON.stringify(recorder.events)}`,
  );
  assert.equal(
    recorder.events.some((e) => e[0] === "begin"),
    false,
    "failed begin must not report recordTransactionBegin",
  );

  // File database opened read-only reads rows and refuses writes
  const dir = mkdtempSync(join(tmpdir(), "pgorm-napi-ro-turso-"));
  const file = join(dir, "rw.db");
  const roCopy = join(dir, "ro.db");
  try {
    {
      await using setup = await connect(file, { maxSize: 1 });
      await setup.execute("CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT NOT NULL)");
      await setup.execute("INSERT INTO items VALUES (1, 'one')");
    }
    for (const entry of readdirSync(dir)) {
      if (entry.startsWith("rw.db")) {
        copyFileSync(join(dir, entry), join(dir, entry.replace(/^rw\.db/, "ro.db")));
      }
    }
    await using roFile = await connectReadOnly(roCopy, { maxSize: 1 });
    assert.deepEqual(await Item.find().all(roFile), [{ id: 1, name: "one" }]);
    await assert.rejects(() => Item.insert({ id: 2, name: "two" }).execute(roFile as unknown as Queryable), TypeError);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
