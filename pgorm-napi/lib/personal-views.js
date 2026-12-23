// @ts-check

// Borrowed inventory views (`KeyedInventory`, `ChoiceInventory`) and shared
// inventory argument helpers.
// [spec:pgorm:req:napi.personal-data]

import { fileURLToPath } from "node:url";

import { native } from "./operations.js";
import { Activity, SubjectValue } from "./personal-declarations.js";
import { handleOf, maskSubjectReport, withToString } from "./personal-masking.js";
import { runWriteJob } from "./runs.js";
import { heldOf } from "./scopes.js";

/** Construction token shared with `personal.js`. */
export const MADE_INV = Symbol("pgorm-napi inventory");

/**
 * Normalize a directory argument (string or file URL).
 *
 * @param {unknown} directory
 */
export function dirPath(directory) {
  const path = directory instanceof URL ? fileURLToPath(directory) : directory;
  if (typeof path !== "string") throw new TypeError("expected a directory path string or URL");
  return path;
}

/**
 * Attach `toString()` returning `gap.message` on each `Gap` object.
 *
 * @param {any[]} gaps
 */
export function wrapGaps(gaps) {
  return Object.freeze(gaps.map((g) => Object.freeze(withToString(g, g.message))));
}

/**
 * Normalize an `activity` argument (Activity instance or name string).
 *
 * @param {unknown} act
 */
export function activityName(act) {
  if (act instanceof Activity) return act.name;
  if (typeof act === "string") return act;
  throw new TypeError("activity must be an Activity or activity name string");
}

/**
 * @param {unknown} subjectValue
 */
export function subjectValueHandle(subjectValue) {
  if (!(subjectValue instanceof SubjectValue)) {
    throw new TypeError("subject must be a SubjectValue made by calling a Subject, e.g. Educator(id)");
  }
  return handleOf(subjectValue, "a SubjectValue");
}

/** A personal-data inventory lent a {@link PseudonymKey}. */
export class KeyedInventory {
  /** @type {unknown} */
  #inv;
  /** @type {unknown} */
  #key;

  /**
   * @param {unknown} inv
   * @param {unknown} key
   * @param {symbol} token
   */
  constructor(inv, key, token) {
    if (token !== MADE_INV) throw new TypeError("a KeyedInventory comes from inventory.key(key)");
    this.#inv = inv;
    this.#key = key;
    Object.freeze(this);
  }

  /**
   * @param {unknown} db
   * @param {unknown} subject
   * @param {{ signal?: AbortSignal }} [options]
   */
  async erase(db, subject, options) {
    const job = native.personalInventoryEraseJob(this.#inv, null, subjectValueHandle(subject), this.#key);
    return maskSubjectReport(await runWriteJob(db, job, options));
  }

  /**
   * @param {unknown} db
   * @param {unknown} cx
   * @param {unknown} subject
   * @param {{ signal?: AbortSignal }} [options]
   */
  async eraseFor(db, cx, subject, options) {
    const job = native.personalInventoryEraseJob(this.#inv, heldOf(cx), subjectValueHandle(subject), this.#key);
    return maskSubjectReport(await runWriteJob(db, job, options));
  }

  /**
   * @param {unknown} db
   * @param {number} batch
   * @param {{ signal?: AbortSignal }} [options]
   */
  async sweep(db, batch, options) {
    const job = native.personalInventorySweepJob(this.#inv, null, batch, this.#key);
    return Object.freeze(await runWriteJob(db, job, options));
  }

  /**
   * @param {unknown} db
   * @param {unknown} cx
   * @param {number} batch
   * @param {{ signal?: AbortSignal }} [options]
   */
  async sweepFor(db, cx, batch, options) {
    const job = native.personalInventorySweepJob(this.#inv, heldOf(cx), batch, this.#key);
    return Object.freeze(await runWriteJob(db, job, options));
  }

  /**
   * @param {unknown} db
   * @param {unknown} cx
   * @param {{ signal?: AbortSignal }} [options]
   */
  async disposeScope(db, cx, options) {
    const job = native.personalInventoryDisposeScopeJob(this.#inv, heldOf(cx), this.#key);
    return Object.freeze(await runWriteJob(db, job, options));
  }
}

/** A personal-data inventory lent a choice `statement` and `by`. */
export class ChoiceInventory {
  /** @type {unknown} */
  #inv;
  /** @type {string | null} */
  #statement;
  /** @type {string | null} */
  #by;

  /**
   * @param {unknown} inv
   * @param {string | null} statement
   * @param {string | null} by
   * @param {symbol} token
   */
  constructor(inv, statement, by, token) {
    if (token !== MADE_INV) throw new TypeError("a ChoiceInventory comes from inventory.choice(statement, by)");
    this.#inv = inv;
    this.#statement = statement;
    this.#by = by;
    Object.freeze(this);
  }

  /**
   * @param {string} op
   * @param {unknown} db
   * @param {unknown} held
   * @param {unknown} subject
   * @param {string | null} activity
   * @param {{ signal?: AbortSignal }} [options]
   */
  async #run(op, db, held, subject, activity, options) {
    const job = native.personalInventoryChoiceJob(
      this.#inv,
      op,
      held,
      subjectValueHandle(subject),
      activity,
      this.#statement,
      this.#by,
    );
    return maskSubjectReport(await runWriteJob(db, job, options));
  }

  /** @param {unknown} db @param {unknown} subject @param {unknown} activity @param {{ signal?: AbortSignal }} [options] */
  optOut(db, subject, activity, options) {
    return this.#run("optOut", db, null, subject, activityName(activity), options);
  }

  /** @param {unknown} db @param {unknown} cx @param {unknown} subject @param {unknown} activity @param {{ signal?: AbortSignal }} [options] */
  optOutFor(db, cx, subject, activity, options) {
    return this.#run("optOut", db, heldOf(cx), subject, activityName(activity), options);
  }

  /** @param {unknown} db @param {unknown} subject @param {unknown} activity @param {{ signal?: AbortSignal }} [options] */
  optIn(db, subject, activity, options) {
    return this.#run("optIn", db, null, subject, activityName(activity), options);
  }

  /** @param {unknown} db @param {unknown} cx @param {unknown} subject @param {unknown} activity @param {{ signal?: AbortSignal }} [options] */
  optInFor(db, cx, subject, activity, options) {
    return this.#run("optIn", db, heldOf(cx), subject, activityName(activity), options);
  }

  /** @param {unknown} db @param {unknown} subject @param {{ signal?: AbortSignal }} [options] */
  restrict(db, subject, options) {
    return this.#run("restrict", db, null, subject, null, options);
  }

  /** @param {unknown} db @param {unknown} cx @param {unknown} subject @param {{ signal?: AbortSignal }} [options] */
  restrictFor(db, cx, subject, options) {
    return this.#run("restrict", db, heldOf(cx), subject, null, options);
  }

  /** @param {unknown} db @param {unknown} subject @param {{ signal?: AbortSignal }} [options] */
  unrestrict(db, subject, options) {
    return this.#run("unrestrict", db, null, subject, null, options);
  }

  /** @param {unknown} db @param {unknown} cx @param {unknown} subject @param {{ signal?: AbortSignal }} [options] */
  unrestrictFor(db, cx, subject, options) {
    return this.#run("unrestrict", db, heldOf(cx), subject, null, options);
  }
}
