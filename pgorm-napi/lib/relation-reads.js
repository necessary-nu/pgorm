// @ts-check

// Reading along a relation: the tables a find joins back, each held to the
// scopes its context holds of it, the narrowing of a find to one row's key,
// and a load's one read of the far end for every row's key, its rows
// bucketed back by key. Held apart from the classes declaring relations,
// whose finds and loads build on it.
// [spec:pgorm:req:bindings.relations+3]

import { Condition } from "./conditions.js";
import { ConstructionError, DecodeError } from "./errors.js";
import { any, col, literal, tuple } from "./expressions.js";
import { columnValue } from "./model-columns.js";
import { decodeAll } from "./model-decode.js";
import { recipeOf } from "./model-clauses.js";
import { ModelQuery, query } from "./model-queries.js";
import { heldOn, projected, qualified, sameTable } from "./model-shape.js";
import { native } from "./operations.js";
import { partsOf, relationOn } from "./relation-parts.js";
import { select } from "./select.js";
import { Decimal, Interval, Uuid } from "./values.js";

/**
 * @typedef {import("./model-shape.js").Shape} Shape
 * @typedef {import("./model-shape.js").Field} Field
 * @typedef {import("./model-queries.js").Recipe["joins"][number]} Joined
 * @typedef {import("./relations.js").Relation} Relation
 */

/**
 * The name a load joins its starting model back under, pgorm's loader's for
 * the input entity; a find joins it under its own name unless that is taken.
 */
const SOURCE = "pgorm_loader_src";
const LATERAL = "pgorm_lateral";
const LOAD_OPTIONS = new Set(["query", "signal", "limitPerParent", "offsetPerParent"]);

/**
 * The values of `fields` in `row`, or null when one of them is null.
 *
 * @param {readonly Field[]} fields
 * @param {unknown} row
 * @returns {unknown[] | null}
 */
export function keyValues(fields, row) {
  if (typeof row !== "object" || row === null) throw new TypeError("a relation reads a record of the model it starts at");
  const values = fields.map((field) => {
    if (!Object.hasOwn(row, field.field)) throw new ConstructionError(`the record has no ${field.field}`);
    return /** @type {Record<string, unknown>} */ (row)[field.field];
  });
  return values.some((value) => value === null) ? null : values;
}

/**
 * A key as text two equal keys share: integers whatever their JavaScript
 * type, and the module's values and Temporal's by their text.
 *
 * @param {readonly unknown[]} key
 */
export function keyText(key) {
  return JSON.stringify(key.map((value) => {
    if (typeof value === "bigint" || typeof value === "number") return `n:${value}`;
    if (typeof value === "string") return `s:${value}`;
    if (value instanceof Uint8Array) return `b:${Array.from(value, (byte) => byte.toString(16).padStart(2, "0")).join("")}`;
    if (value instanceof Decimal || value instanceof Uuid || value instanceof Interval) return `v:${value}`;
    return `o:${String(value)}`;
  }));
}

/**
 * `qualifier`, or `SOURCE` where a table the read has answers to it.
 *
 * @param {string} qualifier
 * @param {Set<string>} taken
 */
export function free(qualifier, taken) {
  if (!taken.has(qualifier)) return qualifier;
  if (taken.has(SOURCE)) throw new ConstructionError(`the read already has a table called ${JSON.stringify(SOURCE)}`);
  return SOURCE;
}

// [spec:pgorm:req:napi.scopes]
/**
 * `join` held to its table's scopes as `held` holds them, ANDed into its
 * `ON`: refused where its table is scoped and `held` is `null`.
 *
 * @param {import("./model-shape.js").Held} held
 * @param {Joined} join
 * @returns {Joined}
 */
export function scoped(held, join) {
  const condition = heldOn(join.shape, held, join.qualifier);
  return condition === null ? join : { ...join, on: Condition.all(join.on, condition) };
}

/**
 * The relation's starting table joined under `left` from the table
 * answering to `right`, its far end: the relation walked backwards, its
 * condition written in the roles it was declared with.
 *
 * @param {Relation} relation
 * @param {string} left
 * @param {string} right
 * @param {"inner" | "left"} kind
 * @returns {Joined}
 */
