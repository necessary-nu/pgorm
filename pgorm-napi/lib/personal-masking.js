// @ts-check

// Shared native-handle registry, inspection masking helpers, pseudonymisation
// keys, and processor-report customer records for personal-data declarations.
// [spec:pgorm:req:napi.personal-data]

import { inspect } from "node:util";

import { native } from "./operations.js";

/** Shared private construction token for personal-data declaration classes. */
export const MADE = Symbol("pgorm-napi personal");
const CUSTOM_INSPECT = Symbol.for("nodejs.util.inspect.custom");
const DENO_INSPECT = Symbol.for("Deno.customInspect");

/** @type {WeakMap<object, unknown>} */
export const handles = new WeakMap();
/** @type {WeakMap<object, unknown>} */
const exportHandles = new WeakMap();

/**
 * Retrieve a native handle stored for `obj`, or throw `TypeError`.
 *
 * @param {unknown} obj
 * @param {string} expected
 */
export function handleOf(obj, expected) {
  const h = typeof obj === "object" && obj !== null || typeof obj === "function"
    ? handles.get(/** @type {object} */ (obj))
    : undefined;
  if (h === undefined) throw new TypeError(`expected ${expected}`);
  return h;
}

/**
 * Attach non-enumerable `toString()` returning `text` (used by Markdown reports
 * and `Gap` entries so `JSON.stringify` and `Object.keys` stay plain).
 *
 * @template {object} T
 * @param {T} obj
 * @param {string} text
 * @returns {T}
 */
export function withToString(obj, text) {
  Object.defineProperty(obj, "toString", {
    value: () => text,
    enumerable: false,
    configurable: false,
  });
  return obj;
}

/**
 * Attach non-enumerable custom inspection for Node.js (`util.inspect`) and Deno
 * (`Deno.inspect`).
 *
 * @template {object} T
 * @param {T} obj
 * @param {(depth: number, options: any, inspectFn: any) => string} fn
 * @returns {T}
 */
export function withCustomInspect(obj, fn) {
  Object.defineProperty(obj, CUSTOM_INSPECT, {
    value: fn,
    enumerable: false,
    configurable: false,
  });
  Object.defineProperty(obj, DENO_INSPECT, {
    value: (/** @type {any} */ inspectFn, /** @type {any} */ options) => fn(options?.depth ?? 2, options, inspectFn),
    enumerable: false,
    configurable: false,
  });
  return obj;
}

/**
 * Attach personal/classified/redacted inspection masking onto a record object,
 * leaving property access and `JSON.stringify` untouched.
 * [spec:pgorm:req:bindings.personal-masking]
 *
 * @template {Record<string, unknown>} T
 * @param {T} record
 * @param {ReadonlyMap<string, string>} masks field/column name -> "<personal>" | "<classified>" | "<redacted>"
 * @returns {T}
 */
export function maskRecord(record, masks) {
  if (masks.size === 0) return record;
  return withCustomInspect(record, (_depth, options, inspectFn) => {
    const fmt = typeof inspectFn === "function" ? inspectFn : inspect;
    const entries = Object.entries(record).map(([key, value]) => {
      const label = masks.get(key);
      return label !== undefined ? `${key}: ${label}` : `${key}: ${fmt(value, options)}`;
    });
    return `{ ${entries.join(", ")} }`;
  });
}

/**
 * Attach masked inspection to a `SubjectExport`, hiding subject `id`, row
 * `key` values, and field `value`s as `<personal>` while leaving `JSON.stringify`
 * and property access plain.
 *
 * @template {Record<string, unknown>} T
 * @param {T} exported
 * @param {unknown} nativeHandle
 * @returns {T}
 */
export function registerExport(exported, nativeHandle) {
  exportHandles.set(exported, nativeHandle);
  withCustomInspect(exported, (_depth, options, inspectFn) => {
    const fmt = typeof inspectFn === "function" ? inspectFn : inspect;
    const subject = /** @type {any} */ (exported.subject);
    const tables = /** @type {any[]} */ (exported.tables).map((t) => ({
      schema: t.schema,
      table: t.table,
      rows: t.rows.map((/** @type {any} */ r) => ({
        key: Object.fromEntries(Object.keys(r.key).map((k) => [k, "<personal>"])),
        fields: r.fields.map((/** @type {any} */ f) => ({
          field: f.field,
          column: f.column,
          label: f.label,
          category: f.category,
          value: "<personal>",
        })),
      })),
    }));
    const masked = {
      ...exported,
      subject: subject ? { name: subject.name, label: subject.label, id: "<personal>" } : subject,
      tables,
      choices: /** @type {any[]} */ (exported.choices).map((c) => ({
        ...c,
        by: c.by === null ? null : "<personal>",
      })),
    };
    return fmt(masked, options);
  });
  return Object.freeze(exported);
}

/**
 * Retrieve the native `ExportHandle` behind a `SubjectExport`.
 *
 * @param {unknown} exported
 */
export function exportHandleOf(exported) {
  const h = typeof exported === "object" && exported !== null ? exportHandles.get(exported) : undefined;
  if (h === undefined) throw new TypeError("expected a SubjectExport returned by inventory.export()");
  return h;
}

