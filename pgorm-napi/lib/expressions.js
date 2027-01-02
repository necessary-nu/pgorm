// @ts-check

// Expressions over pgorm-query's builders. An operand that is not an
// expression is a value, bound as a parameter: nothing a caller passes becomes
// SQL text, and an identifier is quoted wherever it appears.
// [spec:pgorm:req:bindings.expressions+4]
// [spec:pgorm:req:bindings.quantifiers+4]

import { arg, Builder, Deferred, Handle, made, operandArg, trusted, TRUSTED } from "./builder.js";
import { ConstructionError } from "./errors.js";
import { native } from "./operations.js";
import { Predicate } from "./predicates.js";
import { Value, valueHandle } from "./values.js";
import { Windowed } from "./windows.js";

/**
 * @param {Expr} expr
 * @param {"asc" | "desc"} direction
 * @param {{ nulls?: "first" | "last" }} options
 */
function ordering(expr, direction, { nulls } = {}) {
  return new OrderBy(native.exprOrder(arg(expr), direction, nulls), TRUSTED);
}

/** An SQL expression. Every method returns a new expression. */
export class Expr extends Predicate {
  /**
   * @param {unknown} handle
   * @param {symbol} [token]
   */
  constructor(handle, token) {
    trusted(token, "SQL expression", "col(), bind(), literal(), call() and the other expression functions");
    super(handle);
  }

  /**
   * @param {string | import("./values.js").TypeName} type
   * @param {{ array?: boolean }} [options]
   */
  cast(type, { array = false } = {}) {
    return new Expr(native.exprCast(arg(this), type, array === true), TRUSTED);
  }

  /**
   * @param {string} collation
   * @param {{ schema?: string }} [options]
   */
  collate(collation, { schema } = {}) {
    return new Expr(native.exprCollate(arg(this), collation, schema), TRUSTED);
  }

  /** @param {unknown} index */
  at(index) {
    return new Expr(native.exprSubscript(arg(this), arg(index)), TRUSTED);
  }

  /**
   * @param {unknown} lower
   * @param {unknown} upper
   */
  slice(lower, upper) {
    return new Expr(native.exprSubscript(arg(this), arg(lower ?? null), arg(upper ?? null), true), TRUSTED);
  }

  /**
   * This call over a `Window` or an `ExtendedWindow` written inline, or over
   * the window the statement names; only a function call or `jsonArrayagg` /
   * `jsonObjectagg` takes one.
   *
   * @param {import("./windows.js").Window | import("./windows.js").ExtendedWindow | string} window
   */
  over(window) {
    return new Windowed(native.exprOver(arg(this), arg(window)), TRUSTED);
  }

  /** @param {string} alias */
  as(alias) {
    return new Aliased(native.exprAlias(arg(this), alias), TRUSTED);
  }

  /** @param {{ nulls?: "first" | "last" }} [options] */
  asc(options) {
    return ordering(this, "asc", options);
  }

  /** @param {{ nulls?: "first" | "last" }} [options] */
  desc(options) {
    return ordering(this, "desc", options);
  }
}

made.expr = (handle) => new Expr(handle, TRUSTED);

/** An expression and the name of the output column it makes. */
export class Aliased extends Builder {
  /**
   * @param {unknown} handle
   * @param {symbol} [token]
   */
  constructor(handle, token) {
    trusted(token, "aliased projection", "expr.as(name)");
    super(handle);
  }
}

/** An ORDER BY item. */
export class OrderBy extends Builder {
  /**
   * @param {unknown} handle
   * @param {symbol} [token]
   */
  constructor(handle, token) {
    trusted(token, "ordering", "expr.asc() or expr.desc()");
    super(handle);
  }
}

/**
 * A column, qualified by a table and its schema when they are given.
 *
 * @param {string} name
 * @param {{ table?: string, schema?: string }} [options]
 */
export function col(name, { table, schema } = {}) {
  return new Expr(native.exprCol(name, table, schema), TRUSTED);
}

/**
 * A value bound as a parameter, inferred as a parameter is or declared with
 * `Value`.
 *
 * @param {unknown} value
 */
export function bind(value) {
  return new Expr(native.exprBind(value instanceof Value ? valueHandle(value) : value), TRUSTED);
}

