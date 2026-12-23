// @ts-check

// SQL text and its values held together inside the module, where a reader of
// raw SQL keeps a statement it runs more than once; and the run-time checks
// that stand in for Rust's compile-time `sql!` and `prql!`. A program's own
// statements stay SQL text and an array, as every terminal takes them
// (napi.raw).

import { ConstructionError } from "./errors.js";
import { native } from "./operations.js";

/**
 * SQL text and the values its placeholders bind, as a tagged template,
 * `prql()`, a `SelectorRaw`, a page of one or its count holds them.
 */
export class Held {
  /** @type {string} */
  #sql;
  /** @type {readonly unknown[]} */
  #values;
  /** @type {boolean | null} */
  #reads;

  /**
   * @param {unknown} sql
   * @param {unknown} [values]
   * @param {boolean | null} [reads]
   */
  constructor(sql, values = [], reads = null) {
    if (typeof sql !== "string") throw new TypeError("the statement is a string");
    if (!Array.isArray(values)) throw new TypeError("a statement's parameters are an array");
    if (sql.includes("\0")) throw new ConstructionError("statement text cannot contain NUL");
    this.#sql = sql;
    this.#values = Object.freeze([...values]);
    this.#reads = reads;
    /** @readonly */
    this.sql = this.#sql;
    /** @readonly */
    this.values = this.#values;
    Object.freeze(this);
  }

  /** Whether every statement in the checked text only reads (`null` when unchecked). */
  get reads() {
    return this.#reads;
  }

  /** The SQL and values running it sends. */
  inspect() {
    return Object.freeze({ sql: this.#sql, values: this.#values });
  }
}

/**
 * @typedef {{ readonly sql: string, readonly reads: boolean, readonly arity: number }} CheckedTemplate
 */

/**
 * Checked SQL templates keyed by their `TemplateStringsArray` call-site object
 * so grammar validation runs once per call site without pinning dead modules.
 *
 * @type {WeakMap<TemplateStringsArray, CheckedTemplate>}
 */
const checkedSql = new WeakMap();

/**
 * Compiled PRQL templates keyed by their `TemplateStringsArray` call-site
 * object so compilation and grammar validation run once per call site.
 *
 * @type {WeakMap<TemplateStringsArray, CheckedTemplate>}
 */
const checkedPrql = new WeakMap();

/**
 * Whether `value` is a JavaScript tagged template literal's `TemplateStringsArray`.
 *
 * @param {unknown} value
 * @returns {value is TemplateStringsArray}
 */
function isTemplateStrings(value) {
  return Array.isArray(value) &&
    Object.prototype.hasOwnProperty.call(value, "raw") &&
    Array.isArray(/** @type {{ raw?: unknown }} */ (value).raw);
}

/**
 * Look up or compile a tagged template call site in `cache`, then pair the
 * cached SQL with this evaluation's bound values.
 *
 * @param {WeakMap<TemplateStringsArray, CheckedTemplate>} cache
 * @param {(pieces: string[]) => [string, boolean]} compile
 * @param {string} kind
 * @param {TemplateStringsArray} strings
 * @param {readonly unknown[]} values
 * @returns {Held}
 */
function templateCall(cache, compile, kind, strings, values) {
  let entry = cache.get(strings);
  if (entry === undefined) {
    if (strings.length === 0) throw new TypeError(`a ${kind} template has at least one string piece`);
    const [text, reads] = compile([...strings]);
    entry = Object.freeze({ sql: text, reads, arity: strings.length - 1 });
    cache.set(strings, entry);
  }
  if (values.length !== entry.arity) {
    throw new TypeError(`a ${kind} template with ${entry.arity} interpolation(s) received ${values.length} value(s)`);
  }
  return new Held(entry.sql, values, entry.reads);
}

/**
 * Hold SQL to PostgreSQL 19's grammar:
 * - As a tagged template ``sql`SELECT … WHERE id = ${id}` ``, each `${..}`
 *   becomes the next `$n` bound parameter, checked once per call site through
 *   its `TemplateStringsArray`, and returns a branded statement every terminal
 *   accepts directly.
 * - As `sql(text)`, returns `text` unchanged after checking it, as Rust's
 *   `sql!` holds a literal while its crate compiles.
 * - As `sql(text, values)`, checks `text` and returns a branded statement
 *   holding `text` and `values`.
 * [spec:pgorm:req:bindings.sql-check+3]
 *
 * @param {TemplateStringsArray | string} first
 * @param {...unknown} rest
 * @returns {any}
 */
export function sql(first, ...rest) {
  if (isTemplateStrings(first)) {
    return templateCall(checkedSql, (pieces) => native.sqlTemplateCheck(pieces), "SQL", first, rest);
  }
  if (rest.length === 0 || (rest.length === 1 && rest[0] === undefined)) {
    return native.sqlCheck(first);
  }
  const values = rest[0];
  if (!Array.isArray(values)) throw new TypeError("a query's values are an array");
  const reads = /** @type {boolean} */ (native.sqlCheckClassified(first));
  return new Held(first, values, reads);
}

/**
 * Compile PRQL to PostgreSQL SQL held to PostgreSQL 19's grammar:
 * - As a tagged template ``prql`from users | filter id == ${id}` ``, each
 *   `${..}` becomes the next `$n` bound parameter, compiled and checked once
 *   per call site through its `TemplateStringsArray`.
 * - As `prql(text, values?)`, compiles `text` and binds `values` to its
 *   placeholders in order, as Rust's `prql!` expands.
 * [spec:pgorm:req:bindings.prql-text]
 *
 * @param {TemplateStringsArray | string} first
 * @param {...unknown} rest
 * @returns {Held}
 */
export function prql(first, ...rest) {
  if (isTemplateStrings(first)) {
    return templateCall(checkedPrql, (pieces) => native.prqlTemplateSql(pieces), "PRQL", first, rest);
  }
  const values = rest[0] ?? [];
  if (!Array.isArray(values)) throw new TypeError("a query's values are an array");
  const [text, reads] = /** @type {[string, boolean]} */ (native.prqlSql(first, values.length));
  return new Held(text, values, reads);
}
