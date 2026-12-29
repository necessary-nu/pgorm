// @ts-check

// Models JavaScript declares: a table, schema-qualified or not, and its
// columns' kinds, nullability, keys and defaults, read and written through
// the statement builders. Declaring a model sends nothing and runs no DDL,
// and claims no Rust entity: no derive, `pgorm::Entity` or ActiveModel hook is
// behind it.
// [spec:pgorm:req:bindings.models+7]
// [spec:pgorm:req:bindings.model-unique-keys+2]
// [spec:pgorm:req:bindings.schema-from-model]
// [spec:pgorm:req:napi.personal-data-terse]

import { Condition } from "./conditions.js";
import { ConstructionError } from "./errors.js";
import { graphOf } from "./graphs.js";
import { Column, column, columnKey } from "./model-columns.js";
import { query } from "./model-queries.js";
import { described, fieldOf, qualified, register, shapeOf } from "./model-shape.js";
import { heldOf } from "./scopes.js";
import { findByStatement } from "./raw.js";
import { picked } from "./model-rows.js";
import { active, hooksOf } from "./model-active.js";
import { deleteRows, insertMany, insertOne, updateSet } from "./model-writes.js";
import { native } from "./operations.js";
import { linked, related, relation } from "./relations.js";
import { findByIds as batchFindByIds } from "./relation-reads.js";
import { Table } from "./select.js";
import { CreatedMultirange, CreatedRange, isIdentifier, TypeName } from "./values.js";

/** Marks a construction from `model()`. */
const MADE = Symbol("pgorm-napi model");

/**
 * Whether `spec` is a bare column kind accepted in the terse model form.
 *
 * @param {unknown} spec
 */
function isBareKind(spec) {
  return typeof spec === "string" || spec instanceof TypeName || spec instanceof CreatedRange ||
    spec instanceof CreatedMultirange;
}

/**
 * The fields of `columns`, each with the SQL column it names, refusing a
 * field that is no column declaration (or bare kind when `terse` is true) and
 * two fields of one column.
 *
 * @param {unknown} columns
 * @param {string | null} renameAll The case style a field's column is named in, where its column names none.
 * @param {boolean} terse Whether bare kind values are accepted alongside `Column` instances.
 * @returns {import("./model-shape.js").Field[]}
 */
function fieldsOf(columns, renameAll, terse) {
  if (typeof columns !== "object" || columns === null || Array.isArray(columns)) {
    throw new TypeError("a model's columns are an object of column() declarations");
  }
  const fields = Object.entries(columns).map(([field, declared]) => {
    /** @type {Column} */
    let col;
    if (declared instanceof Column) {
      col = declared;
    } else if (terse && isBareKind(declared)) {
      col = column(declared);
    } else {
      throw new TypeError(terse ? `${field} is no column declaration or kind` : `${field} is no column() declaration`);
    }
    if (field === "") throw new ConstructionError("a field has a name");
    const sql = col.name ?? (renameAll === null ? field : native.modelRenamed(field, renameAll));
    if (!isIdentifier(sql)) throw new ConstructionError("an identifier is 1–63 UTF-8 bytes without NUL");
    return { field, sql, column: col };
  });
  if (fields.length === 0) throw new ConstructionError("a model has at least one column");
  const sql = new Set(fields.map((field) => field.sql));
  if (sql.size !== fields.length) throw new ConstructionError("two fields of a model name one column");
  return fields;
}

/**
 * Whether a 2-argument `model(name, second)` call uses the object form
 * `{ columns: { ... }, schema?, ... }` rather than the terse form `{ id: key("i32"), ... }`.
 *
 * @param {object} declaration
 */
function isObjectForm(declaration) {
  if (!Object.hasOwn(declaration, "columns")) return false;
  const cols = /** @type {{ columns?: unknown }} */ (declaration).columns;
  return typeof cols === "object" && cols !== null && !Array.isArray(cols) &&
    !(cols instanceof Column) && !isBareKind(cols);
}

/**
 * The comparisons of each primary-key field of `shape` with the value
 * `values` gives it, refusing a key that gives another field or leaves one
 * out.
 *
 * @param {import("./model-shape.js").Shape} shape
 * @param {unknown} values
 */