// [spec:pgorm:req:bindings.operands]
/**
 * A value written into the SQL text, as pgorm-query renders a constant, read
 * as a parameter is read. Every other operand is bound.
 *
 * @param {unknown} value
 */
export function literal(value) {
  return new Expr(native.exprLiteral(value), TRUSTED);
}

/**
 * A call to one of the functions pgorm-query constructs.
 *
 * @param {string} name
 * @param {...unknown} operands
 */
export function call(name, ...operands) {
  return new Expr(native.exprCall(name, operands.map(operandArg)), TRUSTED);
}

/**
 * PostgreSQL `TS_HEADLINE([config, ]document, query[, options])`.
 * [spec:pgorm:req:fts-trgm.bindings]
 *
 * @param {unknown} document
 * @param {unknown} query
 * @param {{ config?: unknown, options?: unknown }} [opts]
 */
export function tsHeadline(document, query, opts) {
  const config = opts?.config === undefined || opts?.config === null ? undefined : operandArg(opts.config);
  const options = opts?.options === undefined || opts?.options === null ? undefined : operandArg(opts.options);
  return new Expr(
    native.exprTsHeadline(config, operandArg(document), operandArg(query), options),
    TRUSTED,
  );
}

/**
 * PostgreSQL `SETWEIGHT(vector, weight)` with closed weight `"A" | "B" | "C" | "D"`.
 * [spec:pgorm:req:fts-trgm.bindings]
 *
 * @param {unknown} vector
 * @param {"A" | "B" | "C" | "D"} weight
 */
export function setweight(vector, weight) {
  return new Expr(native.exprSetweight(operandArg(vector), weight), TRUSTED);
}

/**
 * PostgreSQL `pg_trgm` `SIMILARITY(left, right)`.
 * [spec:pgorm:req:fts-trgm.bindings]
 *
 * @param {unknown} left
 * @param {unknown} right
 */
export function similarity(left, right) {
  return call("similarity", left, right);
}

/**
 * PostgreSQL `pg_trgm` `WORD_SIMILARITY(left, right)`.
 * [spec:pgorm:req:fts-trgm.bindings]
 *
 * @param {unknown} left
 * @param {unknown} right
 */
export function wordSimilarity(left, right) {
  return call("word_similarity", left, right);
}

/**
 * PostgreSQL `pg_trgm` `STRICT_WORD_SIMILARITY(left, right)`.
 * [spec:pgorm:req:fts-trgm.bindings]
 *
 * @param {unknown} left
 * @param {unknown} right
 */
export function strictWordSimilarity(left, right) {
  return call("strict_word_similarity", left, right);
}

/**
 * PostgreSQL `pg_trgm` `SHOW_TRGM(text)`.
 * [spec:pgorm:req:fts-trgm.bindings]
 *
 * @param {unknown} text
 */
export function showTrgm(text) {
  return call("show_trgm", text);
}

/**
 * A call of the function `name`, any function the server has, each operand
 * bound unless it is an expression: Rust's `Func::named`. The name is an
 * identifier, written bare when it is a lowercase name PostgreSQL does not
 * restrict and quoted otherwise, so it names a function and is never read
 * as syntax.
 * [spec:pgorm:req:bindings.named-functions]
 *
 * @param {string} name
 * @param {...unknown} operands
 */
export function func(name, ...operands) {
  return new Expr(native.exprFunc(name, operands.map(operandArg)), TRUSTED);
}

// [spec:pgorm:req:bindings.current-keywords]
/** `CURRENT_DATE`, the date the transaction started. */
export function currentDate() {
  return new Expr(native.exprCurrent("date"), TRUSTED);
}

/** `CURRENT_TIME`, the time of day the transaction started. */
export function currentTime() {
  return new Expr(native.exprCurrent("time"), TRUSTED);
}

/** `CURRENT_TIMESTAMP`, the instant the transaction started. */
export function currentTimestamp() {
  return new Expr(native.exprCurrent("timestamp"), TRUSTED);
}

/**
 * A piece of SQL the builders have no method for, written as a tagged
 * template: its text is SQL, and each interpolation goes between the
 * pieces, an expression embedded as it is and any other value bound, as
 * Rust's `Expr::template` binds its values. Called as a function with a
 * string, it refuses, so text built at run time cannot become a template by
 * accident: the text is the program's, as Rust's `&'static str` holds it to
 * be.
 * [spec:pgorm:req:bindings.template]
 *
 * @param {TemplateStringsArray} strings
 * @param {...unknown} values
 */
