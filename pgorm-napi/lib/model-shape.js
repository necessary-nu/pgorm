// @ts-check

// What the model modules know of a model: its table, how its columns are
// qualified, and its fields in declaration order. Held apart from the Model
// class so the query, relation and graph modules read it without importing
// the class that builds on them.
// [spec:pgorm:req:bindings.models+7]
// [spec:pgorm:req:bindings.model-unique-keys+2]

import { arg, TRUSTED } from "./builder.js";
import { Condition } from "./conditions.js";
import { ConstructionError } from "./errors.js";
import { Expr } from "./expressions.js";
import { columnValue, describedColumn, modelColumn, selected } from "./model-columns.js";
import { native } from "./operations.js";

/**
 * One field: its property in a record, its SQL column, its declaration.
 *
 * @typedef {object} Field
 * @property {string} field
 * @property {string} sql
 * @property {import("./model-columns.js").Column} column
 */

/**
 * A unique key of a model's table: the constraint's name, or null for
 * PostgreSQL to choose one, its fields in key order, and whether nulls are
 * equal under it.
 *
 * @typedef {object} UniqueKey
 * @property {string | null} name
 * @property {readonly Field[]} fields
 * @property {boolean} nullsNotDistinct
 */

/**
 * A model as the other model modules read it.
 *
 * @typedef {object} Shape
 * @property {object} model The model itself.
 * @property {string} name
 * @property {string | null} schema
 * @property {string | null} alias
 * @property {string} qualifier What its columns are qualified by: its alias, or else its table's name.
 * @property {import("./select.js").Table} table
 * @property {readonly Field[]} fields
 * @property {ReadonlyMap<string, Field>} byField
 * @property {readonly Field[]} primaryKey
 * @property {readonly UniqueKey[]} uniqueKeys
 * @property {string | null} comment The table's comment, which its schema writes.
 * @property {Readonly<Record<string, Function>>} hooks The hooks its record writes run, by name.
 * @property {readonly [string, string, string][]} scopes Each scope column's field, SQL name and scope.
 * @property {readonly [string, string][]} immutables Each immutable column's field and SQL name.
 * @property {boolean} noPersonalData Whether the model declares `noPersonalData: true`.
 * @property {boolean} gated Whether the model declares `gated: true`.
 * @property {{ key: string, described: object }[]} belongsTo Registered belongsTo foreign keys for inventory & via gating.
 * @property {readonly [string, "personal" | "classified" | "redacted"][]} masks Masked SQL columns for error scrubbing.
 * @property {{ cached: unknown, built: boolean }} gateCache Lazily built native `ModelGateHandle`.
 */

/**
 * A context as the native functions read it, or `null` for a statement
 * given none.
 *
 * @typedef {{ label: string, held: [string, unknown, boolean][], activities: unknown[] } | null} Held
 */

/** @type {WeakMap<object, Shape>} */
const shapes = new WeakMap();

/**
 * @param {object} model
 * @param {Shape} shape
 */
export function register(model, shape) {
  shapes.set(model, shape);
}

/**
 * The shape of `model`, which `model()` must have made.
 *
 * @param {unknown} model
 * @returns {Shape}
 */
export function shapeOf(model) {
  const shape = typeof model === "object" && model !== null ? shapes.get(model) : undefined;
  if (!shape) throw new TypeError("expected a model made by model()");
  return shape;
}

/**
 * Whether `value` is a model `model()` made.
 *
 * @param {unknown} value
 */
export function isModel(value) {
  return typeof value === "object" && value !== null && shapes.has(value);
}

/**
 * The field of `shape` named `name`.
 *
 * @param {Shape} shape
 * @param {unknown} name
 * @returns {Field}
 */
export function fieldOf(shape, name) {
  if (typeof name !== "string") throw new TypeError("a field is named by a string");
  const field = shape.byField.get(name);
  if (!field) throw new ConstructionError(`${shape.name} has no field ${JSON.stringify(name)}`);
  return field;
}

/** @type {WeakMap<import("./model-columns.js").ModelColumn, string>} */
const columnSqlNames = new WeakMap();

