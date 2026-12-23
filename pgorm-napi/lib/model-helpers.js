// @ts-check

// Column shorthand factories for the terse model form: key(), varchar(),
// numeric(), nullable(), scoped() and retainFrom().
// [spec:pgorm:req:napi.personal-data-terse]

import { DataType } from "./data-type.js";
import { ConstructionError } from "./errors.js";
import { Column, column, columnOptions } from "./model-columns.js";
import { Scope } from "./scopes.js";
import { CreatedMultirange, CreatedRange, TypeName } from "./values.js";

const SERIAL = new Set(["i16", "i32", "i64"]);

/**
 * @param {unknown} value
 * @returns {value is Record<string, unknown>}
 */
function isOptionsObject(value) {
  return typeof value === "object" && value !== null && !Array.isArray(value) &&
    !(value instanceof Column) && !(value instanceof TypeName) &&
    !(value instanceof CreatedRange) && !(value instanceof CreatedMultirange);
}

/**
 * @param {unknown} options
 * @returns {Record<string, unknown>}
 */
function checkOptions(options) {
  if (typeof options !== "object" || options === null || Array.isArray(options)) {
    throw new TypeError("a column's options are an object");
  }
  return /** @type {Record<string, unknown>} */ (options);
}

/**
 * Primary-key column, defaulting to `"i32"`. Serial integer kinds enable
 * `autoIncrement` by default unless `autoIncrement` or another fill option
 * is explicitly provided.
 *
 * @param {unknown} [kind]
 * @param {unknown} [options]
 */
export function key(kind = "i32", options = {}) {
  const opts = checkOptions(options);
  if (opts.primaryKey === false) throw new ConstructionError("key() declares a primary-key column");
  const hasFill = opts.autoIncrement !== undefined || opts.generated !== undefined || opts.default !== undefined ||
    opts.defaultValue !== undefined || opts.defaultExpr !== undefined || opts.generatedStored !== undefined ||
    opts.generatedVirtual !== undefined;
  const autoIncrement = typeof kind === "string" && SERIAL.has(kind) && !hasFill;
  return column(kind, autoIncrement ? { ...opts, primaryKey: true, autoIncrement: true } : { ...opts, primaryKey: true });
}

/**
 * @param {unknown} [lengthOrOptions]
 * @param {unknown} [maybeOptions]
 */
export function varchar(lengthOrOptions, maybeOptions) {
  /** @type {number | undefined} */
  let length;
  /** @type {Record<string, unknown>} */
  let opts;
  if (lengthOrOptions === undefined) {
    opts = checkOptions(maybeOptions ?? {});
  } else if (isOptionsObject(lengthOrOptions)) {
    if (maybeOptions !== undefined) throw new TypeError("varchar(options) takes one options object");
    opts = lengthOrOptions;
  } else {
    if (typeof lengthOrOptions !== "number") throw new TypeError("varchar()'s length is a number");
    length = lengthOrOptions;
    opts = checkOptions(maybeOptions ?? {});
  }
  if (opts.columnType !== undefined) throw new ConstructionError("varchar() already sets columnType");
  return column("text", { ...opts, columnType: new DataType("varchar", length === undefined ? {} : { length }) });
}

/**
 * @param {unknown} [precisionOrOptions]
 * @param {unknown} [scaleOrOptions]
 * @param {unknown} [maybeOptions]
 */
export function numeric(precisionOrOptions, scaleOrOptions, maybeOptions) {
  /** @type {number | undefined} */
  let precision;
  /** @type {number | undefined} */
  let scale;
  /** @type {Record<string, unknown>} */
  let opts;
  if (precisionOrOptions === undefined) {
    if (scaleOrOptions !== undefined || maybeOptions !== undefined) {
      throw new TypeError("numeric() takes (precision?, scale?, options?)");
    }
    opts = {};
  } else if (isOptionsObject(precisionOrOptions)) {
    if (scaleOrOptions !== undefined || maybeOptions !== undefined) {
      throw new TypeError("numeric(options) takes one options object");
    }
    opts = precisionOrOptions;
  } else {
    if (typeof precisionOrOptions !== "number") throw new TypeError("numeric()'s precision is a number");
    precision = precisionOrOptions;
    if (scaleOrOptions === undefined) {
      opts = checkOptions(maybeOptions ?? {});
    } else if (isOptionsObject(scaleOrOptions)) {
      if (maybeOptions !== undefined) throw new TypeError("numeric(precision, options) takes two arguments");
      opts = scaleOrOptions;
    } else {
      if (typeof scaleOrOptions !== "number") throw new TypeError("numeric()'s scale is a number");
      scale = scaleOrOptions;
      opts = checkOptions(maybeOptions ?? {});
    }
  }
  if (opts.columnType !== undefined) throw new ConstructionError("numeric() already sets columnType");
  /** @type {{ precision?: number, scale?: number }} */
  const typeOpts = {};
  if (precision !== undefined) typeOpts.precision = precision;
  if (scale !== undefined) typeOpts.scale = scale;
  return column("decimal", { ...opts, columnType: new DataType("numeric", typeOpts) });
}

