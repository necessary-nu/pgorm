// @ts-check

// Scoped direct join and recursive loop-step helpers for `pgorm.pipeline.Pipeline`.
// [spec:pgorm:req:pipeline-ext.bindings]

import { arg, args, Handle, trusted, TRUSTED } from "./builder.js";
import { gateOf, isModel, shapeOf } from "./model-shape.js";
import { native } from "./operations.js";
import { col, PipelineExpr } from "./pipeline-expressions.js";
import { heldOf } from "./scopes.js";

/**
 * Mints a stage's placeholders; it binds only while its `With` function runs.
 */
export class Binder {
  /** @type {unknown} */
  #scope;

  /**
   * @param {unknown} scope
   * @param {symbol} [token]
   */
  constructor(scope, token) {
    trusted(token, "Binder", "a pipeline stage's With form");
    this.#scope = scope;
  }

  /**
   * One placeholder for one value, usable only in the expressions the
   * function returns to its stage.
   *
   * @param {unknown} value
   */
  bind(value) {
    return new PipelineExpr(native.pipelineBind(this.#scope, arg(value)), TRUSTED);
  }
}

/** A relation read under a name of its own. */
export class Source extends Handle {
  /**
   * @param {unknown} handle
   * @param {symbol} [token]
   */
  constructor(handle, token) {
    trusted(token, "Source", "pipeline.source(relation)");
    super(handle);
  }

  /** @param {string} name */
  named(name) {
    return new Source(native.pipelineNamed(arg(this), name), TRUSTED);
  }
}

/** A window: its partition, ordering and frame. */
export class Over extends Handle {
  /**
   * @param {unknown} handle
   * @param {symbol} [token]
   */
  constructor(handle, token) {
    trusted(token, "Over", "pipeline.over()");
    super(handle);
  }

  /** @param {...unknown} keys */
  by(...keys) {
    return new Over(native.pipelineOverKeys(arg(this), "by", args(keys)), TRUSTED);
  }

  /** @param {...unknown} keys */
  sortBy(...keys) {
    return new Over(native.pipelineOverKeys(arg(this), "sortBy", args(keys)), TRUSTED);
  }

  /**
   * @param {number | bigint | null} start
   * @param {number | bigint | null} end
   */
  rows(start, end) {
    return new Over(native.pipelineOverFrame(arg(this), "rows", start, end), TRUSTED);
  }

  /**
   * @param {number | bigint | null} start
   * @param {number | bigint | null} end
   */
  range(start, end) {
    return new Over(native.pipelineOverFrame(arg(this), "range", start, end), TRUSTED);
  }
}

/**
 * Direct scoped join helper shared by `Pipeline.joinFor` and `joinForWith`.
 *
 * @param {import("./pipeline.js").Pipeline} pipeline
 * @param {unknown} cx
 * @param {unknown} source
 * @param {unknown} onOrFn
 * @param {"inner" | "left" | "right" | "full"} kind
 * @param {boolean} withBinder
 * @param {{
 *   scoped: (fn: any, single: boolean, apply: (result: unknown, scope: unknown) => any) => any,
 *   pipelineOf: (handle: unknown, entries?: any) => import("./pipeline.js").Pipeline,
 *   purposeOf: (pipeline: import("./pipeline.js").Pipeline) => any,
 *   checkPurpose: (pipeline: import("./pipeline.js").Pipeline) => void,
 * }} hooks
 */
export function joinForImpl(pipeline, cx, source, onOrFn, kind, withBinder, hooks) {
  const held = heldOf(cx);
  if (!isModel(source)) {
    const entity = arg(source);
    const scoping = native.entityScoping(entity, held);
    if (withBinder) {
      return hooks.scoped(onOrFn, true, (on, scope) =>
        hooks.pipelineOf(
          native.entityJoinPipelineFor(arg(pipeline), kind, entity, scoping, on, scope),
          hooks.purposeOf(pipeline),
        ),
      );
    }
    return hooks.pipelineOf(
      native.entityJoinPipelineFor(arg(pipeline), kind, entity, scoping, arg(onOrFn)),
      hooks.purposeOf(pipeline),
    );
  }
  const shape = shapeOf(source);
  /** @type {import("./pipeline-expressions.js").PipelineExpr[]} */
  const scopePreds = [];
  if (shape.scopes.length > 0) {
    const pairs = /** @type {[string, unknown][]} */ (native.scopeCondition(shape.name, shape.scopes, held));
    for (const [field, value] of pairs) {
      scopePreds.push(col(/** @type {object} */ (source), field).eq(value));
    }
  }
  const gate = gateOf(shape);
  const merged = [
    ...(hooks.purposeOf(pipeline) ?? []),
    ...(gate !== null && held.activities.length > 0 ? [[gate, held, shape.alias]] : []),
  ];
  /**
   * @param {unknown} onArg
   * @param {unknown} scope
   */
  const apply = (onArg, scope) => {
    const handle = gate !== null
      ? native.personalGateJoinPipeline(gate, arg(pipeline), kind, arg(shape.table), onArg, scope, held, shape.qualifier)
      : native.pipelineJoin(arg(pipeline), kind, arg(shape.table), onArg, scope);
    const next = hooks.pipelineOf(handle, merged);
    hooks.checkPurpose(next);
    return next;
  };
  if (withBinder) {
    if (typeof onOrFn !== "function") throw new TypeError("joinForWith takes a function of its binder");
    const fn = /** @type {(binder: unknown) => unknown} */ (onOrFn);
    return hooks.scoped(
      (/** @type {unknown} */ binder) => {
        const expr = fn(binder);
        return scopePreds.reduce((acc, pred) => /** @type {any} */ (acc).and(pred), expr);
      },
      true,
      apply,
    );
  }
  const combined = scopePreds.reduce((acc, pred) => /** @type {any} */ (acc).and(pred), onOrFn);
  return apply(arg(combined), undefined);
}

/**
 * Recursive step helper (`WITH RECURSIVE`) for `Pipeline.loopStep`.
 *
 * @param {import("./pipeline.js").Pipeline} pipeline
 * @param {unknown} fn
 * @param {new (...args: any[]) => import("./pipeline.js").Pipeline} PipelineClass
 * @param {{
 *   pipelineOf: (handle: unknown, entries?: any) => import("./pipeline.js").Pipeline,
 *   purposeOf: (pipeline: import("./pipeline.js").Pipeline) => any,
 * }} hooks
 */
export function loopStepImpl(pipeline, fn, PipelineClass, hooks) {
  if (typeof fn !== "function") throw new TypeError("loopStep takes a function of its step pipeline");
  /** @type {readonly unknown[]} */
  let stepPurpose = [];
  const next = native.pipelineLoopStep(arg(pipeline), (/** @type {unknown} */ emptyHandle) => {
    const result = fn(hooks.pipelineOf(emptyHandle));
    if (result !== null && typeof result === "object" && typeof Object(result).then === "function") {
      throw new TypeError("a loopStep function is synchronous: it returns a Pipeline, not a promise");
    }
    if (!(result instanceof PipelineClass)) {
      throw new TypeError("loopStep callback must return a Pipeline");
    }
    stepPurpose = hooks.purposeOf(result) ?? [];
    return arg(result);
  });
  return hooks.pipelineOf(next, [...(hooks.purposeOf(pipeline) ?? []), ...stepPurpose]);
}
