// @ts-check

// Request-scoped BatchLoader coalescing concurrent Promise.all lookups across
// one microtask turn into chunked batched database queries.
// [spec:pgorm:req:n-plus-one.dataloader.bindings]

import { ConstructionError, DecodeError, LifecycleError } from "./errors.js";
import { heldOn, shapeOf } from "./model-shape.js";
import { Model } from "./models.js";
import { native } from "./operations.js";
import { partsOf } from "./relation-parts.js";
import { keyText, keyValues, startKey } from "./relation-reads.js";
import { Linked, Related, Relation } from "./relations.js";
import { heldOf } from "./scopes.js";

const LOADER_OPTIONS = new Set(["maxBatchSize", "cacheEnabled"]);
const RELATION_LOADER_OPTIONS = new Set([
  "query",
  "limitPerParent",
  "offsetPerParent",
  "maxBatchSize",
  "cacheEnabled",
]);

/**
 * @param {unknown} options
 * @param {Set<string>} allowed
 * @returns {Record<string, unknown>}
 */
function checkOptions(options, allowed) {
  if (options === undefined) return {};
  if (typeof options !== "object" || options === null || Array.isArray(options)) {
    throw new TypeError("BatchLoader options must be an object");
  }
  const obj = /** @type {Record<string, unknown>} */ (options);
  for (const key of Object.keys(obj)) {
    if (!allowed.has(key)) throw new TypeError(`${JSON.stringify(key)} is no BatchLoader option`);
  }
  return obj;
}

/**
 * @param {unknown} key
 * @param {readonly import("./model-shape.js").Field[] | null} keyFields
 * @returns {string}
 */
function keyToken(key, keyFields) {
  if (keyFields !== null) {
    const vals = keyValues(keyFields, key);
    return vals === null ? "null" : keyText(vals);
  }
  if (Array.isArray(key)) return `a:${keyText(key)}`;
  if (typeof key === "object" && key !== null && Object.getPrototypeOf(key) === Object.prototype) {
    const obj = /** @type {Record<string, unknown>} */ (key);
    const entries = Object.keys(obj).sort().map((k) => [k, obj[k]]);
    return `o:${JSON.stringify(entries.map(([k]) => k))}:${keyText(entries.map(([, v]) => v))}`;
  }
  return `v:${keyText([key])}`;
}

/**
 * @param {unknown} options
 * @returns {AbortSignal | undefined}
 */
function loadSignal(options) {
  if (options === undefined) return undefined;
  if (typeof options !== "object" || options === null || Array.isArray(options)) {
    throw new TypeError("load options must be an object");
  }
  const obj = /** @type {{ signal?: unknown }} */ (options);
  for (const key of Object.keys(obj)) {
    if (key !== "signal") throw new TypeError(`${JSON.stringify(key)} is no load option`);
  }
  if (obj.signal === undefined) return undefined;
  if (!(obj.signal instanceof AbortSignal)) throw new TypeError("signal must be an AbortSignal");
  return obj.signal;
}

function abortError(/** @type {AbortSignal} */ signal) {
  if (signal.reason instanceof Error) return signal.reason;
  const err = new Error("The operation was aborted");
  err.name = "AbortError";
  return err;
}

/**
 * Request-scoped batch coalescer that merges concurrent `load` / `loadMany`
 * calls within a single microtask turn into chunked batched database queries.
 * Holds zero global state; call `close()` (or use `using` / `await using`)
 * when the request completes.
 *
 * @template K
 * @template V
 */
export class BatchLoader {
  /** @type {(keys: K[]) => Promise<readonly V[] | Map<K, V>>} */
  #batchFn;
  /** @type {number} */
  #maxBatchSize;
  /** @type {boolean} */
  #cacheEnabled;
  /** @type {readonly import("./model-shape.js").Field[] | null} */
  #keyFields;
  /** @type {Map<string, V>} */
  #cache = new Map();
  /** @type {Map<string, { resolve: (v: V) => void, reject: (e: unknown) => void }[]>} */
  #inFlight = new Map();
  /** @type {{ token: string, key: K, waiter: { resolve: (v: V) => void, reject: (e: unknown) => void } }[]} */
  #pending = [];
  /** @type {boolean} */
  #flushScheduled = false;
  /** @type {boolean} */
  #closed = false;