export function back(relation, left, right, kind) {
  const { from } = partsOf(relation);
  const table = left === from.qualifier ? from.table : from.table.as(left);
  return { table, on: relationOn(relation, left, right), kind, shape: from, qualifier: left };
}

/**
 * The fields a find joining its starting model keys the row by: the model's
 * primary key, as pgorm keys a model, or where it declares none, the fields
 * its path starts from.
 *
 * @param {Shape} shape
 * @param {readonly Field[]} fields
 */
export function startKey(shape, fields) {
  return shape.primaryKey.length > 0 ? shape.primaryKey : fields;
}

/**
 * `found` narrowed to the rows whose `fields` of `shape`, answering to
 * `qualifier`, are `row`'s: none when one of the row's is null.
 *
 * @param {ModelQuery} found
 * @param {Shape} shape
 * @param {string} qualifier
 * @param {readonly Field[]} fields
 * @param {unknown} row
 */
export function keyed(found, shape, qualifier, fields, row) {
  const values = keyValues(fields, row);
  if (values === null) return found.where(Condition.any());
  return found.where(Condition.all(...fields.map((field, index) => qualified(field, qualifier).eq(values[index]))));
}

/**
 * `fields`, answering to `qualifier`, among `keys`: an IN list of one
 * column, or of a row of the key's columns.
 *
 * @param {readonly Field[]} fields
 * @param {string} qualifier
 * @param {unknown[][]} keys
 */
function among(fields, qualifier, keys) {
  const columns = fields.map((field) => qualified(field, qualifier));
  const bound = keys.map((key) => key.map((value, index) => {
    const field = /** @type {Field} */ (fields[index]);
    return columnValue(field.column, field.field, value);
  }));
  if (columns.length === 1) return /** @type {import("./model-columns.js").ModelColumn} */ (columns[0]).isIn(bound.map((key) => key[0]));
  return tuple(...columns).isIn(bound.map((key) => tuple(...key)));
}

/**
 * The one read a load runs, as pgorm's loader builds it: the far end's query
 * re-rooted, each hop walked backwards from it, and the model the path starts
 * at joined back under `SOURCE` as the one required source, whose key fields
 * carry each row's key out of the join.
 *
 * @param {import("./model-queries.js").Recipe} recipe
 * @param {Relation} first
 * @param {readonly Relation[]} hops
 * @param {unknown[][]} keys
 */
export function loader(recipe, first, hops, keys) {
  const root = recipe.shape;
  const joins = [...recipe.joins];
  const taken = new Set([root.qualifier, ...joins.map((join) => join.qualifier)]);
  let right = root.qualifier;
  for (const relation of [...hops].reverse()) {
    let left = partsOf(relation).from.qualifier;
    if (taken.has(left)) left = "pgorm_loader_via";
    joins.push(back(relation, left, right, "left"));
    taken.add(left);
    right = left;
  }
  if (taken.has(SOURCE)) throw new ConstructionError(`a loaded query cannot read a table called ${JSON.stringify(SOURCE)}`);
  joins.push(back(first, SOURCE, right, "inner"));
  const { fromFields } = partsOf(first);
  const targetNames = recipe.fields.map((field) => native.modelResultName("s0_", field.sql));
  const sourceNames = fromFields.map((field) => native.modelResultName("s1_", field.sql));
  let statement = select(
    ...recipe.fields.map((field, index) => projected(field, qualified(field, root.qualifier), /** @type {string} */ (targetNames[index]))),
    ...fromFields.map((field, index) => projected(field, qualified(field, SOURCE), /** @type {string} */ (sourceNames[index]))),
  ).from(root.table);
  for (const join of joins) statement = statement.join(join.table, join.on, { kind: join.kind });
  for (const where of [...recipe.wheres, among(fromFields, SOURCE, keys)]) statement = statement.where(where);
  if (recipe.orders.length > 0) statement = statement.orderBy(...recipe.orders);
  if (recipe.limit !== null) statement = statement.limit(recipe.limit);
  if (recipe.offset !== null) statement = statement.offset(recipe.offset);
  return {
    statement,
    sources: [
      { fields: recipe.fields, names: targetNames, optional: false },
      { fields: fromFields, names: sourceNames, optional: false },
    ],
  };
}

