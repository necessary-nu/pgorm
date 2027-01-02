// @ts-check

// What a model query and a projection of one share: the recipe a statement
// is built from — fields or items, joins, conditions, grouping, DISTINCT,
// ordering, window and lock — the clauses that change it, and the cursor and
// pages over it.
// [spec:pgorm:req:bindings.model-reads+1]
// [spec:pgorm:req:bindings.model-clauses]

import { arg, TRUSTED } from "./builder.js";
import { Condition } from "./conditions.js";
import { ConstructionError } from "./errors.js";
import { Expr, OrderBy } from "./expressions.js";
import { cursorOver, paginatorOver } from "./cursors.js";
import {
  checkStatementPurpose,
  fieldOf,
  heldOnJoin,
  projected,
  qualified,
  sameTable,
  shapeOf,
} from "./model-shape.js";
import { native } from "./operations.js";
import { relationOn, shapesOf, startOf } from "./relation-parts.js";
import { heldOf } from "./scopes.js";
import { Select, select } from "./select.js";

const JOINS = ["inner", "left", "right", "full"];

/** The lock strengths and waits a model query takes, as the statement builder's `lock` does. */
const STRENGTHS = ["update", "noKeyUpdate", "share", "keyShare"];
const WAITS = ["nowait", "skipLocked"];

/**
 * One item of a projection: the key its value is read under, the result
 * column it is projected as, the expression projected, and the declaration
 * its value decodes by.
 *
 * @typedef {object} Item
 * @property {import("./model-shape.js").Field} field `field.field` is the key, `field.sql` the result column.
 * @property {Expr | import("./expressions.js").Aliased} projected
 */

/**
 * What a model query reads and how: the fields it selects, or a projection's
 * items; the tables it joins, its conditions, grouping, DISTINCT, ordering,
 * window and lock.
 *
 * @typedef {object} Recipe
 * @property {import("./model-shape.js").Shape} shape
 * @property {import("./model-shape.js").Held} held
 * @property {readonly import("./model-shape.js").Field[]} fields
 * @property {readonly { table: import("./select.js").Table, on: Expr | Condition, kind: "inner" | "left" | "right" | "full", shape: import("./model-shape.js").Shape, qualifier: string, held?: import("./model-shape.js").Held }[]} joins
 * @property {readonly (Expr | Condition)[]} wheres
 * @property {readonly OrderBy[]} orders
 * @property {number | bigint | null} limit
 * @property {number | bigint | null} offset
 * @property {boolean | readonly Expr[]} distinct `true` is DISTINCT, a list of columns DISTINCT ON; the later call wins.
 * @property {readonly unknown[]} groups
 * @property {readonly (Expr | Condition)[]} havings
 * @property {{ strength: string, wait: string | undefined, of: readonly unknown[] } | null} lock
 * @property {readonly Item[] | null} items
 * @property {readonly import("./model-tree.js").TreeBranch[]} [includes]
 * @property {string} [includeStrategy]
 */

/**
 * @param {unknown} predicate
 * @returns {Expr | Condition}
 */
export function predicateOf(predicate) {
  if (!(predicate instanceof Expr) && !(predicate instanceof Condition)) {
    throw new TypeError("a condition is an expression or a Condition");
  }
  return predicate;
}

/**
 * @param {readonly unknown[]} orderings
 * @returns {OrderBy[]}
 */
export function orderingsOf(orderings) {
  return orderings.map((ordering) => {
    if (!(ordering instanceof OrderBy)) throw new TypeError("an ordering is expr.asc() or expr.desc()");
    return ordering;
  });
}

/**
 * How many lists of fields, other than its every field, a shape keeps the
 * SELECT of: a program names a handful, and one past them is built each
 * time.
 */
const KEPT_SELECTIONS = 16;

/** @type {WeakMap<import("./model-shape.js").Shape, { every: unknown, named: Map<string, unknown> }>} */
const selections = new WeakMap();

// [spec:pgorm:req:bindings.statements]
// [spec:pgorm:req:bindings.model-casts]
/**
 * The native half of `SELECT fields FROM table`, each field projected as its
 * declaration reads it, which every query of `fields` of `shape` starts from.
 * Nothing it is built from changes and no builder changes it, so it is built
 * once per list of fields, except where a field reads through a
 * `selectWith`: that function is the program's, and runs as each query is
 * made.
 *
 * @param {import("./model-shape.js").Shape} shape
 * @param {readonly import("./model-shape.js").Field[]} fields
 * @returns {unknown}
 */
