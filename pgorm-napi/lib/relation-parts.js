// @ts-check

// What the query and graph modules read of a relation: its two ends' shapes,
// the fields each pairs, its own condition and where it starts. Held apart
// from the Relation class, whose `find` builds a model query, so the modules
// the queries build on read a relation without importing it.
// [spec:pgorm:req:bindings.relations+3]

import { Condition } from "./conditions.js";
import { ConstructionError } from "./errors.js";
import { Expr } from "./expressions.js";
import { fieldOf, qualified } from "./model-shape.js";
import { isIdentifier } from "./values.js";

/**
 * @typedef {import("./model-shape.js").Shape} Shape
 * @typedef {import("./model-shape.js").Field} Field
 * @typedef {(left: object, right: object) => unknown} OnCondition
 */

/**
 * A relation's two ends and the fields each pairs, matched in order; the
 * condition of its own it adds and how the two compose; the table a
 * `fromAlias` starts it from; and the actions and name of the foreign key a
 * `belongsTo` relation holds.
 *
 * @typedef {object} Parts
 * @property {Shape} from
 * @property {Shape} to
 * @property {Field[]} fromFields
 * @property {Field[]} toFields
 * @property {OnCondition | null} onCondition
 * @property {"all" | "any"} conditionType
 * @property {string | null} start
 * @property {string | null} onDelete
 * @property {string | null} onUpdate
 * @property {string | null} fkName
 */

/** @type {WeakMap<object, Parts>} */
const parts = new WeakMap();

/**
 * @param {object} relation
 * @param {Parts} relationParts
 */
export function registerRelation(relation, relationParts) {
  parts.set(relation, relationParts);
}

/**
 * The parts of `relation`, which a model's relation method must have made.
 *
 * @param {unknown} relation
 * @returns {Parts}
 */
export function partsOf(relation) {
  const found = typeof relation === "object" && relation !== null ? parts.get(relation) : undefined;
  if (!found) throw new TypeError("expected a Relation");
  return found;
}

/**
 * `shape`'s model answering to `qualifier`: itself when that is its name,
 * otherwise aliased to it.
 *
 * @param {Shape} shape
 * @param {string} qualifier
 * @returns {object}
 */
export function answering(shape, qualifier) {
  return shape.qualifier === qualifier ? shape.model : /** @type {{ as(alias: string): object }} */ (shape.model).as(qualifier);
}

/**
 * `value`, a condition a function gave, which is an expression or a
 * `Condition`.
 *
 * @param {unknown} value
 * @param {string} what
 * @returns {Expr | Condition}
 */
export function conditionOf(value, what) {
  if (!(value instanceof Expr) && !(value instanceof Condition)) throw new TypeError(`${what} gives an expression or a Condition`);
  return value;
}

/**
 * The join condition of `relation` between the tables answering to `left`
 * and `right`, as pgorm's `join_condition` writes it: each pair of its
 * fields equal, the pairs ANDed, then its `onCondition` given the two ends
 * as they are named, the two composed by its `conditionType`.
 *
 * @param {unknown} relation
 * @param {string} left
 * @param {string} right
 */
export function relationOn(relation, left, right) {
  const { from, to, fromFields, toFields, onCondition, conditionType } = partsOf(relation);
  /** @type {(Expr | Condition)[]} */
  const parts = [Condition.all(...fromFields.map((field, index) =>
    qualified(field, left).eq(qualified(/** @type {Field} */ (toFields[index]), right))
  ))];
  if (onCondition !== null) {
    parts.push(conditionOf(onCondition(answering(from, left), answering(to, right)), "a relation's onCondition"));
  }
  return conditionType === "any" ? Condition.any(...parts) : Condition.all(...parts);
}

/**
 * The shapes at a relation's two ends.
 *
 * @param {unknown} relation
 * @returns {[Shape, Shape]}
 */
export function shapesOf(relation) {
  const { from, to } = partsOf(relation);
  return [from, to];
}

