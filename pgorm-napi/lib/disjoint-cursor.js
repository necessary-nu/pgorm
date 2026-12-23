// @ts-check

// A keyset cursor over a disjoint read, as pgorm's `Cursor` pages one.

import { arg, TRUSTED } from "./builder.js";
import { ConstructionError } from "./errors.js";
import { native } from "./operations.js";
import { Select } from "./select.js";

/** PostgreSQL reads LIMIT and OFFSET as bigint; a number holds this many exactly. */
const ROWS_MAX = Number.MAX_SAFE_INTEGER;

/**
 * @param {unknown} value
 * @param {string} what
 */
export function rows(value, what) {
  if (typeof value !== "number" || !Number.isInteger(value)) throw new TypeError(`${what} is an integer`);
  if (value < 0 || value > ROWS_MAX) throw new ConstructionError(`${what} is a non-negative safe integer`);
  return value;
}

/**
 * @typedef {object} Position
 * @property {readonly string[]} fields
 * @property {string[]} columns
 * @property {unknown[] | null} after
 * @property {unknown[] | null} before
 * @property {[boolean, number] | null} window
 * @property {boolean} descending
 */

/**
 * @typedef {object} CursorHooks
 * @property {symbol} token
 * @property {(owner: any) => unknown} handleOf
 * @property {(owner: any) => any} viewOf
 * @property {(owner: any, select: Select, terminal: "all" | "one" | "write") => import("./index.d.ts").Compiled} inspectOf
 * @property {(owner: any, db: unknown, select: Select, terminal: "all" | "one" | "write", options: unknown) => Promise<any[]>} runOn
 */

/**
 * A keyset cursor over a disjoint read, as pgorm's `Cursor` pages one:
 * ordered by base fields, each base row one row of the read, so the order
 * fields are the whole keyset. Every method returns a new cursor.
 */
export class DisjointCursor {
  /** @type {any} */
  #owner;
  /** @type {Select} */
  #select;
  /** @type {Position} */
  #position;
  /** @type {CursorHooks} */
  #hooks;

  /**
   * @param {any} owner
   * @param {Select} select
   * @param {Position} position
   * @param {CursorHooks} hooks
   * @param {symbol} token
   */
  constructor(owner, select, position, hooks, token) {
    if (!hooks || token !== hooks.token) throw new TypeError("a DisjointCursor comes from a disjoint read's cursor()");
    this.#owner = owner;
    this.#select = select;
    this.#position = position;
    this.#hooks = hooks;
    Object.freeze(this);
  }

  /** @param {Partial<Position>} change */
  #with(change) {
    return new DisjointCursor(this.#owner, this.#select, Object.freeze({ ...this.#position, ...change }), this.#hooks, this.#hooks.token);
  }

  /** @param {unknown[]} values */
  #boundary(values) {
    const { fields } = this.#position;
    if (values.length !== fields.length) {
      throw new ConstructionError(`a cursor boundary of ${values.length} values does not match ${fields.length} order field(s)`);
    }
    return this.#hooks.viewOf(this.#owner).boundary(/** @type {readonly string[]} */ (fields), values);
  }

  /** @param {...unknown} values */
  after(...values) {
    return this.#with({ after: this.#boundary(values) });
  }

  /** @param {...unknown} values */
  before(...values) {
    return this.#with({ before: this.#boundary(values) });
  }

  /** @param {unknown} count */
  first(count) {
    return this.#with({ window: [false, rows(count, "a window's rows")] });
  }

  /** @param {unknown} count */
  last(count) {
    return this.#with({ window: [true, rows(count, "a window's rows")] });
  }

  asc() {
    return this.#with({ descending: false });
  }

  desc() {
    return this.#with({ descending: true });
  }

  /** @returns {[Select, boolean]} */
  #statement() {
    const { columns, after, before, window, descending } = this.#position;
    const [select, reversed] = native.disjointCursor(
      this.#hooks.handleOf(this.#owner),
      arg(this.#select),
      columns,
      after,
      before,
      window,
      descending,
    );
    return [new Select(select, TRUSTED), reversed];
  }

  /** @returns {import("./index.d.ts").Compiled} */
  inspect() {
    return this.#hooks.inspectOf(this.#owner, this.#statement()[0], "all");
  }

  /**
   * The window's rows in the cursor's order: a `last` window is read
   * backwards and returned forwards.
   *
   * @param {unknown} db
   * @param {{ signal?: AbortSignal }} [options]
   */
  async all(db, options) {
    const [select, reversed] = this.#statement();
    const found = await this.#hooks.runOn(this.#owner, db, select, "all", options);
    return reversed ? found.reverse() : found;
  }
}
