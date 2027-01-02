// @ts-check

// Shared base classes for read-only and writable database handles
// (`ReadOnlyQueryable` and `Queryable`), kept free of connection/model cycles.
// [spec:pgorm:req:napi.promises]

import { assertReadStatement, statementArgs } from "./builder.js";
import { notifyJob } from "./listen.js";
import { abortable, COPY, JOB, LATE, native, queryOptions, records, RUN } from "./operations.js";

/** @type {(run: (job: unknown, options: unknown) => Promise<any>, statement: unknown, model: unknown, options: unknown) => Promise<void>} */
let verifyStatement;

/**
 * @type {{
 *   copyIn: (runner: any, statement: unknown, source: unknown, options?: unknown) => Promise<number>,
 *   copyInColumns: (runner: any, statement: unknown, options?: unknown) => Promise<readonly import("./copy-columns.js").CopyColumn[]>,
 *   copyInRows: (runner: any, statement: unknown, rows?: unknown, options?: unknown) => Promise<number | import("./copy-sink.js").CopyRowSink>,
 *   copyOut: (runner: any, statement: unknown, options?: unknown) => Promise<import("./copy.js").CopyOutStream>,
 *   copyOutColumns: (runner: any, statement: unknown, options?: unknown) => Promise<readonly import("./copy-columns.js").CopyColumn[]>,
 *   copyOutRows: (runner: any, statement: unknown, options?: unknown) => Promise<import("./copy-rows.js").CopyRowStream>,
 * }}
 */
let copyOps;

/**
 * Register `raw.js`'s `verify` implementation so `queryable.js` stays acyclic.
 *
 * @param {typeof verifyStatement} fn
 */
export function registerVerify(fn) {
  verifyStatement = fn;
}

/**
 * Register `copy.js`'s COPY runners so `queryable.js` stays acyclic.
 *
 * @param {typeof copyOps} ops
 */
export function registerCopy(ops) {
  copyOps = ops;
}

/**
 * What every pool, connection and transaction (read-only or writable) runs
 * read statements and COPY TO through. A read-only subclass refuses any
 * statement not known to read before sending SQL to the server.
 */
export class ReadOnlyQueryable {
  /**
   * @param {"in" | "out" | "columns"} _direction
   * @param {unknown} _copy
   * @param {unknown} _token
   * @param {boolean} _rows
   * @returns {Promise<unknown>}
   */
  [COPY](_direction, _copy, _token, _rows) {
    return Promise.reject(new TypeError("COPY runs on a Pool, a Connection or a Transaction"));
  }

  /** @returns {Promise<void>} */
  async [LATE]() {}

  /**
   * @param {"execute" | "all" | "one" | "optional"} _terminal
   * @param {unknown} _sql
   * @param {readonly unknown[]} _params
   * @param {boolean} _tagged
   * @param {unknown} _token
   * @param {readonly [string, string][]} [_masks]
   * @returns {Promise<any>}
   */
  [RUN](_terminal, _sql, _params, _tagged, _token, _masks) {
    return Promise.reject(
      new TypeError("ReadOnlyQueryable is implemented by Pool, Connection, Transaction and their read-only counterparts"),
    );
  }

  /**
   * @param {unknown} _job
   * @param {unknown} _token
   * @returns {Promise<any>}
   */
  [JOB](_job, _token) {
    return Promise.reject(
      new TypeError("ReadOnlyQueryable is implemented by Pool, Connection, Transaction and their read-only counterparts"),
    );
  }

