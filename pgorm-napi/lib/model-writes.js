// @ts-check

// A model's writes: INSERT, UPDATE and DELETE of its fields, each value
// converted through its column's declared kind, a field left out apart from
// one set to NULL; RETURNING the fields as records; and the terminals that
// read a written row's two versions, as pgorm's `exec_returning_change(s)`
// and `exec_returning_upsert(s)` read them.
// [spec:pgorm:req:bindings.model-writes+3]

import { arg } from "./builder.js";
import { requireWritable, runWriteStatement } from "./runs.js";
import { ConstructionError, DecodeError } from "./errors.js";
import { columnValue, omissible, saved } from "./model-columns.js";
import { decodeAll, decodeOne, decodeOptional } from "./model-decode.js";
import {
  checkColumnsPurpose,
  checkStatementPurpose,
  checkWholeModelPurpose,
  fieldOf,
  filled,
  heldOn,
  isModel,
  masksOf,
  shapeOf,
  unscopedJoin,
} from "./model-shape.js";
import { native } from "./operations.js";
import { heldOf } from "./scopes.js";
import { predicateOf } from "./model-clauses.js";
import { Conflict, ConflictUpdate } from "./conflicts.js";
import { change, NEW, OLD, picked, returned, rowsOf, upserted, versions, written } from "./model-rows.js";
import { tryMany, tryOne } from "./model-try-inserts.js";
import { Value } from "./values.js";
import { deleteFrom, insert, update, withAssignments, withRows } from "./writes.js";

/** Marks a construction from within the module. */
const MADE = Symbol("pgorm-napi model write");

/**
 * The fields `values` sets, in declaration order whatever order it names
 * them in, each with the value it becomes.
 *
 * @param {import("./model-shape.js").Shape} shape
 * @param {unknown} values
 * @param {"insert" | "update"} write
 * @returns {[import("./model-shape.js").Field, unknown][]}
 */
function assignments(shape, values, write) {
  if (typeof values !== "object" || values === null || Array.isArray(values)) {
    throw new TypeError(`an ${write} takes an object of the fields it sets`);
  }
  const given = /** @type {Record<string, unknown>} */ (values);
  for (const name of Object.keys(given)) {
    const field = fieldOf(shape, name);
    if (field.column.generated === "always") {
      throw new ConstructionError(`${field.field} is generated always: the server writes it`);
    }
  }
  // [spec:pgorm:req:napi.scopes]    a scope column is written by its insert alone
  if (write === "update" && shape.scopes.length > 0) native.scopeImmutable(shape.name, shape.scopes, Object.keys(given));
  if (write === "update" && shape.immutables.length > 0) native.modelImmutableUpdate(shape.name, shape.immutables, Object.keys(given));
  if (write === "insert") {
    for (const field of shape.fields) {
      const { column } = field;
      if (!omissible(column) && !Object.hasOwn(given, field.field)) {
        throw new ConstructionError(`${field.field} is required: it is not nullable and has no default`);
      }
    }
  }
  return shape.fields
    .filter((field) => Object.hasOwn(given, field.field))
    .map((field) => [field, saved(field.column, columnValue(field.column, field.field, given[field.field]))]);
}

/**
 * @typedef {{
 *   shape: import("./model-shape.js").Shape,
 *   held: import("./model-shape.js").Held,
 *   statement: import("./writes.js").Insert | null,
 *   columns: readonly string[] | null,
 *   conflict: Conflict | ConflictUpdate | null,
 * }} InsertState
 */

/** @type {(insert: Inserting) => InsertState} */
let stateOf;

/**
 * What a model's INSERT of one row and of a batch share: its rows' statement,
 * the SQL names of the fields they set — `null` for an insert of no rows, an
 * empty list for a row of defaults — its conflict clause, kept apart from the
 * statement so that an insert of no rows, which has none, keeps it for the
 * rows added after, and the methods both kinds have.
 */
class Inserting {
  /** @type {InsertState} */
  #state;