/**
 * Correlated PostgreSQL `INNER JOIN LATERAL` loader statement for per-parent
 * `limitPerParent` / `offsetPerParent` slicing.
 * [spec:pgorm:req:n-plus-one.per-parent-limit.bindings]
 *
 * @param {import("./model-queries.js").Recipe} recipe
 * @param {Relation} first
 * @param {readonly Relation[]} hops
 * @param {unknown[][]} keys
 * @param {number | null} limit
 * @param {number | null} offset
 */
export function lateralLoader(recipe, first, hops, keys, limit, offset) {
  const root = recipe.shape;
  const joins = [...recipe.joins];
  const taken = new Set([root.qualifier, ...joins.map((join) => join.qualifier)]);
  let right = root.qualifier;
  for (const relation of [...hops].reverse()) {
    let left = partsOf(relation).from.qualifier;
    if (taken.has(left)) left = "pgorm_loader_via";
    joins.push(scoped(recipe.held, back(relation, left, right, "inner")));
    taken.add(left);
    right = left;
  }
  if (taken.has(SOURCE)) throw new ConstructionError(`a loaded query cannot read a table called ${JSON.stringify(SOURCE)}`);
  if (taken.has(LATERAL)) throw new ConstructionError(`a loaded query cannot read a table called ${JSON.stringify(LATERAL)}`);

  const { from, fromFields } = partsOf(first);
  const targetNames = recipe.fields.map((field) => native.modelResultName("s0_", field.sql));
  const sourceNames = fromFields.map((field) => native.modelResultName("s1_", field.sql));

  let lateralSub = select(
    ...recipe.fields.map((field, index) => projected(field, qualified(field, root.qualifier), /** @type {string} */ (targetNames[index]))),
  ).from(root.table);
  for (const join of joins) lateralSub = lateralSub.join(join.table, join.on, { kind: join.kind });
  for (const where of [...recipe.wheres, relationOn(first, SOURCE, right)]) {
    lateralSub = lateralSub.where(where);
  }
  if (recipe.orders.length > 0) lateralSub = lateralSub.orderBy(...recipe.orders);
  if (limit !== null) lateralSub = lateralSub.limit(limit);
  if (offset !== null) lateralSub = lateralSub.offset(offset);

  const distinctCols = fromFields.map((field) => qualified(field, from.qualifier));
  const srcSub = select()
    .distinctOn(...distinctCols)
    .from(from.table)
    .where(among(fromFields, from.qualifier, keys));

  const outer = select(
    ...targetNames.map((name) => col(name, { table: LATERAL }).as(name)),
    ...fromFields.map((field, index) => projected(field, qualified(field, SOURCE), /** @type {string} */ (sourceNames[index]))),
  )
    .from(srcSub.as(SOURCE))
    .join(lateralSub.as(LATERAL), literal(true), { kind: "inner", lateral: true });

  return {
    statement: outer,
    sources: [
      { fields: recipe.fields, names: targetNames, optional: false },
      { fields: fromFields, names: sourceNames, optional: false },
    ],
  };
}

/**
 * Parse and validate `LoadOptions` including `limitPerParent` and `offsetPerParent`.
 *
 * @param {unknown} options
 * @param {boolean} hasWholeBatchSlice
 * @param {boolean} isToMany
 */
function parseLoadOptions(options, hasWholeBatchSlice, isToMany) {
  if (options !== undefined && (typeof options !== "object" || options === null || Array.isArray(options))) {
    throw new TypeError("load options must be an object");
  }
  const opts = /** @type {{ query?: unknown, signal?: AbortSignal, limitPerParent?: unknown, offsetPerParent?: unknown }} */ (options ?? {});
  for (const key of Object.keys(opts)) {
    if (!LOAD_OPTIONS.has(key)) throw new TypeError(`${JSON.stringify(key)} is no load option`);
  }
  const [perLimit, perOffset] = /** @type {[number | null, number | null]} */ (
    native.modelValidatePerParent(opts.limitPerParent, opts.offsetPerParent, hasWholeBatchSlice, isToMany)
  );
  /** @type {{ signal?: AbortSignal }} */
  const operation = {};
  if (opts.signal !== undefined) operation.signal = opts.signal;
  return { perLimit, perOffset, operation };
}