function fieldsSelect(shape, fields) {
  const build = () =>
    arg(select(...fields.map((field) => projected(field, qualified(field, shape.qualifier), field.sql))).from(shape.table));
  if (fields.some((field) => field.column.selectWith !== null)) return build();
  let kept = selections.get(shape);
  if (kept === undefined) {
    kept = { every: undefined, named: new Map() };
    selections.set(shape, kept);
  }
  if (fields === shape.fields) return kept.every ??= build();
  const key = JSON.stringify(fields.map((field) => field.field));
  let handle = kept.named.get(key);
  if (handle === undefined) {
    handle = build();
    if (kept.named.size < KEPT_SELECTIONS) kept.named.set(key, handle);
  }
  return handle;
}

/**
 * The SELECT a recipe reads, its ordering and window those given.
 *
 * @param {Recipe} recipe
 * @param {readonly OrderBy[]} orders
 * @param {readonly (Expr | Condition)[]} wheres
 * @param {number | bigint | null} limit
 * @returns {Select}
 */
export function selectOf(recipe, orders = recipe.orders, wheres = recipe.wheres, limit = recipe.limit) {
  const { shape } = recipe;
  let query;
  if (recipe.items === null) {
    query = new Select(fieldsSelect(shape, recipe.fields), TRUSTED);
  } else if (recipe.items.length === 0) {
    throw new ConstructionError("a projection selects at least one item");
  } else {
    query = select(...recipe.items.map((item) => item.projected)).from(shape.table);
  }
  for (const join of recipe.joins) query = query.join(join.table, join.on, { kind: /** @type {any} */ (join.kind) });
  for (const where of wheres) query = query.where(where);
  if (recipe.groups.length > 0) query = query.groupBy(.../** @type {any[]} */ (recipe.groups));
  for (const having of recipe.havings) query = query.having(having);
  if (recipe.distinct === true) query = query.distinct();
  else if (recipe.distinct !== false) query = query.distinctOn(...recipe.distinct);
  if (orders.length > 0) query = query.orderBy(...orders);
  if (limit !== null) query = query.limit(limit);
  if (recipe.offset !== null) query = query.offset(recipe.offset);
  if (recipe.lock !== null) {
    const { strength, wait, of } = recipe.lock;
    query = query.lock(/** @type {any} */ (strength), { of: /** @type {any[]} */ (of), wait: /** @type {any} */ (wait) });
  }
  return query;
}

/**
 * The source a recipe's rows decode as: its fields, or its projection's
 * items, each under the result column it is projected as.
 *
 * @param {Recipe} recipe
 * @returns {readonly import("./model-decode.js").Source[]}
 */
export function sourcesOf(recipe) {
  if (recipe.items !== null) return sourcesFor(recipe.items.map((item) => item.field));
  let sources = fieldSources.get(recipe.fields);
  if (sources === undefined) {
    sources = sourcesFor(recipe.fields);
    fieldSources.set(recipe.fields, sources);
  }
  return sources;
}

/** @type {WeakMap<readonly import("./model-shape.js").Field[], readonly import("./model-decode.js").Source[]>} */
const fieldSources = new WeakMap();

/** @param {readonly import("./model-shape.js").Field[]} fields */
function sourcesFor(fields) {
  return Object.freeze([Object.freeze({ fields, names: Object.freeze(fields.map((field) => field.sql)), optional: false })]);
}

/**
 * Every `(shape, held, alias)` participating in `recipe`, for runtime
 * purpose-limitation SQL checking.
 *
 * @param {Recipe} recipe
 */
export function purposeTablesOf(recipe) {
  return [
    { shape: recipe.shape, held: recipe.held, alias: recipe.shape.alias },
    ...recipe.joins.map((join) => ({
      shape: join.shape,
      held: join.held ?? recipe.held,
      alias: join.qualifier === join.shape.name ? null : join.qualifier,
    })),
  ];
}

/**
 * Check `statement` against `recipe`'s purpose limitations.
 *
 * @param {Recipe} recipe
 * @param {Select} statement
 */
export function checkRecipePurpose(recipe, statement) {
  checkStatementPurpose(purposeTablesOf(recipe), statement);
}

/**
 * Each model a recipe reads, with the name its table answers to.
 *
 * @param {Recipe} recipe
 * @returns {{ shape: import("./model-shape.js").Shape, qualifier: string }[]}
 */
export function tablesOf(recipe) {
  return [{ shape: recipe.shape, qualifier: recipe.shape.qualifier }, ...recipe.joins];
}