  /**
   * @param {import("./model-shape.js").Shape} shape
   * @param {import("./writes.js").Insert | null} statement
   * @param {readonly string[] | null} columns
   * @param {Conflict | ConflictUpdate | null} conflict
   * @param {symbol} token
   * @param {import("./model-shape.js").Held} [held]
   */
  constructor(shape, statement, columns, conflict, token, held = null) {
    if (token !== MADE) throw new TypeError(`a ${new.target.name} comes from a model's insert() or insertMany()`);
    this.#state = { shape, held, statement, columns, conflict };
  }

  static {
    stateOf = (insert) => insert.#state;
  }

  get statement() {
    return written(this.#state.statement);
  }

  /**
   * What a conflict does: the statement builders' `Conflict`, naming SQL
   * columns. An insert of no rows takes one too, still sending nothing.
   * [spec:pgorm:req:bindings.model-writes+3]
   *
   * @param {unknown} action
   * @returns {this}
   */
  onConflict(action) {
    if (!(action instanceof Conflict) && !(action instanceof ConflictUpdate)) {
      throw new TypeError("a conflict's action is Conflict.doNothing(), or a target's doNothing() or update(..)");
    }
    const { shape, held, statement, columns } = this.#state;
    if (shape.scopes.length > 0) native.scopeUpsert(shape.name, shape.scopes, arg(action));
    if (shape.immutables.length > 0) native.modelImmutableUpsert(shape.name, shape.immutables, arg(action));
    const nextStmt = statement && statement.onConflict(action);
    if (nextStmt !== null && held !== null && held.activities.length > 0) {
      checkStatementPurpose([{ shape, held, alias: null }], nextStmt);
    }
    const Kind = /** @type {new (...args: unknown[]) => this} */ (this.constructor);
    return new Kind(shape, nextStmt, columns, action, MADE, held);
  }

  /**
   * The insert with one more row, which makes it a batch, as Rust's
   * `Insert::add` does; its conflict clause is kept.
   *
   * @param {unknown} values
   */
  add(values) {
    return this.#added(null, [values]);
  }

  /**
   * Rust's `Insert::add_for`: `add` of a row whose scope columns `cx`
   * fills.
   *
   * @param {unknown} cx
   * @param {unknown} values
   */
  addFor(cx, values) {
    return this.#added(heldOf(cx), [values]);
  }

  /**
   * The insert with `rows` after its own, a batch, as Rust's
   * `Insert::add_many` makes one.
   *
   * @param {unknown} rows
   */
  addMany(rows) {
    return this.#added(null, rows);
  }

  /**
   * Rust's `Insert::add_many_for`: `addMany` of rows whose scope columns
   * `cx` fills.
   *
   * @param {unknown} cx
   * @param {unknown} rows
   */
  addManyFor(cx, rows) {
    return this.#added(heldOf(cx), rows);
  }

  /**
   * @param {import("./model-shape.js").Held} held
   * @param {unknown} rows
   */
  #added(held, rows) {
    if (!Array.isArray(rows)) throw new TypeError("addMany takes an array of rows");
    const { shape, statement, columns, conflict } = this.#state;
    heldOn(shape, held);
    const rowsFilled = rows.map((row) => filled(shape, held, row));
    return new ModelInsertMany(shape, ...appended(shape, statement, columns, rowsFilled, conflict), conflict, MADE, held);
  }

  /** @param {...string} fields */
  returning(...fields) {
    const { shape, held, statement } = this.#state;
    const picks = picked(shape, fields);
    if (fields.length === 0) checkWholeModelPurpose(shape, held);
    else checkColumnsPurpose(shape, held, picks.map((f) => f.sql));
    return rowsOf(statement && statement.returning(returned(picks)), picks);
  }

  /**
   * The rows written; an insert of no rows sends nothing and writes none.
   *
   * @param {unknown} db
   * @param {{ signal?: AbortSignal }} [options]
   */
  async execute(db, options) {
    requireWritable(db);
    const { shape, statement } = this.#state;
    if (statement === null) return 0;
    return await runWriteStatement(db, "execute", statement, options, masksOf([shape]));
  }
}