/**
 * @param {unknown} db
 * @param {readonly unknown[]} rows
 * @param {Relation} first
 * @param {readonly Relation[]} hops
 * @param {{ query?: unknown, signal?: AbortSignal, limitPerParent?: number | null, offsetPerParent?: number | null } | undefined} options
 * @param {boolean} many
 */
export async function load(db, rows, first, hops, options, many) {
  if (!Array.isArray(rows)) throw new TypeError("load takes an array of records");
  if (options !== undefined && (typeof options !== "object" || options === null || Array.isArray(options))) {
    throw new TypeError("load options must be an object");
  }
  const given = options?.query;
  const far = partsOf(/** @type {Relation} */ (hops.at(-1) ?? first)).to;
  let found;
  if (given === undefined) {
    found = query(far, far.fields, null);
  } else if (!(given instanceof ModelQuery)) {
    throw new TypeError("load's query is a query of the far end's model");
  } else {
    found = given;
    const shape = recipeOf(found).shape;
    if (!sameTable(shape, far)) throw new ConstructionError(`load reads ${far.name}, and the query reads ${shape.name}`);
  }
  const recipe = recipeOf(found);
  const { perLimit, perOffset, operation } = parseLoadOptions(
    options,
    recipe.limit !== null || recipe.offset !== null,
    many,
  );
  const { fromFields } = partsOf(first);
  const keys = rows.map((row) => keyValues(fromFields, row));
  if (perLimit === 0) return keys.map(() => []);
  /** @type {Map<string, unknown[]>} */
  const wanted = new Map();
  for (const key of keys) if (key !== null) wanted.set(keyText(key), key);
  /** @type {Map<string, Record<string, unknown>[]>} */
  const buckets = new Map([...wanted.keys()].map((text) => [text, []]));
  if (wanted.size > 0) {
    const { statement, sources } = (perLimit !== null || perOffset !== null)
      ? lateralLoader(recipe, first, hops, [...wanted.values()], perLimit, perOffset)
      : loader(recipe, first, hops, [...wanted.values()]);
    for (const [target, source] of await decodeAll(db, statement, sources, operation)) {
      const text = keyText(fromFields.map((field) => source[field.field]));
      const bucket = buckets.get(text);
      if (bucket === undefined) {
        throw new DecodeError(`a loaded row's key ${text}, read back from ${fromFields.map((field) => field.field).join(", ")}, equals none of the rows' keys`);
      }
      bucket.push(target);
    }
  }
  if (many) return keys.map((key) => key === null ? [] : [.../** @type {Record<string, unknown>[]} */ (buckets.get(keyText(key)))]);
  return keys.map((key) => key === null ? null : single(/** @type {Record<string, unknown>[]} */ (buckets.get(keyText(key))), key, far));
}

/**
 * The one row a key of a relation to one row reached: repeats of one row,
 * which joining the starting model back makes, collapse, counted by the far
 * end's primary key where the query reads it.
 *
 * @param {Record<string, unknown>[]} bucket
 * @param {unknown[]} key
 * @param {Shape} far
 */
export function single(bucket, key, far) {
  /** @type {Map<string, Record<string, unknown>>} */
  const distinct = new Map();
  for (const record of bucket) {
    const fields = far.primaryKey.length > 0 && far.primaryKey.every((field) => Object.hasOwn(record, field.field))
      ? far.primaryKey.map((field) => field.field)
      : Object.keys(record);
    const text = keyText(fields.map((field) => record[field]));
    if (!distinct.has(text)) distinct.set(text, record);
  }
  if (distinct.size > 1) throw new DecodeError(`${distinct.size} ${far.name} rows have the key ${keyText(key)}, where one is`);
  return distinct.values().next().value ?? null;
}

/**
 * Normalize one key entry for `findByIds` into an array of primary-key values.
 *
 * @param {Shape} shape
 * @param {unknown} raw
 * @returns {unknown[]}
 */
