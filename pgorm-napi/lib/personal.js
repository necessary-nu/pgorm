// @ts-check

// Personal-data inventory (`personal.inventory`), routing every migration,
// verification, export, erasure, choice, restriction, disclosure, sweep,
// offboarding, and reporting call through pgorm-bindings.
// [spec:pgorm:req:napi.personal-data]

import { arg, TRUSTED } from "./builder.js";
import { Entity } from "./entities.js";
import { ConstructionError } from "./errors.js";
import { MigrationFile } from "./migration-file.js";
import { described, isModel, shapeOf } from "./model-shape.js";
import { native } from "./operations.js";
import { Hold } from "./personal-declarations.js";
import { Disclosure } from "./personal-links.js";
import {
  Customer,
  handleOf,
  maskScopeExport,
  maskSubjectReport,
  PseudonymKey,
  registerExport,
  withToString,
} from "./personal-masking.js";
import { builtinRegimeName, registerInventory } from "./personal-regimes.js";
import {
  activityName,
  ChoiceInventory,
  dirPath,
  KeyedInventory,
  MADE_INV,
  subjectValueHandle,
  wrapGaps,
} from "./personal-views.js";
import { runJob, runWriteJob } from "./runs.js";
import { heldOf, Scope } from "./scopes.js";

export { ChoiceInventory, KeyedInventory } from "./personal-views.js";

/**
 * Parse a `context` option of `personal.inventory`: a single `Scope`, an array
 * of `Scope`s, or a plain object mapping field names to `Scope`s.
 *
 * @param {unknown} ctx
 * @returns {[string, string[]] | null}
 */
function parseContext(ctx) {
  if (ctx === undefined || ctx === null) return null;
  if (ctx instanceof Scope) return [ctx.scopeName, [ctx.scopeName]];
  if (Array.isArray(ctx)) {
    if (!ctx.every((s) => s instanceof Scope)) throw new TypeError("inventory context array must contain Scopes");
    const names = ctx.map((s) => s.scopeName);
    return [`{ ${names.join(", ")} }`, names];
  }
  if (typeof ctx === "object" && Object.getPrototypeOf(ctx) === Object.prototype) {
    const entries = Object.entries(ctx);
    const scopes = entries.map(([, val]) => {
      if (!(val instanceof Scope)) throw new TypeError("inventory context fields must be Scopes");
      return val.scopeName;
    });
    return [`{ ${entries.map(([k]) => k).join(", ")} }`, scopes];
  }
  throw new TypeError("inventory context must be a Scope, an array of Scopes, or an object of Scopes");
}

/**
 * @typedef {{
 *   name: string,
 *   readFacts: (declaration: { kind: string, name: string }, facts: Record<string, unknown>) => unknown,
 *   check: (report: any) => unknown,
 * }} HostRegime
 */

/**
 * Parse the `regimes` array into native descriptors and custom JS host regimes.
 *
 * @param {unknown} list
 * @returns {{ descriptors: [string, string][], hosts: HostRegime[] }}
 */
function parseRegimes(list) {
  if (list === undefined || list === null) return { descriptors: [], hosts: [] };
  if (!Array.isArray(list)) throw new TypeError("inventory regimes must be an array");
  /** @type {[string, string][]} */
  const descriptors = [];
  /** @type {HostRegime[]} */
  const hosts = [];
  for (const item of list) {
    const builtin = builtinRegimeName(item);
    if (builtin !== null) {
      descriptors.push(["builtin", builtin]);
      continue;
    }
    if (
      typeof item === "object" && item !== null &&
      typeof /** @type {any} */ (item).name === "string" &&
      typeof /** @type {any} */ (item).readFacts === "function" &&
      typeof /** @type {any} */ (item).check === "function"
    ) {
      const host = /** @type {HostRegime} */ (item);
      descriptors.push(["host", host.name]);
      hosts.push(host);
      continue;
    }
    throw new TypeError("each regime must be a built-in regime (e.g. gdpr.regime) or { name, readFacts, check }");
  }
  return { descriptors, hosts };
}

/** A built personal-data inventory made by {@link inventory}. */
export class Inventory {
  /** @type {unknown} */
  #handle;

