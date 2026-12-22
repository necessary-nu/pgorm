// @ts-check

// First-party regimes (`gdpr`, `ukGdpr`, `ccpa`, `app`): fact constructors,
// regime tokens, and typed reports (`gdpr.records`, `gdpr.processorRecords`,
// `gdpr.portable`, `ccpa.disclosures`, `app.policyFacts`), plus validation of
// custom JavaScript regime facts.
// [spec:pgorm:req:napi.personal-data]

import { ConstructionError } from "./errors.js";
import { native } from "./operations.js";
import { Customer, exportHandleOf, handleOf, registerExport, withToString } from "./personal-masking.js";

const FACTS = Symbol("pgorm-napi regime facts");
const BUILTIN_REGIME = Symbol("pgorm-napi built-in regime");
const AUTHORISED_BY_LAW = Symbol("pgorm-napi authorisedByLaw");

/** @type {WeakMap<object, unknown>} */
const inventoryHandles = new WeakMap();

/**
 * Register an inventory's native handle so regime reports can read it without
 * circular module imports.
 *
 * @param {object} inventory
 * @param {unknown} nativeHandle
 */
export function registerInventory(inventory, nativeHandle) {
  inventoryHandles.set(inventory, nativeHandle);
}

/**
 * @param {unknown} inventory
 */
function inventoryHandleOf(inventory) {
  const h = typeof inventory === "object" && inventory !== null ? inventoryHandles.get(inventory) : undefined;
  if (h === undefined) throw new TypeError("expected an Inventory made by personal.inventory()");
  return h;
}

/**
 * Identify whether `value` is one of pgorm's built-in regime tokens.
 *
 * @param {unknown} value
 * @returns {string | null}
 */
export function builtinRegimeName(value) {
  if (typeof value === "object" && value !== null && BUILTIN_REGIME in value) {
    return /** @type {{ [BUILTIN_REGIME]: string }} */ (value)[BUILTIN_REGIME];
  }
  return null;
}

/**
 * @param {string} name
 */
function makeBuiltinRegime(name) {
  return Object.freeze({ name, [BUILTIN_REGIME]: name });
}

/**
 * @param {string} regime
 * @param {string} kind
 * @param {string} json
 */
function makeFacts(regime, kind, json) {
  return Object.freeze({ [FACTS]: { regime, kind, json } });
}

/**
 * Convert an object `{ k: v }`, array of pairs `[[k, v]]`, or array of objects
 * `[{ [a]: k, [b]: v }]` into `[[k, v], ...]`.
 *
 * @param {unknown} input
 * @param {string} keyA
 * @param {string} keyB
 * @param {string} what
 * @returns {[string, string][]}
 */
function pairsOf(input, keyA, keyB, what) {
  if (input === undefined || input === null) return [];
  if (Array.isArray(input)) {
    return input.map((item) => {
      if (Array.isArray(item) && item.length === 2 && typeof item[0] === "string" && typeof item[1] === "string") {
        return [item[0], item[1]];
      }
      if (typeof item === "object" && item !== null && !Array.isArray(item)) {
        const rec = /** @type {Record<string, unknown>} */ (item);
        if (typeof rec[keyA] === "string" && typeof rec[keyB] === "string") {
          return [/** @type {string} */ (rec[keyA]), /** @type {string} */ (rec[keyB])];
        }
      }
      throw new TypeError(`${what} entries must be [${keyA}, ${keyB}] or { ${keyA}, ${keyB} }`);
    });
  }
  if (typeof input === "object" && Object.getPrototypeOf(input) === Object.prototype) {
    return Object.entries(input).map(([k, v]) => {
      if (typeof v !== "string") throw new TypeError(`${what} values must be strings`);
      return [k, v];
    });
  }
  throw new TypeError(`${what} must be an object or array of pairs`);
}

/**
 * @param {unknown} options
 * @param {ReadonlySet<string>} allowed
 * @param {string} what
 * @returns {Record<string, unknown>}
 */
function checkObj(options, allowed, what) {
  if (typeof options !== "object" || options === null || Array.isArray(options)) {
    throw new TypeError(`${what} takes an options object`);
  }
  for (const key of Object.keys(options)) {
    if (!allowed.has(key)) throw new TypeError(`${JSON.stringify(key)} is no ${what} option`);
  }
  return /** @type {Record<string, unknown>} */ (options);
}

/**
 * @param {unknown} value
 * @param {string} what
 */