function normalizeId(shape, raw) {
  const pk = shape.primaryKey;
  if (pk.length === 1) {
    const field = /** @type {Field} */ (pk[0]);
    let value = raw;
    if (
      typeof raw === "object" && raw !== null && !Array.isArray(raw) &&
      !(raw instanceof Uint8Array) && !(raw instanceof Decimal) &&
      !(raw instanceof Uuid) && !(raw instanceof Interval) &&
      Object.getPrototypeOf(raw) === Object.prototype
    ) {
      const obj = /** @type {Record<string, unknown>} */ (raw);
      const keys = Object.keys(obj);
      if (keys.length !== 1 || keys[0] !== field.field) {
        throw new ConstructionError("findByIds key object requires every declared primary-key field and no others");
      }
      value = obj[field.field];
    }
    if (value === null || value === undefined) {
      throw new ConstructionError(`primary key field ${JSON.stringify(field.field)} cannot be null or undefined`);
    }
    columnValue(field.column, field.field, value);
    return [value];
  }

  /** @type {unknown[]} */
  let values;
  if (Array.isArray(raw)) {
    if (raw.length !== pk.length) {
      throw new ConstructionError(`composite primary key expects ${pk.length} values, got ${raw.length}`);
    }
    values = raw;
  } else if (typeof raw === "object" && raw !== null) {
    const obj = /** @type {Record<string, unknown>} */ (raw);
    const keys = Object.keys(obj);
    if (keys.length !== pk.length || !pk.every((field) => Object.hasOwn(obj, field.field))) {
      throw new ConstructionError("findByIds key object requires every declared primary-key field and no others");
    }
    values = pk.map((field) => obj[field.field]);
  } else {
    throw new TypeError("composite primary key lookup requires an object or array of key values");
  }
  values.forEach((value, index) => {
    const field = /** @type {Field} */ (pk[index]);
    if (value === null || value === undefined) {
      throw new ConstructionError(`primary key field ${JSON.stringify(field.field)} cannot be null or undefined`);
    }
    columnValue(field.column, field.field, value);
  });
  return values;
}

/**
 * Batched primary-key lookup supporting unary/composite keys, empty-input
 * short-circuit, scope enforcement, and optional input alignment.
 * [spec:pgorm:req:n-plus-one.batch-primitives.bindings]
 *
 * @param {Shape} shape
 * @param {import("./model-shape.js").Held} held
 * @param {unknown} db
 * @param {readonly unknown[]} ids
 * @param {{ aligned?: boolean, signal?: AbortSignal } | undefined} options
 */
export async function findByIds(shape, held, db, ids, options) {
  if (!Array.isArray(ids)) throw new TypeError("findByIds takes an array of keys");
  if (options !== undefined && (typeof options !== "object" || options === null || Array.isArray(options))) {
    throw new TypeError("findByIds options must be an object");
  }
  let aligned = false;
  /** @type {{ signal?: AbortSignal }} */
  const operation = {};
  if (options !== undefined) {
    for (const key of Object.keys(options)) {
      if (key !== "aligned" && key !== "signal") {
        throw new TypeError(`${JSON.stringify(key)} is no findByIds option`);
      }
    }
    if (options.aligned !== undefined) {
      if (typeof options.aligned !== "boolean") throw new TypeError("aligned must be a boolean");
      aligned = options.aligned;
    }
    if (options.signal !== undefined) operation.signal = options.signal;
  }
  const pk = shape.primaryKey;
  if (pk.length === 0) throw new ConstructionError("model has no declared primary key");

  // Enforce scopes before short-circuiting empty inputs.
  const baseQuery = query(shape, shape.fields, held);
  const normalized = ids.map((item) => normalizeId(shape, item));
  if (normalized.length === 0) return [];

  /** @type {Map<string, unknown[]>} */
  const uniqueMap = new Map();
  for (const key of normalized) {
    const text = keyText(key);
    if (!uniqueMap.has(text)) uniqueMap.set(text, key);
  }
  const uniqueKeys = [...uniqueMap.values()];

  let predicate;
  if (pk.length === 1) {
    const field = /** @type {Field} */ (pk[0]);
    const col = qualified(field, shape.qualifier);
    const values = uniqueKeys.map((k) => k[0]);
    if (!field.column.array) {
      try {
        predicate = col.eq(any(values));
      } catch {
        predicate = col.isIn(values);
      }
    } else {
      predicate = col.isIn(values);
    }
  } else {
    const columns = pk.map((field) => qualified(field, shape.qualifier));
    const boundRows = uniqueKeys.map((key) =>
      tuple(...key.map((value, idx) => {
        const field = /** @type {Field} */ (pk[idx]);
        return columnValue(field.column, field.field, value);
      }))
    );
    predicate = tuple(...columns).isIn(boundRows);
  }

  const rows = await baseQuery.where(predicate).all(db, operation);
  if (!aligned) return rows;
  /** @type {Map<string, Record<string, unknown>>} */
  const byKey = new Map();
  for (const row of rows) {
    const record = /** @type {Record<string, unknown>} */ (row);
    byKey.set(keyText(pk.map((field) => record[field.field])), record);
  }
  return normalized.map((key) => byKey.get(keyText(key)) ?? null);
}

