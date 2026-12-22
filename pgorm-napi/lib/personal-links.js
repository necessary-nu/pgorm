// @ts-check

// Subject links (`anyOf`, `allOf`, `via`) and disclosure descriptors
// (`disclosure`) for personal-data columns and inventory calls.
// [spec:pgorm:req:napi.personal-data]

import { isModel, shapeOf } from "./model-shape.js";
import { native } from "./operations.js";
import { Activity, PersonalCategory, Recipient } from "./personal-declarations.js";
import { checkOptions, handles, MADE } from "./personal-masking.js";

/** @type {WeakMap<object, unknown>} */
const linkSpecs = new WeakMap();

/** A subject link made by {@link anyOf}, {@link allOf}, or {@link via}. */
export class SubjectLink {
  /**
   * @param {unknown} spec
   * @param {symbol} token
   */
  constructor(spec, token) {
    if (token !== MADE) throw new TypeError("a SubjectLink is made by anyOf(..), allOf(..) or via(..)");
    linkSpecs.set(this, spec);
    Object.freeze(this);
  }
}

/**
 * Relate a personal field to any of several links (`anyOf("studentId", "teacherId")`,
 * `anyOf("senderId", via(Thread))`).
 *
 * @param {...unknown} links
 */
export function anyOf(...links) {
  const checked = links.map((link) => {
    if (typeof link === "string") return link;
    if (link instanceof SubjectLink) return link;
    throw new TypeError("anyOf takes field names or SubjectLinks (via, anyOf, allOf)");
  });
  return new SubjectLink({ kind: "any", links: checked }, MADE);
}

/**
 * Relate a personal field to all of several subject fields on the same model
 * (`allOf("giverId", "receiverId")`).
 *
 * @param {...unknown} columns
 */
export function allOf(...columns) {
  const checked = columns.map((col) => {
    if (typeof col !== "string") throw new TypeError("allOf takes field name strings");
    return col;
  });
  return new SubjectLink({ kind: "all", columns: checked }, MADE);
}

/**
 * Relate a personal field to its subject through a belongs-to target model
 * (`via(Thread)`).
 *
 * @param {unknown} target
 */
export function via(target) {
  if (!isModel(target)) throw new TypeError("via takes a declared Model");
  return new SubjectLink({ kind: "via", model: target }, MADE);
}

/**
 * Lower an `of` option (field name string or `SubjectLink`) into the descriptor
 * `src/models/shape.rs` reads, resolving JS field names to SQL column names and
 * collecting any `via(model)` target models.
 *
 * @param {unknown} link
 * @param {ReadonlyMap<string, string>} fieldToSql
 * @param {Set<object>} viaModels
 * @returns {unknown}
 */
export function lowerLink(link, fieldToSql, viaModels) {
  if (link === null || link === undefined) return null;
  if (typeof link === "string") return fieldToSql.get(link) ?? link;
  if (link instanceof SubjectLink) {
    const spec = /** @type {any} */ (linkSpecs.get(link));
    if (spec.kind === "via") {
      viaModels.add(spec.model);
      const s = shapeOf(spec.model);
      return { kind: "via", schema: s.schema, table: s.name };
    }
    if (spec.kind === "any") {
      return {
        kind: "any",
        links: spec.links.map((/** @type {unknown} */ item) => lowerLink(item, fieldToSql, viaModels)),
      };
    }
    if (spec.kind === "all") {
      return {
        kind: "all",
        columns: spec.columns.map((/** @type {string} */ c) => fieldToSql.get(c) ?? c),
      };
    }
  }
  throw new TypeError("a column's `of` is a field name, anyOf(..), allOf(..) or via(..)");
}

/** A recorded disclosure descriptor made by {@link disclosure}. */
export class Disclosure {
  /**
   * @param {string} activity
   * @param {string} recipient
   * @param {readonly string[]} categories
   * @param {string | null} source
   * @param {string | null} authority
   * @param {unknown} nativeHandle
   * @param {symbol} token
   */
  constructor(activity, recipient, categories, source, authority, nativeHandle, token) {
    if (token !== MADE) throw new TypeError("a Disclosure is made by disclosure({ activity, recipient, categories, ... })");
    this.activity = activity;
    this.recipient = recipient;
    this.categories = Object.freeze([...categories]);
    this.source = source;
    this.authority = authority;
    handles.set(this, nativeHandle);
    Object.freeze(this);
  }
}

const DISCLOSURE_OPTIONS = new Set(["activity", "recipient", "categories", "source", "authority"]);

/**
 * Create a disclosure descriptor:
 * `disclosure({ activity, recipient, categories, source?, authority? })`.
 *
 * @param {unknown} options
 */
export function disclosure(options) {
  const opts = checkOptions(options, DISCLOSURE_OPTIONS, "disclosure");
  const actName = opts.activity instanceof Activity
    ? opts.activity.name
    : typeof opts.activity === "string"
    ? opts.activity
    : (() => {
      throw new TypeError("disclosure's activity is an Activity or activity name");
    })();
  const recName = opts.recipient instanceof Recipient
    ? opts.recipient.name
    : typeof opts.recipient === "string"
    ? opts.recipient
    : (() => {
      throw new TypeError("disclosure's recipient is a Recipient or recipient name");
    })();
  if (!Array.isArray(opts.categories)) {
    throw new TypeError("disclosure's categories is an array of PersonalCategories or names");
  }
  const catNames = opts.categories.map((c) => {
    if (c instanceof PersonalCategory) return c.name;
    if (typeof c === "string") return c;
    throw new TypeError("each disclosure category is a PersonalCategory or category name");
  });
  if (opts.source !== undefined && typeof opts.source !== "string") {
    throw new TypeError("disclosure's source is a string");
  }
  if (opts.authority !== undefined && typeof opts.authority !== "string") {
    throw new TypeError("disclosure's authority is a string");
  }
  const nativeHandle = native.personalDisclosure(
    actName,
    recName,
    catNames,
    opts.source ?? null,
    opts.authority ?? null,
  );
  return new Disclosure(
    actName,
    recName,
    catNames,
    /** @type {string | null} */ (opts.source ?? null),
    /** @type {string | null} */ (opts.authority ?? null),
    nativeHandle,
    MADE,
  );
}