function groundOf(value, what) {
  if (value === undefined || value === null) return null;
  if (typeof value === "string") return value;
  if (typeof value === "object" && AUTHORISED_BY_LAW in value) {
    return ["authorisedByLaw", /** @type {{ [AUTHORISED_BY_LAW]: string }} */ (value)[AUTHORISED_BY_LAW]];
  }
  if (
    typeof value === "object" && !Array.isArray(value) &&
    typeof /** @type {{ authorisedByLaw?: unknown }} */ (value).authorisedByLaw === "string"
  ) {
    return ["authorisedByLaw", /** @type {{ authorisedByLaw: string }} */ (value).authorisedByLaw];
  }
  throw new TypeError(`${what} must be a ground string, gdpr.authorisedByLaw(law), or { authorisedByLaw }`);
}

/**
 * Extract built-in and custom JS regime facts from a declaration's options.
 *
 * @param {Record<string, unknown>} opts
 * @param {"recipient" | "activity" | "category" | "hold"} kind
 * @returns {[string, string][]}
 */
export function readRegimeFacts(opts, kind) {
  /** @type {[string, string][]} */
  const out = [];
  const slots = /** @type {const} */ ([
    ["gdpr", "gdpr"],
    ["ukGdpr", "uk_gdpr"],
    ["ccpa", "ccpa"],
    ["app", "app"],
  ]);
  for (const [prop, canonical] of slots) {
    const val = opts[prop];
    if (val === undefined) continue;
    if (typeof val !== "object" || val === null || !(FACTS in val)) {
      throw new TypeError(`${prop} facts must be constructed with ${prop}.${kind}(..)`);
    }
    const meta = /** @type {{ [FACTS]: { regime: string, kind: string, json: string } }} */ (val)[FACTS];
    if (meta.kind !== kind) {
      throw new TypeError(`${prop} expects ${prop}.${kind}(..) facts, got ${meta.regime}.${meta.kind}(..)`);
    }
    if (meta.regime !== canonical && !(canonical === "uk_gdpr" && meta.regime === "gdpr")) {
      throw new TypeError(`${prop} expects ${prop}.${kind}(..) facts, got ${meta.regime}.${meta.kind}(..)`);
    }
    out.push([canonical, meta.json]);
  }
  if (opts.facts !== undefined) {
    if (typeof opts.facts !== "object" || opts.facts === null || Array.isArray(opts.facts)) {
      throw new TypeError("facts must be a plain object mapping regime names to fact objects");
    }
    for (const [regimeName, factObj] of Object.entries(opts.facts)) {
      if (typeof factObj !== "object" || factObj === null || Array.isArray(factObj)) {
        throw new ConstructionError(`facts for regime ${JSON.stringify(regimeName)} must be a plain JSON object`);
      }
      let json;
      try {
        json = JSON.stringify(factObj);
      } catch (err) {
        throw new ConstructionError(`facts for regime ${JSON.stringify(regimeName)} could not be serialized: ${err}`);
      }
      out.push([regimeName, json]);
    }
  }
  return out;
}

// ---------------------------------------------------------------------------
// GDPR & UK GDPR
// ---------------------------------------------------------------------------

const GDPR_RECIPIENT_OPTS = new Set(["transfers", "organisation"]);
const GDPR_ACTIVITY_OPTS = new Set(["basis", "special", "criminal", "directMarketing", "automated", "restricted"]);
const GDPR_CATEGORY_OPTS = new Set(["special", "criminal"]);
const GDPR_HOLD_OPTS = new Set(["ground"]);

/**
 * Art. 10 / Art. 22(2) `AuthorisedByLaw(law)` ground value.
 *
 * @param {unknown} law
 */
function authorisedByLaw(law) {
  if (typeof law !== "string") throw new TypeError("authorisedByLaw takes a law string");
  return Object.freeze({ [AUTHORISED_BY_LAW]: law, authorisedByLaw: law });
}

/**
 * @param {boolean} uk
 * @param {unknown} options
 */
function makeGdprRecipient(uk, options = {}) {
  const prefix = uk ? "ukGdpr.recipient" : "gdpr.recipient";
  const opts = checkObj(options, GDPR_RECIPIENT_OPTS, prefix);
  const transfers = pairsOf(opts.transfers, "country", "safeguard", `${prefix} transfers`);
  if (opts.organisation !== undefined && typeof opts.organisation !== "string") {
    throw new TypeError(`${prefix} organisation must be a string`);
  }
  const json = native.gdprRecipientFacts(uk, transfers, opts.organisation ?? null);
  return makeFacts(uk ? "uk_gdpr" : "gdpr", "recipient", json);
}

