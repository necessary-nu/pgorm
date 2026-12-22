// @ts-check

// Personal and classified data declarations: subjects, classification schemes,
// recipients, activities, holds, retention periods, replacements, and personal
// or classified categories.
// [spec:pgorm:req:napi.personal-data]
// [spec:pgorm:req:napi.personal-data-terse]

import { ConstructionError } from "./errors.js";
import { Column, column } from "./model-columns.js";
import { cloneColumn } from "./model-helpers.js";
import { native } from "./operations.js";
import { checkOptions, handleOf, handles, MADE, withCustomInspect } from "./personal-masking.js";
import { readRegimeFacts } from "./personal-regimes.js";
import { ACTIVITY_HANDLE } from "./scopes.js";

/** @type {WeakMap<object, { name: string, key: unknown, label: string, layer: string }>} */
const subjectMeta = new WeakMap();

/**
 * @type {WeakMap<object, {
 *   name: string,
 *   label: string,
 *   activities: readonly Activity[],
 *   retain: string | RetainFor,
 *   erase: string | ReplaceValue,
 *   level: ClassificationLevel | null,
 *   hold: Hold | null,
 * }>}
 */
const personalMeta = new WeakMap();

/**
 * @type {WeakMap<object, {
 *   name: string,
 *   label: string,
 *   retain: string | RetainFor,
 *   erase: string | ReplaceValue,
 *   level: ClassificationLevel | null,
 * }>}
 */
const classifiedMeta = new WeakMap();

// ---------------------------------------------------------------------------
// Subject & SubjectValue
// ---------------------------------------------------------------------------

/** A data subject declared by {@link subject}; callable as `Educator(id)`. */
export class Subject {
  /** @param {symbol} token */
  constructor(token) {
    if (token !== MADE || new.target === Subject) {
      throw new TypeError('a Subject is made by subject("name", { key })');
    }
  }

  get subjectName() {
    return /** @type {{ name: string }} */ (subjectMeta.get(this)).name;
  }

  /**
   * Declare a column of this subject's key kind holding this subject.
   *
   * @param {unknown} [options]
   */
  key(options = {}) {
    if (typeof options !== "object" || options === null || Array.isArray(options)) {
      throw new TypeError("a column's options are an object");
    }
    const opts = /** @type {Record<string, unknown>} */ (options);
    if (opts.subject !== undefined && opts.subject !== this) {
      throw new ConstructionError("a subject's key() already sets its subject");
    }
    const kind = /** @type {{ key: unknown }} */ (subjectMeta.get(this)).key;
    return column(kind, { ...opts, subject: this });
  }

  get label() {
    return /** @type {{ label: string }} */ (subjectMeta.get(this)).label;
  }

  get layer() {
    return /** @type {{ layer: string }} */ (subjectMeta.get(this)).layer;
  }
}

/** One value of a declared subject: `Educator(id)`. */
export class SubjectValue {
  /**
   * @param {Subject} subject
   * @param {unknown} value
   * @param {unknown} nativeHandle
   * @param {symbol} token
   */
  constructor(subject, value, nativeHandle, token) {
    if (token !== MADE) throw new TypeError("a SubjectValue is made by calling its Subject");
    this.subject = subject;
    this.value = value;
    handles.set(this, nativeHandle);
    withCustomInspect(this, () => `${subject.subjectName}(<personal>)`);
    Object.freeze(this);
  }
}

const SUBJECT_OPTIONS = new Set(["key", "label", "layer"]);

/**
 * Declare a data subject: `subject("educator", { key: "uuid", label?, layer? })`.
 *
 * @param {unknown} name
 * @param {unknown} options
 */
