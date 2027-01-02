// @ts-check

// Aggregate, window, and subquery helper constructors for `pgorm.pipeline`.
// Re-exported by `pipeline-expressions.js` and `pipeline.js`.

import { arg, args } from "./builder.js";
import { native } from "./operations.js";
import { wrapPipelineExpr } from "./pipeline-expressions.js";

/**
 * @param {string} name
 * @param {...unknown} operands
 */
function call(name, ...operands) {
  return wrapPipelineExpr(native.pipelineFunction(name, ...args(operands)));
}

/** @param {unknown} value */
export const sum = (value) => call("sum", value);
/** @param {unknown} value */
export const min = (value) => call("min", value);
/** @param {unknown} value */
export const max = (value) => call("max", value);
/** @param {unknown} value */
export const average = (value) => call("average", value);
/** @param {unknown} value */
export const stddev = (value) => call("stddev", value);
/** @param {unknown} value */
export const count = (value) => call("count", value);
/** @param {unknown} value */
export const countDistinct = (value) => call("countDistinct", value);
export const countRows = () => call("countRows");
export const rowNumber = () => call("rowNumber");
/** @param {unknown} value */
export const rank = (value) => call("rank", value);
/** @param {unknown} value */
export const rankDense = (value) => call("rankDense", value);
/** @param {unknown} value */
export const first = (value) => call("first", value);
/** @param {unknown} value */
export const last = (value) => call("last", value);

/**
 * @param {number} offset
 * @param {unknown} value
 */
export const lag = (offset, value) => call("lag", offset, value);

/**
 * @param {number} offset
 * @param {unknown} value
 */
export const lead = (offset, value) => call("lead", offset, value);

/**
 * PostgreSQL `EXISTS (<subpipeline>)`.
 *
 * @param {import("./pipeline.js").Pipeline} subquery
 */
// [spec:pgorm:req:pipeline-ext.bindings]
export function exists(subquery) {
  return wrapPipelineExpr(native.pipelineExists(arg(subquery)));
}

/**
 * PostgreSQL `NOT EXISTS (<subpipeline>)`.
 *
 * @param {import("./pipeline.js").Pipeline} subquery
 */
// [spec:pgorm:req:pipeline-ext.bindings]
export function notExists(subquery) {
  return wrapPipelineExpr(native.pipelineNotExists(arg(subquery)));
}

/**
 * PostgreSQL `<aggregate> FILTER (WHERE <predicate>)`.
 *
 * @param {unknown} aggregate
 * @param {unknown} predicate
 */
// [spec:pgorm:req:pipeline-ext.bindings]
export function aggFilter(aggregate, predicate) {
  return wrapPipelineExpr(native.pipelineBinary(arg(aggregate), "filterAgg", arg(predicate)));
}
