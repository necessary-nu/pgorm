// @ts-check

// Read-only pools, connections and transactions: sessions enforce
// `default_transaction_read_only=on` on PostgreSQL (and open read-only on
// native Turso), while write operations are refused statically by TypeScript
// and at run time with `TypeError` before sending SQL.

import { assertReadStatement, statementArgs } from "./builder.js";
import {
  lentStream,
  POOL_OPTIONS,
  registerReadOnly,
} from "./connections.js";
import { ReadOnlyQueryable } from "./queryable.js";
import { ConstructionError } from "./errors.js";
import { hooked } from "./hooks.js";
import {
  abortable,
  COPY,
  JOB,
  knownOptions,
  LATE,
  native,
  queryOptions,
  release,
  RUN,
  scoped,
  signalOf,
  TRUSTED,
} from "./operations.js";
import { retried } from "./retry.js";
import { RowStream } from "./streams.js";

/** @type {(pool: ReadOnlyPool) => unknown} */
export let readOnlyPoolHandle;

/** @type {(connection: ReadOnlyConnection) => unknown} */
export let readOnlyConnectionHandle;

/** @type {(transaction: ReadOnlyTransaction) => unknown} */
export let readOnlyTransactionHandle;

/**
 * Validate read-only transaction options, refusing `"readWrite"` before
 * opening a transaction.
 *
 * @param {unknown} options
 * @param {readonly string[]} allowed
 */
function readOnlyTxMode(options, allowed) {
  if (typeof options !== "object" || options === null) throw new TypeError("options is an object");
  knownOptions(options, allowed);
  const { mode = "default", isolation = null, signal } =
    /** @type {{ mode?: unknown, isolation?: unknown, signal?: unknown }} */ (options);
  if (mode === "readWrite") {
    throw new TypeError('a read-only transaction cannot use mode "readWrite"');
  }
  return { mode, isolation, signal };
}

/**
 * A pool whose connections may only read: each session starts with
 * `default_transaction_read_only=on` on PostgreSQL (and opens read-only on
 * native Turso), and writes are refused with `TypeError` before sending SQL.
 */
export class ReadOnlyPool extends ReadOnlyQueryable {
  /** @type {unknown} */
  #native;

  static {
    readOnlyPoolHandle = (pool) => pool.#native;
  }

  /**
   * @param {string | symbol} dsn
   * @param {import("./index.d.ts").PoolOptions | unknown} [options]
   */
  constructor(dsn, options = {}) {
    super();
    if (dsn === TRUSTED) {
      this.#native = options;
      return;
    }
    if (typeof dsn !== "string") throw new TypeError("dsn is a connection string");
    if (typeof options !== "object" || options === null) throw new TypeError("options is an object");
    knownOptions(options, POOL_OPTIONS);
    this.#native = native.poolNewReadOnly(dsn, hooked(options));
  }

