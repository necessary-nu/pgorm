// @ts-check

// What the connection classes share: the addon they call, the abort tokens an
// `AbortSignal` fires, how a row's values become an object, how a lent
// connection is released, and how a callback's transaction ends.
// [spec:pgorm:req:napi.cancellation+2]

import { DatabaseError, LifecycleError } from "./errors.js";

/** @type {any} */
export let native;

/**
 * Hand the module the addon its classes call.
 *
 * @param {any} addon
 */
export function installConnections(addon) {
  native = addon;
}

/**
 * Close the connection `handle` is. `connectionCloseNow` returns an idle one
 * to its pool on this thread, with nothing to wait for; only for one an
 * operation, a transaction or a stream still holds is there a promise of its
 * release.
 * [spec:pgorm:req:bindings.connections+5]
 *
 * @param {unknown} handle
 * @returns {Promise<void> | undefined}
 */
export function release(handle) {
  return native.connectionCloseNow(handle) ? undefined : native.connectionClose(handle);
}

/** Marks a construction from a handle the addon made. */
export const TRUSTED = Symbol("pgorm-napi native handle");

/**
 * @param {unknown} signal
 * @returns {AbortSignal | undefined}
 */
export function signalOf(signal) {
  if (signal === undefined) return undefined;
  if (!(signal instanceof AbortSignal)) throw new TypeError("options.signal is an AbortSignal");
  return signal;
}

/**
 * What a pool, a connection and a transaction do with an operation that
 * finished in the addon after its signal fired, which the caller is told was
 * aborted: nothing, its result being discarded, or, in a transaction, end the
 * transaction with nothing committed, as an abort the addon saw does.
 */
export const LATE = Symbol("pgorm-napi late abort");

/** The statement runner each database class implements, keyed privately. */
export const RUN = Symbol("run");

/** The job runner each database class implements, keyed privately. */
export const JOB = Symbol("job");

/** The COPY opener each database class implements, keyed privately. */
export const COPY = Symbol("copy");

/**
 * Run `start` with a native abort token that `signal` fires, rejecting with
 * the signal's reason once it has: an aborted operation's outcome is unknown,
 * and the addon has discarded the connection it ran on.
 *
 * The operation can finish in the addon before the abort reaches it, its
 * result still queued for this thread. The call was aborted first all the
 * same, so it rejects with the signal's reason, after `late` has released
 * what the result holds.
 *
 * @template T
 * @param {AbortSignal | undefined} signal
 * @param {(token: unknown) => Promise<T>} start
 * @param {(result: T) => unknown} [late]
 * @returns {Promise<T>}
 */
export async function abortable(signal, start, late) {
  if (signal === undefined) return await start(undefined);
  signal.throwIfAborted();
  const token = native.abortToken();
  const onAbort = () => native.abort(token);
  signal.addEventListener("abort", onAbort, { once: true });
  let result;
  try {
    result = await start(token);
  } catch (error) {
    if (signal.aborted) throw signal.reason;
    throw error;
  } finally {
    signal.removeEventListener("abort", onAbort);
  }
  if (signal.aborted) {
    await late?.(result);
    throw signal.reason;
  }
  return result;
}

/**
 * Each result's row template, an object defining every column's key, by the
 * result's array of column names: a stream's rows all share its one array.
 *
 * @type {WeakMap<readonly string[], Record<string, unknown>>}
 */
const templates = new WeakMap();

/** @param {readonly string[]} names */
function template(names) {
  let made = templates.get(names);
  if (made === undefined) {
    made = Object.fromEntries(names.map((name) => [name, null]));
    templates.set(names, made);
  }
  return made;
}

/**
 * A result's rows, from its columns of values, each an object keyed by
 * column name in column order. Each is a copy of one template that defines
 * every key, so that assigning a column named `__proto__` sets that property
 * rather than the object's prototype.
 * [spec:pgorm:req:napi.records]
 *
 * @param {readonly string[]} names
 * @param {readonly unknown[][]} columns
 * @param {number} count
 * @returns {Record<string, unknown>[]}
 */