/**
 * @param {boolean} uk
 * @param {unknown} options
 */
function makeGdprActivity(uk, options = {}) {
  const prefix = uk ? "ukGdpr.activity" : "gdpr.activity";
  const opts = checkObj(options, GDPR_ACTIVITY_OPTS, prefix);
  for (const key of ["basis", "special", "restricted"]) {
    if (opts[key] !== undefined && typeof opts[key] !== "string") {
      throw new TypeError(`${prefix} ${key} must be a string`);
    }
  }
  if (opts.directMarketing !== undefined && typeof opts.directMarketing !== "boolean") {
    throw new TypeError(`${prefix} directMarketing must be a boolean`);
  }
  const json = native.gdprActivityFacts(
    uk,
    opts.basis ?? null,
    opts.special ?? null,
    groundOf(opts.criminal, `${prefix} criminal`),
    opts.directMarketing ?? null,
    groundOf(opts.automated, `${prefix} automated`),
    opts.restricted ?? null,
  );
  return makeFacts(uk ? "uk_gdpr" : "gdpr", "activity", json);
}

/**
 * @param {boolean} uk
 * @param {unknown} options
 */
function makeGdprCategory(uk, options = {}) {
  const prefix = uk ? "ukGdpr.category" : "gdpr.category";
  const opts = checkObj(options, GDPR_CATEGORY_OPTS, prefix);
  if (opts.special !== undefined && typeof opts.special !== "string") {
    throw new TypeError(`${prefix} special must be a string`);
  }
  const criminal = opts.criminal ?? false;
  if (typeof criminal !== "boolean") throw new TypeError(`${prefix} criminal must be a boolean`);
  const json = native.gdprCategoryFacts(opts.special ?? null, criminal);
  return makeFacts(uk ? "uk_gdpr" : "gdpr", "category", json);
}

/**
 * @param {boolean} uk
 * @param {unknown} options
 */
function makeGdprHold(uk, options = {}) {
  const prefix = uk ? "ukGdpr.hold" : "gdpr.hold";
  const opts = checkObj(options, GDPR_HOLD_OPTS, prefix);
  if (opts.ground !== undefined && typeof opts.ground !== "string") {
    throw new TypeError(`${prefix} ground must be a string`);
  }
  const json = native.gdprHoldFacts(opts.ground ?? null);
  return makeFacts(uk ? "uk_gdpr" : "gdpr", "hold", json);
}

/**
 * @param {unknown} customers
 */
function customerHandles(customers) {
  if (!Array.isArray(customers) || !customers.every((c) => c instanceof Customer)) {
    throw new TypeError("customers must be an array of Customers made by customer(..)");
  }
  return customers.map((c) => handleOf(c, "a Customer"));
}

/** GDPR regime namespace (`gdpr.regime`, `gdpr.ukRegime`, constructors, reports). */
export const gdpr = Object.freeze({
  regime: makeBuiltinRegime("gdpr"),
  ukRegime: makeBuiltinRegime("uk_gdpr"),
  authorisedByLaw,
  /** @param {unknown} [options] */
  recipient: (options) => makeGdprRecipient(false, options),
  /** @param {unknown} [options] */
  activity: (options) => makeGdprActivity(false, options),
  /** @param {unknown} [options] */
  category: (options) => makeGdprCategory(false, options),
  /** @param {unknown} [options] */
  hold: (options) => makeGdprHold(false, options),
  /** @param {unknown} inventory */
  records: (inventory) => {
    const [data, markdown] = native.gdprRecords(inventoryHandleOf(inventory));
    return Object.freeze(withToString(data, markdown));
  },
  /**
   * @param {unknown} inventory
   * @param {unknown} customers
   */
  processorRecords: (inventory, customers) => {
    const [data, markdown] = native.gdprProcessorRecords(
      inventoryHandleOf(inventory),
      customerHandles(customers),
    );
    return Object.freeze(withToString(data, markdown));
  },
  /** @param {unknown} subjectExport */
  portable: (subjectExport) => {
    const [handle, data] = native.gdprPortable(exportHandleOf(subjectExport));
    return registerExport(data, handle);
  },
});