  /** @returns {boolean} */
  get closed() {
    return native.poolClosed(this.#native);
  }

  /** @returns {string} */
  get tag() {
    return native.poolTag(this.#native);
  }

  /** @returns {import("./index.d.ts").PoolStatus} */
  status() {
    return native.poolStatus(this.#native);
  }

  clearStatementCaches() {
    native.poolClearStatementCaches(this.#native);
  }

  /**
   * @param {{ signal?: AbortSignal }} [options]
   * @returns {Promise<ReadOnlyConnection>}
   */
  async acquire(options = {}) {
    const { signal } = queryOptions(options);
    const handle = await abortable(
      signal,
      (token) => native.poolAcquire(this.#native, token),
      (acquired) => native.connectionClose(acquired),
    );
    return new ReadOnlyConnection(handle, TRUSTED);
  }

  /**
   * @template T
   * @param {(connection: ReadOnlyConnection) => Promise<T>} use
   * @param {{ signal?: AbortSignal }} [options]
   * @returns {Promise<T>}
   */
  async connection(use, options = {}) {
    const connection = await this.acquire(options);
    try {
      return await use(connection);
    } finally {
      await connection.close();
    }
  }

  /**
   * @template T
   * @param {(transaction: ReadOnlyTransaction) => Promise<T>} use
   * @param {import("./index.d.ts").ReadOnlyTransactionOptions} [options]
   * @returns {Promise<T>}
   */
  async transaction(use, options = {}) {
    const { signal } = readOnlyTxMode(options, ["mode", "isolation", "signal"]);
    return await this.connection((connection) => connection.transaction(use, options), {
      signal: signalOf(signal),
    });
  }

  /**
   * @template T
   * @param {(transaction: ReadOnlyTransaction) => Promise<T>} use
   * @param {import("./index.d.ts").ReadOnlyRetryOptions} options
   * @returns {Promise<T>}
   */
  async transactionWithRetry(use, options) {
    const { signal } = readOnlyTxMode(options, ["retries", "mode", "isolation", "signal"]);
    return await this.connection((connection) => connection.transactionWithRetry(use, options), {
      signal: signalOf(signal),
    });
  }

  /**
   * @param {unknown} statement
   * @param {unknown} [params]
   * @param {unknown} [options]
   * @returns {RowStream}
   */
  stream(statement, params, options) {
    assertReadStatement(statement);
    const [sql, values, rest] = statementArgs(statement, params, options);
    return new RowStream(
      (token) => lentStream(this, token, (lent) => native.connectionStream(lent, sql, values, token)),
      rest,
      TRUSTED,
    );
  }

  /**
   * @param {{ signal?: AbortSignal }} [options]
   * @returns {Promise<boolean>}
   */
  async ping(options = {}) {
    return await this.connection((connection) => connection.ping(options), options);
  }

  /** @returns {ReadOnlyPool} */
  readOnly() {
    return this;
  }

  /** @returns {Promise<void>} */
  async close() {
    await native.poolClose(this.#native);
  }

  [Symbol.asyncDispose]() {
    return this.close();
  }

  /**
   * @override
   * @param {"execute" | "all" | "one" | "optional"} terminal
   * @param {unknown} sql
   * @param {readonly unknown[]} params
   * @param {boolean} tagged
   * @param {unknown} token
   * @param {readonly [string, string][]} [masks]
   */
  [RUN](terminal, sql, params, tagged, token, masks) {
    return native.poolRun(this.#native, terminal, sql, params, tagged, token, masks);
  }

  /**
   * @override
   * @param {unknown} job
   * @param {unknown} token
   */
  [JOB](job, token) {
    return native.poolJob(this.#native, job, token);
  }

  /**
   * @override
   * @param {"in" | "out" | "columns"} direction
   * @param {unknown} copy
   * @param {unknown} token
   * @param {boolean} rows
   */
  [COPY](direction, copy, token, rows) {
    if (direction === "columns") return native.poolCopyColumns(this.#native, copy, token);
    if (direction === "in") return Promise.reject(new TypeError("a read-only pool cannot run COPY FROM"));
    return native.poolCopyOut(this.#native, copy, token, rows);
  }
}

/**
 * Open and ping a read-only pool; refuses native `:memory:` targets before
 * opening anything.
 *
 * @param {string} dsn
 * @param {import("./index.d.ts").PoolOptions} [options]
 * @returns {Promise<ReadOnlyPool>}
 */
export async function connectReadOnly(dsn, options = {}) {
  const pool = new ReadOnlyPool(dsn, options);
  try {
    await pool.ping();
  } catch (error) {
    await pool.close();
    throw error;
  }
  return pool;
}

/** One read-only connection checked out of a {@link ReadOnlyPool} or downgraded from a {@link Connection}. */
export class ReadOnlyConnection extends ReadOnlyQueryable {
  /** @type {unknown} */
  #native;

  /**
   * @param {unknown} handle
   * @param {symbol} trusted
   */
  constructor(handle, trusted) {
    super();
    if (trusted !== TRUSTED) {
      throw new TypeError("a ReadOnlyConnection comes from readOnlyPool.acquire() or connection.readOnly()");
    }
    this.#native = handle;
  }

  static {
    readOnlyConnectionHandle = (connection) => connection.#native;
  }

  /** @returns {boolean} */
  get closed() {
    return native.connectionClosed(this.#native);
  }

  /**
   * @template T
   * @param {(transaction: ReadOnlyTransaction) => Promise<T>} use
   * @param {import("./index.d.ts").ReadOnlyTransactionOptions} [options]
   * @returns {Promise<T>}
   */
  async transaction(use, options = {}) {
    const { mode, isolation, signal } = readOnlyTxMode(options, ["mode", "isolation", "signal"]);
    const handle = await abortable(
      signalOf(signal),
      (token) => native.connectionBegin(this.#native, mode, isolation, token),
      (begun) => native.transactionAbort(begun),
    );
    return await scoped(handle, new ReadOnlyTransaction(handle, this, TRUSTED), use);
  }

  /**
   * @template T
   * @param {(transaction: ReadOnlyTransaction) => Promise<T>} use
   * @param {import("./index.d.ts").ReadOnlyRetryOptions} options
   * @returns {Promise<T>}
   */
  async transactionWithRetry(use, options) {
    if (typeof options !== "object" || options === null) throw new TypeError("options is an object with retries");
    const { mode, isolation, signal } = readOnlyTxMode(options, ["retries", "mode", "isolation", "signal"]);
    const { retries } = options;
    if (typeof retries !== "number") throw new TypeError("retries is a number");
    if (!Number.isInteger(retries) || retries < 0 || retries > 0xffffffff) {
      throw new ConstructionError("retries is a whole number from 0 to 4294967295");
    }
    signalOf(signal);
    const retrying = await native.connectionBeginRetrying(this.#native, mode, isolation, retries);
    return await retried(retrying, ReadOnlyTransaction, this, use);
  }

  /**
   * @param {unknown} statement
   * @param {unknown} [params]
   * @param {unknown} [options]
   * @returns {RowStream}
   */
  stream(statement, params, options) {
    assertReadStatement(statement);
    const [sql, values, rest] = statementArgs(statement, params, options);
    const connection = this;
    return new RowStream(
      async (token) => [await native.connectionStream(connection.#native, sql, values, token), undefined],
      rest,
      TRUSTED,
    );
  }

  /**
   * @param {{ signal?: AbortSignal }} [options]
   * @returns {Promise<boolean>}
   */
  async ping(options = {}) {
    const { signal } = queryOptions(options);
    return await abortable(signal, (token) => native.connectionPing(this.#native, token));
  }

  /** @returns {ReadOnlyConnection} */
  readOnly() {
    return this;
  }

  /** @returns {Promise<void>} */
  async close() {
    await release(this.#native);
  }

  /** @returns {Promise<void>} */
  async discard() {
    await native.connectionDiscard(this.#native);
  }

  [Symbol.asyncDispose]() {
    return this.close();
  }

  /**
   * @override
   * @param {"execute" | "all" | "one" | "optional"} terminal
   * @param {unknown} sql
   * @param {readonly unknown[]} params
   * @param {boolean} tagged
   * @param {unknown} token
   * @param {readonly [string, string][]} [masks]
   */
  [RUN](terminal, sql, params, tagged, token, masks) {
    return native.connectionRun(this.#native, terminal, sql, params, tagged, token, masks);
  }

  /**
   * @override
   * @param {unknown} job
   * @param {unknown} token
   */
  [JOB](job, token) {
    return native.connectionJob(this.#native, job, token);
  }

  /**
   * @override
   * @param {"in" | "out" | "columns"} direction
   * @param {unknown} copy
   * @param {unknown} token
   * @param {boolean} rows
   */
  [COPY](direction, copy, token, rows) {
    if (direction === "columns") return native.connectionCopyColumns(this.#native, copy, token);
    if (direction === "in") return Promise.reject(new TypeError("a read-only connection cannot run COPY FROM"));
    return native.connectionCopyOut(this.#native, copy, token, rows);
  }
}

export class ReadOnlyTransaction extends ReadOnlyQueryable {
  /** @type {unknown} */
  #native;
  /** @type {import("./connections.js").Connection | import("./connections.js").Transaction | ReadOnlyConnection | ReadOnlyTransaction | null} */
  #parent;

  /**
   * @param {unknown} handle
   * @param {import("./connections.js").Connection | import("./connections.js").Transaction | ReadOnlyConnection | ReadOnlyTransaction | null} parent
   * @param {symbol} trusted
   */
  constructor(handle, parent, trusted) {
    super();
    if (trusted !== TRUSTED) {
      throw new TypeError("a ReadOnlyTransaction comes from a read-only transaction() or tx.readOnly()");
    }
    this.#native = handle;
    this.#parent = parent;
  }

  static {
    readOnlyTransactionHandle = (transaction) => transaction.#native;
  }

  /** @returns {import("./connections.js").Connection | import("./connections.js").Transaction | ReadOnlyConnection | ReadOnlyTransaction | null} */
  get parent() {
    return this.#parent;
  }

  /** @returns {boolean} */
  get closed() {
    return native.transactionClosed(this.#native);
  }

  /** @override */
  async [LATE]() {
    await native.transactionAbort(this.#native);
  }

  /**
   * @template T
   * @param {(transaction: ReadOnlyTransaction) => Promise<T>} use
   * @param {{ signal?: AbortSignal }} [options]
   * @returns {Promise<T>}
   */
  async transaction(use, options = {}) {
    const { signal } = queryOptions(options);
    const handle = await abortable(
      signal,
      (token) => native.transactionBegin(this.#native, token),
      (begun) => native.transactionAbort(begun),
    );
    return await scoped(handle, new ReadOnlyTransaction(handle, this, TRUSTED), use);
  }

  /**
   * @param {unknown} statement
   * @param {unknown} [params]
   * @param {unknown} [options]
   * @returns {RowStream}
   */
  stream(statement, params, options) {
    assertReadStatement(statement);
    const [sql, values, rest] = statementArgs(statement, params, options);
    const transaction = this;
    return new RowStream(
      async (token) => [await native.transactionStream(transaction.#native, sql, values, token), undefined],
      rest,
      TRUSTED,
    );
  }

  /** @returns {ReadOnlyTransaction} */
  readOnly() {
    return this;
  }

  /**
   * @override
   * @param {"execute" | "all" | "one" | "optional"} terminal
   * @param {unknown} sql
   * @param {readonly unknown[]} params
   * @param {boolean} tagged
   * @param {unknown} token
   * @param {readonly [string, string][]} [masks]
   */
  [RUN](terminal, sql, params, tagged, token, masks) {
    return native.transactionRun(this.#native, terminal, sql, params, tagged, token, masks);
  }

  /**
   * @override
   * @param {unknown} job
   * @param {unknown} token
   */
  [JOB](job, token) {
    return native.transactionJob(this.#native, job, token);
  }

  /**
   * @override
   * @param {"in" | "out" | "columns"} direction
   * @param {unknown} copy
   * @param {unknown} token
   * @param {boolean} rows
   */
  [COPY](direction, copy, token, rows) {
    if (direction === "columns") return native.transactionCopyColumns(this.#native, copy, token);
    if (direction === "in") return Promise.reject(new TypeError("a read-only transaction cannot run COPY FROM"));
    return native.transactionCopyOut(this.#native, copy, token, rows);
  }
}

registerReadOnly({
  pool: (handle) => new ReadOnlyPool(TRUSTED, handle),
  connection: (handle) => new ReadOnlyConnection(handle, TRUSTED),
  transaction: (handle, parent) => new ReadOnlyTransaction(handle, parent, TRUSTED),
  poolHandle: readOnlyPoolHandle,
});
