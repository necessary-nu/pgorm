// @ts-check

// What the model modules know of a model: its table, how its columns are
// qualified, and its fields in declaration order. Held apart from the Model
// class so the query, relation and graph modules read it without importing
// the class that builds on them.
// [spec:pgorm:req:bindings.models+7]
// [spec:pgorm:req:bindings.model-unique-keys+2]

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
 */

/**
 * A context as the native functions read it, or `null` for a statement
 * given none.
 *
 * @typedef {{ label: string, held: [string, unknown, boolean][] } | null} Held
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

/**
 * A field's column as an expression qualified by `qualifier`, as pgorm
 * qualifies an entity's columns: by the table's alias or its name, not its
 * schema.
 *
 * @param {Field} field
 * @param {string} qualifier
 */
export function qualified(field, qualifier) {
  return modelColumn(reference(field, qualifier), field.field, field.column);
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
/**
 * A model's table as the native table shape is described from: its columns,
 * its key and how the key is generated, its unique keys and its comment.
 *
 * @param {Shape} shape
 */
export function described(shape) {
  return {
    schema: shape.schema,
    table: shape.name,
    columns: shape.fields.map(({ sql, column }) => describedColumn(sql, column)),
    key: shape.primaryKey.map((field) => field.sql),
    autoIncrement: shape.primaryKey.some((field) => field.column.autoIncrement),
    withoutOverlaps: shape.primaryKey.some((field) => field.column.withoutOverlaps),
    uniqueKeys: shape.uniqueKeys.map((key) => ({
      name: key.name,
      columns: key.fields.map((field) => field.sql),
      nullsNotDistinct: key.nullsNotDistinct,
    })),
    comment: shape.comment,
  };
}

// [spec:pgorm:req:napi.scopes]
/**
 * The condition `held`'s scopes put on a row of `shape` read under
 * `qualifier`, its own by default: `null` where it holds every value of
 * each, or the model is unscoped. Refused, as Rust's compile error stops the
 * statement, where `held` is `null` or does not hold a scope.
 *
 * @param {Shape} shape
 * @param {Held} held
 * @param {string} [qualifier]
 * @returns {Condition | null}
 */
export function heldOn(shape, held, qualifier = shape.qualifier) {
  if (shape.scopes.length === 0) return null;
  const pairs = /** @type {[string, unknown][]} */ (native.scopeCondition(shape.name, shape.scopes, held));
  if (pairs.length === 0) return null;
  return Condition.all(...pairs.map(([field, value]) => qualified(fieldOf(shape, field), qualifier).eq(value)));
}

// [spec:pgorm:req:napi.scopes]
/**
 * `values`, a row an insert under `held` writes, with each scope column it
 * leaves out set to the value `held` holds, refused where it sets one to
 * another value or leaves one out under every value.
 *
 * @param {Shape} shape
 * @param {Held} held
 * @param {unknown} values
 */
export function filled(shape, held, values) {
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
 * is scoped.
 *
 * @param {Shape} shape
 */
export function unscopedJoin(shape) {
  if (shape.scopes.length > 0) native.scopeJoin(shape.name, shape.scopes);
}