/**
 * What a try-insert reads of `insert`: whether it writes nothing — no rows,
 * or a row that sets no field, which pgorm's `TryInsert` answers `Empty`
 * without sending — and whether a conflict clause is attached.
 *
 * @param {ModelInsert | ModelInsertMany} insert
 */
export function attempt(insert) {
  const { statement, columns, conflict } = stateOf(insert);
  return { empty: statement === null || columns?.length === 0, conflict: conflict !== null };
}

/**
 * `insert` with `ON CONFLICT` on the primary key `DO NOTHING`, or `ON
 * CONFLICT DO NOTHING` for a model with no primary key, as pgorm's
 * `on_conflict_do_nothing` writes it.
 *
 * @template {Inserting} I
 * @param {I} insert
 * @returns {I}
 */
function doNothing(insert) {
  const key = stateOf(insert).shape.primaryKey.map((field) => field.sql);
  return insert.onConflict(key.length > 0 ? Conflict.on(...key).doNothing() : Conflict.doNothing());
}

/**
 * The insert's statement with the RETURNING list of both versions, and the
 * sources they decode as.
 *
 * @param {Inserting} insert
 */
function upserts(insert) {
  const { shape, statement } = stateOf(insert);
  const { items, sources } = versions(shape);
  return { statement: statement && statement.returning(items, { oldAs: OLD, newAs: NEW }), sources };
}

/**
 * The SQL and values `insert` runs, or the ones its upsert terminal, `named`,
 * runs.
 *
 * @param {Inserting} insert
 * @param {unknown} terminal
 * @param {string} named
 */
function inspected(insert, terminal, named) {
  if (terminal === undefined) return written(stateOf(insert).statement).inspect();
  if (terminal !== named) throw new TypeError(`an insert inspects itself, or its "${named}"`);
  return written(upserts(insert).statement).inspect();
}

/** A model's INSERT of one row: Rust's `Insert<A, OneRow>`. */
export class ModelInsert extends Inserting {
  /**
   * The SQL and values it runs, or the ones `returningUpsert` runs.
   *
   * @param {"returningUpsert"} [terminal]
   */
  inspect(terminal) {
    return inspected(this, terminal, "returningUpsert");
  }

  /**
   * What the insert did with its row, as `exec_returning_upsert` says:
   * inserted it, updated the row that was there, or — null — wrote nothing,
   * its conflict clause holding it back.
   *
   * @param {unknown} db
   * @param {{ signal?: AbortSignal }} [options]
   */
  async returningUpsert(db, options) {
    requireWritable(db);
    const { statement, sources } = upserts(this);
    const pair = await decodeOptional(db, written(statement), sources, options);
    return pair === null ? null : upserted(pair);
  }

  /**
   * The insert skipping a row that conflicts on the primary key, as pgorm's
   * `on_conflict_do_nothing`: a `ModelTryInsert`, whose terminals say
   * whether the row was written.
   */
  onConflictDoNothing() {
    return tryOne(doNothing(this));
  }

  /**
   * The insert as a `ModelTryInsert`, its statement unchanged, as pgorm's
   * `on_empty_do_nothing` makes one: a row that sets no field is empty and
   * sends nothing.
   */
  onEmptyDoNothing() {
    return tryOne(this);
  }
}

/** A model's INSERT of a batch: Rust's `Insert<A, ManyRows>`. */
export class ModelInsertMany extends Inserting {
  /**
   * The SQL and values it runs, or the ones `returningUpserts` runs.
   *
   * @param {"returningUpserts"} [terminal]
   */
  inspect(terminal) {
    return inspected(this, terminal, "returningUpserts");
  }

  /**
   * What the insert did with each row it wrote, as `exec_returning_upserts`
   * says; a row its conflict clause held back is left out, and a batch of
   * none sends nothing.
   *
   * @param {unknown} db
   * @param {{ signal?: AbortSignal }} [options]
   */
  async returningUpserts(db, options) {
    requireWritable(db);
    const { statement, sources } = upserts(this);
    if (statement === null) return [];
    return (await decodeAll(db, statement, sources, options)).map(upserted);
  }