/**
 * Clone an existing `Column` with additional options merged over its original
 * options, running the full `Column` validation on the result.
 *
 * @param {Column} base
 * @param {Record<string, unknown>} extra
 */
export function cloneColumn(base, extra) {
  return column(base.kind, { ...columnOptions.get(base), ...extra });
}

/**
 * @param {unknown} kindOrColumn
 * @param {unknown} [options]
 */
export function nullable(kindOrColumn, options = {}) {
  const opts = checkOptions(options);
  if (opts.nullable === false) throw new ConstructionError("nullable() makes a column nullable");
  if (kindOrColumn instanceof Column) {
    return cloneColumn(kindOrColumn, { ...opts, nullable: true });
  }
  return column(kindOrColumn, { ...opts, nullable: true });
}

/**
 * @param {unknown} scope
 * @param {unknown} [kindOrOptions]
 * @param {unknown} [maybeOptions]
 */
export function scoped(scope, kindOrOptions, maybeOptions) {
  if (!(scope instanceof Scope)) throw new TypeError('scoped() takes a scope made by scope("..")');
  /** @type {unknown} */
  let kind = "i64";
  /** @type {Record<string, unknown>} */
  let opts;
  if (kindOrOptions === undefined) {
    opts = checkOptions(maybeOptions ?? {});
  } else if (isOptionsObject(kindOrOptions)) {
    if (maybeOptions !== undefined) throw new TypeError("scoped(scope, options) takes two arguments");
    opts = kindOrOptions;
  } else {
    kind = kindOrOptions;
    opts = checkOptions(maybeOptions ?? {});
  }
  if (opts.scope !== undefined && opts.scope !== scope) {
    throw new ConstructionError("scoped() already sets the column's scope");
  }
  return column(kind, { ...opts, scope });
}

/**
 * Mark a bare column kind or an existing `Column` as the row's retention clock
 * (`retainFrom: true`), preserving every other option.
 *
 * @param {unknown} kindOrColumn
 * @param {unknown} [options]
 */
export function retainFrom(kindOrColumn, options = {}) {
  const opts = checkOptions(options);
  if (opts.retainFrom === false) throw new ConstructionError("retainFrom() marks a column as the retention clock");
  if (kindOrColumn instanceof Column) {
    return cloneColumn(kindOrColumn, { ...opts, retainFrom: true });
  }
  return column(kindOrColumn, { ...opts, retainFrom: true });
}

/**
 * Mark a bare column kind or an existing `Column` as redacted
 * (`redacted: true`), decoding non-null values to {@link Redacted}.
 *
 * @param {unknown} kindOrColumn
 * @param {unknown} [options]
 */
export function redacted(kindOrColumn, options = {}) {
  const opts = checkOptions(options);
  if (opts.redacted === false) throw new ConstructionError("redacted() marks a column as redacted");
  if (kindOrColumn instanceof Column) {
    return cloneColumn(kindOrColumn, { ...opts, redacted: true });
  }
  return column(kindOrColumn, { ...opts, redacted: true });
}

/**
 * Mark a bare column kind or an existing `Column` as immutable
 * (`immutable: true`), written on insert and refused on update or upsert.
 *
 * @param {unknown} kindOrColumn
 * @param {unknown} [options]
 */
export function immutable(kindOrColumn, options = {}) {
  const opts = checkOptions(options);
  if (opts.immutable === false) throw new ConstructionError("immutable() marks a column as immutable");
  if (kindOrColumn instanceof Column) {
    return cloneColumn(kindOrColumn, { ...opts, immutable: true });
  }
  return column(kindOrColumn, { ...opts, immutable: true });
}