export function subject(name, options) {
  if (typeof name !== "string") throw new TypeError("a subject's name is a string");
  const opts = checkOptions(options, SUBJECT_OPTIONS, "subject");
  if (opts.key === undefined) throw new ConstructionError("a subject requires a `key` column kind");
  if (opts.label !== undefined && typeof opts.label !== "string") {
    throw new TypeError("a subject's label is a string");
  }
  if (opts.layer !== undefined && typeof opts.layer !== "string") {
    throw new TypeError("a subject's layer is a string");
  }
  const key = opts.key === "timestamptz" ? "datetime_utc" : opts.key;
  const nativeHandle = native.personalSubject(name, key, opts.label ?? null, opts.layer ?? null);
  /** @param {unknown} id */
  const made = (id) => {
    const valueHandle = native.personalSubjectValue(nativeHandle, id);
    return new SubjectValue(/** @type {Subject} */ (/** @type {unknown} */ (made)), id, valueHandle, MADE);
  };
  Object.setPrototypeOf(made, Subject.prototype);
  handles.set(made, nativeHandle);
  subjectMeta.set(made, {
    name,
    key,
    label: /** @type {string} */ (opts.label ?? name),
    layer: /** @type {string} */ (opts.layer ?? "pgorm_personal"),
  });
  return Object.freeze(made);
}

// ---------------------------------------------------------------------------
// Classification & ClassificationLevel
// ---------------------------------------------------------------------------

/** One level of a classification scheme, accessed as `Level.restricted`. */
export class ClassificationLevel {
  /**
   * @param {string} scheme
   * @param {string} name
   * @param {string} label
   * @param {number} rank
   * @param {unknown} nativeHandle
   * @param {symbol} token
   */
  constructor(scheme, name, label, rank, nativeHandle, token) {
    if (token !== MADE) throw new TypeError("a ClassificationLevel comes from classification(name, levels)");
    this.scheme = scheme;
    this.name = name;
    this.label = label;
    this.rank = rank;
    handles.set(this, nativeHandle);
    Object.freeze(this);
  }
}

/** A classification scheme of ranked levels, made by {@link classification}. */
export class Classification {
  /**
   * @param {unknown} nativeHandle
   * @param {readonly ClassificationLevel[]} levelList
   * @param {symbol} token
   */
  constructor(nativeHandle, levelList, token) {
    if (token !== MADE) throw new TypeError("a Classification is made by classification(name, levels)");
    handles.set(this, nativeHandle);
    for (const lvl of levelList) {
      Object.defineProperty(this, lvl.name, { value: lvl, enumerable: true });
    }
    Object.freeze(this);
  }
}

/**
 * Declare a classification scheme with levels in rank order (lowest first):
 * `classification("level", ["public", "internal", "confidential", "restricted"])`.
 *
 * @param {unknown} name
 * @param {unknown} levels
 */
export function classification(name, levels) {
  if (typeof name !== "string") throw new TypeError("a classification scheme's name is a string");
  if (!Array.isArray(levels)) throw new TypeError("a classification scheme's levels are an array");
  /** @type {[string, string | null][]} */
  const parsed = levels.map((item) => {
    if (typeof item === "string") return [item, null];
    if (typeof item === "object" && item !== null && !Array.isArray(item)) {
      const rec = /** @type {{ name?: unknown, label?: unknown }} */ (item);
      if (typeof rec.name !== "string") throw new TypeError("a level's name is a string");
      if (rec.label !== undefined && typeof rec.label !== "string") {
        throw new TypeError("a level's label is a string");
      }
      return [rec.name, rec.label ?? null];
    }
    throw new TypeError("each classification level is a string or { name, label? }");
  });
  const nativeHandle = native.personalClassification(name, parsed);
  const levelObjects = parsed.map(([lvlName, lbl], rank) => {
    const lvlHandle = native.personalClassificationLevel(nativeHandle, lvlName);
    return new ClassificationLevel(name, lvlName, lbl ?? lvlName, rank, lvlHandle, MADE);
  });
  return new Classification(nativeHandle, levelObjects, MADE);
}