  /**
   * @param {(keys: K[]) => Promise<readonly V[] | Map<K, V>>} batchFn
   * @param {{ maxBatchSize?: number | null, cacheEnabled?: boolean }} [options]
   * @param {readonly import("./model-shape.js").Field[] | null} [keyFields]
   */
  constructor(batchFn, options, keyFields = null) {
    if (typeof batchFn !== "function") {
      throw new TypeError("BatchLoader requires a batch function");
    }
    const opts = checkOptions(options, LOADER_OPTIONS);
    const cacheEnabled = opts.cacheEnabled === undefined ? true : opts.cacheEnabled;
    if (typeof cacheEnabled !== "boolean") throw new TypeError("cacheEnabled must be a boolean");
    this.#batchFn = batchFn;
    this.#maxBatchSize = native.validateBatchLoaderSize(opts.maxBatchSize);
    this.#cacheEnabled = cacheEnabled;
    this.#keyFields = keyFields;
  }

  /**
   * @template K2
   * @template V2
   * @param {(keys: K2[]) => Promise<readonly V2[] | Map<K2, V2>>} batchFn
   * @param {{ maxBatchSize?: number | null, cacheEnabled?: boolean }} [options]
   * @returns {BatchLoader<K2, V2>}
   */
  static custom(batchFn, options) {
    return new BatchLoader(batchFn, options);
  }

  /**
   * @param {unknown} db
   * @param {Model} model
   * @param {{ maxBatchSize?: number | null, cacheEnabled?: boolean }} [options]
   */
  static byId(db, model, options) {
    if (!(model instanceof Model)) throw new TypeError("BatchLoader.byId requires a Model");
    const shape = shapeOf(model);
    if (shape.primaryKey.length === 0) throw new ConstructionError("model has no declared primary key");
    heldOn(shape, null);
    return new BatchLoader((keys) => model.findByIds(db, keys, { aligned: true }), options);
  }

  /**
   * @param {unknown} db
   * @param {Model} model
   * @param {unknown} cx
   * @param {{ maxBatchSize?: number | null, cacheEnabled?: boolean }} [options]
   */
  static byIdFor(db, model, cx, options) {
    if (!(model instanceof Model)) throw new TypeError("BatchLoader.byIdFor requires a Model");
    const shape = shapeOf(model);
    if (shape.primaryKey.length === 0) throw new ConstructionError("model has no declared primary key");
    heldOn(shape, heldOf(cx));
    return new BatchLoader((keys) => model.findByIdsFor(cx, db, keys, { aligned: true }), options);
  }

  /**
   * @param {unknown} db
   * @param {Relation} relation
   * @param {{ query?: unknown, limitPerParent?: number | null, offsetPerParent?: number | null, maxBatchSize?: number | null, cacheEnabled?: boolean }} [options]
   */
  static forRelation(db, relation, options) {
    if (!(relation instanceof Relation)) throw new TypeError("BatchLoader.forRelation requires a Relation");
    const opts = checkOptions(options, RELATION_LOADER_OPTIONS);
    const loadOpts = {
      ...(opts.query !== undefined ? { query: opts.query } : {}),
      ...(opts.limitPerParent !== undefined ? { limitPerParent: /** @type {number | null} */ (opts.limitPerParent) } : {}),
      ...(opts.offsetPerParent !== undefined ? { offsetPerParent: /** @type {number | null} */ (opts.offsetPerParent) } : {}),
    };
    const cfg = {
      ...(opts.maxBatchSize !== undefined ? { maxBatchSize: /** @type {number | null} */ (opts.maxBatchSize) } : {}),
      ...(opts.cacheEnabled !== undefined ? { cacheEnabled: /** @type {boolean} */ (opts.cacheEnabled) } : {}),
    };
    return new BatchLoader(
      (parents) => /** @type {Promise<any[]>} */ (relation.load(db, parents, loadOpts)),
      cfg,
      partsOf(relation).fromFields,
    );
  }

