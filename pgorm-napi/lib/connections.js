// @ts-check

// Pools, connections and transactions. Each holds a native handle and
// releases what it holds when closed — `close()`, `await using`, the end of a
// callback — never by waiting for garbage collection.
// [spec:pgorm:req:bindings.connections+5]
// [spec:pgorm:req:napi.lifecycle+3]
// [spec:pgorm:req:bindings.results+3]
// [spec:pgorm:req:napi.raw]
// [spec:pgorm:req:bindings.transactions+5]
// [spec:pgorm:req:napi.transactions+5]
// [spec:pgorm:req:bindings.copy+1]
// [spec:pgorm:req:bindings.listen+3]
// [spec:pgorm:req:bindings.tls+1]
// [spec:pgorm:req:bindings.pool-hooks]
// [spec:pgorm:req:bindings.multi-pool]

import { statementArgs } from "./builder.js";
import { verify } from "./raw.js";
import { COPY, CopyRunner } from "./copy.js";
import { ConstructionError } from "./errors.js";
import { Listener, LISTENER, listenerOptions, notifyJob } from "./listen.js";
import { abortable, JOB, knownOptions, LATE, native, queryOptions, records, release, RUN, scoped, signalOf, TRUSTED } from "./operations.js";
import { retried } from "./retry.js";
import { hooked } from "./hooks.js";
import { RowStream } from "./streams.js";

/** The options every pool built from one connection string shares, as `SharedPoolOptions` declares them. */
export const SHARED_POOL_OPTIONS = [
  "tls",
  "ca",
  "cert",
  "key",
  "connectTimeout",
  "statementCacheSize",
  "recycle",
  "recycleSql",
  "statementCacheChannel",
];

/** The options one pool takes of its own, as `PoolShapeOptions` declares them. */
export const POOL_SHAPE_OPTIONS = [
  "maxSize",
  "acquireTimeout",
  "waitTimeout",
  "createTimeout",
  "recycleTimeout",
  "queueMode",
  "postCreate",
  "preRecycle",
  "postRecycle",
];

/** The options a pool takes, as `PoolOptions` declares them. */
const POOL_OPTIONS = [...SHARED_POOL_OPTIONS, ...POOL_SHAPE_OPTIONS, "tag"];


/**
 * What a pool, a connection and a transaction run statements through: bound
 * SQL, its result decoded to rows. Every method that does I/O is an async
 * function, so an argument the addon refuses synchronously rejects its
 * promise rather than throwing at the call site. COPY's `copyIn` and
 * `copyOut` come from {@link CopyRunner}, each class opening a COPY in the
 * addon on what it holds.
 * [spec:pgorm:req:napi.promises]
 */