function keyComparisons(shape, values) {
  if (shape.primaryKey.length === 0) throw new ConstructionError(`${shape.name} declares no primary key`);
  if (typeof values !== "object" || values === null) throw new TypeError("a key is an object of the key's fields");
  const given = Object.keys(values);
  const wanted = shape.primaryKey.map((field) => field.field);
  if (given.length !== wanted.length || !wanted.every((name) => Object.hasOwn(values, name))) {
    throw new TypeError(`a key of ${shape.name} gives ${wanted.join(", ")}, and nothing else`);
  }
  return shape.primaryKey.map((field) =>
    qualified(field, shape.qualifier).eq(/** @type {Record<string, unknown>} */ (values)[field.field])
  );
}

/**
 * What a read by key filters on: the one comparison of a one-field key,
 * which a `WHERE` writes as it writes the condition of it alone, or the
 * condition of every comparison of a composite key.
 *
 * @param {import("./model-shape.js").Shape} shape
 * @param {unknown} values
 */
function keyMatch(shape, values) {
  const comparisons = keyComparisons(shape, values);
  return comparisons.length === 1 ? /** @type {import("./expressions.js").Expr} */ (comparisons[0]) : Condition.all(...comparisons);
}

const KEY_OPTIONS = new Set(["fields", "name", "nullsNotDistinct"]);

/**
 * One of a model's unique keys, its fields among `fields`, refused as
 * PostgreSQL or the Rust derive would refuse it.
 *
 * @param {unknown} key
 * @param {ReadonlyMap<string, import("./model-shape.js").Field>} fields
 * @returns {import("./model-shape.js").UniqueKey}
 */
function uniqueKeyOf(key, fields) {
  if (typeof key !== "object" || key === null || Array.isArray(key)) {
    throw new TypeError("a unique key is an object of its fields and options");
  }
  for (const option of Object.keys(key)) {
    if (!KEY_OPTIONS.has(option)) throw new TypeError(`${JSON.stringify(option)} is no unique key option`);
  }
  const { fields: given = [], name = null, nullsNotDistinct = false } =
    /** @type {{ fields?: unknown, name?: unknown, nullsNotDistinct?: unknown }} */ (key);
  const named = typeof given === "string" ? [given] : given;
  if (!Array.isArray(named)) throw new TypeError("a unique key's fields are a field or an array of them");
  /** @type {import("./model-shape.js").Field[]} */
  const keyed = [];
  for (const field of named) {
    if (typeof field !== "string") throw new TypeError("a unique key's field is named by a string");
    const declared = fields.get(field);
    if (!declared) throw new ConstructionError(`a unique key names ${JSON.stringify(field)}, which is no field of the model`);
    if (keyed.includes(declared)) {
      throw new ConstructionError(`a unique key names ${JSON.stringify(field)} twice, which PostgreSQL refuses`);
    }
    keyed.push(declared);
  }
  if (keyed.length === 0) throw new ConstructionError("a unique key names at least one field");
  if (name !== null) {
    if (typeof name !== "string") throw new TypeError("a unique key's name is a string");
    if (!isIdentifier(name)) throw new ConstructionError("an identifier is 1–63 UTF-8 bytes without NUL");
  }
  if (typeof nullsNotDistinct !== "boolean") throw new TypeError("a unique key's nullsNotDistinct is a boolean");
  return Object.freeze({ name, fields: Object.freeze(keyed), nullsNotDistinct });
}

// [spec:pgorm:req:bindings.schema-from-model]
/**
 * Refuse a key the serial family or a period cannot be part of: a serial key
 * is of one column, and a period is the last column of a key of two or more,
 * as PostgreSQL requires of `WITHOUT OVERLAPS`.
 *
 * @param {readonly import("./model-shape.js").Field[]} key
 */