  /**
   * @param {unknown} db
   * @param {Related} related
   * @param {{ query?: unknown, limitPerParent?: number | null, offsetPerParent?: number | null, maxBatchSize?: number | null, cacheEnabled?: boolean }} [options]
   */
  static forRelated(db, related, options) {
    if (!(related instanceof Related)) throw new TypeError("BatchLoader.forRelated requires a Related path");
    const opts = checkOptions(options, RELATION_LOADER_OPTIONS);
    const loadOpts = {
      ...(opts.query !== undefined ? { query: opts.query } : {}),
      ...(opts.limitPerParent !== undefined ? { limitPerParent: /** @type {number | null} */ (opts.limitPerParent) } : {}),
      ...(opts.offsetPerParent !== undefined ? { offsetPerParent: /** @type {number | null} */ (opts.offsetPerParent) } : {}),
    };
    const cfg = {
      ...(opts.maxBatchSize !== undefined ? { maxBatchSize: /** @type {number | null} */ (opts.maxBatchSize) } : {}),
      ...(opts.cacheEnabled !== undefined ? { cacheEnabled: /** @type {boolean} */ (opts.cacheEnabled) } : {}),
    };
    return new BatchLoader(
      (parents) => /** @type {Promise<any[]>} */ (related.load(db, parents, loadOpts)),
      cfg,
      partsOf(related.via).fromFields,
    );
  }

  /**
   * @param {unknown} db
   * @param {Linked} linked
   * @param {{ query?: unknown, limitPerParent?: number | null, offsetPerParent?: number | null, maxBatchSize?: number | null, cacheEnabled?: boolean }} [options]
   */
  static forLinked(db, linked, options) {
    if (!(linked instanceof Linked)) throw new TypeError("BatchLoader.forLinked requires a Linked chain");
    const opts = checkOptions(options, RELATION_LOADER_OPTIONS);
    const loadOpts = {
      ...(opts.query !== undefined ? { query: opts.query } : {}),
      ...(opts.limitPerParent !== undefined ? { limitPerParent: /** @type {number | null} */ (opts.limitPerParent) } : {}),
      ...(opts.offsetPerParent !== undefined ? { offsetPerParent: /** @type {number | null} */ (opts.offsetPerParent) } : {}),
    };
    const cfg = {
      ...(opts.maxBatchSize !== undefined ? { maxBatchSize: /** @type {number | null} */ (opts.maxBatchSize) } : {}),
      ...(opts.cacheEnabled !== undefined ? { cacheEnabled: /** @type {boolean} */ (opts.cacheEnabled) } : {}),
    };
    const first = partsOf(/** @type {Relation} */ (linked.relations[0]));
    return new BatchLoader(
      (parents) => linked.load(db, parents, loadOpts),
      cfg,
      startKey(first.from, first.fromFields),
    );
  }

  #ensureOpen() {
    if (this.#closed) throw new LifecycleError("BatchLoader is closed");
  }

