// @ts-check

// pgorm's PRQL-shaped pipeline: relation-to-relation stages over sources,
// compiled through prqlc to PostgreSQL SQL. Each stage returns a new
// pipeline. A stage's `With` form calls its function once with a `Binder`,
// whose placeholders belong to that stage alone, as pgorm brands them.
// [spec:pgorm:req:bindings.pipeline+1]
// [spec:pgorm:req:bindings.pipeline-binder]

import { arg, args, Builder, Handle, trusted, TRUSTED } from "./builder.js";
import { ReadOnlyQueryable } from "./connections.js";
import { gateOf, isModel, shapeOf } from "./model-shape.js";
import { native } from "./operations.js";
import { col, PipelineExpr } from "./pipeline-expressions.js";
import { heldOf } from "./scopes.js";
import { modelRead, selectModels, tupleRead } from "./pipeline-reads.js";
import { Binder, joinForImpl, loopStepImpl, Over, Source } from "./pipeline-ext.js";
import { SourceSelection, selectSourcesOf } from "./entity-sources.js";

export { Binder, Over, Source };

export {
  aggFilter,
  alias,
  average,
  caseWhen,
  col,
  count,
  countDistinct,
  countRows,
  exists,
  first,
  lag,
  last,
  lead,
  literal,
  max,
  min,
  notExists,
  PipelineExpr,
  rank,
  rankDense,
  rowNumber,
  stddev,
  sum,
  thatColumn,
  thisColumn,
} from "./pipeline-expressions.js";

/**
 * @typedef {import("./select.js").Table | string | Pipeline | Source | object} SourceInput
 * @typedef {(binder: Binder) => unknown} BinderFunction
 */

/**
 * The relation `source` names, a declared model read as its table, under its
 * alias when it has one.
 * [spec:pgorm:req:bindings.pipeline-models+1]
 *
 * @param {unknown} source
 */
function relation(source) {
  if (!isModel(source)) return arg(source);
  const shape = shapeOf(source);
  // [spec:pgorm:req:napi.scopes]    a scoped model is a source only through fromFor
  if (shape.scopes.length > 0) native.scopeCondition(shape.name, shape.scopes, null);
  // [spec:pgorm:req:bindings.personal-gates]    a gated model is a source only through fromFor
  const gate = gateOf(shape);
  if (gate !== null) native.personalGateCheckContext(gate, null);
  return arg(shape.table);
}

/**
 * Call a `With` function with a binder whose scope closes as it returns or
 * throws, and hand its result to `apply` with the scope: one expression, or a
 * list of them for a list-taking stage.
 *
 * @template T
 * @param {BinderFunction} fn
 * @param {boolean} single
 * @param {(result: unknown, scope: unknown) => T} apply
 * @returns {T}
 */
function scoped(fn, single, apply) {
  if (typeof fn !== "function") throw new TypeError("a With stage takes a function of its binder");
  const scope = native.pipelineScopeOpen();
  /** @type {unknown} */
  let result;
  try {
    result = fn(new Binder(scope, TRUSTED));
  } finally {
    native.pipelineScopeClose(scope);
  }
  if (result !== null && typeof result === "object" && typeof Object(result).then === "function") {
    throw new TypeError("a binder's function is synchronous: it returns expressions, not a promise");
  }
  if (single) return apply(arg(result), scope);
  if (result instanceof PipelineExpr) return apply([arg(result)], scope);
  if (!Array.isArray(result)) {
    throw new TypeError("a list stage's function returns an expression or an array of them");
  }
  return apply(args(result), scope);
}

/** @type {WeakMap<object, [unknown, import("./model-shape.js").Held, string | null][]>} */
const pipelinePurpose = new WeakMap();

/**
 * Attach `entries` (purpose-limitation check metadata) to `target` if non-empty.
 *
 * @template {object} T
 * @param {T} target
 * @param {readonly [unknown, import("./model-shape.js").Held, string | null][]} entries
 * @returns {T}
 */
function carryPurpose(target, entries) {
  if (entries.length > 0) pipelinePurpose.set(target, [...entries]);
  return target;
}