function checkKey(key) {
  if (key.some((field) => field.column.autoIncrement) && key.length !== 1) {
    throw new ConstructionError("autoIncrement draws a one-column key from the serial family");
  }
  const periods = key.flatMap((field, index) => (field.column.withoutOverlaps ? [index] : []));
  if (periods.length > 0 && (periods.length !== 1 || periods[0] !== key.length - 1 || key.length < 2)) {
    throw new ConstructionError("withoutOverlaps marks the last field of a key of two or more as its period");
  }
}

/**
 * @param {unknown} keys
 * @param {readonly import("./model-shape.js").Field[]} fields
 */
function uniqueKeysOf(keys, fields) {
  if (!Array.isArray(keys)) throw new TypeError("a model's uniqueKeys are an array of keys");
  const byField = new Map(fields.map((field) => [field.field, field]));
  return Object.freeze(keys.map((key) => uniqueKeyOf(key, byField)));
}

/**
 * A model: a table and its columns' declarations. Its methods build the
 * queries and writes over it, each a new value; nothing about a model
 * changes once it is made.
 */
export class Model {
  /**
   * @param {string} name
   * @param {string | null} schema
   * @param {string | null} alias
   * @param {readonly import("./model-shape.js").Field[]} fields
   * @param {readonly import("./model-shape.js").UniqueKey[]} uniqueKeys
   * @param {string | null} comment
   * @param {Readonly<Record<string, Function>>} hooks
   * @param {boolean} noPersonalData
   * @param {boolean} gated
   * @param {symbol} token
   * @param {{ key: string, described: object }[]} [belongsTo]
   */
  constructor(name, schema, alias, fields, uniqueKeys, comment, hooks, noPersonalData, gated, token, belongsTo = []) {
    if (token !== MADE) throw new TypeError("a Model is made by model(name, { columns })");
    const table = new Table(name, { schema: schema ?? undefined, alias: alias ?? undefined });
    const qualifier = alias ?? name;
    for (const field of fields) qualified(field, qualifier);
    const primaryKey = fields.filter((field) => field.column.primaryKey);
    checkKey(primaryKey);
    /** @type {[string, string, string][]} */
    const scopes = fields.flatMap(({ field, sql, column }) => (column.scope === null ? [] : [[field, sql, column.scope.scopeName]]));
    if (scopes.length > 0) native.scopeDeclared(name, scopes);
    /** @type {[string, string][]} */
    const immutables = fields.flatMap(({ field, sql, column }) => (column.immutable ? [[field, sql]] : []));
    /** @type {[string, "personal" | "classified" | "redacted"][]} */
    const masks = [];
    for (const { sql, column } of fields) {
      if (column.redacted) masks.push([sql, "redacted"]);
      else if (column.classified !== null) masks.push([sql, "classified"]);
      else if (column.personal !== null) masks.push([sql, "personal"]);
    }
    /** @type {import("./model-shape.js").Shape} */
    const shape = {
      model: this,
      name,
      schema,
      alias,
      qualifier,
      table,
      fields,
      byField: new Map(fields.map((field) => [field.field, field])),
      primaryKey,
      uniqueKeys,
      comment,
      hooks,
      scopes,
      immutables: Object.freeze(immutables),
      noPersonalData,
      gated,
      belongsTo,
      masks: Object.freeze(masks),
      gateCache: { cached: null, built: false },
    };
    native.modelTable(described(shape));
    register(this, shape);
    Object.freeze(this);
  }

  /** The table's name. */
  get name() {
    return shapeOf(this).name;
  }

  get schema() {
    return shapeOf(this).schema;
  }

  get alias() {
    return shapeOf(this).alias;
  }

  /** The table's comment, which its schema writes. */
  get comment() {
    return shapeOf(this).comment;
  }

  /** The table, schema-qualified and aliased as the model is. */
  get table() {
    return shapeOf(this).table;
  }

  /** Each field's column declaration. */
  get columns() {
    return Object.freeze(Object.fromEntries(shapeOf(this).fields.map((field) => [field.field, field.column])));
  }

  /** The primary key's fields, in declaration order. */
  get primaryKey() {
    return Object.freeze(shapeOf(this).primaryKey.map((field) => field.field));
  }

  /** The scopes its columns hold, by name, in declaration order: none for an unscoped model. */
  get scopes() {
    return Object.freeze(shapeOf(this).scopes.map(([, , name]) => name));
  }