/**
 * A field's column as an expression qualified by `qualifier`, as pgorm
 * qualifies an entity's columns: by the table's alias or its name, not its
 * schema.
 *
 * @param {Field} field
 * @param {string} qualifier
 */
export function qualified(field, qualifier) {
  const col = modelColumn(reference(field, qualifier), field.field, field.column);
  columnSqlNames.set(col, field.sql);
  return col;
}

/**
 * The SQL column name of a `ModelColumn` (accounting for `renameAll` as well
 * as explicit `column.name`).
 *
 * @param {import("./model-columns.js").ModelColumn} column
 */
export function sqlNameOf(column) {
  return columnSqlNames.get(column) ?? column.column.name ?? column.field;
}

/**
 * How many qualifiers each field keeps its column's reference under: a
 * program reads a model under its own name and a few aliases, and a
 * reference under any qualifier past them is made each time.
 */
const KEPT_QUALIFIERS = 8;

/** @type {WeakMap<Field, Map<string, unknown>>} */
const references = new WeakMap();

// [spec:pgorm:req:bindings.statements]
/**
 * The native half of `field`'s column qualified by `qualifier`, made once
 * and shared by every expression over it, as a builder's state never
 * changes.
 *
 * @param {Field} field
 * @param {string} qualifier
 */
function reference(field, qualifier) {
  let kept = references.get(field);
  if (kept === undefined) {
    kept = new Map();
    references.set(field, kept);
  }
  let handle = kept.get(qualifier);
  if (handle === undefined) {
    handle = native.exprCol(field.sql, qualifier, undefined);
    if (kept.size < KEPT_QUALIFIERS) kept.set(qualifier, handle);
  }
  return handle;
}

/**
 * `expr`, a field's column, as a statement projects it under the result
 * column `name`: as it is when that is the column's own name, aliased
 * otherwise, and cast to `text`, or `text[]` for an array, when the field is
 * read from its text (`readsText`).
 *
 * @param {Field} field
 * @param {import("./expressions.js").Expr} expr
 * @param {string} name
 */
export function projected(field, expr, name) {
  const read = selected(field.column, expr);
  return read === expr && name === field.sql ? expr : read.as(name);
}

/**
 * The same table, which two shapes are when they name one schema and name.
 *
 * @param {Shape} left
 * @param {Shape} right
 */
export function sameTable(left, right) {
  return left.name === right.name && left.schema === right.schema;
}

// [spec:pgorm:req:bindings.model-unique-keys+2]
// [spec:pgorm:req:bindings.schema-from-model]
// [spec:pgorm:req:napi.personal-data]
/**
 * A model's table as the native table shape is described from: its columns,
 * its key and how the key is generated, its unique keys, its comment, its
 * scopes, and its personal/classified declarations.
 *
 * @param {Shape} shape
 * @param {Set<object>} [viaModels]
 */
export function described(shape, viaModels = new Set()) {
  const fieldToSql = new Map(shape.fields.map(({ field, sql }) => [field, sql]));
  // Resolve a camelCase `retainFor({ from: "createdAt" })` matching a JS field
  // whose SQL column is renamed (e.g. `created_at`) when no column already
  // declares `retainFrom: true`.
  const hasExplicitClock = shape.fields.some(({ column }) => column.retainFrom);
  /** @type {string | null} */
  let inferredClockField = null;
  if (!hasExplicitClock) {
    /** @type {Set<string>} */
    const froms = new Set();
    for (const { column } of shape.fields) {
      const cat = column.personal ?? column.classified;
      if (cat && typeof cat.retain === "object" && cat.retain !== null && typeof cat.retain.from === "string") {
        froms.add(cat.retain.from);
      }
    }
    if (froms.size === 1) {
      const [only] = froms;
      const matched = shape.byField.get(only);
      if (matched !== undefined && matched.sql !== only && !shape.fields.some((f) => f.sql === only)) {
        inferredClockField = only;
      }
    }
  }
  return {
    schema: shape.schema,
    table: shape.name,
    columns: shape.fields.map(({ field, sql, column }) => {
      const desc = describedColumn(sql, column, field, fieldToSql, viaModels);
      if (field === inferredClockField) desc.retainFrom = true;
      return desc;
    }),
    key: shape.primaryKey.map((field) => field.sql),
    autoIncrement: shape.primaryKey.some((field) => field.column.autoIncrement),
    withoutOverlaps: shape.primaryKey.some((field) => field.column.withoutOverlaps),
    uniqueKeys: shape.uniqueKeys.map((key) => ({
      name: key.name,
      columns: key.fields.map((field) => field.sql),
      nullsNotDistinct: key.nullsNotDistinct,
    })),
    comment: shape.comment,
    noPersonalData: shape.noPersonalData,
    gated: shape.gated,
    scopes: shape.scopes,
  };
}

