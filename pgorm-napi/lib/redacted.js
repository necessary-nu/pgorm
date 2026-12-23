// @ts-check

// Secret values kept out of logs, console inspection and JSON serialization
// until `.expose()` is called explicitly.

import { ConstructionError } from "./errors.js";

const INSPECT = Symbol.for("nodejs.util.inspect.custom");
const DENO_INSPECT = Symbol.for("Deno.customInspect");

/** @type {Function | null} */
let decimalClass = null;

/**
 * Register `Decimal` from `values.js` without an import cycle so
 * `Redacted.equals` compares `Decimal` values by their canonical text.
 *
 * @param {Function} cls
 */
export function registerDecimal(cls) {
  decimalClass = cls;
}

/**
 * Compare two wrapped values for equality: primitives by `Object.is`, byte
 * arrays by bytes, values with `.equals()` through it, and `Decimal`s by text.
 *
 * @param {unknown} left
 * @param {unknown} right
 * @returns {boolean}
 */
function sameInner(left, right) {
  if (Object.is(left, right)) return true;
  if (left instanceof Uint8Array && right instanceof Uint8Array) {
    if (left.length !== right.length) return false;
    for (let i = 0; i < left.length; i++) {
      if (left[i] !== right[i]) return false;
    }
    return true;
  }
  if (decimalClass !== null && left instanceof decimalClass && right instanceof decimalClass) {
    return left.toString() === right.toString();
  }
  if (typeof left === "object" && left !== null && typeof Reflect.get(left, "equals") === "function") {
    return Boolean(/** @type {{ equals(other: unknown): unknown }} */ (left).equals(right));
  }
  return false;
}

/**
 * A secret value kept out of `util.inspect`, `Deno.inspect`, `toString()` and
 * `JSON.stringify` until {@link Redacted.expose} is called explicitly.
 *
 * @template T
 */
export class Redacted {
  /** @type {T} */
  #value;

  /** @param {T} value */
  constructor(value) {
    this.#value = value;
    Object.freeze(this);
  }

  /** @returns {T} */
  expose() {
    return this.#value;
  }

  /** @param {unknown} other */
  equals(other) {
    return other instanceof Redacted && sameInner(this.#value, other.#value);
  }

  toString() {
    return "<redacted>";
  }

  [INSPECT]() {
    return "<redacted>";
  }

  [DENO_INSPECT]() {
    return "<redacted>";
  }

  /** @returns {never} */
  toJSON() {
    throw new ConstructionError("a Redacted value cannot be serialized to JSON: call .expose() explicitly");
  }
}
