// @ts-check

// Request- and test-scoped query budgets and fingerprint-based N+1 detection.
// [spec:pgorm:req:n-plus-one.budget.bindings]

import {
  Connection,
  connectionHandle,
  Pool,
  poolHandle,
  Transaction,
  transactionHandle,
} from "./connections.js";
import {
  ReadOnlyConnection,
  readOnlyConnectionHandle,
  ReadOnlyPool,
  readOnlyPoolHandle,
  ReadOnlyTransaction,
  readOnlyTransactionHandle,
} from "./read-only.js";
import { QueryFingerprint } from "./metrics.js";
import { knownOptions, native, TRUSTED } from "./operations.js";

/**
 * How a {@link QueryBudget} reacts when a limit is exceeded.
 */
export class BudgetPolicy {
  /** @type {string} */
  #value;

  /**
   * @param {string} value
   * @param {symbol} trusted
   */
  constructor(value, trusted) {
    if (trusted !== TRUSTED) {
      throw new TypeError("use BudgetPolicy.warn, BudgetPolicy.error, or BudgetPolicy.record");
    }
    this.#value = value;
  }

  /** @returns {string} */
  get value() {
    return this.#value;
  }

  toString() {
    return this.#value;
  }

  static warn = new BudgetPolicy("warn", TRUSTED);
  static error = new BudgetPolicy("error", TRUSTED);
  static record = new BudgetPolicy("record", TRUSTED);
}

/**
 * @param {unknown} policy
 * @returns {string}
 */
function policyName(policy) {
  if (policy instanceof BudgetPolicy) return policy.value;
  if (typeof policy === "string") return policy;
  throw new TypeError('policy must be a BudgetPolicy or one of "warn", "error", "record"');
}

/**
 * @param {string | null} hex
 * @returns {QueryFingerprint | null}
 */
function toFingerprint(hex) {
  return hex === null ? null : new QueryFingerprint(BigInt(`0x${hex}`), TRUSTED);
}

/**
 * @param {unknown} options
 * @param {readonly string[]} allowed
 * @returns {Record<string, unknown>}
 */
function readOptions(options, allowed) {
  if (options === undefined) return {};
  if (typeof options !== "object" || options === null || Array.isArray(options)) {
    throw new TypeError("options must be an object");
  }
  knownOptions(options, allowed);
  return /** @type {Record<string, unknown>} */ (options);
}

/**
 * Disposable exemption guard restoring prior budget limits on `release()` or
 * `[Symbol.dispose]()`.
 */
class BudgetExemption {
  /** @type {unknown} */
  #handle;

  /** @param {unknown} handle */
  constructor(handle) {
    this.#handle = handle;
  }

  release() {
    native.budgetExemptionRelease(this.#handle);
  }

  [Symbol.dispose]() {
    this.release();
  }
}

/**
 * Snapshot of query counts, per-fingerprint entries, and recorded violations
 * observed under a {@link QueryBudget}.
 */
export class BudgetReport {
  /** @type {unknown} */
  #handle;

  /**
   * @param {any} raw
   * @param {symbol} trusted
   */
  constructor(raw, trusted) {
    if (trusted !== TRUSTED) throw new TypeError("a BudgetReport comes from budget.report()");
    this.#handle = raw.handle;
    /** @type {number} */
    this.totalQueries = raw.totalQueries;
    /**
     * @type {readonly {
     *   fingerprint: QueryFingerprint | null,
     *   sqlPreview: string,
     *   count: number,
     * }[]}
     */
    this.fingerprints = Object.freeze(
      raw.fingerprints.map((/** @type {any} */ entry) =>
        Object.freeze({
          fingerprint: toFingerprint(entry.fingerprintHex),
          sqlPreview: entry.sqlPreview,
          count: entry.count,
        })
      ),
    );
    /**
     * @type {readonly {
     *   kind: string,
     *   observed: number,
     *   limit: number,
     *   operation: string,
     *   fingerprint: QueryFingerprint | null,
     *   sqlPreview: string | null,
     * }[]}
     */
    this.violations = Object.freeze(
      raw.violations.map((/** @type {any} */ entry) =>
        Object.freeze({
          kind: entry.kind,
          observed: entry.observed,
          limit: entry.limit,
          operation: entry.operation,
          fingerprint: toFingerprint(entry.fingerprintHex),
          sqlPreview: entry.sqlPreview,
        })
      ),
    );
  }

  /**
   * Throw {@link QueryBudgetError} if observed counts exceed the supplied
   * bounds.
   *
   * @param {{ maxQueries?: number | null, maxRepeatedFingerprint?: number | null }} [options]
   */
  assertWithin(options) {
    const opts = readOptions(options, ["maxQueries", "maxRepeatedFingerprint"]);
    native.budgetReportAssertWithin(
      this.#handle,
      opts.maxQueries ?? null,
      opts.maxRepeatedFingerprint ?? null,
    );
  }
}

class ScopedBudgetPool extends Pool {
  /** @type {unknown} */
  #scopedHandle;