  /**
   * @param {K} key
   * @param {V} value
   */
  prime(key, value) {
    this.#ensureOpen();
    if (this.#cacheEnabled) this.#cache.set(keyToken(key, this.#keyFields), value);
    return this;
  }

  /** @param {K} key */
  clear(key) {
    this.#ensureOpen();
    this.#cache.delete(keyToken(key, this.#keyFields));
    return this;
  }

  clearAll() {
    this.#ensureOpen();
    this.#cache.clear();
    return this;
  }

  close() {
    if (this.#closed) return;
    this.#closed = true;
    this.#cache.clear();
    const pending = this.#pending;
    this.#pending = [];
    this.#flushScheduled = false;
    for (const item of pending) item.waiter.reject(new LifecycleError("BatchLoader is closed"));
  }

  [Symbol.dispose]() {
    this.close();
  }

  async [Symbol.asyncDispose]() {
    this.close();
  }

  /**
   * @param {K} key
   * @param {{ signal?: AbortSignal }} [options]
   * @returns {Promise<V>}
   */
  load(key, options) {
    try {
      this.#ensureOpen();
    } catch (err) {
      return Promise.reject(err);
    }
    let signal;
    try {
      signal = loadSignal(options);
    } catch (err) {
      return Promise.reject(err);
    }
    if (signal?.aborted) return Promise.reject(abortError(signal));

    let token;
    try {
      token = keyToken(key, this.#keyFields);
    } catch (err) {
      return Promise.reject(err);
    }
    if (this.#cacheEnabled && this.#cache.has(token)) {
      return Promise.resolve(/** @type {V} */ (this.#cache.get(token)));
    }

    return new Promise((resolve, reject) => {
      let settled = false;
      const onAbort = () => {
        if (settled) return;
        settled = true;
        reject(abortError(/** @type {AbortSignal} */ (signal)));
      };
      if (signal) signal.addEventListener("abort", onAbort, { once: true });
      const waiter = {
        resolve: (/** @type {V} */ value) => {
          if (settled) return;
          settled = true;
          if (signal) signal.removeEventListener("abort", onAbort);
          resolve(value);
        },
        reject: (/** @type {unknown} */ err) => {
          if (settled) return;
          settled = true;
          if (signal) signal.removeEventListener("abort", onAbort);
          reject(err);
        },
      };

      const inFlightList = this.#cacheEnabled ? this.#inFlight.get(token) : undefined;
      if (inFlightList !== undefined) {
        inFlightList.push(waiter);
      } else {
        this.#pending.push({ token, key, waiter });
        if (this.#cacheEnabled) this.#inFlight.set(token, [waiter]);
        if (!this.#flushScheduled) {
          this.#flushScheduled = true;
          queueMicrotask(() => this.#flush());
        }
      }
    });
  }

  /**
   * @param {readonly K[]} keys
   * @param {{ signal?: AbortSignal }} [options]
   * @returns {Promise<V[]>}
   */
  loadMany(keys, options) {
    try {
      this.#ensureOpen();
      if (!Array.isArray(keys)) throw new TypeError("loadMany takes an array of keys");
    } catch (err) {
      return Promise.reject(err);
    }
    if (keys.length === 0) return Promise.resolve([]);
    return Promise.all(keys.map((key) => this.load(key, options)));
  }

  #flush() {
    this.#flushScheduled = false;
    if (this.#closed || this.#pending.length === 0) return;
    const batch = this.#pending;
    this.#pending = [];

    /** @type {string[]} */
    const uniqueTokens = [];
    /** @type {K[]} */
    const uniqueKeys = [];
    /** @type {Map<string, { resolve: (v: V) => void, reject: (e: unknown) => void }[]>} */
    const waitersByToken = new Map();
    for (const item of batch) {
      const existing = waitersByToken.get(item.token);
      if (existing === undefined) {
        uniqueTokens.push(item.token);
        uniqueKeys.push(item.key);
        const inFlight = this.#cacheEnabled ? this.#inFlight.get(item.token) : undefined;
        const list = inFlight !== undefined ? inFlight : [item.waiter];
        waitersByToken.set(item.token, list);
      } else if (!existing.includes(item.waiter)) {
        existing.push(item.waiter);
      }
    }

    const size = this.#maxBatchSize;
    for (let start = 0; start < uniqueKeys.length; start += size) {
      const chunkTokens = uniqueTokens.slice(start, start + size);
      const chunkKeys = uniqueKeys.slice(start, start + size);
      const chunkWaiters = chunkTokens.map((t) => /** @type {NonNullable<ReturnType<typeof waitersByToken.get>>} */ (waitersByToken.get(t)));
      void this.#dispatchChunk(chunkTokens, chunkKeys, chunkWaiters);
    }
  }

  /**
   * @param {string[]} tokens
   * @param {K[]} keys
   * @param {{ resolve: (v: V) => void, reject: (e: unknown) => void }[][]} waiterLists
   */
  async #dispatchChunk(tokens, keys, waiterLists) {
    /** @type {V[]} */
    let resolved;
    try {
      const raw = await this.#batchFn(keys);
      if (raw instanceof Map) {
        resolved = keys.map((key) => {
          if (!raw.has(key)) throw new DecodeError(`BatchLoader.custom Map did not contain key ${String(key)}`);
          return /** @type {V} */ (raw.get(key));
        });
      } else if (Array.isArray(raw)) {
        if (raw.length !== keys.length) {
          throw new DecodeError(`BatchLoader.custom returned ${raw.length} values for ${keys.length} keys`);
        }
        resolved = /** @type {V[]} */ (raw);
      } else {
        throw new DecodeError("BatchLoader.custom must return an Array or Map aligned to keys");
      }
    } catch (err) {
      for (let i = 0; i < tokens.length; i += 1) {
        this.#inFlight.delete(/** @type {string} */ (tokens[i]));
        for (const waiter of /** @type {{ resolve: (v: V) => void, reject: (e: unknown) => void }[]} */ (waiterLists[i])) {
          waiter.reject(err);
        }
      }
      return;
    }

    for (let i = 0; i < tokens.length; i += 1) {
      const token = /** @type {string} */ (tokens[i]);
      const value = /** @type {V} */ (resolved[i]);
      this.#inFlight.delete(token);
      if (this.#cacheEnabled && !this.#closed) this.#cache.set(token, value);
      for (const waiter of /** @type {{ resolve: (v: V) => void, reject: (e: unknown) => void }[]} */ (waiterLists[i])) {
        waiter.resolve(value);
      }
    }
  }
}