// ---------------------------------------------------------------------------
// Recipient, Activity, Hold
// ---------------------------------------------------------------------------

/** A recipient declared by {@link recipient}. */
export class Recipient {
  /**
   * @param {string} name
   * @param {string} label
   * @param {string} kind
   * @param {readonly string[]} countries
   * @param {unknown} nativeHandle
   * @param {symbol} token
   */
  constructor(name, label, kind, countries, nativeHandle, token) {
    if (token !== MADE) throw new TypeError("a Recipient is made by recipient(name, options)");
    this.name = name;
    this.label = label;
    this.kind = kind;
    this.countries = Object.freeze([...countries]);
    handles.set(this, nativeHandle);
    Object.freeze(this);
  }
}

const RECIPIENT_OPTIONS = new Set(["kind", "countries", "label", "gdpr", "ukGdpr", "ccpa", "app", "facts"]);

/**
 * Declare a data recipient: `recipient(name, { kind: "processor", countries, label?, ... })`.
 *
 * @param {unknown} name
 * @param {unknown} options
 */
export function recipient(name, options) {
  if (typeof name !== "string") throw new TypeError("a recipient's name is a string");
  const opts = checkOptions(options, RECIPIENT_OPTIONS, "recipient");
  if (opts.kind !== undefined && typeof opts.kind !== "string") {
    throw new TypeError("a recipient's kind is a string");
  }
  if (!Array.isArray(opts.countries) || !opts.countries.every((c) => typeof c === "string")) {
    throw new TypeError("a recipient's countries is an array of ISO 3166-1 alpha-2 country codes");
  }
  if (opts.label !== undefined && typeof opts.label !== "string") {
    throw new TypeError("a recipient's label is a string");
  }
  const facts = readRegimeFacts(opts, "recipient");
  const nativeHandle = native.personalRecipient(
    name,
    opts.kind ?? null,
    opts.countries,
    opts.label ?? null,
    facts,
  );
  return new Recipient(
    name,
    /** @type {string} */ (opts.label ?? name),
    /** @type {string} */ (opts.kind),
    opts.countries,
    nativeHandle,
    MADE,
  );
}

/**
 * A processing activity declared by {@link activity}. An `Activity` is itself a
 * context holding that activity (for `findFor(Marketing)` etc.).
 */
export class Activity {
  /**
   * @param {string} name
   * @param {string} label
   * @param {readonly string[]} purposes
   * @param {readonly Recipient[]} recipients
   * @param {string} gate
   * @param {readonly string[]} automatedDecisions
   * @param {string} whenRestricted
   * @param {boolean} processor
   * @param {unknown} nativeHandle
   * @param {symbol} token
   */
  constructor(name, label, purposes, recipients, gate, automatedDecisions, whenRestricted, processor, nativeHandle, token) {
    if (token !== MADE) throw new TypeError("an Activity is made by activity(name, options)");
    this.name = name;
    this.label = label;
    this.purposes = Object.freeze([...purposes]);
    this.recipients = Object.freeze([...recipients]);
    this.gate = gate;
    this.automatedDecisions = Object.freeze([...automatedDecisions]);
    this.whenRestricted = whenRestricted;
    this.processor = processor;
    handles.set(this, nativeHandle);
    Object.defineProperty(this, ACTIVITY_HANDLE, { value: nativeHandle, enumerable: false });
    Object.freeze(this);
  }
}

const ACTIVITY_OPTIONS = new Set([
  "purposes",
  "recipients",
  "gate",
  "automatedDecisions",
  "label",
  "whenRestricted",
  "processor",
  "gdpr",
  "ukGdpr",
  "ccpa",
  "app",
  "facts",
]);

/**
 * Declare a processing activity:
 * `activity(name, { purposes, recipients?, gate, automatedDecisions?, ... })`.
 *
 * @param {unknown} name
 * @param {unknown} options
 */