  /** @param {unknown} handle */
  constructor(handle) {
    super(TRUSTED, handle);
    this.#scopedHandle = handle;
  }

  /** @override */
  async close() {
    native.poolDetach(this.#scopedHandle);
  }

  /** @override */
  async [Symbol.asyncDispose]() {
    native.poolDetach(this.#scopedHandle);
  }
}

class ScopedBudgetReadOnlyPool extends ReadOnlyPool {
  /** @type {unknown} */
  #scopedHandle;

  /** @param {unknown} handle */
  constructor(handle) {
    super(TRUSTED, handle);
    this.#scopedHandle = handle;
  }

  /** @override */
  async close() {
    native.poolDetach(this.#scopedHandle);
  }

  /** @override */
  async [Symbol.asyncDispose]() {
    native.poolDetach(this.#scopedHandle);
  }
}

class ScopedBudgetConnection extends Connection {
  /** @type {unknown} */
  #scopedHandle;

  /** @param {unknown} handle */
  constructor(handle) {
    super(handle, TRUSTED);
    this.#scopedHandle = handle;
  }

  /** @override */
  async close() {
    native.connectionDetach(this.#scopedHandle);
  }

  /** @override */
  async [Symbol.asyncDispose]() {
    native.connectionDetach(this.#scopedHandle);
  }
}

class ScopedBudgetReadOnlyConnection extends ReadOnlyConnection {
  /** @type {unknown} */
  #scopedHandle;

  /** @param {unknown} handle */
  constructor(handle) {
    super(handle, TRUSTED);
    this.#scopedHandle = handle;
  }

  /** @override */
  async close() {
    native.connectionDetach(this.#scopedHandle);
  }

  /** @override */
  async [Symbol.asyncDispose]() {
    native.connectionDetach(this.#scopedHandle);
  }
}

class ScopedBudgetTransaction extends Transaction {
  /** @type {unknown} */
  #scopedHandle;

  /**
   * @param {unknown} handle
   * @param {any} parent
   */
  constructor(handle, parent) {
    super(handle, parent, TRUSTED);
    this.#scopedHandle = handle;
  }

  async [Symbol.asyncDispose]() {
    native.transactionDetach(this.#scopedHandle);
  }
}

class ScopedBudgetReadOnlyTransaction extends ReadOnlyTransaction {
  /** @type {unknown} */
  #scopedHandle;

  /**
   * @param {unknown} handle
   * @param {any} parent
   */
  constructor(handle, parent) {
    super(handle, parent, TRUSTED);
    this.#scopedHandle = handle;
  }

  async [Symbol.asyncDispose]() {
    native.transactionDetach(this.#scopedHandle);
  }
}

/**
 * Request- or test-scoped query budget tracking total query count and
 * per-fingerprint repeats.
 */
export class QueryBudget {
  /** @type {unknown} */
  #native;

  /**
   * @param {{
   *   maxQueries?: number | null,
   *   maxRepeatedFingerprint?: number | null,
   *   policy?: BudgetPolicy | "warn" | "error" | "record",
   * }} [options]
   */
  constructor(options) {
    const opts = readOptions(options, ["maxQueries", "maxRepeatedFingerprint", "policy"]);
    const policy = opts.policy === undefined ? "error" : policyName(opts.policy);
    this.#native = native.budgetNew(
      policy,
      opts.maxQueries ?? null,
      opts.maxRepeatedFingerprint ?? null,
    );
  }

  /**
   * @param {{ maxQueries?: number | null, maxRepeatedFingerprint?: number | null }} [options]
   * @returns {QueryBudget}
   */
  static warn(options) {
    const opts = readOptions(options, ["maxQueries", "maxRepeatedFingerprint"]);
    return new QueryBudget({ ...opts, policy: BudgetPolicy.warn });
  }

  /**
   * @param {{ maxQueries?: number | null, maxRepeatedFingerprint?: number | null }} [options]
   * @returns {QueryBudget}
   */
  static error(options) {
    const opts = readOptions(options, ["maxQueries", "maxRepeatedFingerprint"]);
    return new QueryBudget({ ...opts, policy: BudgetPolicy.error });
  }

  /**
   * @param {{ maxQueries?: number | null, maxRepeatedFingerprint?: number | null }} [options]
   * @returns {QueryBudget}
   */
  static record(options) {
    const opts = readOptions(options, ["maxQueries", "maxRepeatedFingerprint"]);
    return new QueryBudget({ ...opts, policy: BudgetPolicy.record });
  }

  /** @returns {BudgetPolicy} */
  get policy() {
    const name = native.budgetPolicy(this.#native);
    if (name === "warn") return BudgetPolicy.warn;
    if (name === "record") return BudgetPolicy.record;
    return BudgetPolicy.error;
  }

  /** @returns {number | null} */
  get maxQueries() {
    return native.budgetMaxQueries(this.#native);
  }

  /** @returns {number | null} */
  get maxRepeatedFingerprint() {
    return native.budgetMaxRepeatedFingerprint(this.#native);
  }

  /**
   * Attach this budget to a pool, read-only pool, connection or transaction,
   * returning a disposable scoped view without mutating `target`.
   *
   * @template {Pool | ReadOnlyPool | Connection | ReadOnlyConnection | Transaction | ReadOnlyTransaction} T
   * @param {T} target
   * @returns {T}
   */
  attach(target) {
    if (target instanceof Pool) {
      return /** @type {any} */ (
        new ScopedBudgetPool(native.poolWithBudget(poolHandle(target), this.#native))
      );
    }
    if (target instanceof ReadOnlyPool) {
      return /** @type {any} */ (
        new ScopedBudgetReadOnlyPool(
          native.poolWithBudget(readOnlyPoolHandle(target), this.#native),
        )
      );
    }
    if (target instanceof Connection) {
      return /** @type {any} */ (
        new ScopedBudgetConnection(
          native.connectionWithBudget(connectionHandle(target), this.#native),
        )
      );
    }
    if (target instanceof ReadOnlyConnection) {
      return /** @type {any} */ (
        new ScopedBudgetReadOnlyConnection(
          native.connectionWithBudget(readOnlyConnectionHandle(target), this.#native),
        )
      );
    }
    if (target instanceof Transaction) {
      return /** @type {any} */ (
        new ScopedBudgetTransaction(
          native.transactionWithBudget(transactionHandle(target), this.#native),
          target,
        )
      );
    }
    if (target instanceof ReadOnlyTransaction) {
      return /** @type {any} */ (
        new ScopedBudgetReadOnlyTransaction(
          native.transactionWithBudget(readOnlyTransactionHandle(target), this.#native),
          target,
        )
      );
    }
    throw new TypeError(
      "QueryBudget.attach expects a Pool, ReadOnlyPool, Connection, ReadOnlyConnection, Transaction, or ReadOnlyTransaction",
    );
  }

  /**
   * Run `fn(budgeted)` with this budget attached to `target` and detach the
   * scoped handle when `fn` settles.
   *
   * @template {Pool | ReadOnlyPool | Connection | ReadOnlyConnection | Transaction | ReadOnlyTransaction} T
   * @template R
   * @param {T} target
   * @param {(db: T) => Promise<R> | R} fn
   * @returns {Promise<R>}
   */
  async scope(target, fn) {
    if (typeof fn !== "function") throw new TypeError("QueryBudget.scope expects a function");
    const scoped = this.attach(target);
    try {
      return await fn(scoped);
    } finally {
      await /** @type {any} */ (scoped)[Symbol.asyncDispose]();
    }
  }

  /**
   * Temporarily raise `maxRepeatedFingerprint`. With a callback `fn`, runs
   * `fn` and restores the previous limit when `fn` settles; without a
   * callback, returns a disposable guard (`using _ = budget.allowRepeated(n)`).
   *
   * @template R
   * @param {number} maxRepeated
   * @param {(() => Promise<R> | R)} [fn]
   * @returns {any}
   */
  allowRepeated(maxRepeated, fn) {
    const guard = new BudgetExemption(native.budgetAllowRepeated(this.#native, maxRepeated));
    if (fn === undefined) return guard;
    if (typeof fn !== "function") {
      guard.release();
      throw new TypeError("allowRepeated callback must be a function");
    }
    return Promise.resolve()
      .then(() => fn())
      .finally(() => guard.release());
  }

  /**
   * Temporarily raise `maxQueries` and/or `maxRepeatedFingerprint`.
   *
   * @template R
   * @param {{ maxQueries?: number | null, maxRepeatedFingerprint?: number | null }} options
   * @param {(() => Promise<R> | R)} [fn]
   * @returns {any}
   */
  withHigherBudget(options, fn) {
    const opts = readOptions(options, ["maxQueries", "maxRepeatedFingerprint"]);
    const guard = new BudgetExemption(
      native.budgetWithHigherBudget(
        this.#native,
        opts.maxQueries ?? null,
        opts.maxRepeatedFingerprint ?? null,
      ),
    );
    if (fn === undefined) return guard;
    if (typeof fn !== "function") {
      guard.release();
      throw new TypeError("withHigherBudget callback must be a function");
    }
    return Promise.resolve()
      .then(() => fn())
      .finally(() => guard.release());
  }

  /** @returns {BudgetReport} */
  report() {
    return new BudgetReport(native.budgetReport(this.#native), TRUSTED);
  }

  /**
   * Throw {@link QueryBudgetError} if observed counts exceed the supplied (or
   * configured) bounds.
   *
   * @param {{ maxQueries?: number | null, maxRepeatedFingerprint?: number | null }} [options]
   */
  assertWithin(options) {
    const opts = readOptions(options, ["maxQueries", "maxRepeatedFingerprint"]);
    native.budgetAssertWithin(
      this.#native,
      opts.maxQueries ?? null,
      opts.maxRepeatedFingerprint ?? null,
    );
  }
}