/**
 * Return the lazily constructed native `ModelGateHandle` for `shape` (or `null`
 * if `shape` is neither gated nor holds any personal column).
 *
 * @param {Shape} shape
 */
export function gateOf(shape) {
  if (!shape.gateCache.built) {
    const hasPersonal = shape.gated || shape.fields.some(({ column }) => column.personal !== null);
    if (!hasPersonal) {
      shape.gateCache.cached = null;
      shape.gateCache.built = true;
    } else {
      /** @type {Set<object>} */
      const viaModels = new Set();
      const desc = described(shape, viaModels);
      const viaTargets = [...viaModels].map((target) => {
        const ts = shapeOf(target);
        return [described(ts), ts.belongsTo.map((b) => b.described)];
      });
      shape.gateCache.cached = native.personalModelGate(
        desc,
        shape.belongsTo.map((b) => b.described),
        viaTargets,
      );
      shape.gateCache.built = true;
    }
  }
  return shape.gateCache.cached;
}

/**
 * Invalidate `shape`'s cached `ModelGate` (called when a `belongsTo` relation
 * is attached to `shape`).
 *
 * @param {Shape} shape
 */
export function invalidateGate(shape) {
  shape.gateCache.built = false;
  shape.gateCache.cached = null;
}

// [spec:pgorm:req:napi.scopes]
// [spec:pgorm:req:bindings.personal-gates]
/**
 * The condition `held`'s scopes and personal-data gate put on a row of `shape`
 * read under `qualifier`, its own by default: `null` where it holds every value
 * of each and no gate applies. Refused where `held` is `null` or misses a
 * scope or processing activity.
 *
 * @param {Shape} shape
 * @param {Held} held
 * @param {string} [qualifier]
 * @returns {Condition | null}
 */
export function heldOn(shape, held, qualifier = shape.qualifier) {
  /** @type {(Expr | Condition)[]} */
  const parts = [];
  if (shape.scopes.length > 0) {
    const pairs = /** @type {[string, unknown][]} */ (native.scopeCondition(shape.name, shape.scopes, held));
    for (const [field, value] of pairs) {
      parts.push(qualified(fieldOf(shape, field), qualifier).eq(value));
    }
  }
  const gate = gateOf(shape);
  if (gate !== null) {
    const cond = native.personalGateCondition(gate, held, qualifier);
    if (cond !== null) parts.push(new Condition(cond, TRUSTED));
  }
  return parts.length === 0 ? null : Condition.all(...parts);
}

/**
 * Like {@link heldOn} for joining `shape` under `qualifier`: uses
 * `personalGateJoinCondition` so plain joins into gated tables refuse with
 * `ungated_join`.
 *
 * @param {Shape} shape
 * @param {Held} held
 * @param {string} qualifier
 * @returns {Condition | null}
 */
export function heldOnJoin(shape, held, qualifier) {
  /** @type {(Expr | Condition)[]} */
  const parts = [];
  if (shape.scopes.length > 0) {
    if (held === null) native.scopeJoin(shape.name, shape.scopes);
    const pairs = /** @type {[string, unknown][]} */ (native.scopeCondition(shape.name, shape.scopes, held));
    for (const [field, value] of pairs) {
      parts.push(qualified(fieldOf(shape, field), qualifier).eq(value));
    }
  }
  const gate = gateOf(shape);
  if (gate !== null) {
    const cond = native.personalGateJoinCondition(gate, held, qualifier);
    if (cond !== null) parts.push(new Condition(cond, TRUSTED));
  }
  return parts.length === 0 ? null : Condition.all(...parts);
}

