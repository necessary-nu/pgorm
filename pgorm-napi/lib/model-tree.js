// @ts-check

// Declarative nested and multi-branch eager loading (`ModelQuery.include`)
// supporting both breadth-first `"batched"` execution (pipelining sibling
// edges per depth via `db.batch`) and opt-in single-query PostgreSQL
// `"lateral_json"` execution.
// [spec:pgorm:req:n-plus-one.tree.bindings]

import { ConstructionError, DecodeError } from "./errors.js";
import { col, func, literal, OrderBy } from "./expressions.js";
import { orderingsOf, predicateOf, recipeOf } from "./model-clauses.js";
import { decodeAll } from "./model-decode.js";
import { heldOn, heldOnJoin, projected, qualified, sameTable } from "./model-shape.js";
import { native } from "./operations.js";
import { partsOf, relationOn } from "./relation-parts.js";
import {
  back,
  keyText,
  keyValues,
  lateralLoader,
  loader,
  loadLinked,
  scoped,
  single,
  startKey,
} from "./relation-reads.js";
import { Linked, Related, Relation } from "./relations.js";
import { select } from "./select.js";
import { Decimal, Uuid } from "./values.js";

const BRANCH_OPTIONS = new Set([
  "relation",
  "related",
  "linked",
  "where",
  "filter",
  "orderBy",
  "limitPerParent",
  "offsetPerParent",
  "include",
  "query",
]);

/**
 * @typedef {import("./model-shape.js").Shape} Shape
 * @typedef {import("./model-shape.js").Field} Field
 * @typedef {import("./model-shape.js").Held} Held
 * @typedef {import("./model-clauses.js").Recipe} Recipe
 *
 * @typedef {object} TreeBranch
 * @property {string} name
 * @property {Relation | Related | Linked} edge
 * @property {boolean} isMany
 * @property {Shape} targetShape
 * @property {import("./expressions.js").Expr | import("./conditions.js").Condition | null} where
 * @property {readonly OrderBy[]} orders
 * @property {number | null} limitPerParent
 * @property {number | null} offsetPerParent
 * @property {import("./model-queries.js").ModelQuery | null} query
 * @property {readonly TreeBranch[]} children
 */

/**
 * @param {Shape} shape
 * @param {readonly Field[]} fields
 * @returns {[string, string, boolean][]}
 */
function columnSpecs(shape, fields) {
  return fields.map((field) => {
    const colDecl = field.column;
    const base = typeof colDecl.kind === "string" ? colDecl.kind : "custom";
    const kind = colDecl.array ? `${base}[]` : base;
    const masked = Boolean(colDecl.redacted || colDecl.personal !== null || colDecl.classified !== null);
    return [field.field, kind, masked];
  });
}

/**
 * @param {Relation | Related | Linked} edge
 * @param {Held} held
 * @param {import("./model-queries.js").ModelQuery | null} explicitQuery
 */
function validateBranchScopes(edge, held, explicitQuery) {
  const targetShape = edge instanceof Relation
    ? partsOf(edge).to
    : edge instanceof Related
      ? partsOf(edge.relation).to
      : partsOf(/** @type {Relation} */ (edge.relations.at(-1))).to;
  if (explicitQuery === null) heldOn(targetShape, held);
  if (edge instanceof Related) {
    heldOnJoin(partsOf(edge.relation).from, held, partsOf(edge.relation).from.qualifier);
  } else if (edge instanceof Linked) {
    for (const rel of edge.relations.slice(1)) {
      heldOnJoin(partsOf(rel).from, held, partsOf(rel).from.qualifier);
    }
  }
}

/**
 * Validate and normalize an `include(branches, options)` specification before
 * any SQL runs.
 * [spec:pgorm:req:n-plus-one.tree.bindings]
 *
 * @param {Shape} parentShape
 * @param {Held} held
 * @param {unknown} branches
 * @param {Set<string>} existingNames
 * @param {string} strategy
 * @param {Function} ModelQueryCtor
 * @returns {TreeBranch[]}
 */