  /**
   * @param {unknown} nativeHandle
   * @param {symbol} token
   */
  constructor(nativeHandle, token) {
    if (token !== MADE_INV) throw new TypeError("an Inventory is made by personal.inventory(tables, options)");
    this.#handle = nativeHandle;
    const [regimes, digest] = /** @type {[string[], string]} */ (native.personalInventoryMeta(nativeHandle));
    this.regimes = Object.freeze(regimes);
    this.digest = digest;
    registerInventory(this, nativeHandle);
    Object.freeze(this);
  }

  completeness() {
    return wrapGaps(native.personalInventoryCompleteness(this.#handle));
  }

  /**
   * @param {unknown} db
   * @param {{ signal?: AbortSignal }} [options]
   */
  async verify(db, options) {
    return wrapGaps(await runJob(db, native.personalInventoryVerifyJob(this.#handle), options));
  }

  /** @param {string} name */
  migrationFile(name) {
    if (typeof name !== "string") throw new TypeError("migrationFile takes a migration name string");
    return new MigrationFile(native.personalInventoryMigrationFile(this.#handle, name), TRUSTED);
  }

  /** @param {string} name */
  anonymizerFile(name) {
    if (typeof name !== "string") throw new TypeError("anonymizerFile takes a migration name string");
    return new MigrationFile(native.personalInventoryAnonymizerFile(this.#handle, name), TRUSTED);
  }

  /** @param {string} name */
  accessRecordFile(name) {
    if (typeof name !== "string") throw new TypeError("accessRecordFile takes a migration name string");
    return new MigrationFile(native.personalInventoryAccessRecordFile(this.#handle, name), TRUSTED);
  }

  /** @param {string | URL} directory */
  checkFrozen(directory) {
    native.personalInventoryCheckFrozen(this.#handle, dirPath(directory));
  }

  /** @param {string | URL} directory */
  checkFrozenAnonymizer(directory) {
    native.personalInventoryCheckFrozenAnonymizer(this.#handle, dirPath(directory));
  }

  /** @param {string | URL} directory */
  checkFrozenAccessRecord(directory) {
    native.personalInventoryCheckFrozenAccessRecord(this.#handle, dirPath(directory));
  }

  /** @param {unknown} key */
  key(key) {
    if (!(key instanceof PseudonymKey)) throw new TypeError("key() takes a PseudonymKey made by pseudonymKey(bytes)");
    return new KeyedInventory(this.#handle, handleOf(key, "a PseudonymKey"), MADE_INV);
  }

  /**
   * @param {string | null} [statement]
   * @param {string | null} [by]
   */
  choice(statement = null, by = null) {
    if (statement !== null && typeof statement !== "string") throw new TypeError("statement must be a string or null");
    if (by !== null && typeof by !== "string") throw new TypeError("by must be a string or null");
    return new ChoiceInventory(this.#handle, statement, by, MADE_INV);
  }

  /**
   * @param {string} op
   * @param {unknown} db
   * @param {unknown} held
   * @param {unknown} subject
   * @param {string | null} activity
   * @param {{ signal?: AbortSignal }} [options]
   */
  async #runChoice(op, db, held, subject, activity, options) {
    const job = native.personalInventoryChoiceJob(
      this.#handle,
      op,
      held,
      subjectValueHandle(subject),
      activity,
      null,
      null,
    );
    return maskSubjectReport(await runWriteJob(db, job, options));
  }

  /** @param {unknown} db @param {unknown} subject @param {{ signal?: AbortSignal }} [options] */
  async export(db, subject, options) {
    const job = native.personalInventoryExportJob(this.#handle, null, subjectValueHandle(subject));
    const [exportHandle, data] = await runJob(db, job, options);
    return registerExport(data, exportHandle);
  }

  /** @param {unknown} db @param {unknown} cx @param {unknown} subject @param {{ signal?: AbortSignal }} [options] */
  async exportFor(db, cx, subject, options) {
    const job = native.personalInventoryExportJob(this.#handle, heldOf(cx), subjectValueHandle(subject));
    const [exportHandle, data] = await runJob(db, job, options);
    return registerExport(data, exportHandle);
  }

  /** @param {unknown} db @param {unknown} subject @param {{ signal?: AbortSignal }} [options] */
  async erase(db, subject, options) {
    const job = native.personalInventoryEraseJob(this.#handle, null, subjectValueHandle(subject), null);
    return maskSubjectReport(await runWriteJob(db, job, options));
  }

  /** @param {unknown} db @param {unknown} cx @param {unknown} subject @param {{ signal?: AbortSignal }} [options] */
  async eraseFor(db, cx, subject, options) {
    const job = native.personalInventoryEraseJob(this.#handle, heldOf(cx), subjectValueHandle(subject), null);
    return maskSubjectReport(await runWriteJob(db, job, options));
  }

  /** @param {unknown} db @param {number} batch @param {{ signal?: AbortSignal }} [options] */
  async sweep(db, batch, options) {
    const job = native.personalInventorySweepJob(this.#handle, null, batch, null);
    return Object.freeze(await runWriteJob(db, job, options));
  }

  /** @param {unknown} db @param {unknown} cx @param {number} batch @param {{ signal?: AbortSignal }} [options] */
  async sweepFor(db, cx, batch, options) {
    const job = native.personalInventorySweepJob(this.#handle, heldOf(cx), batch, null);
    return Object.freeze(await runWriteJob(db, job, options));
  }

  /** @param {unknown} db @param {unknown} subject @param {unknown} activity @param {{ signal?: AbortSignal }} [options] */
  optOut(db, subject, activity, options) {
    return this.#runChoice("optOut", db, null, subject, activityName(activity), options);
  }

  /** @param {unknown} db @param {unknown} cx @param {unknown} subject @param {unknown} activity @param {{ signal?: AbortSignal }} [options] */
  optOutFor(db, cx, subject, activity, options) {
    return this.#runChoice("optOut", db, heldOf(cx), subject, activityName(activity), options);
  }

  /** @param {unknown} db @param {unknown} subject @param {unknown} activity @param {{ signal?: AbortSignal }} [options] */
  optIn(db, subject, activity, options) {
    return this.#runChoice("optIn", db, null, subject, activityName(activity), options);
  }

  /** @param {unknown} db @param {unknown} cx @param {unknown} subject @param {unknown} activity @param {{ signal?: AbortSignal }} [options] */
  optInFor(db, cx, subject, activity, options) {
    return this.#runChoice("optIn", db, heldOf(cx), subject, activityName(activity), options);
  }

  /** @param {unknown} db @param {unknown} subject @param {{ signal?: AbortSignal }} [options] */
  restrict(db, subject, options) {
    return this.#runChoice("restrict", db, null, subject, null, options);
  }

  /** @param {unknown} db @param {unknown} cx @param {unknown} subject @param {{ signal?: AbortSignal }} [options] */
  restrictFor(db, cx, subject, options) {
    return this.#runChoice("restrict", db, heldOf(cx), subject, null, options);
  }

  /** @param {unknown} db @param {unknown} subject @param {{ signal?: AbortSignal }} [options] */
  unrestrict(db, subject, options) {
    return this.#runChoice("unrestrict", db, null, subject, null, options);
  }

  /** @param {unknown} db @param {unknown} cx @param {unknown} subject @param {{ signal?: AbortSignal }} [options] */
  unrestrictFor(db, cx, subject, options) {
    return this.#runChoice("unrestrict", db, heldOf(cx), subject, null, options);
  }

  /** @param {unknown} db @param {unknown} subject @param {unknown} disc @param {{ signal?: AbortSignal }} [options] */
  async disclose(db, subject, disc, options) {
    if (!(disc instanceof Disclosure)) throw new TypeError("disclose takes a Disclosure made by disclosure(..)");
    const job = native.personalInventoryDiscloseJob(
      this.#handle,
      null,
      subjectValueHandle(subject),
      handleOf(disc, "a Disclosure"),
    );
    return Object.freeze(await runWriteJob(db, job, options));
  }

  /** @param {unknown} db @param {unknown} cx @param {unknown} subject @param {unknown} disc @param {{ signal?: AbortSignal }} [options] */
  async discloseFor(db, cx, subject, disc, options) {
    if (!(disc instanceof Disclosure)) throw new TypeError("discloseFor takes a Disclosure made by disclosure(..)");
    const job = native.personalInventoryDiscloseJob(
      this.#handle,
      heldOf(cx),
      subjectValueHandle(subject),
      handleOf(disc, "a Disclosure"),
    );
    return Object.freeze(await runWriteJob(db, job, options));
  }

  /** @param {unknown} db @param {unknown} subject @param {{ signal?: AbortSignal }} [options] */
  async recipients(db, subject, options) {
    const job = native.personalInventoryRecipientsJob(this.#handle, null, subjectValueHandle(subject));
    return Object.freeze(await runJob(db, job, options));
  }

  /** @param {unknown} db @param {unknown} cx @param {unknown} subject @param {{ signal?: AbortSignal }} [options] */
  async recipientsFor(db, cx, subject, options) {
    const job = native.personalInventoryRecipientsJob(this.#handle, heldOf(cx), subjectValueHandle(subject));
    return Object.freeze(await runJob(db, job, options));
  }

  /** @param {unknown} db @param {unknown} cx @param {{ signal?: AbortSignal }} [options] */
  async exportScope(db, cx, options) {
    const job = native.personalInventoryExportScopeJob(this.#handle, heldOf(cx));
    return maskScopeExport(await runJob(db, job, options));
  }

  /** @param {unknown} db @param {unknown} cx @param {{ signal?: AbortSignal }} [options] */
  async disposeScope(db, cx, options) {
    const job = native.personalInventoryDisposeScopeJob(this.#handle, heldOf(cx), null);
    return Object.freeze(await runWriteJob(db, job, options));
  }

  /** @param {unknown} customers */
  processorReport(customers) {
    if (!Array.isArray(customers) || !customers.every((c) => c instanceof Customer)) {
      throw new TypeError("processorReport takes an array of Customers made by customer(..)");
    }
    const [data, markdown] = native.personalInventoryProcessorReport(
      this.#handle,
      customers.map((c) => handleOf(c, "a Customer")),
    );
    return Object.freeze(withToString(data, markdown));
  }

  report() {
    const [data, markdown] = native.personalInventoryReport(this.#handle);
    return Object.freeze(withToString(data, markdown));
  }
}

const INVENTORY_OPTIONS = new Set([
  "regimes",
  "context",
  "functions",
  "evidence",
  "pgcryptoSchema",
  "restrictable",
  "accessRecord",
]);
const EVIDENCE_OPTIONS = new Set(["days", "months", "years", "hold"]);

/**
 * Build a personal-data inventory over declared models and registered Rust
 * entities:
 * `personal.inventory([Customer, Invoice], { regimes: [gdpr.regime], functions: "invoker", evidence: { years: 6, hold: Accountability } })`.
 *
 * @param {unknown} tables
 * @param {unknown} [options]
 */
export function inventory(tables, options = {}) {
  if (!Array.isArray(tables)) throw new TypeError("personal.inventory takes an array of Models and registered Entities");
  if (typeof options !== "object" || options === null || Array.isArray(options)) {
    throw new TypeError("personal.inventory options must be an object");
  }
  for (const key of Object.keys(options)) {
    if (!INVENTORY_OPTIONS.has(key)) throw new TypeError(`${JSON.stringify(key)} is no inventory option`);
  }
  const opts = /** @type {Record<string, unknown>} */ (options);
  const tableInputs = tables.map((entry) => {
    if (entry instanceof Entity) return arg(entry);
    if (isModel(entry)) {
      const shape = shapeOf(entry);
      if (shape.alias !== null) {
        throw new ConstructionError("an inventory takes declared models, not aliased ones");
      }
      return [described(shape), shape.belongsTo.map((b) => b.described)];
    }
    throw new TypeError("each inventory table must be a declared Model or a registered Entity");
  });

  const { descriptors, hosts } = parseRegimes(opts.regimes);
  const context = parseContext(opts.context);

  if (opts.functions !== undefined && typeof opts.functions !== "string") {
    throw new TypeError('inventory functions must be "definer" or "invoker"');
  }
  let evDays = null;
  let evMonths = null;
  let evYears = null;
  let evHoldHandle = null;
  if (opts.evidence !== undefined && opts.evidence !== null) {
    if (typeof opts.evidence !== "object" || Array.isArray(opts.evidence)) {
      throw new TypeError("inventory evidence must be { days | months | years, hold }");
    }
    for (const k of Object.keys(opts.evidence)) {
      if (!EVIDENCE_OPTIONS.has(k)) throw new TypeError(`${JSON.stringify(k)} is no evidence option`);
    }
    const ev = /** @type {Record<string, unknown>} */ (opts.evidence);
    evDays = ev.days ?? null;
    evMonths = ev.months ?? null;
    evYears = ev.years ?? null;
    if (!(ev.hold instanceof Hold)) throw new TypeError("evidence.hold must be a Hold");
    evHoldHandle = handleOf(ev.hold, "a Hold");
  }
  if (opts.pgcryptoSchema !== undefined && typeof opts.pgcryptoSchema !== "string") {
    throw new TypeError("inventory pgcryptoSchema must be a string");
  }
  const restrictable = opts.restrictable ?? false;
  if (typeof restrictable !== "boolean") throw new TypeError("inventory restrictable must be a boolean");
  if (opts.accessRecord !== undefined && typeof opts.accessRecord !== "string") {
    throw new TypeError("inventory accessRecord must be a role name string");
  }

  /** @type {{ overrides: [string, string, string, string][], refusals: [string, string, string, string][] } | null} */
  let hostResults = null;
  if (hosts.length > 0) {
    const byName = new Map(hosts.map((h) => [h.name, h]));
    const extracted = /** @type {[string, string, string, string][]} */ (
      native.personalInventoryExtractFacts(tableInputs, evHoldHandle, [...byName.keys()])
    );
    /** @type {[string, string, string, string][]} */
    const overrides = [];
    /** @type {[string, string, string, string][]} */
    const refusals = [];
    for (const [regimeName, declKind, declName, rawJson] of extracted) {
      const host = byName.get(regimeName);
      if (!host) continue;
      let parsed;
      try {
        parsed = JSON.parse(rawJson);
      } catch (err) {
        refusals.push([regimeName, declKind, declName, `facts could not be parsed: ${err}`]);
        continue;
      }
      try {
        const normalized = host.readFacts({ kind: declKind, name: declName }, parsed);
        if (typeof normalized !== "object" || normalized === null || Array.isArray(normalized)) {
          refusals.push([
            regimeName,
            declKind,
            declName,
            `the ${declKind} \`${declName}\`'s facts under \`${regimeName}\` must be a JSON object`,
          ]);
        } else {
          overrides.push([regimeName, declKind, declName, JSON.stringify(normalized)]);
        }
      } catch (err) {
        const msg = err instanceof Error ? err.message : String(err);
        refusals.push([regimeName, declKind, declName, msg]);
      }
    }
    hostResults = { overrides, refusals };
  }

  const nativeHandle = native.personalInventoryBuild(
    tableInputs,
    descriptors,
    context,
    opts.functions ?? null,
    evDays,
    evMonths,
    evYears,
    evHoldHandle,
    opts.pgcryptoSchema ?? null,
    restrictable,
    opts.accessRecord ?? null,
    hostResults,
  );

  const built = new Inventory(nativeHandle, MADE_INV);

  if (hosts.length > 0) {
    const report = built.report();
    /** @type {string[]} */
    const checkRefusals = [];
    for (const host of hosts) {
      try {
        const res = host.check(report);
        if (Array.isArray(res) && res.length > 0) {
          for (const item of res) {
            checkRefusals.push(`under the regime \`${host.name}\`: ${item}`);
          }
        }
      } catch (err) {
        const msg = err instanceof Error ? err.message : String(err);
        checkRefusals.push(`under the regime \`${host.name}\`: ${msg}`);
      }
    }
    if (checkRefusals.length > 0) {
      throw new ConstructionError(checkRefusals.join("; "));
    }
  }

  return built;
}