/**
 * Refuse a whole-model read or write on `shape` under `held` when `held` holds
 * an activity and any personal column of `shape` does not serve it.
 *
 * @param {Shape} shape
 * @param {Held} held
 */
export function checkWholeModelPurpose(shape, held) {
  if (held === null || held.activities.length === 0) return;
  const gate = gateOf(shape);
  if (gate !== null) native.personalGateCheckWholeModel(gate, held);
}

/**
 * Refuse a statement on `shape` under `held` touching `fields` when any named
 * field is personal and does not serve `held`'s activity.
 *
 * @param {Shape} shape
 * @param {Held} held
 * @param {readonly string[]} columns
 */
export function checkColumnsPurpose(shape, held, columns) {
  if (held === null || held.activities.length === 0) return;
  const gate = gateOf(shape);
  if (gate !== null) native.personalGateCheckColumns(gate, held, columns);
}

/**
 * Check a built statement node against purpose limitation for every `(shape, held, alias)`
 * participating in the statement.
 *
 * @param {readonly { shape: Shape, held: Held, alias: string | null }[]} tables
 * @param {unknown} statement
 */
export function checkStatementPurpose(tables, statement) {
  /** @type {[unknown, Held, string | null][]} */
  const entries = [];
  for (const { shape, held, alias } of tables) {
    if (held === null || held.activities.length === 0) continue;
    const gate = gateOf(shape);
    if (gate !== null) entries.push([gate, held, alias]);
  }
  if (entries.length > 0) native.personalGateCheckSql(entries, arg(statement));
}

/**
 * Collect masked `[sqlColumn, "personal" | "classified" | "redacted"]` pairs
 * across `shapes` for PostgreSQL error scrubbing.
 *
 * @param {readonly Shape[]} shapes
 * @returns {[string, "personal" | "classified" | "redacted"][]}
 */
export function masksOf(shapes) {
  /** @type {[string, "personal" | "classified" | "redacted"][]} */
  const out = [];
  for (const shape of shapes) {
    for (const pair of shape.masks) out.push(pair);
  }
  return out;
}

// [spec:pgorm:req:napi.scopes]
// [spec:pgorm:req:bindings.personal-gates]
/**
 * `values`, a row an insert under `held` writes, with each scope column it
 * leaves out set to the value `held` holds, refused where it sets one to
 * another value or leaves one out under every value, and checked against
 * personal-data gates/purpose limitation.
 *
 * @param {Shape} shape
 * @param {Held} held
 * @param {unknown} values
 */
export function filled(shape, held, values) {
  const gate = gateOf(shape);
  if (gate !== null) {
    native.personalGateCheckContext(gate, held);
  }
  if (typeof values === "object" && values !== null && !Array.isArray(values)) {
    if (held !== null && held.activities.length > 0 && gate !== null) {
      const cols = Object.keys(values).map((k) => shape.byField.get(k)?.sql ?? k);
      native.personalGateCheckColumns(gate, held, cols);
    }
  }
  if (shape.scopes.length === 0) return values;
  if (typeof values !== "object" || values === null || Array.isArray(values)) {
    throw new TypeError("an insert takes an object of the fields it sets");
  }
  for (const name of Object.keys(values)) fieldOf(shape, name);
  /** @param {string} field @param {unknown} value */
  const convert = (field, value) => (value instanceof Expr ? null : columnValue(fieldOf(shape, field).column, field, value));
  const fills = /** @type {[string, unknown][]} */ (native.scopeFill(shape.name, shape.scopes, held, values, convert));
  return fills.length === 0 ? values : { ...values, ...Object.fromEntries(fills) };
}

/**
 * Refuse a join into `shape`'s table by a form taking no context, where it
 * is scoped or gated.
 *
 * @param {Shape} shape
 */
export function unscopedJoin(shape) {
  if (shape.scopes.length > 0) native.scopeJoin(shape.name, shape.scopes);
  const gate = gateOf(shape);
  if (gate !== null) native.personalGateJoinCondition(gate, null, shape.qualifier);
}