export function parseIncludeBranches(parentShape, held, branches, existingNames, strategy, ModelQueryCtor) {
  if (typeof branches !== "object" || branches === null || Array.isArray(branches)) {
    throw new TypeError("include takes an object mapping branch names to branch specifications");
  }
  const entries = Object.entries(/** @type {Record<string, unknown>} */ (branches));
  if (entries.length === 0) throw new ConstructionError("include requires at least one branch");

  /** @type {TreeBranch[]} */
  const parsed = [];
  const seen = new Set(existingNames);
  const parentFields = new Set(parentShape.fields.map((f) => f.field));

  for (const [rawName, rawSpec] of entries) {
    const name = native.modelValidateAttachAttr(rawName);
    if (seen.has(name)) throw new ConstructionError(`duplicate include branch name ${JSON.stringify(name)}`);
    if (parentFields.has(name)) {
      throw new ConstructionError(`include branch name ${JSON.stringify(name)} conflicts with field ${JSON.stringify(name)} on ${parentShape.name}`);
    }
    seen.add(name);

    /** @type {Relation | Related | Linked | null} */
    let edge = null;
    /** @type {import("./expressions.js").Expr | import("./conditions.js").Condition | null} */
    let whereExpr = null;
    /** @type {OrderBy[]} */
    let orders = [];
    /** @type {unknown} */
    let limitPerParent = undefined;
    /** @type {unknown} */
    let offsetPerParent = undefined;
    /** @type {unknown} */
    let nestedRaw = undefined;
    /** @type {import("./model-queries.js").ModelQuery | null} */
    let explicitQuery = null;

    if (rawSpec instanceof Relation || rawSpec instanceof Related || rawSpec instanceof Linked) {
      edge = rawSpec;
    } else if (typeof rawSpec === "object" && rawSpec !== null && !Array.isArray(rawSpec)) {
      const spec = /** @type {Record<string, unknown>} */ (rawSpec);
      for (const key of Object.keys(spec)) {
        if (!BRANCH_OPTIONS.has(key)) throw new TypeError(`${JSON.stringify(key)} is not a valid include branch option`);
      }
      const edgeKeys = ["relation", "related", "linked"].filter((k) => spec[k] !== undefined && spec[k] !== null);
      if (edgeKeys.length !== 1) {
        throw new ConstructionError(`include branch ${JSON.stringify(name)} must specify exactly one of relation, related, or linked`);
      }
      const kind = /** @type {string} */ (edgeKeys[0]);
      const val = spec[kind];
      if (kind === "relation") {
        if (!(val instanceof Relation)) throw new TypeError(`include branch ${JSON.stringify(name)} 'relation' must be a Relation`);
        edge = val;
      } else if (kind === "related") {
        if (!(val instanceof Related)) throw new TypeError(`include branch ${JSON.stringify(name)} 'related' must be a Related path`);
        edge = val;
      } else {
        if (!(val instanceof Linked)) throw new TypeError(`include branch ${JSON.stringify(name)} 'linked' must be a Linked chain`);
        edge = val;
      }

      if (spec.where !== undefined && spec.filter !== undefined) {
        throw new ConstructionError(`include branch ${JSON.stringify(name)} cannot specify both 'where' and 'filter'`);
      }
      const rawWhere = spec.where !== undefined ? spec.where : spec.filter;
      if (rawWhere !== undefined && rawWhere !== null) whereExpr = predicateOf(rawWhere);

      if (spec.orderBy !== undefined && spec.orderBy !== null) {
        if (spec.orderBy instanceof OrderBy) orders = [spec.orderBy];
        else if (Array.isArray(spec.orderBy)) orders = orderingsOf(spec.orderBy);
        else throw new TypeError("orderBy must be an OrderBy or an array of OrderBy");
      }

      limitPerParent = spec.limitPerParent;
      offsetPerParent = spec.offsetPerParent;
      nestedRaw = spec.include;

      if (spec.query !== undefined && spec.query !== null) {
        if (!(spec.query instanceof ModelQueryCtor)) {
          throw new TypeError("include branch 'query' must be a ModelQuery");
        }
        explicitQuery = /** @type {import("./model-queries.js").ModelQuery} */ (spec.query);
      }
    } else {
      throw new TypeError(`include branch ${JSON.stringify(name)} must be a Relation, Related, Linked, or options object`);
    }

    const originShape = edge instanceof Relation
      ? partsOf(edge).from
      : edge instanceof Related
        ? partsOf(edge.via).from
        : partsOf(/** @type {Relation} */ (edge.relations[0])).from;
    const targetShape = edge instanceof Relation
      ? partsOf(edge).to
      : edge instanceof Related
        ? partsOf(edge.relation).to
        : partsOf(/** @type {Relation} */ (edge.relations.at(-1))).to;

    if (!sameTable(originShape, parentShape)) {
      throw new ConstructionError(`include branch ${JSON.stringify(name)} starts at ${originShape.name}, not ${parentShape.name}`);
    }
    if (explicitQuery !== null && !sameTable(recipeOf(explicitQuery).shape, targetShape)) {
      throw new ConstructionError(`include branch ${JSON.stringify(name)} targets ${targetShape.name}, not ${recipeOf(explicitQuery).shape.name}`);
    }

    const isMany = edge instanceof Relation ? edge.cardinality === "many" : true;
    const hasSlice = explicitQuery !== null &&
      (recipeOf(explicitQuery).limit !== null || recipeOf(explicitQuery).offset !== null);
    const [perLimit, perOffset] = /** @type {[number | null, number | null]} */ (
      native.modelValidatePerParent(limitPerParent, offsetPerParent, hasSlice, isMany)
    );

    validateBranchScopes(edge, held, explicitQuery);

    if (strategy === "lateral_json") {
      const targetFields = explicitQuery !== null ? recipeOf(explicitQuery).fields : targetShape.fields;
      native.modelValidateLateralJson(columnSpecs(targetShape, targetFields));
    }

    /** @type {TreeBranch[]} */
    let children = [];
    if (nestedRaw !== undefined && nestedRaw !== null) {
      const childHeld = explicitQuery !== null ? recipeOf(explicitQuery).held : held;
      children = parseIncludeBranches(targetShape, childHeld, nestedRaw, new Set(), strategy, ModelQueryCtor);
    }

    parsed.push({
      name,
      edge,
      isMany,
      targetShape,
      where: whereExpr,
      orders,
      limitPerParent: perLimit,
      offsetPerParent: perOffset,
      query: explicitQuery,
      children,
    });
  }
  return parsed;
}