/** UK GDPR regime namespace (`ukGdpr.regime` and UK GDPR fact constructors). */
export const ukGdpr = Object.freeze({
  regime: makeBuiltinRegime("uk_gdpr"),
  authorisedByLaw,
  /** @param {unknown} [options] */
  recipient: (options) => makeGdprRecipient(true, options),
  /** @param {unknown} [options] */
  activity: (options) => makeGdprActivity(true, options),
  /** @param {unknown} [options] */
  category: (options) => makeGdprCategory(true, options),
  /** @param {unknown} [options] */
  hold: (options) => makeGdprHold(true, options),
});

// ---------------------------------------------------------------------------
// CCPA
// ---------------------------------------------------------------------------

const CCPA_RECIPIENT_OPTS = new Set(["kind"]);
const CCPA_ACTIVITY_OPTS = new Set([
  "businessPurposes",
  "commercialPurposes",
  "sold",
  "shared",
  "sensitiveUse",
  "significantDecisions",
  "appeal",
]);
const CCPA_CATEGORY_OPTS = new Set(["category", "sensitive", "retentionCriteria"]);
const CCPA_HOLD_OPTS = new Set(["exception"]);

/** CCPA/CPRA regime namespace (`ccpa.regime`, constructors, `ccpa.disclosures`). */
export const ccpa = Object.freeze({
  regime: makeBuiltinRegime("ccpa"),
  /** @param {unknown} [options] */
  recipient: (options = {}) => {
    const opts = checkObj(options, CCPA_RECIPIENT_OPTS, "ccpa.recipient");
    if (opts.kind !== undefined && typeof opts.kind !== "string") {
      throw new TypeError("ccpa.recipient kind must be a string");
    }
    return makeFacts("ccpa", "recipient", native.ccpaRecipientFacts(opts.kind ?? null));
  },
  /** @param {unknown} [options] */
  activity: (options = {}) => {
    const opts = checkObj(options, CCPA_ACTIVITY_OPTS, "ccpa.activity");
    const businessPurposes = opts.businessPurposes ?? [];
    if (!Array.isArray(businessPurposes) || !businessPurposes.every((p) => typeof p === "string")) {
      throw new TypeError("ccpa.activity businessPurposes must be an array of strings");
    }
    const commercialPurposes = opts.commercialPurposes ?? [];
    if (!Array.isArray(commercialPurposes) || !commercialPurposes.every((p) => typeof p === "string")) {
      throw new TypeError("ccpa.activity commercialPurposes must be an array of strings");
    }
    if (opts.sold !== undefined && typeof opts.sold !== "boolean") {
      throw new TypeError("ccpa.activity sold must be a boolean");
    }
    if (opts.shared !== undefined && typeof opts.shared !== "boolean") {
      throw new TypeError("ccpa.activity shared must be a boolean");
    }
    if (opts.sensitiveUse !== undefined && typeof opts.sensitiveUse !== "string") {
      throw new TypeError("ccpa.activity sensitiveUse must be a string");
    }
    const significantDecisions = pairsOf(
      opts.significantDecisions,
      "decision",
      "kind",
      "ccpa.activity significantDecisions",
    );
    const appeal = opts.appeal ?? false;
    if (typeof appeal !== "boolean") throw new TypeError("ccpa.activity appeal must be a boolean");
    const json = native.ccpaActivityFacts(
      businessPurposes,
      commercialPurposes,
      opts.sold ?? null,
      opts.shared ?? null,
      opts.sensitiveUse ?? null,
      significantDecisions,
      appeal,
    );
    return makeFacts("ccpa", "activity", json);
  },
  /** @param {unknown} [options] */
  category: (options = {}) => {
    const opts = checkObj(options, CCPA_CATEGORY_OPTS, "ccpa.category");
    for (const key of ["category", "sensitive", "retentionCriteria"]) {
      if (opts[key] !== undefined && typeof opts[key] !== "string") {
        throw new TypeError(`ccpa.category ${key} must be a string`);
      }
    }
    const json = native.ccpaCategoryFacts(
      opts.category ?? null,
      opts.sensitive ?? null,
      opts.retentionCriteria ?? null,
    );
    return makeFacts("ccpa", "category", json);
  },
  /** @param {unknown} [options] */
  hold: (options = {}) => {
    const opts = checkObj(options, CCPA_HOLD_OPTS, "ccpa.hold");
    if (opts.exception !== undefined && typeof opts.exception !== "string") {
      throw new TypeError("ccpa.hold exception must be a string");
    }
    return makeFacts("ccpa", "hold", native.ccpaHoldFacts(opts.exception ?? null));
  },
  /** @param {unknown} inventory */
  disclosures: (inventory) => {
    const [data, markdown] = native.ccpaDisclosures(inventoryHandleOf(inventory));
    return Object.freeze(withToString(data, markdown));
  },
});