export function records(names, columns, count) {
  const keys = template(names);
  const width = names.length;
  const rows = [];
  for (let at = 0; at < count; at++) {
    /** @type {Record<string, unknown>} */
    const row = { ...keys };
    for (let column = 0; column < width; column++) {
      row[/** @type {string} */ (names[column])] = /** @type {unknown[]} */ (columns[column])[at];
    }
    rows.push(row);
  }
  return rows;
}

/**
 * One row's values as its object, as `records` makes it.
 * [spec:pgorm:req:napi.records]
 *
 * @param {readonly string[]} names
 * @param {readonly unknown[]} values
 * @returns {Record<string, unknown>}
 */
export function row(names, values) {
  /** @type {Record<string, unknown>} */
  const made = { ...template(names) };
  for (let column = 0; column < names.length; column++) {
    made[/** @type {string} */ (names[column])] = values[column];
  }
  return made;
}

/**
 * Refuse an option the call does not know with a `TypeError`, so a misspelt
 * one is never left out.
 * [spec:pgorm:req:bindings.argument-errors+1]
 *
 * @param {object} options
 * @param {readonly string[]} names
 */
export function knownOptions(options, names) {
  for (const name of Object.keys(options)) {
    if (!names.includes(name)) {
      throw new TypeError(`${JSON.stringify(name)} is no option here: the options are ${names.join(", ")}`);
    }
  }
}

/**
 * @param {unknown} options
 * @returns {{ tagged: boolean, signal: AbortSignal | undefined }}
 */
export function queryOptions(options) {
  if (typeof options !== "object" || options === null) throw new TypeError("options is an object");
  knownOptions(options, ["tagged", "signal"]);
  const { tagged = false, signal } = /** @type {{ tagged?: unknown, signal?: unknown }} */ (options);
  if (typeof tagged !== "boolean") throw new TypeError("options.tagged is a boolean");
  return { tagged, signal: signalOf(signal) };
}

/**
 * Run `use` in the transaction or savepoint `handle` is, which `transaction`
 * wraps: committed (a savepoint released) when `use` resolves, and rolled back
 * when it throws, rejecting with what it threw. A commit that fails ends the
 * transaction, discarding its connection, and rejects with its failure, but a
 * commit of a transaction a caught failure aborted keeps the connection,
 * which pgorm rolled back (`25P02`); a
 * ROLLBACK that fails does too, rejecting with a `SuppressedError` over the
 * rollback's failure and what `use` threw.
 * [spec:pgorm:req:napi.transactions+5]
 *
 * @template T
 * @template Tx
 * @param {unknown} handle
 * @param {Tx} transaction
 * @param {(transaction: Tx) => Promise<T>} use
 * @returns {Promise<T>}
 */
export async function scoped(handle, transaction, use) {
  let result;
  try {
    result = await use(transaction);
  } catch (error) {
    throw await rolledBack(handle, error);
  }
  try {
    await native.transactionFinish(handle, true);
  } catch (error) {
    // [spec:pgorm:req:bindings.transactions+5]    an aborted transaction's rollback leaves its connection in a known state
    if (!(error instanceof DatabaseError && error.sqlstate === "25P02")) await native.transactionAbort(handle);
    throw error;
  }
  return result;
}

/**
 * Roll `handle` back after its callback threw `error`, resolving with what
 * `transaction(fn)` rejects with.
 *
 * @param {unknown} handle
 * @param {unknown} error
 * @returns {Promise<unknown>}
 */
// [spec:pgorm:req:bindings.rollback-failed]
async function rolledBack(handle, error) {
  if (!native.transactionClosed(handle)) {
    try {
      await native.transactionFinish(handle, false);
    } catch (failure) {
      await native.transactionAbort(handle);
      // A refusal is the frame given up — a statement or savepoint still held
      // it, or it had just closed — rather than a ROLLBACK the server failed,
      // so the callback's error stands alone.
      if (failure instanceof LifecycleError) return error;
      return new SuppressedError(failure, error, "the transaction's ROLLBACK failed after its callback threw");
    }
  }
  await native.transactionWaitClosed(handle);
  return error;
}