/**
 * @param {TreeBranch} branch
 * @param {Held} held
 * @param {(shape: Shape, fields: readonly Field[], held: Held) => import("./model-queries.js").ModelQuery} queryFn
 */
function branchQuery(branch, held, queryFn) {
  let q = branch.query !== null ? branch.query : queryFn(branch.targetShape, branch.targetShape.fields, held);
  if (branch.where !== null) q = q.where(branch.where);
  if (branch.orders.length > 0) q = q.orderBy(...branch.orders);
  return q;
}

/**
 * @param {Record<string, unknown>[]} parents
 * @param {TreeBranch} branch
 * @param {Held} held
 * @param {unknown[]} values
 * @param {{ parents: Record<string, unknown>[], branch: TreeBranch, held: Held }[]} nextTasks
 */
function attachAndEnqueue(parents, branch, held, values, nextTasks) {
  /** @type {Record<string, unknown>[]} */
  const childNodes = [];
  for (let i = 0; i < parents.length; i += 1) {
    const parent = /** @type {Record<string, unknown>} */ (parents[i]);
    const val = values[i];
    parent[branch.name] = val;
    if (branch.children.length > 0) {
      if (Array.isArray(val)) childNodes.push(.../** @type {Record<string, unknown>[]} */ (val));
      else if (val !== null && val !== undefined) childNodes.push(/** @type {Record<string, unknown>} */ (val));
    }
  }
  if (branch.children.length > 0 && childNodes.length > 0) {
    const childHeld = branch.query !== null ? recipeOf(branch.query).held : held;
    for (const child of branch.children) {
      nextTasks.push({ parents: childNodes, branch: child, held: childHeld });
    }
  }
}

/**
 * Decode a raw row array returned by `db.batch` for one relation/related branch.
 *
 * @param {Record<string, unknown>[]} rawRows
 * @param {readonly { fields: readonly Field[], names: readonly string[] }[]} sources
 * @param {(unknown[] | null)[]} keys
 * @param {readonly Field[]} keyFields
 * @param {TreeBranch} branch
 */