  /**
   * The same model read under `alias`: its columns qualified by it, as a
   * self-join needs.
   *
   * @param {string} alias
   */
  as(alias) {
    const shape = shapeOf(this);
    return new Model(
      shape.name,
      shape.schema,
      alias,
      shape.fields,
      shape.uniqueKeys,
      shape.comment,
      shape.hooks,
      shape.noPersonalData,
      shape.gated,
      MADE,
      shape.belongsTo,
    );
  }

  /**
   * A field's column, qualified as the model's table is named, whose
   * comparisons convert a value through the field's declared kind.
   *
   * @param {string} field
   */
  col(field) {
    const shape = shapeOf(this);
    return qualified(fieldOf(shape, field), shape.qualifier);
  }

  /**
   * The condition matching the row whose primary key `values` gives: every
   * key field, and no other.
   *
   * @param {unknown} values
   */
  key(values) {
    return Condition.all(...keyComparisons(shapeOf(this), values));
  }

  /** Every field of every row. */
  find() {
    const shape = shapeOf(this);
    return query(shape, shape.fields, null);
  }

  /**
   * Rust's `find_for`: every field of the rows `cx`'s scopes hold.
   *
   * @param {unknown} cx
   */
  findFor(cx) {
    const shape = shapeOf(this);
    return query(shape, shape.fields, heldOf(cx));
  }

  /**
   * The fields named, of every row.
   *
   * @param {...string} fields
   */
  select(...fields) {
    return this.#select(null, fields);
  }

  /**
   * `select` under `cx`, its scopes ANDed into the `WHERE`.
   *
   * @param {unknown} cx
   * @param {...string} fields
   */
  selectFor(cx, ...fields) {
    return this.#select(heldOf(cx), fields);
  }