/** @type {(query: Clauses) => Recipe} */
export let recipeOf;

/**
 * How a clause changes the statement its receiver reads: the statement
 * builder's own call for it. Each clause adds to or replaces only its own
 * part of a statement, so the statement made this way reads as the one
 * `selectOf` builds from the whole changed recipe.
 *
 * @typedef {(statement: Select) => Select} Extend
 */

/**
 * The clauses a model query and a projection of one share: each returns a
 * new query over the changed recipe, made by `make` from it and from the
 * change the clause makes to a statement.
 */
// [spec:pgorm:req:bindings.model-clauses]
export class Clauses {
  /** @type {Recipe} */
  #recipe;
  /** @type {(recipe: Recipe, extend: Extend) => any} */
  #make;

  /**
   * @param {Recipe} recipe
   * @param {(recipe: Recipe, extend: Extend) => any} make
   */
  constructor(recipe, make) {
    this.#recipe = Object.freeze(recipe);
    this.#make = make;
  }

  static {
    recipeOf = (query) => query.#recipe;
  }

  /**
   * @param {Partial<Recipe>} change
   * @param {Extend} extend
   * @returns {this}
   */
  #with(change, extend) {
    return this.#make({ ...this.#recipe, ...change }, extend);
  }

  /**
   * Rows that also satisfy `predicate`.
   *
   * @param {unknown} predicate
   */
  where(predicate) {
    const added = predicateOf(predicate);
    return this.#with({ wheres: [...this.#recipe.wheres, added] }, (statement) => statement.where(added));
  }

  /** @param {...unknown} orderings */
  orderBy(...orderings) {
    const added = orderingsOf(orderings);
    return this.#with(
      { orders: [...this.#recipe.orders, ...added] },
      (statement) => (added.length === 0 ? statement : statement.orderBy(...added)),
    );
  }

  /** @param {number | bigint | null} count */
  limit(count) {
    return this.#with({ limit: count }, (statement) => statement.limit(count));
  }

  /** @param {number | bigint | null} count */
  offset(count) {
    return this.#with({ offset: count }, (statement) => statement.offset(count));
  }

  /** `SELECT DISTINCT`, replacing a `distinctOn`. */
  distinct() {
    return this.#with({ distinct: true }, (statement) => statement.distinct());
  }

  /**
   * `SELECT DISTINCT ON (..)` the columns, of the queried model or a table
   * it joined, replacing `distinct`.
   *
   * @param {...unknown} columns
   */
  distinctOn(...columns) {
    if (columns.length === 0) throw new ConstructionError("distinctOn names at least one column");
    for (const column of columns) {
      if (!(column instanceof Expr)) throw new TypeError("distinctOn takes columns");
    }
    const listed = /** @type {Expr[]} */ (columns);
    return this.#with({ distinct: listed }, (statement) => statement.distinctOn(...listed));
  }

  /**
   * Items added to the GROUP BY list, as the statement builder's `groupBy`
   * takes them.
   *
   * @param {...unknown} items
   */
  groupBy(...items) {
    return this.#with(
      { groups: [...this.#recipe.groups, ...items] },
      (statement) => (items.length === 0 ? statement : statement.groupBy(.../** @type {any[]} */ (items))),
    );
  }

  /** @param {unknown} predicate */
  having(predicate) {
    const added = predicateOf(predicate);
    return this.#with({ havings: [...this.#recipe.havings, added] }, (statement) => statement.having(added));
  }

  /**
   * Lock the rows read, replacing any lock set before, as the statement
   * builder's `lock` does: Rust's `lock`, `lock_shared`, `lock_exclusive`
   * and `lock_with_behavior`.
   *
   * @param {unknown} strength
   * @param {{ of?: readonly unknown[], wait?: unknown }} [options]
   */
  lock(strength, { of = [], wait } = {}) {
    if (typeof strength !== "string" || !STRENGTHS.includes(strength)) {
      throw new TypeError(`a lock's strength is ${STRENGTHS.map((name) => JSON.stringify(name)).join(", ")}`);
    }
    if (wait !== undefined && (typeof wait !== "string" || !WAITS.includes(wait))) {
      throw new TypeError('a lock\'s wait is "nowait" or "skipLocked"');
    }
    if (!Array.isArray(of)) throw new TypeError("a lock's of is a list of Table or FromItem");
    // Refused as the statement builder refuses it, as the query is made.
    select().lock(/** @type {any} */ (strength), { of: /** @type {any[]} */ (of), wait: /** @type {any} */ (wait) });
    const listed = [...of];
    return this.#with(
      { lock: { strength, wait: /** @type {string | undefined} */ (wait), of: listed } },
      (statement) => statement.lock(/** @type {any} */ (strength), { of: /** @type {any[]} */ (listed), wait: /** @type {any} */ (wait) }),
    );
  }

  /**
   * Join the table at the other end of `relation`, from the query's model or
   * a table it joined, without reading its columns: what a condition on a
   * related row needs. The join starts from the first table of the
   * relation's model the query reads, or the one its `fromAlias` names. A
   * scoped far end is joined by `joinFor`.
   *
   * @param {import("./relations.js").Relation} relation
   * @param {{ kind?: "inner" | "left" | "right" | "full", alias?: string }} [options]
   */
  join(relation, options) {
    return this.#join(null, relation, options, false);
  }

  /**
   * Rust's `join_for`: `join` with the far end's scopes, as `cx` holds them,
   * ANDed into the join's `ON`.
   *
   * @param {unknown} cx
   * @param {import("./relations.js").Relation} relation
   * @param {{ kind?: "inner" | "left" | "right" | "full", alias?: string }} [options]
   */
  joinFor(cx, relation, options) {
    return this.#join(heldOf(cx), relation, options, false);
  }

  /**
   * Join the table `relation` starts at, from its far end, which the query's
   * model or a table it joined is: Rust's `join_rev`, the relation's
   * condition as it stands.
   *
   * @param {import("./relations.js").Relation} relation
   * @param {{ kind?: "inner" | "left" | "right" | "full", alias?: string }} [options]
   */
  joinRev(relation, options) {
    return this.#join(null, relation, options, true);
  }

  /**
   * Rust's `join_rev_for`: `joinRev` with the joined table's scopes, as `cx`
   * holds them, ANDed into the join's `ON`.
   *
   * @param {unknown} cx
   * @param {import("./relations.js").Relation} relation
   * @param {{ kind?: "inner" | "left" | "right" | "full", alias?: string }} [options]
   */
  joinRevFor(cx, relation, options) {
    return this.#join(heldOf(cx), relation, options, true);
  }

  /**
   * Ad-hoc INNER JOIN against a declared `Model` without a pre-declared
   * `Relation`, enforcing its scopes and personal-data gates under this
   * query's context (or an explicit `options.cx`).
   * [spec:pgorm:req:adhoc-scoped-join.bindings]
   *
   * @param {import("./models.js").Model<any, any, any, any, any>} model
   * @param {Expr | Condition} on
   * @param {{ alias?: string, cx?: unknown }} [options]
   */
  innerJoinEntity(model, on, options) {
    return this.#joinEntity(model, on, "inner", options);
  }

  /**
   * Ad-hoc LEFT JOIN against a declared `Model` without a pre-declared
   * `Relation`, enforcing its scopes and personal-data gates.
   * [spec:pgorm:req:adhoc-scoped-join.bindings]
   *
   * @param {import("./models.js").Model<any, any, any, any, any>} model
   * @param {Expr | Condition} on
   * @param {{ alias?: string, cx?: unknown }} [options]
   */
  leftJoinEntity(model, on, options) {
    return this.#joinEntity(model, on, "left", options);
  }

  /**
   * Ad-hoc RIGHT JOIN against a declared `Model` without a pre-declared
   * `Relation`, enforcing its scopes and personal-data gates.
   * [spec:pgorm:req:adhoc-scoped-join.bindings]
   *
   * @param {import("./models.js").Model<any, any, any, any, any>} model
   * @param {Expr | Condition} on
   * @param {{ alias?: string, cx?: unknown }} [options]
   */
  rightJoinEntity(model, on, options) {
    return this.#joinEntity(model, on, "right", options);
  }

  // [spec:pgorm:req:adhoc-scoped-join.bindings]
  /**
   * @param {unknown} model
   * @param {Expr | Condition} on
   * @param {"inner" | "left" | "right"} kind
   * @param {{ alias?: string, cx?: unknown }} [options]
   */
  #joinEntity(model, on, kind, { alias, cx } = {}) {
    if (!(on instanceof Expr) && !(on instanceof Condition)) {
      throw new TypeError("an ad-hoc entity join condition is an Expr or a Condition");
    }
    const shape = shapeOf(/** @type {any} */ (model));
    const effectiveHeld = cx !== undefined ? heldOf(cx) : this.#recipe.held;
    const qualifier = alias ?? shape.qualifier;
    const table = alias === undefined ? shape.table : shape.table.as(alias);
    const scoped = heldOnJoin(shape, effectiveHeld, qualifier);
    const joinedOn = scoped !== null ? Condition.all(on, scoped) : on;
    return this.#with(
      { joins: [...this.#recipe.joins, { table, on: joinedOn, kind, shape, qualifier, held: effectiveHeld }] },
      (statement) => statement.join(table, joinedOn, { kind: /** @type {any} */ (kind) }),
    );
  }

  // [spec:pgorm:req:napi.scopes]
  /**
   * @param {import("./model-shape.js").Held} held
   * @param {import("./relations.js").Relation} relation
   * @param {{ kind?: "inner" | "left" | "right" | "full", alias?: string }} options
   * @param {boolean} reverse
   */
  #join(held, relation, { kind = "inner", alias } = {}, reverse) {
    const [from, to] = shapesOf(relation);
    const start = reverse ? this.#start(to, "ends", kind) : this.#start(from, "starts", kind, startOf(relation));
    const end = reverse ? from : to;
    const qualifier = alias ?? end.qualifier;
    const table = alias === undefined ? end.table : end.table.as(alias);
    let on = reverse ? relationOn(relation, qualifier, start) : relationOn(relation, start, qualifier);
    const scoped = heldOnJoin(end, held, qualifier);
    if (scoped !== null) on = Condition.all(on, scoped);
    return this.#with(
      { joins: [...this.#recipe.joins, { table, on, kind, shape: end, qualifier, held }] },
      (statement) => statement.join(table, on, { kind: /** @type {any} */ (kind) }),
    );
  }

  /**
   * The name of the table a join starts from: `shape`'s, which the relation
   * `end` at — the one answering to `named` where a `fromAlias` names it,
   * otherwise the first of `shape`'s the query reads.
   *
   * @param {import("./model-shape.js").Shape} shape
   * @param {string} end
   * @param {unknown} kind
   * @param {string | null} [named]
   */
  #start(shape, end, kind, named = null) {
    if (typeof kind !== "string" || !JOINS.includes(kind)) {
      throw new TypeError('a model join is "inner", "left", "right" or "full"');
    }
    if (named !== null) {
      const read = tablesOf(this.#recipe).find((table) => table.qualifier === named);
      if (read === undefined) throw new ConstructionError(`the query reads no table called ${JSON.stringify(named)}`);
      if (!sameTable(read.shape, shape)) {
        throw new ConstructionError(`${JSON.stringify(named)} is ${read.shape.name}, where the relation ${end} at ${shape.name}`);
      }
      return named;
    }
    const found = tablesOf(this.#recipe).find((table) => sameTable(table.shape, shape));
    if (found === undefined) {
      throw new ConstructionError(`the relation ${end} at ${shape.name}, which the query does not read`);
    }
    return found.qualifier;
  }
}

/**
 * A keyset cursor over `recipe`'s rows ordered by `fields` of its model, each
 * row decoded as `sources` and then made what `read` makes it.
 *
 * @param {Recipe} recipe
 * @param {readonly string[]} fields
 * @param {readonly import("./model-decode.js").Source[]} sources
 * @param {((record: any) => unknown) | null} read
 */
export function keyedCursor(recipe, fields, sources, read) {
  if (fields.length === 0) throw new ConstructionError("a cursor orders by at least one field");
  return cursorOver({
    build: (orders, wheres, limit) => selectOf(recipe, orders, [...recipe.wheres, ...wheres], limit),
    limit: recipe.limit,
    sources,
    read,
    order: fields.map((name) => ({ field: fieldOf(recipe.shape, name), qualifier: recipe.shape.qualifier })),
    tiebreaks: [],
    tables: tablesOf(recipe),
  });
}

/**
 * Pages of `pageSize` of `recipe`'s rows, decoded as `sources` and made what
 * `read` makes each.
 *
 * @param {Recipe} recipe
 * @param {readonly import("./model-decode.js").Source[]} sources
 * @param {((record: any) => unknown) | null} read
 * @param {number} pageSize
 */
export function pagesOf(recipe, sources, read, pageSize) {
  return paginatorOver({
    page: (limit, offset) => selectOf({ ...recipe, offset }, recipe.orders, recipe.wheres, limit),
    counted: countOf(selectOf(recipe)),
    sources,
    read,
  }, pageSize);
}

/**
 * The statement counting the rows `statement` reads.
 *
 * @param {Select} statement
 * @returns {Select}
 */
export function countOf(statement) {
  return new Select(native.modelCount(arg(statement)), TRUSTED);
}