function decodeBatchBranchRows(rawRows, sources, keys, keyFields, branch) {
  const targetSrc = /** @type {{ fields: readonly Field[], names: readonly string[] }} */ (sources[0]);
  const sourceSrc = /** @type {{ fields: readonly Field[], names: readonly string[] }} */ (sources[1]);
  /** @type {Map<string, Record<string, unknown>[]>} */
  const buckets = new Map();
  for (const key of keys) if (key !== null) buckets.set(keyText(key), []);
  for (const row of rawRows) {
    /** @type {Record<string, unknown>} */
    const target = {};
    targetSrc.fields.forEach((field, idx) => {
      target[field.field] = row[/** @type {string} */ (targetSrc.names[idx])];
    });
    const srcKey = sourceSrc.fields.map((_field, idx) => row[/** @type {string} */ (sourceSrc.names[idx])]);
    const text = keyText(srcKey);
    const bucket = buckets.get(text);
    if (bucket === undefined) {
      throw new DecodeError(`loaded row key ${text} equals none of the parent keys`);
    }
    bucket.push(target);
  }
  if (branch.isMany) {
    return keys.map((key) => key === null ? [] : (/** @type {Record<string, unknown>[]} */ (buckets.get(keyText(key)))).map((r) => ({ ...r })));
  }
  return keys.map((key) => {
    if (key === null) return null;
    const found = single(/** @type {Record<string, unknown>[]} */ (buckets.get(keyText(key))), key, branch.targetShape);
    return found === null ? null : { ...found };
  });
}

/**
 * @param {unknown} db
 * @param {{ parents: Record<string, unknown>[], branch: TreeBranch, held: Held }[]} tasks
 * @param {{ signal?: AbortSignal } | undefined} operation
 * @param {(shape: Shape, fields: readonly Field[], held: Held) => import("./model-queries.js").ModelQuery} queryFn
 */
async function executeBatchedLevel(db, tasks, operation, queryFn) {
  /** @type {{ parents: Record<string, unknown>[], branch: TreeBranch, held: Held }[]} */
  const nextTasks = [];
  /** @type {{ parents: Record<string, unknown>[], branch: TreeBranch, held: Held, statement: import("./select.js").Select, sources: any[], keys: (unknown[] | null)[], keyFields: readonly Field[] }[]} */
  const pipelined = [];
  /** @type {{ parents: Record<string, unknown>[], branch: TreeBranch, held: Held }[]} */
  const linkedTasks = [];

  for (const task of tasks) {
    const { parents, branch, held } = task;
    if (parents.length === 0) continue;
    if (branch.edge instanceof Linked) {
      linkedTasks.push(task);
      continue;
    }
    const firstRel = branch.edge instanceof Related ? branch.edge.via : branch.edge;
    const hops = branch.edge instanceof Related ? [branch.edge.relation] : [];
    const { fromFields } = partsOf(firstRel);
    const keys = parents.map((row) => keyValues(fromFields, row));
    if (branch.limitPerParent === 0) {
      for (const parent of parents) parent[branch.name] = [];
      continue;
    }
    /** @type {Map<string, unknown[]>} */
    const wanted = new Map();
    for (const key of keys) if (key !== null) wanted.set(keyText(key), key);
    if (wanted.size === 0) {
      for (const parent of parents) parent[branch.name] = branch.isMany ? [] : null;
      continue;
    }
    const q = branchQuery(branch, held, queryFn);
    const recipe = recipeOf(q);
    const built = (branch.limitPerParent !== null || branch.offsetPerParent !== null)
      ? lateralLoader(recipe, firstRel, hops, [...wanted.values()], branch.limitPerParent, branch.offsetPerParent)
      : loader(recipe, firstRel, hops, [...wanted.values()]);
    pipelined.push({
      parents,
      branch,
      held,
      statement: built.statement,
      sources: built.sources,
      keys,
      keyFields: fromFields,
    });
  }

  if (pipelined.length === 1) {
    const item = /** @type {typeof pipelined[number]} */ (pipelined[0]);
    /** @type {Map<string, Record<string, unknown>[]>} */
    const buckets = new Map();
    for (const key of item.keys) if (key !== null) buckets.set(keyText(key), []);
    for (const [target, source] of await decodeAll(db, item.statement, item.sources, operation ?? {})) {
      const text = keyText(item.keyFields.map((f) => source[f.field]));
      const bucket = buckets.get(text);
      if (bucket === undefined) throw new DecodeError(`loaded row key ${text} equals none of the parent keys`);
      bucket.push(target);
    }
    const values = item.branch.isMany
      ? item.keys.map((k) => k === null ? [] : (/** @type {Record<string, unknown>[]} */ (buckets.get(keyText(k)))).map((r) => ({ ...r })))
      : item.keys.map((k) => {
        if (k === null) return null;
        const found = single(/** @type {Record<string, unknown>[]} */ (buckets.get(keyText(k))), k, item.branch.targetShape);
        return found === null ? null : { ...found };
      });
    attachAndEnqueue(item.parents, item.branch, item.held, values, nextTasks);
  } else if (pipelined.length > 1) {
    const rawBatches = /** @type {Record<string, unknown>[][]} */ (
      await /** @type {{ batch(ops: unknown[], opts?: unknown): Promise<unknown[]> }} */ (db).batch(
        pipelined.map((p) => p.statement),
        operation,
      )
    );
    pipelined.forEach((item, idx) => {
      const values = decodeBatchBranchRows(
        /** @type {Record<string, unknown>[]} */ (rawBatches[idx]),
        item.sources,
        item.keys,
        item.keyFields,
        item.branch,
      );
      attachAndEnqueue(item.parents, item.branch, item.held, values, nextTasks);
    });
  }

  for (const { parents, branch, held } of linkedTasks) {
    const linkedEdge = /** @type {Linked} */ (branch.edge);
    const q = branchQuery(branch, held, queryFn);
    const loaded = await loadLinked(db, parents, linkedEdge.relations, {
      query: q,
      ...(branch.limitPerParent !== null ? { limitPerParent: branch.limitPerParent } : {}),
      ...(branch.offsetPerParent !== null ? { offsetPerParent: branch.offsetPerParent } : {}),
      ...(operation?.signal !== undefined ? { signal: operation.signal } : {}),
    });
    const values = loaded.map((bucket) => bucket.map((r) => ({ ...r })));
    attachAndEnqueue(parents, branch, held, values, nextTasks);
  }

  return nextTasks;
}