export function template(strings, ...values) {
  if (!Array.isArray(strings) || !Array.isArray(/** @type {{ raw?: unknown }} */ (strings).raw) || !Object.isFrozen(strings)) {
    throw new TypeError("a template is a tagged template literal, template`..`, whose text is the program's own");
  }
  return new Expr(native.exprTemplate([...strings], values.map(operandArg)), TRUSTED);
}

/** @param {...unknown} items */
export function tuple(...items) {
  return new Expr(native.exprTuple(items.map(operandArg)), TRUSTED);
}

/**
 * `EXISTS (select)`.
 *
 * @param {import("./select.js").Select} select
 */
export function exists(select) {
  return new Expr(native.exprSubquery("exists", arg(select)), TRUSTED);
}

/**
 * `(select)`, a subquery yielding one value.
 *
 * @param {import("./select.js").Select} select
 */
export function scalar(select) {
  return new Expr(native.exprSubquery("scalar", arg(select)), TRUSTED);
}

/**
 * `ARRAY(select)`: the subquery's one column collected into one array value,
 * which can be cast and compared as a value where a subquery's rows cannot.
 *
 * @param {import("./select.js").Select} select
 */
export function array(select) {
  return new Expr(native.exprSubquery("array", arg(select)), TRUSTED);
}

/**
 * The quantifier and the values `value` ranges over when it is `any(..)` or
 * `all(..)` over a list holding no expression: what a registered column
 * converts to its declared kind and compares through its `pgorm::Column`.
 *
 * @type {(value: unknown) => readonly ["any" | "all", readonly unknown[]] | undefined}
 */
export let listedValues;

/**
 * `ANY (..)` or `ALL (..)`, the right operand of an operator PostgreSQL reads
 * one after and nothing else: `col("id").eq(any(ids))`,
 * `col("name").like(any(patterns))`. It has no SQL of its own to inspect.
 */
export class Quantified extends Handle {
  /** @type {readonly ["any" | "all", readonly unknown[]] | undefined} */
  #listed;

  /**
   * @param {unknown} handle
   * @param {symbol} [token]
   * @param {"any" | "all"} [quantifier]
   * @param {unknown} [source]
   */
  constructor(handle, token, quantifier, source) {
    trusted(token, "quantified operand", "any() or all()");
    super(handle);
    if (quantifier !== undefined && listable(source)) {
      this.#listed = Object.freeze([quantifier, Object.freeze([...source])]);
    }
  }

  static {
    listedValues = (value) => value instanceof Quantified ? value.#listed : undefined;
  }
}

/**
 * `ANY (..)`: true when the operator holds for some element of an array —
 * an expression, or a value bound as one array parameter — or some row of a
 * subquery. Over an empty array or no rows it is false.
 *
 * @param {import("./select.js").Select | unknown} source
 */
export function any(source) {
  return quantified("any", source);
}

/**
 * `ALL (..)`: true when the operator holds for every element of an array,
 * or every row of a subquery. Over an empty array or no rows it is true.
 *
 * @param {import("./select.js").Select | unknown} source
 */
export function all(source) {
  return quantified("all", source);
}

/**
 * Whether `source` is a list of values a registered column can type: an
 * array holding no expression.
 *
 * @param {unknown} source
 * @returns {source is unknown[]}
 */
function listable(source) {
  return Array.isArray(source) && !source.some((item) => item instanceof Handle);
}

/**
 * `ANY` or `ALL` of `source`. A list the array cannot be inferred from, an
 * empty one or one of ranges of no inferable kind, is kept for a registered
 * column to type, and refused, with the error inferring it met, wherever it
 * is used beside anything else.
 * [spec:pgorm:req:bindings.quantifiers+4]
 *
 * @param {"any" | "all"} quantifier
 * @param {unknown} source
 */
function quantified(quantifier, source) {
  try {
    return new Quantified(native.exprQuantified(quantifier, arg(source)), TRUSTED, quantifier, source);
  } catch (error) {
    if (!(error instanceof ConstructionError) || !listable(source)) throw error;
    return new Quantified(new Deferred(error), TRUSTED, quantifier, source);
  }
}
