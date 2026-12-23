// @ts-check

// How the addon builds a statement's result a column at a time
// (`src/rows.rs`): each column's array made from blocks of its values, and
// the values that crossed in the form they are built from built in one loop
// per column.
// [spec:pgorm:req:napi.values+2]
// [spec:pgorm:req:napi.records]

import { Decimal, Interval, revive, TRUSTED, Uuid } from "./values.js";

/**
 * `values` as an array when `array` is null, or appended to `array`: how the
 * addon makes a result's column, a block of values per call.
 *
 * @param {unknown[] | null} array
 * @param {...unknown} values
 */
export function gather(array, ...values) {
  if (array === null) return values;
  for (const value of values) array.push(value);
  return array;
}

/**
 * Build one column's JavaScript values from the column-oriented transfer form
 * `src/rows.rs` produced for `built`.
 *
 * @param {any} raw
 * @param {string} built
 * @returns {unknown[]}
 */
function finishColumn(raw, built) {
  if (built === "") return raw;
  if (built === "json" || built === "json-wide") {
    const parse = built === "json"
      ? (/** @type {string} */ text) => JSON.parse(text)
      : (/** @type {string} */ text) => JSON.parse(text, /** @type {any} */ (revive));
    return raw.length === 1 ? parse(raw[0]) : raw.flatMap(parse);
  }
  if (built === "date") {
    const data = /** @type {Int32Array} */ (raw);
    const out = new Array(data.length);
    for (let row = 0; row < data.length; row++) {
      const p = /** @type {number} */ (data[row]);
      out[row] = p === 0 ? null : new Temporal.PlainDate(p >> 9, (p >> 5) & 15, p & 31);
    }
    return out;
  }
  if (built === "time") {
    const data = /** @type {Int32Array} */ (raw);
    const count = data.length >> 1;
    const out = new Array(count);
    for (let row = 0; row < count; row++) {
      const base = row << 1;
      const t = /** @type {number} */ (data[base]);
      if (t < 0) {
        out[row] = null;
      } else {
        const us = /** @type {number} */ (data[base + 1]);
        out[row] = new Temporal.PlainTime(t >> 12, (t >> 6) & 63, t & 63, (us / 1000) | 0, us % 1000);
      }
    }
    return out;
  }
  if (built === "datetime") {
    const data = /** @type {Int32Array} */ (raw);
    const count = (data.length / 3) | 0;
    const out = new Array(count);
    for (let row = 0; row < count; row++) {
      const base = row * 3;
      const d = /** @type {number} */ (data[base]);
      if (d === 0) {
        out[row] = null;
      } else {
        const t = /** @type {number} */ (data[base + 1]);
        const us = /** @type {number} */ (data[base + 2]);
        out[row] = new Temporal.PlainDateTime(
          d >> 9,
          (d >> 5) & 15,
          d & 31,
          t >> 12,
          (t >> 6) & 63,
          t & 63,
          (us / 1000) | 0,
          us % 1000,
        );
      }
    }
    return out;
  }
  if (built === "interval") {
    const [parts, micros] = /** @type {[Int32Array, BigInt64Array]} */ (raw);
    const out = new Array(micros.length);
    for (let row = 0; row < micros.length; row++) {
      const base = row * 3;
      out[row] = parts[base] === 0
        ? null
        : new Interval(
          {
            months: /** @type {number} */ (parts[base + 1]),
            days: /** @type {number} */ (parts[base + 2]),
            microseconds: /** @type {bigint} */ (micros[row]),
          },
          TRUSTED,
        );
    }
    return out;
  }
  if (built === "bytes") {
    const [data, lengths] = /** @type {[Uint8Array, Int32Array]} */ (raw);
    const out = new Array(lengths.length);
    let offset = 0;
    for (let row = 0; row < lengths.length; row++) {
      const len = /** @type {number} */ (lengths[row]);
      if (len < 0) {
        out[row] = null;
      } else {
        out[row] = data.slice(offset, offset + len);
        offset += len;
      }
    }
    return out;
  }
  if (built === "array") {
    const [lengths, innerRaw, innerBuilt] = /** @type {[Int32Array, unknown, string]} */ (raw);
    const flat = finishColumn(innerRaw, innerBuilt);
    const out = new Array(lengths.length);
    let offset = 0;
    for (let row = 0; row < lengths.length; row++) {
      const len = /** @type {number} */ (lengths[row]);
      if (len < 0) {
        out[row] = null;
      } else if (len === 0) {
        out[row] = [];
      } else {
        out[row] = flat.slice(offset, offset + len);
        offset += len;
      }
    }
    return out;
  }
  const column = /** @type {any[]} */ (raw);
  for (let row = 0; row < column.length; row++) {
    const value = column[row];
    if (value === null) continue;
    column[row] = built === "decimal"
      ? new Decimal(value, TRUSTED)
      : built === "uuid"
      ? new Uuid(value, TRUSTED)
      : new Temporal.Instant(value);
  }
  return column;
}

/**
 * Build, in place, the values of each column of a result that crossed in the
 * form they are built from, as `builds` names it.
 *
 * @param {unknown[][]} columns
 * @param {string[]} builds
 */
export function finish(columns, builds) {
  for (let at = 0; at < columns.length; at++) {
    const built = /** @type {string} */ (builds[at]);
    if (built !== "") columns[at] = finishColumn(columns[at], built);
  }
}