/**
 * @param {unknown} kind
 * @param {unknown} value
 * @returns {unknown}
 */
function coerceJsonScalar(kind, value) {
  if (value === null || value === undefined) return null;
  if (kind === "i64" && (typeof value === "number" || typeof value === "string")) return BigInt(value);
  if (kind === "decimal") return new Decimal(String(value));
  if (kind === "uuid" && typeof value === "string") return new Uuid(value);
  return value;
}

/**
 * @param {Field} field
 * @param {unknown} value
 * @returns {unknown}
 */
function coerceJsonField(field, value) {
  if (value === null || value === undefined) return null;
  if (field.column.array && Array.isArray(value)) {
    return value.map((item) => coerceJsonScalar(field.column.kind, item));
  }
  return coerceJsonScalar(field.column.kind, value);
}

/**
 * @param {TreeBranch} branch
 * @param {unknown} rawVal
 * @returns {unknown}
 */
function decodeJsonBranch(branch, rawVal) {
  if (rawVal === null || rawVal === undefined) return branch.isMany ? [] : null;
  if (!Array.isArray(rawVal)) {
    throw new DecodeError(`lateral_json branch ${JSON.stringify(branch.name)} expected JSON array`);
  }
  const fields = branch.query !== null ? recipeOf(branch.query).fields : branch.targetShape.fields;
  const records = rawVal.map((item) => {
    if (typeof item !== "object" || item === null || Array.isArray(item)) {
      throw new DecodeError(`lateral_json branch ${JSON.stringify(branch.name)} item must be a JSON object`);
    }
    const rawObj = /** @type {Record<string, unknown>} */ (item);
    /** @type {Record<string, unknown>} */
    const rec = {};
    for (const field of fields) rec[field.field] = coerceJsonField(field, rawObj[field.field]);
    for (const child of branch.children) rec[child.name] = decodeJsonBranch(child, rawObj[child.name]);
    return rec;
  });
  if (branch.isMany) return records;
  if (records.length > 1) {
    throw new DecodeError(`${records.length} ${branch.targetShape.name} rows matched to-one branch ${JSON.stringify(branch.name)}`);
  }
  return records[0] ?? null;
}