export function activity(name, options) {
  if (typeof name !== "string") throw new TypeError("an activity's name is a string");
  const opts = checkOptions(options, ACTIVITY_OPTIONS, "activity");
  if (!Array.isArray(opts.purposes) || !opts.purposes.every((p) => typeof p === "string")) {
    throw new TypeError("an activity's purposes is an array of strings");
  }
  const recipients = opts.recipients ?? [];
  if (!Array.isArray(recipients) || !recipients.every((r) => r instanceof Recipient)) {
    throw new TypeError("an activity's recipients is an array of Recipients");
  }
  if (opts.gate !== undefined && typeof opts.gate !== "string") {
    throw new TypeError("an activity's gate is a string");
  }
  const automatedDecisions = opts.automatedDecisions ?? [];
  if (!Array.isArray(automatedDecisions) || !automatedDecisions.every((d) => typeof d === "string")) {
    throw new TypeError("an activity's automatedDecisions is an array of strings");
  }
  if (opts.label !== undefined && typeof opts.label !== "string") {
    throw new TypeError("an activity's label is a string");
  }
  if (opts.whenRestricted !== undefined && typeof opts.whenRestricted !== "string") {
    throw new TypeError("an activity's whenRestricted is a string");
  }
  const processor = opts.processor ?? false;
  if (typeof processor !== "boolean") {
    throw new TypeError("an activity's processor is a boolean");
  }
  const facts = readRegimeFacts(opts, "activity");
  const recHandles = recipients.map((r) => handleOf(r, "a Recipient"));
  const nativeHandle = native.personalActivity(
    name,
    opts.purposes,
    recHandles,
    opts.gate ?? null,
    automatedDecisions,
    opts.label ?? null,
    opts.whenRestricted ?? null,
    processor,
    facts,
  );
  return new Activity(
    name,
    /** @type {string} */ (opts.label ?? name),
    opts.purposes,
    recipients,
    /** @type {string} */ (opts.gate),
    automatedDecisions,
    /** @type {string} */ (opts.whenRestricted ?? "stop"),
    processor,
    nativeHandle,
    MADE,
  );
}

/** A legal hold declared by {@link hold}. */
export class Hold {
  /**
   * @param {string} name
   * @param {string} label
   * @param {unknown} nativeHandle
   * @param {symbol} token
   */
  constructor(name, label, nativeHandle, token) {
    if (token !== MADE) throw new TypeError("a Hold is made by hold(name, options)");
    this.name = name;
    this.label = label;
    handles.set(this, nativeHandle);
    Object.freeze(this);
  }
}

const HOLD_OPTIONS = new Set(["label", "gdpr", "ukGdpr", "ccpa", "app", "facts"]);

/**
 * Declare a legal hold: `hold(name, { label?, gdpr?, ukGdpr?, ccpa?, app?, facts? })`.
 *
 * @param {unknown} name
 * @param {unknown} [options]
 */
export function hold(name, options = {}) {
  if (typeof name !== "string") throw new TypeError("a hold's name is a string");
  const opts = checkOptions(options, HOLD_OPTIONS, "hold");
  if (opts.label !== undefined && typeof opts.label !== "string") {
    throw new TypeError("a hold's label is a string");
  }
  const facts = readRegimeFacts(opts, "hold");
  const nativeHandle = native.personalHold(name, opts.label ?? null, facts);
  return new Hold(name, /** @type {string} */ (opts.label ?? name), nativeHandle, MADE);
}

// ---------------------------------------------------------------------------
// RetainFor, ReplaceValue, PersonalCategory, ClassifiedCategory
// ---------------------------------------------------------------------------

/** A timed retention rule made by {@link retainFor}. */
export class RetainFor {
  /**
   * @param {unknown} nativeHandle
   * @param {string | null} from
   * @param {symbol} token
   */
  constructor(nativeHandle, from, token) {
    if (token !== MADE) throw new TypeError("a RetainFor is made by retainFor({ days | months | years, from? })");
    this.from = from;
    handles.set(this, nativeHandle);
    Object.freeze(this);
  }
}