  /**
   * @param {"all" | "one" | "optional"} terminal
   * @param {unknown} statement
   * @param {unknown} params
   * @param {unknown} options
   * @returns {Promise<Record<string, unknown>[]>}
   */
  async #rows(terminal, statement, params, options) {
    if (!(this instanceof Queryable)) assertReadStatement(statement);
    const [sql, values, rest] = statementArgs(statement, params, options);
    const { tagged, signal } = queryOptions(rest);
    const [names, columns, , count] = await abortable(
      signal,
      (token) => this[RUN](terminal, sql, values, tagged, token),
      () => this[LATE](),
    );
    return records(names, columns, count);
  }

  /**
   * @param {unknown} statement
   * @param {unknown} [params]
   * @param {unknown} [options]
   */
  async query(statement, params, options) {
    return await this.#rows("all", statement, params, options);
  }

  /**
   * @param {unknown} statement
   * @param {unknown} [params]
   * @param {unknown} [options]
   */
  async one(statement, params, options) {
    return (await this.#rows("one", statement, params, options))[0];
  }

  /**
   * @param {unknown} statement
   * @param {unknown} [params]
   * @param {unknown} [options]
   */
  async optional(statement, params, options) {
    return (await this.#rows("optional", statement, params, options))[0] ?? null;
  }

  /**
   * @param {unknown} statement
   * @param {unknown} [options]
   * @returns {Promise<import("./copy.js").CopyOutStream>}
   */
  async copyOut(statement, options = {}) {
    return await copyOps.copyOut(this, statement, options);
  }

  /**
   * @param {unknown} statement
   * @param {unknown} [options]
   * @returns {Promise<readonly import("./copy-columns.js").CopyColumn[]>}
   */
  async copyOutColumns(statement, options = {}) {
    return await copyOps.copyOutColumns(this, statement, options);
  }

  /**
   * @param {unknown} statement
   * @param {unknown} [options]
   * @returns {Promise<import("./copy-rows.js").CopyRowStream>}
   */
  async copyOutRows(statement, options = {}) {
    return await copyOps.copyOutRows(this, statement, options);
  }

  /**
   * @param {unknown} statement
   * @param {unknown} model
   * @param {{ signal?: AbortSignal }} [options]
   * @returns {Promise<void>}
   */
  async verify(statement, model, options = {}) {
    await verifyStatement((job, rest) => {
      const { signal } = queryOptions(rest);
      return abortable(signal, (token) => this[JOB](job, token), () => this[LATE]());
    }, statement, model, options);
  }

  /**
   * Execute `operations` over a single connection or transaction via pgorm's
   * wire pipelining, returning results in submission order.
   * [spec:pgorm:req:n-plus-one.wire-pipeline.bindings]
   *
   * @param {readonly unknown[]} operations
   * @param {{ tagged?: boolean, signal?: AbortSignal }} [options]
   * @returns {Promise<unknown[]>}
   */
  async batch(operations, options = {}) {
    if (!Array.isArray(operations)) throw new TypeError("batch takes an array of operations");
    const { tagged, signal } = queryOptions(options);
    const readOnly = !(this instanceof Queryable);
    /** @type {[string, unknown, readonly unknown[]][]} */
    const entries = [];
    /** @type {(((raw: unknown) => unknown) | null)[]} */
    const decoders = [];
    for (const op of operations) {
      let statement = op;
      /** @type {unknown} */
      let params = undefined;
      /** @type {unknown} */
      let mode = "all";
      /** @type {((raw: unknown) => unknown) | null} */
      let decoder = null;
      if (Array.isArray(op)) {
        if (op.length < 1 || op.length > 3) {
          throw new TypeError("a batch tuple is [statement, params?, mode?]");
        }
        statement = op[0];
        params = op[1];
        if (op.length === 3) mode = op[2];
      } else if (
        typeof op === "object" && op !== null &&
        Object.getPrototypeOf(op) === Object.prototype
      ) {
        const spec = /** @type {Record<string, unknown>} */ (op);
        for (const key of Object.keys(spec)) {
          if (key !== "query" && key !== "sql" && key !== "params" && key !== "mode") {
            throw new TypeError(`${JSON.stringify(key)} is no batch operation option`);
          }
        }
        statement = spec.query !== undefined ? spec.query : spec.sql;
        params = spec.params;
        if (spec.mode !== undefined) mode = spec.mode;
      } else if (
        typeof op === "object" && op !== null &&
        typeof (/** @type {{ statement?: unknown }} */ (op)).statement === "object" &&
        (/** @type {{ statement?: unknown }} */ (op)).statement !== null
      ) {
        const obj = /** @type {{ statement: unknown, _batchMode?: unknown, _decodeBatch?: (v: unknown) => unknown }} */ (op);
        statement = obj.statement;
        if (typeof obj._batchMode === "string") mode = obj._batchMode;
        if (typeof obj._decodeBatch === "function") decoder = (v) => /** @type {(v: unknown) => unknown} */ (obj._decodeBatch)(v);
      }
      if (typeof mode !== "string") throw new TypeError("batch operation mode must be a string");
      if (readOnly) {
        if (mode === "execute") {
          throw new TypeError("read-only handle cannot execute write statements in batch");
        }
        assertReadStatement(statement);
      }
      const [sql, values] = statementArgs(statement, params, undefined);
      entries.push([mode, sql, values]);
      decoders.push(decoder);
    }
    const job = native.batchJob(entries, tagged);
    const raw = /** @type {[string, any][]} */ (
      await abortable(signal, (token) => this[JOB](job, token), () => this[LATE]())
    );
    return raw.map(([kind, payload], index) => {
      const decode = decoders[index];
      /** @type {unknown} */
      let value;
      if (kind === "execute") {
        value = payload;
      } else if (kind === "optional_none") {
        value = null;
      } else {
        const [names, columns, , count] = payload;
        const rows = records(names, columns, count);
        value = kind === "all" ? rows : rows[0] ?? null;
      }
      return decode ? decode(value) : value;
    });
  }
}

/**
 * What a writable pool, connection and transaction run statements through:
 * bound SQL (reads and writes), COPY IN/OUT, `batchExecute` and `notify`.
 */
export class Queryable extends ReadOnlyQueryable {
  /**
   * @param {unknown} statement
   * @param {unknown} [params]
   * @param {unknown} [options]
   * @returns {Promise<number>}
   */
  async execute(statement, params, options) {
    const [sql, values, rest] = statementArgs(statement, params, options);
    const { signal } = queryOptions(rest);
    return await abortable(signal, (token) => this[RUN]("execute", sql, values, false, token), () => this[LATE]());
  }

  /**
   * [spec:pgorm:req:bindings.batch-execute+1]
   *
   * @param {string} script
   * @param {{ signal?: AbortSignal }} [options]
   * @returns {Promise<void>}
   */
  async batchExecute(script, options = {}) {
    const job = native.batchExecuteJob(script);
    const { signal } = queryOptions(options);
    await abortable(signal, (token) => this[JOB](job, token), () => this[LATE]());
  }

  /**
   * @param {string} channel
   * @param {string} payload
   * @param {{ signal?: AbortSignal }} [options]
   * @returns {Promise<void>}
   */
  async notify(channel, payload, options = {}) {
    const job = notifyJob(channel, payload);
    const { signal } = queryOptions(options);
    await abortable(signal, (token) => this[JOB](job, token), () => this[LATE]());
  }

  /**
   * @param {unknown} statement
   * @param {unknown} source
   * @param {unknown} [options]
   * @returns {Promise<number>}
   */
  async copyIn(statement, source, options = {}) {
    return await copyOps.copyIn(this, statement, source, options);
  }

  /**
   * @param {unknown} statement
   * @param {unknown} [options]
   * @returns {Promise<readonly import("./copy-columns.js").CopyColumn[]>}
   */
  async copyInColumns(statement, options = {}) {
    return await copyOps.copyInColumns(this, statement, options);
  }

  /**
   * @param {unknown} statement
   * @param {unknown} [rows]
   * @param {unknown} [options]
   * @returns {Promise<number | import("./copy-sink.js").CopyRowSink>}
   */
  async copyInRows(statement, rows, options = {}) {
    return await copyOps.copyInRows(this, statement, rows, options);
  }
}