  /**
   * The batch skipping each row that conflicts on the primary key, as
   * pgorm's `on_conflict_do_nothing`: a `ModelTryInsertMany`.
   */
  onConflictDoNothing() {
    return tryMany(doNothing(this));
  }

  /**
   * The batch as a `ModelTryInsertMany`, its statement unchanged, as pgorm's
   * `on_empty_do_nothing` makes one: a batch of no rows is empty.
   */
  onEmptyDoNothing() {
    return tryMany(this);
  }
}

/**
 * The FROM item a write reads beside its own table: another model's table, or
 * a table or FROM item of the statement builders.
 *
 * @param {unknown} source
 */
function sourceOf(source) {
  if (!isModel(source)) return source;
  const shape = shapeOf(source);
  unscopedJoin(shape);
  return shape.table;
}

/** A model's UPDATE. */
export class ModelUpdate {
  /** @type {import("./model-shape.js").Shape} */
  #shape;
  /** @type {import("./model-shape.js").Held} */
  #held;
  /** @type {import("./writes.js").Update} */
  #statement;
  /** @type {boolean} Whether it reads another table through FROM. */
  #sourced;

  /**
   * @param {import("./model-shape.js").Shape} shape
   * @param {import("./writes.js").Update} statement
   * @param {symbol} token
   * @param {boolean} [sourced]
   * @param {import("./model-shape.js").Held} [held]
   */
  constructor(shape, statement, token, sourced = false, held = null) {
    if (token !== MADE) throw new TypeError("a ModelUpdate comes from a model's update()");
    this.#shape = shape;
    this.#held = held;
    this.#statement = statement;
    this.#sourced = sourced;
  }

  get statement() {
    return this.#statement;
  }

  /**
   * The SQL and values it runs, or the ones the change terminals run.
   *
   * @param {"returningChange" | "returningChanges"} [terminal]
   */
  inspect(terminal) {
    if (terminal === undefined) return this.#statement.inspect();
    if (terminal === "returningChange" || terminal === "returningChanges") return this.#versions().statement.inspect();
    throw new TypeError('an update inspects itself, or its "returningChange" or "returningChanges"');
  }