  /**
   * @param {import("./model-shape.js").Held} held
   * @param {readonly string[]} fields
   */
  #select(held, fields) {
    const shape = shapeOf(this);
    if (fields.length === 0) throw new ConstructionError("select names at least one field");
    return query(shape, picked(shape, fields), held);
  }

  /**
   * The row whose primary key `values` gives.
   *
   * @param {unknown} values
   */
  findByKey(values) {
    const shape = shapeOf(this);
    return query(shape, shape.fields, null).where(keyMatch(shape, values));
  }

  /**
   * Rust's `find_by_id_for`: the row of the key, read only where `cx`'s
   * scopes hold it, so `one` finds no row outside them.
   *
   * @param {unknown} cx
   * @param {unknown} values
   */
  findByKeyFor(cx, values) {
    return this.findFor(cx).where(keyMatch(shapeOf(this), values));
  }

  /**
   * Batched primary-key lookup supporting unary and composite keys,
   * empty-input short-circuiting, and optional input alignment (`{ aligned: true }`).
   * [spec:pgorm:req:n-plus-one.batch-primitives.bindings]
   *
   * @param {unknown} db
   * @param {readonly unknown[]} ids
   * @param {{ aligned?: boolean, signal?: AbortSignal }} [options]
   */
  async findByIds(db, ids, options) {
    return await batchFindByIds(shapeOf(this), null, db, ids, options);
  }

  /**
   * Scoped batched primary-key lookup under `cx`.
   * [spec:pgorm:req:n-plus-one.batch-primitives.bindings]
   *
   * @param {unknown} cx
   * @param {unknown} db
   * @param {readonly unknown[]} ids
   * @param {{ aligned?: boolean, signal?: AbortSignal }} [options]
   */
  async findByIdsFor(cx, db, ids, options) {
    return await batchFindByIds(shapeOf(this), heldOf(cx), db, ids, options);
  }

  /**
   * The rows of `statement`, SQL text, and its `params` decoded into this
   * model's records, as Rust's
   * `FromQueryResult::find_by_statement` decodes them: each field read from
   * the column of its SQL name and held to its declared kind, other columns
   * left unread. Raw SQL is outside scopes.
   * [spec:pgorm:req:bindings.raw-models]
   *
   * @param {unknown} statement
   * @param {readonly unknown[]} [params]
   */
  findByStatement(statement, params) {
    return findByStatement(this, statement, params);
  }

  /**
   * An INSERT of one row: the fields `values` sets, each converted through
   * its declared kind. A field left out takes its default; one the model
   * declares neither nullable nor defaulted must be set.
   *
   * @param {unknown} values
   */
  insert(values) {
    return insertOne(shapeOf(this), null, values);
  }

  /**
   * Rust's `Insert::one_for`: the row's scope columns filled from `cx`, a
   * row setting one to another value refused.
   *
   * @param {unknown} cx
   * @param {unknown} values
   */
  insertFor(cx, values) {
    return insertOne(shapeOf(this), heldOf(cx), values);
  }

  /**
   * An INSERT of rows that each set the same fields.
   *
   * @param {unknown} rows
   */
  insertMany(rows) {
    return insertMany(shapeOf(this), null, rows);
  }

  /**
   * Rust's `Insert::many_for`: each row as {@link insertFor} writes one;
   * under `every(..)` each sets that scope's field itself.
   *
   * @param {unknown} cx
   * @param {unknown} rows
   */
  insertManyFor(cx, rows) {
    return insertMany(shapeOf(this), heldOf(cx), rows);
  }

  /**
   * An UPDATE of the fields `values` sets, which needs a `where` or
   * `allRows()` before it runs.
   *
   * @param {unknown} values
   */
  update(values) {
    return updateSet(shapeOf(this), null, values);
  }

  /**
   * Rust's `Update::many_for`: the rows `cx`'s scopes hold, their condition
   * the update's first. A scope column is never set.
   *
   * @param {unknown} cx
   * @param {unknown} values
   */
  updateFor(cx, values) {
    return updateSet(shapeOf(this), heldOf(cx), values);
  }

  /**
   * The fields one record write sets, whose `insert`, `update` and `delete`
   * run the model's hooks around the write, as a Rust `ActiveModel`'s do;
   * on a scoped model `insertFor`, `updateFor` and `deleteFor`.
   *
   * @param {unknown} [values]
   */
  active(values) {
    return active(this, values);
  }

  /** A DELETE, which needs `where` or `allRows()` before it runs. */
  delete() {
    return deleteRows(shapeOf(this), null);
  }

  /**
   * Rust's `Delete::many_for`: the rows `cx`'s scopes hold, their condition
   * the delete's first.
   *
   * @param {unknown} cx
   */
  deleteFor(cx) {
    return deleteRows(shapeOf(this), heldOf(cx));
  }

  /**
   * A relation from this model's foreign key to the key of `target`.
   * `keys.onCondition`, given the two ends as a join names them, adds a
   * condition of its own, ANDed with the fields' equality, or ORed when
   * `keys.conditionType` is `"any"`.
   *
   * @param {unknown} target
   * @param {unknown} keys
   */
  belongsTo(target, keys) {
    return relation("belongsTo", this, target, keys);
  }

  /**
   * A relation from this model's key to at most one row of `target`.
   *
   * @param {unknown} target
   * @param {unknown} keys
   */
  hasOne(target, keys) {
    return relation("hasOne", this, target, keys);
  }

  /**
   * A relation from this model's key to any number of rows of `target`.
   *
   * @param {unknown} target
   * @param {unknown} keys
   */
  hasMany(target, keys) {
    return relation("hasMany", this, target, keys);
  }

  /**
   * The path from this model through a junction, as a Rust `Related`
   * implementation with a `via` declares it: `options.via` from this model
   * to the junction, then `target` from the junction to the far end.
   *
   * @param {unknown} target
   * @param {unknown} options
   */
  related(target, options) {
    return related(this, target, options);
  }

  /**
   * A chain of relations from this model, each starting where the one
   * before it ends, as a Rust `Linked` type lists them.
   *
   * @param {...unknown} relations
   */
  linked(...relations) {
    return linked(this, relations);
  }

  /** A graph rooted at this model. */
  graph() {
    return graphOf(shapeOf(this), null);
  }

  /**
   * Rust's `graph_for`: a graph under `cx`, its root's scopes in the
   * `WHERE` and each slot's and hop's in its join's `ON`.
   *
   * @param {unknown} cx
   */
  graphFor(cx) {
    return graphOf(shapeOf(this), heldOf(cx));
  }

  /** The declaration as data: the table, its keys, and each field's column. */
  describe() {
    const shape = shapeOf(this);
    return {
      schema: shape.schema,
      table: shape.name,
      alias: shape.alias,
      primaryKey: shape.primaryKey.map((field) => field.field),
      hooks: Object.keys(shape.hooks),
      uniqueKeys: shape.uniqueKeys.map((key) => ({
        name: key.name,
        fields: key.fields.map((field) => field.field),
        nullsNotDistinct: key.nullsNotDistinct,
      })),
      fields: Object.fromEntries(shape.fields.map(({ field, sql, column }) => [field, {
        column: sql,
        kind: columnKey(column),
        nullable: column.nullable,
        primaryKey: column.primaryKey,
        default: column.default,
        generated: column.generated,
        values: column.values,
      }])),
    };
  }
}

