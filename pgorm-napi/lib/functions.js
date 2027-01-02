// @ts-check

// Typed PostgreSQL stored functions and `SECURITY DEFINER` doors: validates
// identifiers, enforces `reads` vs `writes` access (defaulting to `writes`)
// before any SQL reaches PostgreSQL, extracts `Scope` arguments from a
// `ScopeContext`, wraps `Redacted` arguments so errors and metrics scrub them,
// and integrates with `db.batch(...)` wire pipelining and `QueryBudget`.
// [spec:pgorm:req:db-fn.bindings]

import { ConstructionError } from "./errors.js";
import { Queryable, ReadOnlyQueryable } from "./queryable.js";
import { Held } from "./raw-sql.js";
import { Redacted } from "./redacted.js";
import { heldOf, Scope } from "./scopes.js";

const ACCESS_MODES = new Set(["reads", "writes"]);
const RETURN_MODES = new Set(["void", "scalar", "opt_scalar", "row", "opt_row", "rows"]);
const CAST_RE = /^[A-Za-z_][A-Za-z0-9_.\[\] "]*$/;
const MADE = Symbol("pgorm-napi db function");

/**
 * @param {unknown} name
 * @param {string} what
 * @returns {string}
 */
function quoteIdent(name, what) {
  if (typeof name !== "string" || name.length === 0) {
    throw new ConstructionError(`a DB function ${what} must be a non-empty identifier`);
  }
  if (name.includes("\0")) {
    throw new ConstructionError(`a DB function ${what} cannot contain NUL`);
  }
  return `"${name.replaceAll('"', '""')}"`;
}

/**
 * @param {unknown} cast
 * @returns {string | null}
 */
function validateCast(cast) {
  if (cast === undefined || cast === null) return null;
  if (typeof cast !== "string" || !CAST_RE.test(cast)) {
    throw new ConstructionError(`invalid PostgreSQL parameter cast: ${String(cast)}`);
  }
  return cast;
}

/**
 * @param {unknown} scope
 * @returns {string | null}
 */
function scopeLabel(scope) {
  if (scope === undefined || scope === null) return null;
  if (scope instanceof Scope) return scope.scopeName;
  if (typeof scope === "string" && scope.length > 0) return scope;
  throw new ConstructionError("a DB parameter scope must be a Scope or non-empty scope name");
}

/**
 * Extract the sole column value of a scalar row object.
 *
 * @param {Record<string, unknown>} row
 * @returns {unknown}
 */
function firstColumn(row) {
  const keys = Object.keys(row);
  return keys.length === 0 ? undefined : row[keys[0]];
}

/** A prepared call to a {@link DbFunction}, ready to run or pass to `db.batch(...)`. */
// [spec:pgorm:req:db-fn.bindings]
export class DbFunctionCall {
  /** @type {Held} */
  #statement;
  /** @type {"reads" | "writes"} */
  #access;
  /** @type {"void" | "scalar" | "opt_scalar" | "row" | "opt_row" | "rows"} */
  #returns;

  /**
   * @param {Held} statement
   * @param {"reads" | "writes"} access
   * @param {"void" | "scalar" | "opt_scalar" | "row" | "opt_row" | "rows"} returns
   * @param {symbol} [token]
   */
  constructor(statement, access, returns, token) {
    if (token !== MADE) throw new TypeError("a DbFunctionCall comes from dbFunction(..).prepare(..)");
    this.#statement = statement;
    this.#access = access;
    this.#returns = returns;
    /** @readonly */
    this.statement = statement;
    /** @readonly */
    this.access = access;
    /** @readonly */
    this.returns = returns;
    Object.freeze(this);
  }

  inspect() {
    return this.#statement.inspect();
  }

  /** @returns {"all" | "one" | "optional" | "execute"} */
  get _batchMode() {
    if (this.#returns === "scalar" || this.#returns === "row") return "one";
    if (this.#returns === "opt_scalar" || this.#returns === "opt_row") return "optional";
    if (this.#returns === "void") return this.#access === "writes" ? "execute" : "all";
    return "all";
  }

  /**
   * @param {unknown} raw
   * @returns {unknown}
   */
  _decodeBatch(raw) {
    if (this.#returns === "void") return undefined;
    if (this.#returns === "scalar") return firstColumn(/** @type {Record<string, unknown>} */ (raw));
    if (this.#returns === "opt_scalar") {
      return raw === null ? null : firstColumn(/** @type {Record<string, unknown>} */ (raw));
    }
    return raw;
  }

  /**
   * @param {unknown} db
   * @param {unknown} [options]
   */
  async run(db, options) {
    if (!(db instanceof ReadOnlyQueryable)) {
      throw new TypeError("a DB function runs on a Pool, a Connection or a Transaction");
    }
    if (this.#access === "writes" && !(db instanceof Queryable)) {
      throw new TypeError("a read-only connection refuses writes DB functions");
    }
    if (this.#returns === "void") {
      if (this.#access === "writes") {
        await /** @type {Queryable} */ (db).execute(this.#statement, options);
      } else {
        await db.query(this.#statement, options);
      }
      return undefined;
    }
    if (this.#returns === "scalar") {
      return firstColumn(await db.one(this.#statement, options));
    }
    if (this.#returns === "opt_scalar") {
      const row = await db.optional(this.#statement, options);
      return row === null ? null : firstColumn(row);
    }
    if (this.#returns === "row") {
      return await db.one(this.#statement, options);
    }
    if (this.#returns === "opt_row") {
      return await db.optional(this.#statement, options);
    }
    return await db.query(this.#statement, options);
  }
}

/**
 * @typedef {{
 *   readonly name: string,
 *   readonly cast: string | null,
 *   readonly scope: string | null,
 *   readonly optional: boolean,
 *   readonly redacted: boolean,
 * }} NormalizedParam
 */

/** Typed descriptor for a PostgreSQL stored function or `SECURITY DEFINER` door. */
// [spec:pgorm:req:db-fn.bindings]
export class DbFunction {
  /** @type {string} */
  #qualified;
  /** @type {readonly NormalizedParam[]} */
  #params;
  /** @type {"reads" | "writes"} */
  #access;
  /** @type {"void" | "scalar" | "opt_scalar" | "row" | "opt_row" | "rows"} */
  #returns;

  /**
   * @param {{
   *   name: string,
   *   schema?: string | null,
   *   params?: readonly { name: string, cast?: string | null, scope?: unknown, optional?: boolean, redacted?: boolean }[],
   *   access?: "reads" | "writes",
   *   returns?: "void" | "scalar" | "opt_scalar" | "row" | "opt_row" | "rows",
   * }} spec
   * @param {symbol} [token]
   */
  constructor(spec, token) {
    if (token !== MADE) throw new TypeError("a DbFunction comes from dbFunction(..)");
    const { name, schema = null, params = [], access = "writes", returns = "void" } = spec;
    const quotedName = quoteIdent(name, "name");
    this.#qualified = schema !== null && schema !== undefined
      ? `${quoteIdent(schema, "schema")}.${quotedName}`
      : quotedName;
    if (!ACCESS_MODES.has(access)) {
      throw new ConstructionError(`DB function access must be "reads" or "writes", not ${String(access)}`);
    }
    if (!RETURN_MODES.has(returns)) {
      throw new ConstructionError(
        'DB function returns must be one of "void", "scalar", "opt_scalar", "row", "opt_row", "rows"',
      );
    }
    if (!Array.isArray(params)) throw new TypeError("DB function params must be an array");
    /** @type {Set<string>} */
    const seen = new Set();
    /** @type {NormalizedParam[]} */
    const normalized = [];
    for (const raw of params) {
      if (typeof raw !== "object" || raw === null) throw new TypeError("each DB function param is an object");
      if (typeof raw.name !== "string" || raw.name.length === 0) {
        throw new ConstructionError("DB function param name must be a non-empty string");
      }
      if (seen.has(raw.name)) throw new ConstructionError(`duplicate parameter name "${raw.name}"`);
      seen.add(raw.name);
      normalized.push(Object.freeze({
        name: raw.name,
        cast: validateCast(raw.cast),
        scope: scopeLabel(raw.scope),
        optional: Boolean(raw.optional),
        redacted: Boolean(raw.redacted),
      }));
    }
    this.#params = Object.freeze(normalized);
    this.#access = access;
    this.#returns = returns;
    /** @readonly */
    this.name = name;
    /** @readonly */
    this.schema = schema ?? null;
    /** @readonly */
    this.params = this.#params;
    /** @readonly */
    this.access = access;
    /** @readonly */
    this.returns = returns;
    Object.freeze(this);
  }

  get isScoped() {
    return this.#params.some((p) => p.scope !== null);
  }

  get isReads() {
    return this.#access === "reads";
  }

  /**
   * @param {unknown} cx
   * @param {readonly unknown[]} args
   * @returns {DbFunctionCall}
   */
  #bind(cx, args) {
    const callerParams = this.#params.filter((p) => p.scope === null);
    if (args.length !== callerParams.length) {
      throw new TypeError(`${this.name} expects ${callerParams.length} argument(s), got ${args.length}`);
    }
    /** @type {Map<string, [unknown, boolean]>} */
    const scopeMap = new Map();
    if (cx !== undefined) {
      const held = heldOf(cx);
      for (const [sName, sVal, isEvery] of held.held) {
        if (scopeMap.has(sName)) {
          throw new ConstructionError(`context ${held.label} holds scope ${sName} more than once`);
        }
        scopeMap.set(sName, [sVal, isEvery]);
      }
    }
    /** @type {string[]} */
    const placeholders = [];
    /** @type {unknown[]} */
    const values = [];
    let callerIdx = 0;
    for (const param of this.#params) {
      /** @type {unknown} */
      let rawVal;
      if (param.scope !== null) {
        const entry = scopeMap.get(param.scope);
        if (entry === undefined) {
          throw new ConstructionError(`DB function ${this.name} requires scope ${param.scope} in context`);
        }
        const [sVal, isEvery] = entry;
        if (isEvery) {
          if (!param.optional) {
            throw new ConstructionError(
              `DB function ${this.name} parameter "${param.name}" refuses every(${param.scope})`,
            );
          }
          rawVal = null;
        } else {
          rawVal = sVal;
        }
      } else {
        rawVal = args[callerIdx++];
      }

      if (rawVal === null || rawVal === undefined) {
        placeholders.push(param.cast ? `NULL::${param.cast}` : "NULL");
        continue;
      }
      const bound = param.redacted && !(rawVal instanceof Redacted) ? new Redacted(rawVal) : rawVal;
      values.push(bound);
      const pos = values.length;
      placeholders.push(param.cast ? `$${pos}::${param.cast}` : `$${pos}`);
    }
    const callSql = `${this.#qualified}(${placeholders.join(", ")})`;
    const sql = this.#returns === "void" || this.#returns === "scalar" || this.#returns === "opt_scalar"
      ? `SELECT ${callSql}`
      : `SELECT * FROM ${callSql}`;
    const held = new Held(sql, values, this.#access === "reads");
    return new DbFunctionCall(held, this.#access, this.#returns, MADE);
  }

  /** @param {...unknown} args */
  prepare(...args) {
    if (this.isScoped) {
      throw new ConstructionError(`scoped DB function ${this.name} requires prepareFor(cx, ...) or callFor(db, cx, ...)`);
    }
    return this.#bind(undefined, args);
  }

  /**
   * @param {unknown} cx
   * @param {...unknown} args
   */
  prepareFor(cx, ...args) {
    return this.#bind(cx, args);
  }

  /**
   * @param {unknown} db
   * @param {...unknown} args
   */
  async call(db, ...args) {
    return await this.prepare(...args).run(db);
  }

  /**
   * @param {unknown} db
   * @param {unknown} cx
   * @param {...unknown} args
   */
  async callFor(db, cx, ...args) {
    return await this.prepareFor(cx, ...args).run(db);
  }
}

/**
 * Declare a typed PostgreSQL stored function or `SECURITY DEFINER` door.
 * [spec:pgorm:req:db-fn.bindings]
 *
 * @param {{
 *   name: string,
 *   schema?: string | null,
 *   params?: readonly { name: string, cast?: string | null, scope?: unknown, optional?: boolean, redacted?: boolean }[],
 *   access?: "reads" | "writes",
 *   returns?: "void" | "scalar" | "opt_scalar" | "row" | "opt_row" | "rows",
 * }} spec
 */
export function dbFunction(spec) {
  if (typeof spec !== "object" || spec === null) throw new TypeError("dbFunction takes a descriptor object");
  return new DbFunction(spec, MADE);
}