/**
 * Check `target` pipeline against its accumulated purpose limitations.
 *
 * @param {Pipeline} target
 */
function checkPipelinePurpose(target) {
  const entries = pipelinePurpose.get(target);
  if (entries && entries.length > 0) native.personalGateCheckSql(entries, arg(target));
}

/** @type {(handle: unknown, entries?: readonly [unknown, import("./model-shape.js").Held, string | null][]) => Pipeline} */
let pipelineOf;

/** A pipeline grouped and not yet aggregated, which is no relation. */
export class Grouped extends Handle {
  /** @type {unknown} */
  #purpose;

  /**
   * @param {unknown} handle
   * @param {symbol} [token]
   * @param {readonly [unknown, import("./model-shape.js").Held, string | null][]} [purpose]
   */
  constructor(handle, token, purpose = []) {
    trusted(token, "Grouped", "pipeline.group(..)");
    super(handle);
    this.#purpose = purpose;
  }

  /** @param {...unknown} aggregates */
  aggregate(...aggregates) {
    return pipelineOf(native.pipelineAggregate(arg(this), args(aggregates)), /** @type {any} */ (this.#purpose));
  }

  /** @param {BinderFunction} fn */
  aggregateWith(fn) {
    return scoped(fn, false, (list, scope) =>
      pipelineOf(native.pipelineAggregate(arg(this), list, scope), /** @type {any} */ (this.#purpose))
    );
  }
}

/**
 * @param {Pipeline} pipeline
 * @param {"derive" | "select" | "sort"} stage
 * @param {readonly unknown[]} list
 * @param {unknown} [scope]
 */
function listed(pipeline, stage, list, scope) {
  const next = pipelineOf(native.pipelineList(arg(pipeline), stage, list, scope), pipelinePurpose.get(pipeline));
  checkPipelinePurpose(next);
  return next;
}

/**
 * What a pipeline's own terminal runs on.
 *
 * @param {unknown} db
 */
function runner(db) {
  if (!(db instanceof ReadOnlyQueryable)) throw new TypeError("a pipeline runs on a Pool, a Connection or a Transaction");
  return db;
}

/**
 * A pipeline: a relation built stage by stage, run by its own terminals, as
 * Rust's `Pipeline` is, or as any statement is.
 */
export class Pipeline extends Builder {
  /**
   * @param {unknown} handle
   * @param {symbol} [token]
   */
  constructor(handle, token) {
    trusted(token, "Pipeline", "pipeline.from(source)");
    super(handle);
  }

  static {
    pipelineOf = (handle, entries = []) => carryPurpose(new Pipeline(handle, TRUSTED), entries);
  }

  /** @param {unknown} predicate */
  filter(predicate) {
    const next = pipelineOf(native.pipelineFilter(arg(this), arg(predicate)), pipelinePurpose.get(this));
    checkPipelinePurpose(next);
    return next;
  }

  /** @param {BinderFunction} fn */
  filterWith(fn) {
    return scoped(fn, true, (predicate, scope) => {
      const next = pipelineOf(native.pipelineFilter(arg(this), predicate, scope), pipelinePurpose.get(this));
      checkPipelinePurpose(next);
      return next;
    });
  }

  /** @param {...unknown} columns */
  derive(...columns) {
    return listed(this, "derive", args(columns));
  }

  /** @param {BinderFunction} fn */
  deriveWith(fn) {
    return scoped(fn, false, (list, scope) => listed(this, "derive", /** @type {unknown[]} */ (list), scope));
  }

  /** @param {...unknown} columns */
  select(...columns) {
    return listed(this, "select", args(columns));
  }

  /** @param {BinderFunction} fn */
  selectWith(fn) {
    return scoped(fn, false, (list, scope) => listed(this, "select", /** @type {unknown[]} */ (list), scope));
  }

  /** @param {...unknown} keys */
  sort(...keys) {
    return listed(this, "sort", args(keys));
  }

  /** @param {BinderFunction} fn */
  sortWith(fn) {
    return scoped(fn, false, (list, scope) => listed(this, "sort", /** @type {unknown[]} */ (list), scope));
  }

  /** @param {...unknown} keys */
  group(...keys) {
    return new Grouped(native.pipelineGroup(arg(this), args(keys)), TRUSTED, pipelinePurpose.get(this));
  }

  /** @param {BinderFunction} fn */
  groupWith(fn) {
    return scoped(fn, false, (list, scope) =>
      new Grouped(native.pipelineGroup(arg(this), list, scope), TRUSTED, pipelinePurpose.get(this))
    );
  }

  /**
   * @param {Over} over
   * @param {...unknown} columns
   */
  window(over, ...columns) {
    return pipelineOf(native.pipelineWindow(arg(this), arg(over), args(columns)), pipelinePurpose.get(this));
  }

  /**
   * @param {Over} over
   * @param {BinderFunction} fn
   */
  windowWith(over, fn) {
    return scoped(fn, false, (list, scope) =>
      pipelineOf(native.pipelineWindow(arg(this), arg(over), list, scope), pipelinePurpose.get(this))
    );
  }

  /** @param {number | bigint} count */
  take(count) {
    return pipelineOf(native.pipelineTake(arg(this), count), pipelinePurpose.get(this));
  }

  /**
   * Rows `start` through `end`, counted from 1, both included.
   *
   * @param {number | bigint} start
   * @param {number | bigint} end
   */
  takeRange(start, end) {
    return pipelineOf(native.pipelineTake(arg(this), start, end), pipelinePurpose.get(this));
  }

  /**
   * @param {SourceInput} source
   * @param {unknown} on
   * @param {{ kind?: "inner" | "left" | "right" | "full" }} [options]
   */
  join(source, on, { kind = "inner" } = {}) {
    const merged = [
      ...(pipelinePurpose.get(this) ?? []),
      ...(source instanceof Pipeline ? (pipelinePurpose.get(source) ?? []) : []),
    ];
    const next = pipelineOf(native.pipelineJoin(arg(this), kind, relation(source), arg(on)), merged);
    checkPipelinePurpose(next);
    return next;
  }

  /**
   * @param {SourceInput} source
   * @param {BinderFunction} fn
   * @param {{ kind?: "inner" | "left" | "right" | "full" }} [options]
   */
  joinWith(source, fn, { kind = "inner" } = {}) {
    const merged = [
      ...(pipelinePurpose.get(this) ?? []),
      ...(source instanceof Pipeline ? (pipelinePurpose.get(source) ?? []) : []),
    ];
    return scoped(fn, true, (on, scope) => {
      const next = pipelineOf(native.pipelineJoin(arg(this), kind, relation(source), on, scope), merged);
      checkPipelinePurpose(next);
      return next;
    });
  }

  /**
   * Direct scoped join of a model or registered entity under `cx` without
   * wrapping the right-hand side in a CTE (`Pipeline::join_for`).
   * [spec:pgorm:req:pipeline-ext.bindings]
   *
   * @param {unknown} cx
   * @param {unknown} source
   * @param {unknown} on
   * @param {{ kind?: "inner" | "left" | "right" | "full" }} [options]
   */
  joinFor(cx, source, on, { kind = "inner" } = {}) {
    return joinForImpl(this, cx, source, on, kind, false, {
      scoped,
      pipelineOf,
      purposeOf: (p) => pipelinePurpose.get(p),
      checkPurpose: checkPipelinePurpose,
    });
  }

  /**
   * Direct scoped join with a `Binder` callback (`Pipeline::join_for_with`).
   * [spec:pgorm:req:pipeline-ext.bindings]
   *
   * @param {unknown} cx
   * @param {unknown} source
   * @param {BinderFunction} fn
   * @param {{ kind?: "inner" | "left" | "right" | "full" }} [options]
   */
  joinForWith(cx, source, fn, { kind = "inner" } = {}) {
    return joinForImpl(this, cx, source, fn, kind, true, {
      scoped,
      pipelineOf,
      purposeOf: (p) => pipelinePurpose.get(p),
      checkPurpose: checkPipelinePurpose,
    });
  }

  /** @param {SourceInput} source */
  append(source) {
    const merged = [
      ...(pipelinePurpose.get(this) ?? []),
      ...(source instanceof Pipeline ? (pipelinePurpose.get(source) ?? []) : []),
    ];
    return pipelineOf(native.pipelineSet(arg(this), "append", relation(source)), merged);
  }

  /** @param {SourceInput} source */
  intersect(source) {
    const merged = [
      ...(pipelinePurpose.get(this) ?? []),
      ...(source instanceof Pipeline ? (pipelinePurpose.get(source) ?? []) : []),
    ];
    return pipelineOf(native.pipelineSet(arg(this), "intersect", relation(source)), merged);
  }

  /** @param {SourceInput} source */
  remove(source) {
    const merged = [
      ...(pipelinePurpose.get(this) ?? []),
      ...(source instanceof Pipeline ? (pipelinePurpose.get(source) ?? []) : []),
    ];
    return pipelineOf(native.pipelineSet(arg(this), "remove", relation(source)), merged);
  }

  /**
   * The pipeline's last stage: a registered source tuple's sources, each
   * read under the qualifier given for it or its table's name, decoded into
   * their models by the terminals of what this returns; or declared models,
   * each read under its alias or its table's name, every row a tuple of one
   * record per model, `null` where a join left that model's side absent.
   *
   * @param {...unknown} sources
   */
  selectSources(...sources) {
    const [first, options] = sources;
    if (first instanceof SourceSelection) {
      if (sources.length > 2) throw new TypeError("selectSources takes one source tuple and its options");
      return selectSourcesOf(this, first, /** @type {any} */ (options));
    }
    const entries = pipelinePurpose.get(this);
    return selectModels(this, sources, (handle) => {
      const wrapped = pipelineOf(handle, entries);
      checkPipelinePurpose(wrapped);
      return wrapped;
    });
  }

  /**
   * The rows read as a declared model's records, each field from the result
   * column of its SQL name, or as what `fn` makes of each row's record, as
   * Rust's `into_model::<M>` reads them.
   *
   * @param {unknown} target
   */
  intoModel(target) {
    const entries = pipelinePurpose.get(this);
    if (isModel(target) && entries && entries.length > 0) {
      const targetShape = shapeOf(target);
      for (const [gate, held] of entries) {
        if (held !== null && held.activities.length > 0) {
          native.personalGateCheckColumns(gate, held, targetShape.fields.map((f) => f.sql));
        }
      }
    }
    return modelRead(this, target, (handle) => {
      const wrapped = pipelineOf(handle, entries);
      checkPipelinePurpose(wrapped);
      return wrapped;
    });
  }

  /**
   * The rows read by position, each an array of its values in column order,
   * as Rust's `into_tuple` reads them, so a result naming one column twice is
   * read rather than refused.
   */
  intoTuple() {
    checkPipelinePurpose(this);
    return tupleRead(this);
  }

  distinct() {
    return pipelineOf(native.pipelineDistinct(arg(this)), pipelinePurpose.get(this));
  }

  /**
   * PostgreSQL `SELECT DISTINCT ON (<keys...>)`.
   * [spec:pgorm:req:pipeline-ext.bindings]
   *
   * @param {...unknown} keys
   */
  distinctOn(...keys) {
    return pipelineOf(native.pipelineDistinctOn(arg(this), args(keys)), pipelinePurpose.get(this));
  }

  /**
   * Recursive step (`WITH RECURSIVE`), passing a blank step pipeline to `fn`.
   * [spec:pgorm:req:pipeline-ext.bindings]
   *
   * @param {(step: Pipeline) => Pipeline} fn
   */
  loopStep(fn) {
    return loopStepImpl(this, fn, Pipeline, {
      pipelineOf,
      purposeOf: (p) => pipelinePurpose.get(p),
    });
  }

  /**
   * Row-level lock (`FOR UPDATE`, `FOR SHARE`, etc.) with optional `wait`
   * (`"nowait"` or `"skipLocked"`); locked pipelines require a writable handle.
   * [spec:pgorm:req:pipeline-ext.bindings]
   *
   * @param {"update" | "noKeyUpdate" | "share" | "keyShare"} strength
   * @param {{ wait?: "nowait" | "skipLocked" }} [options]
   */
  lock(strength, { wait } = {}) {
    return pipelineOf(native.pipelineLock(arg(this), strength, wait), pipelinePurpose.get(this));
  }

  /**
   * `FOR SHARE` row lock; requires a writable handle at execution.
   * [spec:pgorm:req:pipeline-ext.bindings]
   */
  lockShared() {
    return this.lock("share");
  }

  /**
   * `FOR UPDATE` row lock; requires a writable handle at execution.
   * [spec:pgorm:req:pipeline-ext.bindings]
   */
  lockExclusive() {
    return this.lock("update");
  }

  // [spec:pgorm:req:bindings.pipeline-terminals+1]
  /**
   * The SQL and values a terminal sends: `all`'s, or `one`'s and
   * `optional`'s, which compile with the `take 1` Rust appends.
   *
   * @override
   * @param {"all" | "one" | "optional"} [terminal]
   * @returns {import("./index.d.ts").Compiled}
   */
  inspect(terminal = "all") {
    checkPipelinePurpose(this);
    if (terminal === "all") return super.inspect();
    if (terminal !== "one" && terminal !== "optional") {
      throw new TypeError('a pipeline inspects its terminal "all", "one" or "optional"');
    }
    return this.take(1).inspect();
  }

  /**
   * Every row, by `Pipeline::all`.
   *
   * @param {unknown} db
   * @param {unknown} [options]
   */
  async all(db, options) {
    checkPipelinePurpose(this);
    return await runner(db).query(this, options);
  }

  /**
   * The first row, by `Pipeline::one`, which appends `take 1`; none is a
   * `DecodeError`.
   *
   * @param {unknown} db
   * @param {unknown} [options]
   */
  async one(db, options) {
    checkPipelinePurpose(this);
    return await runner(db).one(this.take(1), options);
  }

  /**
   * The first row, or null, by `Pipeline::one_opt`, which appends `take 1`.
   *
   * @param {unknown} db
   * @param {unknown} [options]
   */
  async optional(db, options) {
    checkPipelinePurpose(this);
    return await runner(db).optional(this.take(1), options);
  }
}

/** @param {SourceInput} source */
export function from(source) {
  return pipelineOf(native.pipelineFrom(relation(source)));
}

// [spec:pgorm:req:napi.scopes]
/**
 * Rust's `Pipeline::from_for`: the rows `cx`'s scopes hold of a model or a
 * registered entity, each scope it holds the value of a `filter` stage
 * binding the value. Another scoped table joins the pipeline as a pipeline
 * of its own, `fromFor(cx, other)`.
 *
 * @param {unknown} cx
 * @param {unknown} source
 */
export function fromFor(cx, source) {
  const held = heldOf(cx);
  if (!isModel(source)) {
    const entity = arg(source);
    return pipelineOf(native.entityPipelineFor(entity, native.entityScoping(entity, held)));
  }
  const shape = shapeOf(source);
  let pipeline = pipelineOf(native.pipelineFrom(arg(shape.table)));
  if (shape.scopes.length > 0) {
    const pairs = /** @type {[string, unknown][]} */ (native.scopeCondition(shape.name, shape.scopes, held));
    if (pairs.length > 0) {
      const compared = pairs.map(([field, value]) => col(/** @type {object} */ (source), field).eq(value));
      pipeline = pipeline.filter(compared.reduce((all, next) => all.and(next)));
    }
  }
  const gate = gateOf(shape);
  if (gate !== null) {
    const entries = held.activities.length > 0 ? [[gate, held, shape.alias]] : [];
    pipeline = pipelineOf(native.personalGatePipeline(gate, arg(pipeline), held, shape.qualifier), /** @type {any} */ (entries));
  }
  return pipeline;
}

/** @param {SourceInput} relationInput the relation, which `named` reads under a name of its own */
export function source(relationInput) {
  return new Source(native.pipelineSource(relation(relationInput)), TRUSTED);
}

export function over() {
  return new Over(native.pipelineOver(), TRUSTED);
}

export { SelectedSources, SourceSelection, sources, sourceTuples } from "./entity-sources.js";
export { PipelineSelector } from "./pipeline-reads.js";