/**
 * Declare a model of the table `name`, in either the object form
 * `model(name, { columns, schema?, uniqueKeys?, ... })` or the terse form
 * `model(name, fields, options?)` where fields live at the top level, bare
 * kind strings declare columns without options, and camelCase fields map to
 * `snake_case` columns by default.
 *
 * @param {unknown} name
 * @param {unknown} declaration
 * @param {unknown} [options]
 */
export function model(name, declaration, options) {
  if (typeof name !== "string") throw new TypeError("a model's table name is a string");
  if (typeof declaration !== "object" || declaration === null || Array.isArray(declaration)) {
    throw new TypeError("a model's declaration is a fields object or { columns, schema?, uniqueKeys? }");
  }
  const terse = options !== undefined || !isObjectForm(declaration);
  /** @type {unknown} */
  let rawColumns;
  /** @type {Record<string, unknown>} */
  let rawOptions;
  if (terse) {
    rawColumns = declaration;
    if (options === undefined) {
      rawOptions = {};
    } else if (typeof options !== "object" || options === null || Array.isArray(options)) {
      throw new TypeError("a model's options are an object");
    } else {
      for (const key of Object.keys(options)) {
        if (!TERSE_MODEL_OPTIONS.has(key)) throw new TypeError(`${JSON.stringify(key)} is no model option`);
      }
      rawOptions = /** @type {Record<string, unknown>} */ (options);
    }
  } else {
    for (const key of Object.keys(declaration)) {
      if (!MODEL_OPTIONS.has(key)) throw new TypeError(`${JSON.stringify(key)} is no model option`);
    }
    rawOptions = /** @type {Record<string, unknown>} */ (declaration);
    rawColumns = rawOptions.columns;
  }
  const {
    schema = null,
    uniqueKeys = [],
    comment = null,
    renameAll = terse ? "snake_case" : null,
    hooks,
    noPersonalData = false,
    gated = false,
  } = rawOptions;
  if (schema !== null && typeof schema !== "string") throw new TypeError("a model's schema is a string");
  if (comment !== null && typeof comment !== "string") throw new TypeError("a model's comment is a string");
  if (renameAll !== null && typeof renameAll !== "string") throw new TypeError("a model's renameAll is a case style's name");
  if (typeof noPersonalData !== "boolean") throw new TypeError("a model's noPersonalData is a boolean");
  if (typeof gated !== "boolean") throw new TypeError("a model's gated is a boolean");
  const fields = fieldsOf(rawColumns, renameAll, terse);
  return new Model(
    name,
    schema,
    null,
    fields,
    uniqueKeysOf(uniqueKeys, fields),
    comment,
    hooksOf(hooks),
    noPersonalData,
    gated,
    MADE,
  );
}

const TERSE_MODEL_OPTIONS = new Set([
  "schema",
  "uniqueKeys",
  "comment",
  "renameAll",
  "hooks",
  "noPersonalData",
  "gated",
]);

const MODEL_OPTIONS = new Set([
  "columns",
  ...TERSE_MODEL_OPTIONS,
]);