// ---------------------------------------------------------------------------
// APP (Australian Privacy Principles)
// ---------------------------------------------------------------------------

const APP_RECIPIENT_OPTS = new Set(["overseas"]);
const APP_ACTIVITY_OPTS = new Set(["purpose", "expectedRelation", "directMarketing"]);
const APP_CATEGORY_OPTS = new Set(["sensitive", "sensitiveCollection", "collectedFrom"]);
const APP_HOLD_OPTS = new Set(["reason"]);

/** Australian Privacy Principles regime namespace (`app.regime`, constructors, `app.policyFacts`). */
export const app = Object.freeze({
  regime: makeBuiltinRegime("app"),
  /** @param {unknown} [options] */
  recipient: (options = {}) => {
    const opts = checkObj(options, APP_RECIPIENT_OPTS, "app.recipient");
    const overseas = pairsOf(opts.overseas, "country", "ground", "app.recipient overseas");
    return makeFacts("app", "recipient", native.appRecipientFacts(overseas));
  },
  /** @param {unknown} [options] */
  activity: (options = {}) => {
    const opts = checkObj(options, APP_ACTIVITY_OPTS, "app.activity");
    let purpose = null;
    let expectedRelation = null;
    if (opts.purpose !== undefined) {
      if (typeof opts.purpose === "string") {
        purpose = opts.purpose;
      } else if (
        typeof opts.purpose === "object" && opts.purpose !== null && !Array.isArray(opts.purpose) &&
        typeof /** @type {{ expected?: unknown }} */ (opts.purpose).expected === "string"
      ) {
        purpose = "expected";
        expectedRelation = /** @type {{ expected: string }} */ (opts.purpose).expected;
      } else {
        throw new TypeError("app.activity purpose must be a string or { expected: relation }");
      }
    }
    if (opts.expectedRelation !== undefined) {
      if (typeof opts.expectedRelation !== "string") {
        throw new TypeError("app.activity expectedRelation must be a string");
      }
      expectedRelation = opts.expectedRelation;
    }
    if (opts.directMarketing !== undefined && typeof opts.directMarketing !== "boolean") {
      throw new TypeError("app.activity directMarketing must be a boolean");
    }
    const json = native.appActivityFacts(purpose, expectedRelation, opts.directMarketing ?? null);
    return makeFacts("app", "activity", json);
  },
  /** @param {unknown} [options] */
  category: (options = {}) => {
    const opts = checkObj(options, APP_CATEGORY_OPTS, "app.category");
    if (opts.sensitive !== undefined && typeof opts.sensitive !== "string") {
      throw new TypeError("app.category sensitive must be a string");
    }
    if (opts.collectedFrom !== undefined && typeof opts.collectedFrom !== "string") {
      throw new TypeError("app.category collectedFrom must be a string");
    }
    let scKind = null;
    let scExc = null;
    if (opts.sensitiveCollection !== undefined) {
      if (opts.sensitiveCollection === "consent") {
        scKind = "consent";
      } else if (
        typeof opts.sensitiveCollection === "object" && opts.sensitiveCollection !== null &&
        !Array.isArray(opts.sensitiveCollection) &&
        typeof /** @type {{ exception?: unknown }} */ (opts.sensitiveCollection).exception === "string"
      ) {
        scKind = "exception";
        scExc = /** @type {{ exception: string }} */ (opts.sensitiveCollection).exception;
      } else {
        throw new TypeError('app.category sensitiveCollection must be "consent" or { exception: string }');
      }
    }
    const json = native.appCategoryFacts(opts.sensitive ?? null, scKind, scExc, opts.collectedFrom ?? null);
    return makeFacts("app", "category", json);
  },
  /** @param {unknown} [options] */
  hold: (options = {}) => {
    const opts = checkObj(options, APP_HOLD_OPTS, "app.hold");
    if (opts.reason !== undefined && typeof opts.reason !== "string") {
      throw new TypeError("app.hold reason must be a string");
    }
    return makeFacts("app", "hold", native.appHoldFacts(opts.reason ?? null));
  },
  /** @param {unknown} inventory */
  policyFacts: (inventory) => {
    const [data, markdown] = native.appPolicyFacts(inventoryHandleOf(inventory));
    return Object.freeze(withToString(data, markdown));
  },
});
