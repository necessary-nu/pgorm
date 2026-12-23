// @ts-check

// Scopes, the dialect of Rust's `Scope`, `Every` and `ScopeContext`: the
// program's own scopes a scoped table's statements are held to, and the
// contexts a statement is built under. `scope("CompanyId")` declares one,
// named as Rust names one by its type; calling it makes a value of it, a
// context holding itself; `every(UserId)` holds every value of a scope,
// lifted on purpose; and a plain object of them is a context holding each.
// What a context holds a statement to is pgorm-bindings' to decide; this
// module reads a context into the items it decides it from.
// [spec:pgorm:req:napi.scopes]

/** Marks a construction from `scope()` or `every()`. */
const MADE = Symbol("pgorm-napi scope");

/**
 * Non-enumerable symbol carried by `Activity` instances (from
 * `personal-declarations.js`), holding their native `ActivityHandle`, so
 * `heldOf` reads activities without a circular module import.
 */
export const ACTIVITY_HANDLE = Symbol("pgorm-napi activity handle");

/**
 * Each scope's name. A scope is a function, so that calling it makes a
 * value, given `Scope.prototype` rather than built by `new Scope`, which a
 * private field would need.
 *
 * @type {WeakMap<object, string>}
 */
const names = new WeakMap();

/**
 * A scope, made by {@link scope}: callable, `CompanyId(7n)` making a value
 * of it.
 */
export class Scope {
  /** @param {symbol} token */
  constructor(token) {
    if (token !== MADE || new.target === Scope) throw new TypeError('a scope is made by scope("CompanyId")');
  }

  /** The scope's name, which a context names it by. */
  get scopeName() {
    return /** @type {string} */ (names.get(this));
  }
}

/** One value of a scope: a context holding itself. */
export class ScopeValue {
  /**
   * @param {Scope} scope
   * @param {unknown} value
   * @param {symbol} token
   */
  constructor(scope, value, token) {
    if (token !== MADE) throw new TypeError("a scope's value is made by calling its scope: CompanyId(7n)");
    /** The scope the value is of. */
    this.scope = scope;
    this.value = value;
    Object.freeze(this);
  }
}

/** Every value of a scope, lifted on purpose: made by {@link every}. */
export class Every {
  /**
   * @param {Scope} scope
   * @param {symbol} token
   */
  constructor(scope, token) {
    if (token !== MADE) throw new TypeError("every value of a scope is every(scope)");
    /** The scope every value of which this holds. */
    this.scope = scope;
    Object.freeze(this);
  }
}

/**
 * Declare the scope `name`.
 *
 * @param {unknown} name
 */
export function scope(name) {
  if (typeof name !== "string") throw new TypeError("a scope's name is a string");
  if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(name)) {
    throw new TypeError("a scope's name is a type's name, such as CompanyId");
  }
  /** @param {unknown} value */
  const made = (value) => new ScopeValue(/** @type {Scope} */ (/** @type {unknown} */ (made)), value, MADE);
  Object.setPrototypeOf(made, Scope.prototype);
  names.set(made, name);
  return Object.freeze(made);
}

/**
 * Every value of `of`, lifted on purpose: a statement under it is held to
 * no value of the scope, and an insert takes the scope's column from its
 * row, which must set it.
 *
 * @param {unknown} of
 */
export function every(of) {
  if (!(of instanceof Scope)) throw new TypeError("every takes a scope");
  return new Every(of, MADE);
}

/**
 * One item of a context, refused unless it is a scope's value or an
 * `every(..)`.
 *
 * @param {unknown} value
 * @returns {[string, unknown, boolean]}
 */
function item(value) {
  if (value instanceof ScopeValue) return [value.scope.scopeName, value.value, false];
  if (value instanceof Every) return [value.scope.scopeName, null, true];
  throw new TypeError("a context's field is a scope's value or an every(..)");
}

/**
 * Whether `value` is an `Activity` carrying a native `ActivityHandle`.
 *
 * @param {unknown} value
 * @returns {value is { name: string, [ACTIVITY_HANDLE]: unknown }}
 */
function isActivity(value) {
  return typeof value === "object" && value !== null && ACTIVITY_HANDLE in value;
}

/**
 * `cx` as the native functions read a context: what it holds of each
 * scope, any processing activities it carries, and the name a refusal names
 * it by, an object's being its fields.
 *
 * @param {unknown} cx
 * @returns {{ label: string, held: [string, unknown, boolean][], activities: unknown[] }}
 */
export function heldOf(cx) {
  if (cx instanceof ScopeValue) return { label: cx.scope.scopeName, held: [item(cx)], activities: [] };
  if (cx instanceof Every) return { label: `every(${cx.scope.scopeName})`, held: [item(cx)], activities: [] };
  if (isActivity(cx)) return { label: cx.name, held: [], activities: [cx[ACTIVITY_HANDLE]] };
  if (typeof cx === "object" && cx !== null && Object.getPrototypeOf(cx) === Object.prototype) {
    /** @type {[string, unknown, boolean][]} */
    const held = [];
    /** @type {unknown[]} */
    const activities = [];
    for (const value of Object.values(cx)) {
      if (isActivity(value)) {
        activities.push(value[ACTIVITY_HANDLE]);
      } else {
        held.push(item(value));
      }
    }
    return { label: `{ ${Object.keys(cx).join(", ")} }`, held, activities };
  }
  throw new TypeError("a context is a scope's value, an every(..), an Activity or an object of them");
}

/**
 * `cx` validated as a context, with each held scope value named in `converters`
 * converted through its converter (omitting extra scopes not declared by the
 * target, while checking duplicates on the full context).
 *
 * @param {unknown} cx
 * @param {ReadonlyMap<string, (value: unknown) => unknown>} converters
 * @returns {{ label: string, held: [string, unknown, boolean][], activities: unknown[] }}
 */
export function heldConvertedOf(cx, converters) {
  const full = heldOf(cx);
  /** @type {Set<string>} */
  const seen = new Set();
  /** @type {[string, unknown, boolean][]} */
  const converted = [];
  for (const [name, value, isEvery] of full.held) {
    if (seen.has(name)) {
      // Preserve duplicates so native Context::new reports the exact refusal.
      converted.push([name, null, true]);
      continue;
    }
    seen.add(name);
    if (isEvery) {
      converted.push([name, null, true]);
    } else {
      const convert = converters.get(name);
      if (convert !== undefined) converted.push([name, convert(value), false]);
    }
  }
  return { label: full.label, held: converted, activities: full.activities };
}