/**
 * @param {TreeBranch} branch
 * @param {string} parentAlias
 * @param {Held} held
 * @param {number[]} counter
 * @param {(shape: Shape, fields: readonly Field[], held: Held) => import("./model-queries.js").ModelQuery} queryFn
 */
function compileLateralBranch(branch, parentAlias, held, counter, queryFn) {
  counter[0] = (counter[0] ?? 0) + 1;
  const tag = counter[0];
  const q = branchQuery(branch, held, queryFn);
  const recipe = recipeOf(q);
  const target = branch.targetShape;
  const childHeld = recipe.held;

  const joins = [...recipe.joins];
  let right = target.qualifier;
  let corrCond;
  if (branch.edge instanceof Relation) {
    corrCond = relationOn(branch.edge, parentAlias, right);
  } else if (branch.edge instanceof Related) {
    const jAlias = `pgorm_tj_${tag}`;
    joins.push(scoped(childHeld, back(branch.edge.relation, jAlias, right, "inner")));
    corrCond = relationOn(branch.edge.via, parentAlias, jAlias);
  } else {
    /** @type {string[]} */
    const aliases = native.modelLinkedHopAliases(branch.edge.relations.length);
    [...branch.edge.relations.slice(1)].reverse().forEach((rel, idx) => {
      const left = `${aliases[idx]}_${tag}`;
      joins.push(scoped(childHeld, back(rel, left, right, "inner")));
      right = left;
    });
    corrCond = relationOn(/** @type {Relation} */ (branch.edge.relations[0]), parentAlias, right);
  }

  let itemSub = select(
    ...recipe.fields.map((field) => projected(field, qualified(field, target.qualifier), field.field)),
  ).from(target.table);
  for (const join of joins) itemSub = itemSub.join(join.table, join.on, { kind: join.kind });
  for (const where of [...recipe.wheres, corrCond]) itemSub = itemSub.where(where);
  if (recipe.orders.length > 0) itemSub = itemSub.orderBy(...recipe.orders);
  if (branch.limitPerParent !== null) itemSub = itemSub.limit(branch.limitPerParent);
  if (branch.offsetPerParent !== null) itemSub = itemSub.offset(branch.offsetPerParent);

  const itemAlias = `pgorm_ti_${tag}`;
  /** @type {import("./expressions.js").Expr[]} */
  const objArgs = [];
  for (const field of recipe.fields) {
    objArgs.push(literal(field.field).cast("text"));
    objArgs.push(col(field.field, { table: itemAlias }));
  }

  /** @type {[import("./select.js").Select, string][]} */
  const childJoins = [];
  branch.children.forEach((child, idx) => {
    const childLatAlias = `pgorm_tl_${tag}_${idx}`;
    const childSub = compileLateralBranch(child, itemAlias, childHeld, counter, queryFn);
    childJoins.push([childSub, childLatAlias]);
    objArgs.push(literal(child.name).cast("text"));
    objArgs.push(col("val", { table: childLatAlias }));
  });

  const rowJson = func("jsonb_build_object", ...objArgs);
  const aggExpr = func("coalesce", func("jsonb_agg", rowJson), literal("[]").cast("jsonb")).as("val");
  let aggSelect = select(aggExpr).from(itemSub.as(itemAlias));
  for (const [childSub, childLatAlias] of childJoins) {
    aggSelect = aggSelect.join(childSub.as(childLatAlias), literal(true), { kind: "left", lateral: true });
  }
  return aggSelect;
}

/**
 * Compile a root `ModelQuery` with `include(..., { strategy: "lateral_json" })`
 * into one single PostgreSQL `SELECT` statement.
 * [spec:pgorm:req:n-plus-one.tree.bindings]
 *
 * @param {import("./model-queries.js").ModelQuery} rootQuery
 * @param {(shape: Shape, fields: readonly Field[], held: Held) => import("./model-queries.js").ModelQuery} queryFn
 */