/**
 * Batched `load_linked` walking `relations` backwards under `r0`, `r1`, ...
 * aliases with intermediate-hop scope enforcement and optional correlated
 * `JOIN LATERAL` per-parent slicing.
 * [spec:pgorm:req:n-plus-one.batch-primitives.bindings]
 * [spec:pgorm:req:n-plus-one.per-parent-limit.bindings]
 *
 * @param {unknown} db
 * @param {readonly unknown[]} rows
 * @param {readonly Relation[]} relations
 * @param {{ query?: unknown, signal?: AbortSignal, limitPerParent?: number | null, offsetPerParent?: number | null } | undefined} options
 */
export async function loadLinked(db, rows, relations, options) {
  if (!Array.isArray(rows)) throw new TypeError("load takes an array of records");
  if (options !== undefined && (typeof options !== "object" || options === null || Array.isArray(options))) {
    throw new TypeError("load options must be an object");
  }
  const given = options?.query;
  const far = partsOf(/** @type {Relation} */ (relations.at(-1))).to;
  let found;
  if (given === undefined) {
    found = query(far, far.fields, null);
  } else if (!(given instanceof ModelQuery)) {
    throw new TypeError("load's query is a query of the far end's model");
  } else {
    found = given;
    const shape = recipeOf(found).shape;
    if (!sameTable(shape, far)) throw new ConstructionError(`load reads ${far.name}, and the query reads ${shape.name}`);
  }

  const recipe = recipeOf(found);
  const { perLimit, perOffset, operation } = parseLoadOptions(
    options,
    recipe.limit !== null || recipe.offset !== null,
    true,
  );
  const firstRel = /** @type {Relation} */ (relations[0]);
  const first = partsOf(firstRel);
  const startFields = startKey(first.from, first.fromFields);
  const keys = rows.map((row) => keyValues(startFields, row));

  // Build hop joins and enforce intermediate-hop scopes before short-circuiting.
  const root = recipe.shape;
  const joins = [...recipe.joins];
  const taken = new Set([root.qualifier, ...joins.map((join) => join.qualifier)]);
  let right = root.qualifier;
  const lastIndex = relations.length - 1;
  /** @type {string[]} */
  const aliases = native.modelLinkedHopAliases(relations.length);
  const lastAlias = /** @type {string} */ (aliases[lastIndex]);
  const isLateral = perLimit !== null || perOffset !== null;
  [...relations].reverse().forEach((relation, index) => {
    const left = /** @type {string} */ (aliases[index]);
    if (taken.has(left)) {
      throw new ConstructionError(`a loaded query cannot already read a table called ${JSON.stringify(left)}`);
    }
    if (index < lastIndex) {
      joins.push(scoped(recipe.held, back(relation, left, right, "inner")));
      taken.add(left);
      right = left;
    } else if (!isLateral) {
      joins.push(back(relation, left, right, "inner"));
      taken.add(left);
    }
  });

  if (perLimit === 0) return keys.map(() => []);

  /** @type {Map<string, unknown[]>} */
  const wanted = new Map();
  for (const key of keys) if (key !== null) wanted.set(keyText(key), key);
  /** @type {Map<string, Record<string, unknown>[]>} */
  const buckets = new Map([...wanted.keys()].map((text) => [text, []]));

  if (wanted.size > 0) {
    const targetNames = recipe.fields.map((field) => native.modelResultName("s0_", field.sql));
    const sourceNames = startFields.map((field) => native.modelResultName("s1_", field.sql));
    let statement;
    if (isLateral) {
      if (taken.has(LATERAL)) {
        throw new ConstructionError(`a loaded query cannot read a table called ${JSON.stringify(LATERAL)}`);
      }
      let lateralSub = select(
        ...recipe.fields.map((field, index) => projected(field, qualified(field, root.qualifier), /** @type {string} */ (targetNames[index]))),
      ).from(root.table);
      for (const join of joins) lateralSub = lateralSub.join(join.table, join.on, { kind: join.kind });
      for (const where of [...recipe.wheres, relationOn(firstRel, lastAlias, right)]) {
        lateralSub = lateralSub.where(where);
      }
      if (recipe.orders.length > 0) lateralSub = lateralSub.orderBy(...recipe.orders);
      if (perLimit !== null) lateralSub = lateralSub.limit(perLimit);
      if (perOffset !== null) lateralSub = lateralSub.offset(perOffset);

      const distinctCols = startFields.map((field) => qualified(field, first.from.qualifier));
      const srcSub = select()
        .distinctOn(...distinctCols)
        .from(first.from.table)
        .where(among(startFields, first.from.qualifier, [...wanted.values()]));

      statement = select(
        ...targetNames.map((name) => col(name, { table: LATERAL }).as(name)),
        ...startFields.map((field, index) => projected(field, qualified(field, lastAlias), /** @type {string} */ (sourceNames[index]))),
      )
        .from(srcSub.as(lastAlias))
        .join(lateralSub.as(LATERAL), literal(true), { kind: "inner", lateral: true });
    } else {
      statement = select(
        ...recipe.fields.map((field, index) => projected(field, qualified(field, root.qualifier), /** @type {string} */ (targetNames[index]))),
        ...startFields.map((field, index) => projected(field, qualified(field, lastAlias), /** @type {string} */ (sourceNames[index]))),
      ).from(root.table);
      for (const join of joins) statement = statement.join(join.table, join.on, { kind: join.kind });
      for (const where of [...recipe.wheres, among(startFields, lastAlias, [...wanted.values()])]) {
        statement = statement.where(where);
      }
      if (recipe.orders.length > 0) statement = statement.orderBy(...recipe.orders);
      if (recipe.limit !== null) statement = statement.limit(recipe.limit);
      if (recipe.offset !== null) statement = statement.offset(recipe.offset);
    }
    const sources = [
      { fields: recipe.fields, names: targetNames, optional: false },
      { fields: startFields, names: sourceNames, optional: false },
    ];
    for (const [target, source] of await decodeAll(db, statement, sources, operation)) {
      const text = keyText(startFields.map((field) => source[field.field]));
      const bucket = buckets.get(text);
      if (bucket === undefined) {
        throw new DecodeError(`a loaded row's key ${text}, read back from ${startFields.map((field) => field.field).join(", ")}, equals none of the rows' keys`);
      }
      bucket.push(target);
    }
  }

  return keys.map((key) => key === null ? [] : [.../** @type {Record<string, unknown>[]} */ (buckets.get(keyText(key)))]);
}

/**
 * Validate `attr` for `attach(...)` before running any query.
 *
 * @param {unknown} attr
 * @returns {string}
 */
export function validateAttachAttr(attr) {
  if (typeof attr !== "string") throw new TypeError("attach attribute name must be a string");
  return native.modelValidateAttachAttr(attr);
}

/**
 * Shallow-copy each row in `rows` with `[attr]: loaded[i]`, never mutating inputs.
 *
 * @param {readonly unknown[]} rows
 * @param {readonly unknown[]} loaded
 * @param {string} attr
 * @returns {Record<string, unknown>[]}
 */
export function attachLoaded(rows, loaded, attr) {
  return rows.map((row, index) => ({
    .../** @type {Record<string, unknown>} */ (row),
    [attr]: loaded[index],
  }));
}