const RETAIN_FOR_OPTIONS = new Set(["days", "months", "years", "from"]);

/**
 * A timed retention rule: `retainFor({ years: 6, from: "createdAt" })`.
 *
 * @param {unknown} options
 */
export function retainFor(options) {
  const opts = checkOptions(options, RETAIN_FOR_OPTIONS, "retainFor");
  if (opts.from !== undefined && typeof opts.from !== "string") {
    throw new TypeError("retainFor's from is a column name string");
  }
  const nativeHandle = native.personalRetainFor(
    opts.days ?? null,
    opts.months ?? null,
    opts.years ?? null,
    opts.from ?? null,
  );
  return new RetainFor(nativeHandle, /** @type {string | null} */ (opts.from ?? null), MADE);
}

/** A replacement erasure value made by {@link replace}. */
export class ReplaceValue {
  /**
   * @param {unknown} value
   * @param {unknown} nativeHandle
   * @param {symbol} token
   */
  constructor(value, nativeHandle, token) {
    if (token !== MADE) throw new TypeError("a ReplaceValue is made by replace(value)");
    this.value = value;
    handles.set(this, nativeHandle);
    Object.freeze(this);
  }
}

/**
 * Erase a field by replacing it with `value`: `replace("[erased]")`.
 *
 * @param {unknown} value
 */
export function replace(value) {
  return new ReplaceValue(value, native.personalReplace(value), MADE);
}

/** A personal-data category declared by {@link personalData}; callable as `CvAnswer("text", options?)`. */
export class PersonalCategory {
  /** @param {symbol} token */
  constructor(token) {
    if (token !== MADE || new.target === PersonalCategory) {
      throw new TypeError("a PersonalCategory is made by personalData(name, options)");
    }
  }

  get name() {
    return /** @type {{ name: string }} */ (personalMeta.get(this)).name;
  }

  get label() {
    return /** @type {{ label: string }} */ (personalMeta.get(this)).label;
  }

  get activities() {
    return /** @type {{ activities: readonly Activity[] }} */ (personalMeta.get(this)).activities;
  }

  get retain() {
    return /** @type {{ retain: string | RetainFor }} */ (personalMeta.get(this)).retain;
  }

  get erase() {
    return /** @type {{ erase: string | ReplaceValue }} */ (personalMeta.get(this)).erase;
  }

  get level() {
    return /** @type {{ level: ClassificationLevel | null }} */ (personalMeta.get(this)).level;
  }

  get hold() {
    return /** @type {{ hold: Hold | null }} */ (personalMeta.get(this)).hold;
  }
}

const PERSONAL_OPTIONS = new Set([
  "activity",
  "retain",
  "erase",
  "level",
  "label",
  "source",
  "hold",
  "anon",
  "gdpr",
  "ukGdpr",
  "ccpa",
  "app",
  "facts",
]);

/**
 * Declare a personal-data category:
 * `personalData(name, { activity, retain, erase, level?, label?, source?, hold?, anon?, ... })`.
 *
 * @param {unknown} name
 * @param {unknown} options
 */