/**
 * The name of the table a relation starts from, when `fromAlias` gave it
 * one, or null.
 *
 * @param {unknown} relation
 */
export function startOf(relation) {
  return partsOf(relation).start;
}

const ACTIONS = new Set(["noAction", "restrict", "cascade", "setNull", "setDefault"]);
const KEY_OPTIONS = new Set(["from", "to", "onCondition", "conditionType", "onDelete", "onUpdate", "fkName"]);

/**
 * @param {unknown} action
 * @param {string} what
 * @returns {string | null}
 */
function actionOf(action, what) {
  if (action === undefined || action === null) return null;
  if (typeof action !== "string" || !ACTIONS.has(action)) {
    throw new TypeError(`a relation's ${what} is one of ${[...ACTIONS].join(", ")}`);
  }
  return action;
}

/**
 * @param {Shape} shape
 * @param {unknown} names
 * @param {string} side
 */
export function keyFields(shape, names, side) {
  const list = typeof names === "string" ? [names] : names;
  if (!Array.isArray(list)) throw new TypeError(`a relation's ${side} is a field or a list of fields`);
  if (list.length === 0) throw new ConstructionError(`a relation's ${side} names at least one field`);
  const fields = list.map((name) => fieldOf(shape, name));
  if (new Set(fields).size !== fields.length) throw new ConstructionError(`a relation's ${side} names each field once`);
  return fields;
}

/**
 * @param {"belongsTo" | "hasOne" | "hasMany"} kind
 * @param {unknown} keys
 */
export function relationOptionsOf(kind, keys) {
  if (typeof keys !== "object" || keys === null) throw new TypeError("a relation's keys are { from, to }");
  for (const option of Object.keys(keys)) {
    if (!KEY_OPTIONS.has(option)) throw new TypeError(`${JSON.stringify(option)} is no relation option`);
  }
  const { from, to, onCondition = null, conditionType = "all", onDelete, onUpdate, fkName = null } =
    /** @type {{ from?: unknown, to?: unknown, onCondition?: unknown, conditionType?: unknown, onDelete?: unknown, onUpdate?: unknown, fkName?: unknown }} */ (keys);
  if (onCondition !== null && typeof onCondition !== "function") {
    throw new TypeError("a relation's onCondition is a function of the two ends, giving a condition");
  }
  if (conditionType !== "all" && conditionType !== "any") throw new TypeError('a relation\'s conditionType is "all" or "any"');
  if (fkName !== null) {
    if (typeof fkName !== "string") throw new TypeError("a relation's fkName is a string");
    if (!isIdentifier(fkName)) throw new ConstructionError("an identifier is 1–63 UTF-8 bytes without NUL");
  }
  if (kind !== "belongsTo" && (onDelete !== undefined || onUpdate !== undefined || fkName !== null)) {
    throw new TypeError("a foreign key is the belongsTo side's: only it takes onDelete, onUpdate and fkName");
  }
  return {
    from,
    to,
    onCondition: /** @type {OnCondition | null} */ (onCondition),
    conditionType: /** @type {"all" | "any"} */ (conditionType),
    onDelete: actionOf(onDelete, "onDelete"),
    onUpdate: actionOf(onUpdate, "onUpdate"),
    fkName: /** @type {string | null} */ (fkName),
  };
}

// [spec:pgorm:req:bindings.schema-from-model]
/**
 * @param {unknown} relation
 */
export function foreignKeyOf(relation) {
  const { to, fromFields, toFields } = partsOf(relation);
  const rel = /** @type {{ onDelete: string | null, onUpdate: string | null, fkName: string | null }} */ (relation);
  return {
    schema: to.schema,
    table: to.name,
    from: fromFields.map((field) => field.sql),
    to: toFields.map((field) => field.sql),
    onDelete: rel.onDelete,
    onUpdate: rel.onUpdate,
    fkName: rel.fkName,
  };
}