export function compileLateralJsonTree(rootQuery, queryFn) {
  const recipe = recipeOf(rootQuery);
  const rootAlias = "pgorm_tree_root";
  const counter = [0];
  /** @type {string[]} */
  const branchCols = [];
  /** @type {[import("./select.js").Select, string, string][]} */
  const branchSubs = [];
  (recipe.includes ?? []).forEach((branch, idx) => {
    const latAlias = `pgorm_tl_r_${idx}`;
    const outCol = `__pgorm_b_${idx}`;
    const sub = compileLateralBranch(branch, rootAlias, recipe.held, counter, queryFn);
    branchSubs.push([sub, latAlias, outCol]);
    branchCols.push(outCol);
  });

  let outer = select(
    ...recipe.fields.map((field) => col(field.sql, { table: rootAlias }).as(field.field)),
    ...branchSubs.map(([, latAlias, outCol]) => col("val", { table: latAlias }).as(outCol)),
  ).from(rootQuery.statement.as(rootAlias));
  for (const [sub, latAlias] of branchSubs) {
    outer = outer.join(sub.as(latAlias), literal(true), { kind: "left", lateral: true });
  }
  return { statement: outer, branchCols };
}

/**
 * Execute a `ModelQuery` with declarative `include(...)` branches under either
 * `"batched"` or `"lateral_json"` strategy.
 * [spec:pgorm:req:n-plus-one.tree.bindings]
 *
 * @param {unknown} db
 * @param {import("./model-queries.js").ModelQuery} rootQuery
 * @param {"all" | "one" | "optional"} terminal
 * @param {{ signal?: AbortSignal } | undefined} options
 * @param {(shape: Shape, fields: readonly Field[], held: Held) => import("./model-queries.js").ModelQuery} queryFn
 * @param {(recipe: Recipe) => import("./model-queries.js").ModelQuery} queryOfFn
 */
export async function executeTree(db, rootQuery, terminal, options, queryFn, queryOfFn) {
  const recipe = recipeOf(rootQuery);
  const includes = recipe.includes ?? [];
  const strategy = recipe.includeStrategy ?? "batched";

  if (strategy === "lateral_json") {
    const { statement, branchCols } = compileLateralJsonTree(rootQuery, queryFn);
    const rawRows = /** @type {Record<string, unknown>[]} */ (
      await /** @type {{ query(s: unknown, o?: unknown): Promise<unknown[]> }} */ (db).query(statement, options)
    );
    if (terminal === "one" && rawRows.length !== 1) {
      throw new DecodeError(`expected exactly one row, received ${rawRows.length}`);
    }
    if (terminal === "optional" && rawRows.length > 1) {
      throw new DecodeError(`expected at most one row, received ${rawRows.length}`);
    }
    const out = rawRows.map((row) => {
      /** @type {Record<string, unknown>} */
      const entry = {};
      for (const field of recipe.fields) entry[field.field] = row[field.field];
      includes.forEach((branch, idx) => {
        entry[branch.name] = decodeJsonBranch(branch, row[/** @type {string} */ (branchCols[idx])]);
      });
      return entry;
    });
    if (terminal === "all") return out;
    return out[0] ?? null;
  }

  // Default "batched" breadth-first strategy.
  const baseQuery = queryOfFn({ ...recipe, includes: [], includeStrategy: "batched" });
  const rootRecords = /** @type {Record<string, unknown>[]} */ (await baseQuery.all(db, options));
  if (terminal === "one" && rootRecords.length !== 1) {
    throw new DecodeError(`expected exactly one row, received ${rootRecords.length}`);
  }
  if (terminal === "optional" && rootRecords.length > 1) {
    throw new DecodeError(`expected at most one row, received ${rootRecords.length}`);
  }
  if (rootRecords.length === 0) return terminal === "all" ? [] : null;

  const nodes = rootRecords.map((rec) => ({ ...rec }));
  /** @type {{ parents: Record<string, unknown>[], branch: TreeBranch, held: Held }[]} */
  let level = includes.map((branch) => ({ parents: nodes, branch, held: recipe.held }));
  while (level.length > 0) {
    level = await executeBatchedLevel(db, level, options, queryFn);
  }
  if (terminal === "all") return nodes;
  return nodes[0] ?? null;
}