export function personalData(name, options) {
  if (typeof name !== "string") throw new TypeError("a personal category's name is a string");
  const opts = checkOptions(options, PERSONAL_OPTIONS, "personalData");
  const rawActs = opts.activity === undefined ? [] : Array.isArray(opts.activity) ? opts.activity : [opts.activity];
  if (!rawActs.every((a) => a instanceof Activity)) {
    throw new TypeError("personalData's activity is an Activity or an array of Activities");
  }
  const retainArg = opts.retain instanceof RetainFor
    ? handleOf(opts.retain, "a RetainFor")
    : opts.retain === undefined
    ? null
    : typeof opts.retain === "string"
    ? opts.retain
    : (() => {
      throw new TypeError('personalData\'s retain is "untilErasure" or retainFor(..)');
    })();
  const eraseArg = opts.erase instanceof ReplaceValue
    ? handleOf(opts.erase, "a ReplaceValue")
    : opts.erase === undefined
    ? null
    : typeof opts.erase === "string"
    ? opts.erase
    : (() => {
      throw new TypeError('personalData\'s erase is "null", "pseudonymise", "deleteRow" or replace(..)');
    })();
  if (opts.label !== undefined && typeof opts.label !== "string") {
    throw new TypeError("personalData's label is a string");
  }
  let sourceChoice = null;
  let sourceThirdParty = null;
  if (opts.source !== undefined) {
    if (typeof opts.source === "string") {
      sourceChoice = opts.source;
    } else if (
      typeof opts.source === "object" && opts.source !== null && !Array.isArray(opts.source) &&
      typeof /** @type {{ thirdParty?: unknown }} */ (opts.source).thirdParty === "string"
    ) {
      sourceThirdParty = /** @type {{ thirdParty: string }} */ (opts.source).thirdParty;
    } else {
      throw new TypeError('personalData\'s source is "subject", "derived" or { thirdParty: name }');
    }
  }
  const holdObj = opts.hold ?? null;
  if (holdObj !== null && !(holdObj instanceof Hold)) {
    throw new TypeError("personalData's hold is a Hold");
  }
  const levelObj = opts.level ?? null;
  if (levelObj !== null && !(levelObj instanceof ClassificationLevel)) {
    throw new TypeError("personalData's level is a ClassificationLevel");
  }
  if (opts.anon !== undefined && typeof opts.anon !== "string") {
    throw new TypeError("personalData's anon is a string");
  }
  const facts = readRegimeFacts(opts, "category");
  const nativeHandle = native.personalCategory(
    name,
    rawActs.map((a) => handleOf(a, "an Activity")),
    retainArg,
    eraseArg,
    opts.label ?? null,
    sourceChoice,
    sourceThirdParty,
    holdObj ? handleOf(holdObj, "a Hold") : null,
    levelObj ? handleOf(levelObj, "a ClassificationLevel") : null,
    opts.anon ?? null,
    facts,
  );
  /**
   * @param {unknown} kindOrColumn
   * @param {unknown} [colOptions]
   */
  const made = (kindOrColumn, colOptions = {}) => {
    if (typeof colOptions !== "object" || colOptions === null || Array.isArray(colOptions)) {
      throw new TypeError("a column's options are an object");
    }
    const extra = /** @type {Record<string, unknown>} */ (colOptions);
    if (extra.personal !== undefined && extra.personal !== made) {
      throw new ConstructionError("a personal category call already sets personal");
    }
    if (kindOrColumn instanceof Column) {
      return cloneColumn(kindOrColumn, { ...extra, personal: made });
    }
    return column(kindOrColumn, { ...extra, personal: made });
  };
  Object.setPrototypeOf(made, PersonalCategory.prototype);
  Object.defineProperty(made, "name", { value: name, enumerable: true, writable: false, configurable: false });
  handles.set(made, nativeHandle);
  personalMeta.set(made, {
    name,
    label: /** @type {string} */ (opts.label ?? name),
    activities: Object.freeze([...rawActs]),
    retain: /** @type {string | RetainFor} */ (opts.retain),
    erase: /** @type {string | ReplaceValue} */ (opts.erase),
    level: levelObj,
    hold: holdObj,
  });
  return Object.freeze(made);
}

/** A classified-data category (relating to no subject) declared by {@link classifiedData}; callable as `ApiToken("text", options?)`. */
export class ClassifiedCategory {
  /** @param {symbol} token */
  constructor(token) {
    if (token !== MADE || new.target === ClassifiedCategory) {
      throw new TypeError("a ClassifiedCategory is made by classifiedData(name, options)");
    }
  }