/**
 * Attach masked inspection to a `ScopeExport`.
 *
 * @template {Record<string, unknown>} T
 * @param {T} exported
 * @returns {T}
 */
export function maskScopeExport(exported) {
  withCustomInspect(exported, (_depth, options, inspectFn) => {
    const fmt = typeof inspectFn === "function" ? inspectFn : inspect;
    const masked = {
      ...exported,
      tables: /** @type {any[]} */ (exported.tables).map((t) => ({
        schema: t.schema,
        table: t.table,
        rows: t.rows.map((/** @type {any} */ r) => Object.fromEntries(Object.keys(r).map((k) => [k, "<personal>"]))),
      })),
      choices: /** @type {any[]} */ (exported.choices).map((c) => ({
        ...c,
        id: "<personal>",
        by: c.by === null ? null : "<personal>",
      })),
      disclosures: /** @type {any[]} */ (exported.disclosures).map((d) => ({
        ...d,
        id: "<personal>",
      })),
    };
    return fmt(masked, options);
  });
  return Object.freeze(exported);
}

/**
 * Attach masked inspection to a `ChoiceReport` or `ErasureReport`.
 *
 * @template {Record<string, unknown>} T
 * @param {T} report
 * @returns {T}
 */
export function maskSubjectReport(report) {
  withCustomInspect(report, (_depth, options, inspectFn) => {
    const fmt = typeof inspectFn === "function" ? inspectFn : inspect;
    const subject = /** @type {any} */ (report.subject);
    const entry = /** @type {any} */ (report.entry);
    const masked = {
      ...report,
      ...(subject ? { subject: { name: subject.name, label: subject.label, id: "<personal>" } } : {}),
      ...(entry ? { entry: { ...entry, by: entry.by === null ? null : "<personal>" } } : {}),
    };
    return fmt(masked, options);
  });
  return Object.freeze(report);
}

/**
 * Validate allowed keys of an options object.
 *
 * @param {unknown} options
 * @param {ReadonlySet<string>} allowed
 * @param {string} what
 * @returns {Record<string, unknown>}
 */
export function checkOptions(options, allowed, what) {
  if (typeof options !== "object" || options === null || Array.isArray(options)) {
    throw new TypeError(`${what} options must be an object`);
  }
  for (const key of Object.keys(options)) {
    if (!allowed.has(key)) throw new TypeError(`${JSON.stringify(key)} is no ${what} option`);
  }
  return /** @type {Record<string, unknown>} */ (options);
}

/**
 * A pseudonymisation key (at least 32 bytes), made by {@link pseudonymKey}.
 * Masked in text/inspection and refused by `JSON.stringify`.
 * [spec:pgorm:req:bindings.personal-inventory]
 */
export class PseudonymKey {
  /**
   * @param {unknown} nativeHandle
   * @param {symbol} token
   */
  constructor(nativeHandle, token) {
    if (token !== MADE) throw new TypeError("a PseudonymKey is made by pseudonymKey(bytes)");
    handles.set(this, nativeHandle);
    withCustomInspect(this, () => "PseudonymKey(<redacted>)");
    Object.freeze(this);
  }

  toString() {
    return "PseudonymKey(<redacted>)";
  }

  toJSON() {
    native.personalRefuseKeyJson();
  }
}

/**
 * Create a pseudonymisation key from raw bytes (at least 32 bytes).
 *
 * @param {unknown} bytes
 */
export function pseudonymKey(bytes) {
  if (!(bytes instanceof Uint8Array)) {
    throw new TypeError("pseudonymKey takes a Uint8Array (or Buffer) of at least 32 bytes");
  }
  return new PseudonymKey(native.personalPseudonymKey(bytes), MADE);
}

/** A customer (controller) for processor reports, made by {@link customer}. */
export class Customer {
  /**
   * @param {string} name
   * @param {string} contact
   * @param {string} context
   * @param {unknown} nativeHandle
   * @param {symbol} token
   */
  constructor(name, contact, context, nativeHandle, token) {
    if (token !== MADE) throw new TypeError("a Customer is made by customer({ name, contact, context })");
    this.name = name;
    this.contact = contact;
    this.context = context;
    handles.set(this, nativeHandle);
    Object.freeze(this);
  }
}

const CUSTOMER_OPTIONS = new Set(["name", "contact", "context"]);

/**
 * Create a customer for processor reports: `customer({ name, contact, context })`.
 *
 * @param {unknown} options
 */
export function customer(options) {
  const opts = checkOptions(options, CUSTOMER_OPTIONS, "customer");
  if (typeof opts.name !== "string") throw new TypeError("customer's name is a string");
  if (typeof opts.contact !== "string") throw new TypeError("customer's contact is a string");
  if (typeof opts.context !== "string") throw new TypeError("customer's context is a string");
  const nativeHandle = native.personalCustomer(opts.name, opts.contact, opts.context);
  return new Customer(opts.name, opts.contact, opts.context, nativeHandle, MADE);
}