export class Queryable extends CopyRunner {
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
    return Promise.reject(new TypeError("Queryable is implemented by Pool, Connection and Transaction"));
  }

  /**
   * @param {unknown} _job
   * @param {unknown} _token
   * @returns {Promise<any>}
   */
  [JOB](_job, _token) {
    return Promise.reject(new TypeError("Queryable is implemented by Pool, Connection and Transaction"));
  }

  /**
   * @param {"all" | "one" | "optional"} terminal
   * @param {unknown} statement
   * @param {unknown} params
   * @param {unknown} options
   * @returns {Promise<Record<string, unknown>[]>}
   */
  async #rows(terminal, statement, params, options) {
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
   * Run a statement — SQL text and its parameters, or a statement a builder
   * made and its options — and resolve with the number of rows it affected.
   *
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
   * Every row.
   *
   * @param {unknown} statement
   * @param {unknown} [params]
   * @param {unknown} [options]
   */
  async query(statement, params, options) {
    return await this.#rows("all", statement, params, options);
  }

  /**
   * Exactly one row; any other count is a `DecodeError`.
   *
   * @param {unknown} statement
   * @param {unknown} [params]
   * @param {unknown} [options]
   */
  async one(statement, params, options) {
    return (await this.#rows("one", statement, params, options))[0];
  }

  /**
   * At most one row, or `null`; more is a `DecodeError`.
   *
   * @param {unknown} statement
   * @param {unknown} [params]
   * @param {unknown} [options]
   */
  async optional(statement, params, options) {
    return (await this.#rows("optional", statement, params, options))[0] ?? null;
  }

  /**
   * Run `script`, statements separated by `;` with no parameters, as Rust's
   * `batch_execute` does: sent as it is through the simple-query protocol,
   * nothing prepared. It is for DDL and fixed scripts, never for values a
   * user supplied.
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
   * Check `model` against the result the server describes for `statement`,
   * SQL text, without running it, as Rust's `verify` does:
   * every field's column returned, of a type the field's kind reads, or a
   * `DecodeError` naming the field.
   *
   * @param {unknown} statement
   * @param {unknown} model
   * @param {{ signal?: AbortSignal }} [options]
   * @returns {Promise<void>}
   */
  async verify(statement, model, options = {}) {
    await verify((job, rest) => {
      const { signal } = queryOptions(rest);
      return abortable(signal, (token) => this[JOB](job, token), () => this[LATE]());
    }, statement, model, options);
  }

  /**
   * Send `payload` on `channel` through `SELECT pg_notify($1, $2)`, both
   * bound. In a transaction it is delivered when the transaction commits, and
   * never if it rolls back.
   *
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
}

/**
 * The native handle of a connection, which a read the addon builds runs on.
 *
 * @type {(connection: Connection) => unknown}
 */
export let connectionHandle;

/**
 * The native handle of a pool, which an {@link InstrumentedPool} is built
 * around.
 *
 * @type {(pool: Pool) => unknown}
 */
export let poolHandle;

/**
 * A stream `open` opens on a connection `pool` lends it alone, and the
 * stream's release of that connection once it has let it go. The pull that
 * reports the end has put the connection back in its slot, so its release
 * waits on nothing.
 * [spec:pgorm:req:bindings.streams+3]
 *
 * @param {Pool} pool
 * @param {unknown} token
 * @param {(lent: unknown) => Promise<unknown>} open
 * @returns {Promise<[unknown, () => Promise<void> | undefined]>}
 */
export async function lentStream(pool, token, open) {
  const lent = await native.poolAcquire(poolHandle(pool), token);
  try {
    return [await open(lent), () => release(lent)];
  } catch (error) {
    await native.connectionClose(lent);
    throw error;
  }
}

/**
 * The native handle of a transaction, which a read the addon builds runs in.
 *
 * @type {(transaction: Transaction) => unknown}
 */
export let transactionHandle;

/**
 * A pool of connections to one server, opened as they are first needed. TLS
 * verifies the server's certificate and host name unless the connection
 * string says `sslmode=disable` or `tls` is `"disable"`.
 */
export class Pool extends Queryable {
  /** @type {unknown} */
  #native;

  static {
    poolHandle = (pool) => pool.#native;
  }

  /**
   * A pool built from a connection string and its options, or, for
   * {@link InstrumentedPool} and {@link MultiPool} alone, around the native
   * handle the addon made.
   *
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
    this.#native = native.poolNew(dsn, hooked(options));
  }

  /** @returns {boolean} */
  get closed() {
    return native.poolClosed(this.#native);
  }

  /**
   * The pool's tag, or the `default-N` pgorm named it.
   *
   * @returns {string}
   */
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
   * A connection of the caller's own until it closes it.
   *
   * @param {{ signal?: AbortSignal }} [options]
   * @returns {Promise<Connection>}
   */
  async acquire(options = {}) {
    const { signal } = queryOptions(options);
    const handle = await abortable(
      signal,
      (token) => native.poolAcquire(this.#native, token),
      (acquired) => native.connectionClose(acquired),
    );
    return new Connection(handle, TRUSTED);
  }

  /**
   * Run `use` with a connection, closed when it settles.
   *
   * @template T
   * @param {(connection: Connection) => Promise<T>} use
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
   * Run `use` in a transaction on a connection of its own: committed when
   * `use` resolves, rolled back when it throws.
   *
   * @template T
   * @param {(transaction: Transaction) => Promise<T>} use
   * @param {import("./index.d.ts").TransactionOptions} [options]
   * @returns {Promise<T>}
   */
  async transaction(use, options = {}) {
    return await this.connection((connection) => connection.transaction(use, options), {
      signal: options.signal,
    });
  }

  /**
   * Run `use` in a transaction on a connection of its own, and again from
   * `BEGIN` while it fails retryably; see `Connection.transactionWithRetry`.
   *
   * @template T
   * @param {(transaction: Transaction) => Promise<T>} use
   * @param {import("./index.d.ts").RetryOptions} options
   * @returns {Promise<T>}
   */
  async transactionWithRetry(use, options) {
    return await this.connection((connection) => connection.transactionWithRetry(use, options), {
      signal: options?.signal,
    });
  }

  /**
   * The rows of `sql`, pulled one at a time over a connection the stream
   * holds until its last row or until it is closed.
   *
   * @param {unknown} statement
   * @param {unknown} [params]
   * @param {unknown} [options]
   * @returns {RowStream}
   */
  stream(statement, params, options) {
    const [sql, values, rest] = statementArgs(statement, params, options);
    return new RowStream(
      (token) => lentStream(this, token, (lent) => native.connectionStream(lent, sql, values, token)),
      rest,
      TRUSTED,
    );
  }

  /**
   * Whether the server answers, on a connection of its own.
   *
   * @param {{ signal?: AbortSignal }} [options]
   * @returns {Promise<boolean>}
   */
  async ping(options = {}) {
    return await this.connection((connection) => connection.ping(options), options);
  }

  /**
   * A listener on a connection of its own, opened with the pool's
   * configuration and closed with the pool, holding at most `capacity`
   * notifications unread.
   *
   * @param {import("./index.d.ts").ListenerOptions} [options]
   * @returns {Promise<Listener>}
   */
  async listener(options = {}) {
    const { capacity, signal } = listenerOptions(options);
    const handle = await abortable(
      signal,
      (token) => native.poolListener(this.#native, capacity, token),
      (opened) => native.listenerClose(opened),
    );
    return new Listener(handle, LISTENER);
  }

  /**
   * Refuse new work, cancel what runs, and resolve once every connection is
   * released.
   *
   * @returns {Promise<void>}
   */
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
    return (direction === "in" ? native.poolCopyIn : native.poolCopyOut)(this.#native, copy, token, rows);
  }
}

/**
 * A validated pool for a PostgreSQL connection string, a database path or `:memory:`.
 *
 * @param {string} dsn
 * @param {import("./index.d.ts").PoolOptions} [options]
 * @returns {Promise<Pool>}
 */
// [spec:pgorm:req:turso.javascript+1]
export async function connect(dsn, options = {}) {
  const pool = new Pool(dsn, options);
  try {
    await pool.ping();
  } catch (error) {
    await pool.close();
    throw error;
  }
  return pool;
}

/** One connection checked out of a pool; one operation at a time. */
export class Connection extends Queryable {
  /** @type {unknown} */
  #native;

  /**
   * @param {unknown} handle
   * @param {symbol} trusted
   */
  constructor(handle, trusted) {
    super();
    if (trusted !== TRUSTED) throw new TypeError("a Connection comes from pool.acquire()");
    this.#native = handle;
  }

  static {
    connectionHandle = (connection) => connection.#native;
  }

  /** @returns {boolean} */
  get closed() {
    return native.connectionClosed(this.#native);
  }

  /**
   * Run `use` in a transaction, which holds the connection until `use`
   * settles: committed when it resolves, rolled back when it throws.
   *
   * @template T
   * @param {(transaction: Transaction) => Promise<T>} use
   * @param {import("./index.d.ts").TransactionOptions} [options]
   * @returns {Promise<T>}
   */
  async transaction(use, options = {}) {
    if (typeof options !== "object" || options === null) throw new TypeError("options is an object");
    knownOptions(options, ["mode", "isolation", "signal"]);
    const { mode = "default", isolation = null, signal } = options;
    const handle = await abortable(
      signalOf(signal),
      (token) => native.connectionBegin(this.#native, mode, isolation, token),
      (begun) => native.transactionAbort(begun),
    );
    return await scoped(handle, new Transaction(handle, this, TRUSTED), use);
  }

  /**
   * Run `use` in a transaction, and again from `BEGIN`, up to `retries` more
   * times, while it fails with a serialization failure or a deadlock, as
   * Rust's `transaction_with_retry` does: `use` rejecting with an error whose
   * `isRetryable` is true, or a `COMMIT` failing so. `use` receives each
   * attempt's `Transaction`, and what it resolves with once an attempt
   * commits is the result. It may run more than once, so whatever it does
   * outside the database happens again each time. Any other failure, or one
   * past the last retry, rejects as `transaction(fn)`'s does.
   * [spec:pgorm:req:bindings.transaction-retry]
   *
   * @template T
   * @param {(transaction: Transaction) => Promise<T>} use
   * @param {import("./index.d.ts").RetryOptions} options
   * @returns {Promise<T>}
   */
  async transactionWithRetry(use, options) {
    if (typeof options !== "object" || options === null) throw new TypeError("options is an object with retries");
    knownOptions(options, ["retries", "mode", "isolation", "signal"]);
    const { retries, mode = "default", isolation = null, signal } = options;
    if (typeof retries !== "number") throw new TypeError("retries is a number");
    if (!Number.isInteger(retries) || retries < 0 || retries > 0xffffffff) {
      throw new ConstructionError("retries is a whole number from 0 to 4294967295");
    }
    signalOf(signal);
    const retrying = await native.connectionBeginRetrying(this.#native, mode, isolation, retries);
    return await retried(retrying, Transaction, this, use);
  }

  /**
   * The rows of `sql`, pulled one at a time; the connection is the stream's
   * until its last row or until it is closed, and a stream closed early
   * discards it.
   *
   * @param {unknown} statement
   * @param {unknown} [params]
   * @param {unknown} [options]
   * @returns {RowStream}
   */
  stream(statement, params, options) {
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

  /**
   * Return the connection to its pool — or, if a transaction or stream still
   * holds it, end that and discard it — and resolve once it is released, an
   * idle one without waiting on the addon.
   *
   * @returns {Promise<void>}
   */
  async close() {
    await release(this.#native);
  }

  /**
   * Close the connection and discard it rather than return it to its pool, as
   * Rust's `DatabaseConnection::discard` does: for a connection whose session
   * state is not what the next borrower should find. The pool opens a fresh
   * one in its place. Resolves once it is released.
   *
   * @returns {Promise<void>}
   */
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
    return (direction === "in" ? native.connectionCopyIn : native.connectionCopyOut)(this.#native, copy, token, rows);
  }
}

/**
 * A transaction, or a savepoint inside one, open for the callback
 * `transaction(fn)` runs and ended as that callback settles. While a savepoint
 * is open its parent refuses statements and other savepoints.
 */
export class Transaction extends Queryable {
  /** @type {unknown} */
  #native;
  /**
   * The connection or transaction this one borrows, kept reachable so that
   * collecting a parent nobody else holds never ends it under its child;
   * `null` for the batch's transaction pgorm-migration's runner lends a
   * migration's `up`, which no connection of JavaScript's opened.
   *
   * @type {Connection | Transaction | null}
   */
  #parent;

  /**
   * @param {unknown} handle
   * @param {Connection | Transaction | null} parent
   * @param {symbol} trusted
   */
  constructor(handle, parent, trusted) {
    super();
    if (trusted !== TRUSTED) throw new TypeError("a Transaction comes from transaction()");
    this.#native = handle;
    this.#parent = parent;
  }

  static {
    transactionHandle = (transaction) => transaction.#native;
  }

  /** @returns {Connection | Transaction | null} */
  get parent() {
    return this.#parent;
  }

  /** @returns {boolean} */
  get closed() {
    return native.transactionClosed(this.#native);
  }

  /**
   * End the whole transaction with nothing committed, discarding its
   * connection, as an abort the addon saw ends it: a statement aborted after
   * it ran leaves no write behind.
   *
   * @override
   * @returns {Promise<void>}
   */
  async [LATE]() {
    await native.transactionAbort(this.#native);
  }

  /**
   * Run `use` in a savepoint, which holds this transaction until `use`
   * settles: released when it resolves, rolled back to when it throws.
   *
   * @template T
   * @param {(transaction: Transaction) => Promise<T>} use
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
    return await scoped(handle, new Transaction(handle, this, TRUSTED), use);
  }

  /**
   * The rows of `sql`, pulled one at a time. The transaction is the
   * stream's until its last row, refusing other work meanwhile; closed
   * before then, the stream discards the transaction with its connection,
   * as a connection's stream discards its connection.
   * [spec:pgorm:req:bindings.streams+3]
   *
   * @param {unknown} statement
   * @param {unknown} [params]
   * @param {unknown} [options]
   * @returns {RowStream}
   */
  stream(statement, params, options) {
    const [sql, values, rest] = statementArgs(statement, params, options);
    const transaction = this;
    return new RowStream(
      async (token) => [await native.transactionStream(transaction.#native, sql, values, token), undefined],
      rest,
      TRUSTED,
    );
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
    return (direction === "in" ? native.transactionCopyIn : native.transactionCopyOut)(this.#native, copy, token, rows);
  }
}