  get name() {
    return /** @type {{ name: string }} */ (classifiedMeta.get(this)).name;
  }

  get label() {
    return /** @type {{ label: string }} */ (classifiedMeta.get(this)).label;
  }

  get retain() {
    return /** @type {{ retain: string | RetainFor }} */ (classifiedMeta.get(this)).retain;
  }

  get erase() {
    return /** @type {{ erase: string | ReplaceValue }} */ (classifiedMeta.get(this)).erase;
  }

  get level() {
    return /** @type {{ level: ClassificationLevel | null }} */ (classifiedMeta.get(this)).level;
  }
}

const CLASSIFIED_OPTIONS = new Set(["retain", "erase", "level", "label", "anon"]);

/**
 * Declare a classified-data category (relating to no subject):
 * `classifiedData(name, { retain: "untilDeleted", erase: "null", level?, label?, anon? })`.
 *
 * @param {unknown} name
 * @param {unknown} options
 */
export function classifiedData(name, options) {
  if (typeof name !== "string") throw new TypeError("a classified category's name is a string");
  const opts = checkOptions(options, CLASSIFIED_OPTIONS, "classifiedData");
  const retainArg = opts.retain instanceof RetainFor
    ? handleOf(opts.retain, "a RetainFor")
    : opts.retain === undefined
    ? null
    : typeof opts.retain === "string"
    ? opts.retain
    : (() => {
      throw new TypeError('classifiedData\'s retain is "untilDeleted" or retainFor(..)');
    })();
  const eraseArg = opts.erase instanceof ReplaceValue
    ? handleOf(opts.erase, "a ReplaceValue")
    : opts.erase === undefined
    ? null
    : typeof opts.erase === "string"
    ? opts.erase
    : (() => {
      throw new TypeError('classifiedData\'s erase is "null", "pseudonymise", "deleteRow" or replace(..)');
    })();
  if (opts.label !== undefined && typeof opts.label !== "string") {
    throw new TypeError("classifiedData's label is a string");
  }
  const levelObj = opts.level ?? null;
  if (levelObj !== null && !(levelObj instanceof ClassificationLevel)) {
    throw new TypeError("classifiedData's level is a ClassificationLevel");
  }
  if (opts.anon !== undefined && typeof opts.anon !== "string") {
    throw new TypeError("classifiedData's anon is a string");
  }
  const nativeHandle = native.personalClassifiedCategory(
    name,
    retainArg,
    eraseArg,
    opts.label ?? null,
    levelObj ? handleOf(levelObj, "a ClassificationLevel") : null,
    opts.anon ?? null,
  );
  /**
   * @param {unknown} kindOrColumn
   * @param {unknown} [colOptions]
   */
  const made = (kindOrColumn, colOptions = {}) => {
    if (typeof colOptions !== "object" || colOptions === null || Array.isArray(colOptions)) {
      throw new TypeError("a column's options are an object");
    }
    const extra = /** @type {Record<string, unknown>} */ (colOptions);
    if (extra.classified !== undefined && extra.classified !== made) {
      throw new ConstructionError("a classified category call already sets classified");
    }
    if (kindOrColumn instanceof Column) {
      return cloneColumn(kindOrColumn, { ...extra, classified: made });
    }
    return column(kindOrColumn, { ...extra, classified: made });
  };
  Object.setPrototypeOf(made, ClassifiedCategory.prototype);
  Object.defineProperty(made, "name", { value: name, enumerable: true, writable: false, configurable: false });
  handles.set(made, nativeHandle);
  classifiedMeta.set(made, {
    name,
    label: /** @type {string} */ (opts.label ?? name),
    retain: /** @type {string | RetainFor} */ (opts.retain),
    erase: /** @type {string | ReplaceValue} */ (opts.erase),
    level: levelObj,
  });
  return Object.freeze(made);
}
