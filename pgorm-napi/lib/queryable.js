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