  /** @param {unknown} predicate */
  where(predicate) {
    const next = this.#statement.where(predicateOf(predicate));
    checkStatementPurpose([{ shape: this.#shape, held: this.#held, alias: this.#shape.alias }], next);
    return new ModelUpdate(this.#shape, next, MADE, this.#sourced, this.#held);
  }

  allRows() {
    return new ModelUpdate(this.#shape, this.#statement.allRows(), MADE, this.#sourced, this.#held);
  }

  // [spec:pgorm:req:bindings.model-write-sources]
  /**
   * The update reading `source` too, PostgreSQL's `UPDATE .. FROM`, as
   * Rust's `Update::many(..).from(..)` adds it: another model's table, or a
   * table or FROM item of the statement builders, whose columns its values
   * and conditions may name.
   *
   * @param {unknown} source
   */
  from(source) {
    return new ModelUpdate(this.#shape, this.#statement.from(/** @type {any} */ (sourceOf(source))), MADE, true, this.#held);
  }

  /** @param {...string} fields */
  returning(...fields) {
    const picks = picked(this.#shape, fields);
    if (fields.length === 0) checkWholeModelPurpose(this.#shape, this.#held);
    else checkColumnsPurpose(this.#shape, this.#held, picks.map((f) => f.sql));
    const table = this.#sourced ? this.#shape.qualifier : undefined;
    return rowsOf(this.#statement.returning(returned(picks, table)), picks);
  }

  /**
   * @param {unknown} db
   * @param {{ signal?: AbortSignal }} [options]
   */
  async execute(db, options) {
    return await runWriteStatement(db, "execute", this.#statement, options, masksOf([this.#shape]));
  }

  #versions() {
    checkWholeModelPurpose(this.#shape, this.#held);
    const { items, sources } = versions(this.#shape);
    return { statement: this.#statement.returning(items, { oldAs: OLD, newAs: NEW }), sources };
  }

  /**
   * The one row the update wrote, before and after; any other count is a
   * `DecodeError`.
   *
   * @param {unknown} db
   * @param {{ signal?: AbortSignal }} [options]
   */
  async returningChange(db, options) {
    requireWritable(db);
    const { statement, sources } = this.#versions();
    return change(await decodeOne(db, statement, sources, options));
  }

  /**
   * Every row the update wrote, before and after.
   *
   * @param {unknown} db
   * @param {{ signal?: AbortSignal }} [options]
   */
  async returningChanges(db, options) {
    requireWritable(db);
    const { statement, sources } = this.#versions();
    return (await decodeAll(db, statement, sources, options)).map(change);
  }
}

/** A model's DELETE. */
export class ModelDelete {
  /** @type {import("./model-shape.js").Shape} */
  #shape;
  /** @type {import("./model-shape.js").Held} */
  #held;
  /** @type {import("./writes.js").Delete} */
  #statement;
  /** @type {boolean} Whether it reads another table through USING. */
  #sourced;

  /**
   * @param {import("./model-shape.js").Shape} shape
   * @param {import("./writes.js").Delete} statement
   * @param {symbol} token
   * @param {boolean} [sourced]
   * @param {import("./model-shape.js").Held} [held]
   */
  constructor(shape, statement, token, sourced = false, held = null) {
    if (token !== MADE) throw new TypeError("a ModelDelete comes from a model's delete()");
    this.#shape = shape;
    this.#held = held;
    this.#statement = statement;
    this.#sourced = sourced;
  }

  get statement() {
    return this.#statement;
  }

  inspect() {
    return this.#statement.inspect();
  }

  /** @param {unknown} predicate */
  where(predicate) {
    const next = this.#statement.where(predicateOf(predicate));
    checkStatementPurpose([{ shape: this.#shape, held: this.#held, alias: this.#shape.alias }], next);
    return new ModelDelete(this.#shape, next, MADE, this.#sourced, this.#held);
  }

  allRows() {
    return new ModelDelete(this.#shape, this.#statement.allRows(), MADE, this.#sourced, this.#held);
  }

  // [spec:pgorm:req:bindings.model-write-sources]
  /**
   * The delete reading `source` too, PostgreSQL's `DELETE .. USING`, as
   * Rust's `Delete::many(..).using(..)` adds it: another model's table, or a
   * table or FROM item of the statement builders, whose columns its
   * conditions may name.
   *
   * @param {unknown} source
   */
  using(source) {
    return new ModelDelete(this.#shape, this.#statement.using(/** @type {any} */ (sourceOf(source))), MADE, true, this.#held);
  }

  /** @param {...string} fields */
  returning(...fields) {
    const picks = picked(this.#shape, fields);
    if (fields.length === 0) checkWholeModelPurpose(this.#shape, this.#held);
    else checkColumnsPurpose(this.#shape, this.#held, picks.map((f) => f.sql));
    const table = this.#sourced ? this.#shape.qualifier : undefined;
    return rowsOf(this.#statement.returning(returned(picks, table)), picks);
  }

  /**
   * @param {unknown} db
   * @param {{ signal?: AbortSignal }} [options]
   */
  async execute(db, options) {
    return await runWriteStatement(db, "execute", this.#statement, options, masksOf([this.#shape]));
  }
}

/**
 * @param {import("./model-shape.js").Shape} shape
 */
function unaliased(shape) {
  if (shape.alias !== null) throw new ConstructionError("an insert names its model's table, unaliased");
}

/**
 * `statement`, the INSERT of rows setting `columns`, with `rows` after them,
 * each setting the same fields; the first row of an insert of none names
 * them, and the statement it starts takes `conflict`.
 *
 * @param {import("./model-shape.js").Shape} shape
 * @param {import("./writes.js").Insert | null} statement
 * @param {readonly string[] | null} columns
 * @param {readonly unknown[]} rows
 * @param {Conflict | ConflictUpdate | null} [conflict]
 * @returns {[import("./writes.js").Insert | null, readonly string[] | null]}
 */
function appended(shape, statement, columns, rows, conflict = null) {
  unaliased(shape);
  let [current, names] = [statement, columns];
  /** @type {unknown[][]} */
  const values = [];
  for (const row of rows) {
    const set = assignments(shape, row, "insert");
    const sql = set.map(([field]) => field.sql);
    if (current === null || names === null) {
      const started = conflict === null ? insert(shape.table) : insert(shape.table).onConflict(conflict);
      if (sql.length === 0) {
        [current, names] = [started.defaultValues(), []];
        continue;
      }
      [current, names] = [started.columns(...sql), sql];
    } else if (names.length === 0) {
      throw new ConstructionError("rows that set no field are inserted one at a time");
    } else if (sql.length !== names.length || sql.some((name, index) => name !== names?.[index])) {
      throw new ConstructionError("every row of an insert sets the same fields");
    }
    const rowValues = set.map(([, value]) => value);
    values.push(rowValues);
    // Appending a row of Values refuses nothing, so such rows wait to be
    // appended together; a row setting an expression is appended at once,
    // as it may be refused before the rows after it are read.
    if (!rowValues.every((value) => value instanceof Value)) {
      current = withRows(current, values.splice(0));
    }
  }
  if (current !== null && values.length > 0) current = withRows(current, values);
  return [current, names];
}

/**
 * An INSERT of one row under `held`, Rust's `Insert::one_for`, or
 * `Insert::one` under `null`.
 *
 * @param {import("./model-shape.js").Shape} shape
 * @param {import("./model-shape.js").Held} held
 * @param {unknown} values
 */
export function insertOne(shape, held, values) {
  return new ModelInsert(shape, ...appended(shape, null, null, [filled(shape, held, values)]), null, MADE, held);
}

/**
 * An INSERT of every row of `rows`, which set the same fields, under
 * `held`, Rust's `Insert::many_for`; no rows writes nothing.
 *
 * @param {import("./model-shape.js").Shape} shape
 * @param {import("./model-shape.js").Held} held
 * @param {unknown} rows
 */
export function insertMany(shape, held, rows) {
  if (!Array.isArray(rows)) throw new TypeError("insertMany takes an array of rows");
  heldOn(shape, held);
  const rowsFilled = rows.map((row) => filled(shape, held, row));
  return new ModelInsertMany(shape, ...appended(shape, null, null, rowsFilled), null, MADE, held);
}

/**
 * An UPDATE setting the fields `values` names under `held`, its scopes the
 * update's first condition; it needs a `where` or `allRows()` before it
 * runs where they add none.
 *
 * @param {import("./model-shape.js").Shape} shape
 * @param {import("./model-shape.js").Held} held
 * @param {unknown} values
 */
export function updateSet(shape, held, values) {
  const scoped = heldOn(shape, held);
  const set = assignments(shape, values, "update");
  if (set.length === 0) throw new ConstructionError("an update sets at least one field");
  checkColumnsPurpose(shape, held, set.map(([field]) => field.sql));
  const statement = withAssignments(update(shape.table), set.map(([field]) => field.sql), set.map(([, value]) => value));
  return new ModelUpdate(shape, scoped === null ? statement : statement.where(scoped), MADE, false, held);
}

/**
 * A DELETE under `held`, its scopes the delete's first condition; it needs
 * a `where` or `allRows()` before it runs where they add none.
 *
 * @param {import("./model-shape.js").Shape} shape
 * @param {import("./model-shape.js").Held} held
 */
export function deleteRows(shape, held) {
  const scoped = heldOn(shape, held);
  const statement = deleteFrom(shape.table);
  return new ModelDelete(shape, scoped === null ? statement : statement.where(scoped), MADE, false, held);
}
