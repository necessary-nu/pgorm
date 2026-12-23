/**
 * SELECT, the tables and other items it reads, and common table expressions.
 *
 * @module
 */

// [spec:pgorm:req:napi.typing+1]
// [spec:pgorm:req:bindings.select+4]
// [spec:pgorm:req:bindings.from-subqueries]
// [spec:pgorm:req:bindings.row-locks]
// [spec:pgorm:req:bindings.with+1]
// [spec:pgorm:req:bindings.cte-options]

import type { Aliased, Builder, Expr, OrderBy, Predicate } from "./expressions.d.ts";
import type { Merge } from "./merge.d.ts";
import type { ExtendedWindow, Window, Windowed } from "./windows.d.ts";
import type { Delete, Insert, Update } from "./writes.d.ts";
import type { ColumnType } from "./schema.d.ts";

/** A table, schema-qualified and aliased when the options say. Its names are identifiers, quoted. */
export declare class Table extends Builder {
  constructor(name: string, options?: { readonly schema?: string; readonly alias?: string });
  as(alias: string): Table;
  /** A column, qualified by the table's alias if it has one, else by its name. */
  col(name: string): Expr;
  /** Every column, `"table".*`. */
  star(): Expr;
  /**
   * The table read through `TABLESAMPLE`: each row (`"bernoulli"`) or page
   * (`"system"`) drawn with probability `percentage` out of 100, and the same
   * sample drawn again for the same `repeatable` seed over unchanged data.
   * Both are bound; a percentage outside 0 to 100 is PostgreSQL's refusal
   * (`2202H`). The item answers to the table's alias, or its name.
   */
  tablesample(method: SampleMethod, percentage: number, options?: { readonly repeatable?: number }): FromItem;
}

/** PostgreSQL's two built-in `TABLESAMPLE` methods: by row, or by page. */
export type SampleMethod = "bernoulli" | "system";

/**
 * A FROM item that is not a named table, always aliased: a subquery,
 * `JSON_TABLE`, a table function, or a sampled table.
 */
export declare class FromItem extends Builder {
  private constructor();
  col(name: string): Expr;
  star(): Expr;
}

/** A source a statement reads. */
export type Source = Table | FromItem;

export type Projection = Expr | Aliased | Windowed;

/** A `SELECT`; every method returns a new statement. `Locked` is `true` once `.lock(...)` is applied. */
export declare class Select<Locked extends boolean = boolean> extends Builder {
  private constructor();
  /** Carries `Locked` for TypeScript assignability checks between locked and unlocked `Select`s. */
  private readonly _locked?: Locked;
  /** The projection replaced by at least one item. */
  select(first: Projection, ...rest: Projection[]): Select<Locked>;
  /** One more FROM item, comma-joined. */
  from(item: Source): Select<Locked>;
  /**
   * A join on `on`. `lateral` lets a subquery read the columns of the items
   * before it.
   */
  join(
    item: Source,
    on: Predicate,
    options?: { readonly kind?: "inner" | "left" | "right" | "full"; readonly lateral?: boolean },
  ): Select<Locked>;
  crossJoin(item: Source): Select<Locked>;
  /** A predicate ANDed to the WHERE clause. */
  where(predicate: Predicate): Select<Locked>;
  /** Items added to the GROUP BY list in order: expressions and grouping elements. */
  groupBy(...items: (Expr | GroupingElement)[]): Select<Locked>;
  /**
   * `GROUP BY DISTINCT`: a grouping set the list reaches more than once —
   * `ROLLUP (a, b)` beside `ROLLUP (a)` reaches `(a)` three ways — grouped
   * once.
   */
  groupByDistinct(): Select<Locked>;
  having(predicate: Predicate): Select<Locked>;
  orderBy(...orderings: OrderBy[]): Select<Locked>;
  /**
   * LIMIT, or none with `null`: a non-negative integer within PostgreSQL's
   * `bigint`. It replaces a tie limit, and `null` removes either.
   */
  limit(count: number | bigint | null): Select<Locked>;
  /**
   * `FETCH FIRST count ROWS WITH TIES` in LIMIT's place: the first `count`
   * rows and every row tied with the last on the ORDER BY. Inspecting or
   * running the statement throws a {@link ConstructionError} when it has no
   * ORDER BY or locks SKIP LOCKED, which PostgreSQL's grammar refuses; the
   * order may be given after the limit.
   */
  limitWithTies(count: number | bigint): Select<Locked>;
  offset(count: number | bigint | null): Select<Locked>;
  distinct(): Select<Locked>;
  /** `DISTINCT ON (..)` the columns, replacing `distinct()`; an expression that is no column is a `ConstructionError`. */
  distinctOn(...columns: [Expr, ...Expr[]]): Select<Locked>;
  /**
   * `UNION`, with `other` as a parenthesised arm. A chain of set operations
   * combines in call order: each takes everything before it as its left
   * operand, so `a.union(b).intersect(c)` is `(a UNION b) INTERSECT c`, the
   * union parenthesised because PostgreSQL binds `INTERSECT` tighter. The
   * receiver's ORDER BY and limits order and bound the combined rows.
   */
  union<L extends boolean>(other: Select<L>): Select<Locked extends true ? true : L>;
  /** `UNION ALL`, combining in call order as {@link Select.union} does. */
  unionAll<L extends boolean>(other: Select<L>): Select<Locked extends true ? true : L>;
  /** `INTERSECT`, combining in call order as {@link Select.union} does. */
  intersect<L extends boolean>(other: Select<L>): Select<Locked extends true ? true : L>;
  /** `INTERSECT ALL`, combining in call order as {@link Select.union} does. */
  intersectAll<L extends boolean>(other: Select<L>): Select<Locked extends true ? true : L>;
  /** `EXCEPT`, combining in call order as {@link Select.union} does. */
  except<L extends boolean>(other: Select<L>): Select<Locked extends true ? true : L>;
  /** `EXCEPT ALL`, combining in call order as {@link Select.union} does. */
  exceptAll<L extends boolean>(other: Select<L>): Select<Locked extends true ? true : L>;
  /** Lock the rows read: `FOR UPDATE` and the weaker strengths, `OF` some items, without waiting. */
  lock(
    strength: "update" | "noKeyUpdate" | "share" | "keyShare",
    options?: { readonly of?: readonly Source[]; readonly wait?: "nowait" | "skipLocked" },
  ): Select<true>;
  /** The statement's WITH clause, replacing any it had. */
  with(clause: With): Select<Locked>;
  /**
   * An entry appended to the WINDOW clause, which `over(name)` reads: a
   * `Window`, or an `ExtendedWindow` built on an entry appended before it.
   * A clause PostgreSQL refuses is refused when the statement is inspected,
   * run or read into another.
   */
  window(name: string, window: Window | ExtendedWindow): Select<Locked>;
  /** This query as a FROM item, `(SELECT ..) AS "alias"`. */
  as(alias: string): FromItem;
}

/** `SELECT items`, or `SELECT *` when there are none. */
export declare function select(...items: Projection[]): Select<false>;

/**
 * An item of a GROUP BY list beyond a bare expression. Each stands for a list
 * of grouping sets, and the list groups by every combination of its items'.
 */
export declare class GroupingElement {
  #private;
  private constructor();
  /** One grouping set, `(a, b)`; one expression renders bare, and none `()`. */
  static set(...expressions: Expr[]): GroupingElement;
  /** The empty grouping set, `()`: the whole input as one group. */
  static empty(): GroupingElement;
  /** `ROLLUP (a, b)`: the sets `(a, b)`, `(a)` and `()`. A `tuple` item is one unit. */
  static rollup(...expressions: Expr[]): GroupingElement;
  /** `CUBE (a, b)`: every subset of the list, `()` included. */
  static cube(...expressions: Expr[]): GroupingElement;
  /** `GROUPING SETS (..)`: exactly its items' sets, an expression the set of itself; never empty. */
  static sets(first: Expr | GroupingElement, ...rest: (Expr | GroupingElement)[]): GroupingElement;
}

/**
 * A set-returning function in FROM before its alias: one call, or several
 * read side by side under `ROWS FROM (..)`, which pads the shorter ones with
 * NULLs. `alias` finishes it as the {@link FromItem} `from` and the joins take.
 */
export declare class TableFunction {
  #private;
  private constructor();
  /**
   * `ROWS FROM (f(..))`, to which `and` adds calls. Over one call it differs
   * from {@link tableFunction} only for a function returning a composite,
   * whose columns `ROWS FROM` expands.
   */
  static rowsFrom(call: Expr): TableFunction;
  /** Another call read beside the others; several calls are always `ROWS FROM`. */
  and(call: Expr): TableFunction;
  /**
   * A column of the `record` the call added last returns, `json_to_record`
   * and its kin among them: its name and type. A lone call writes its list in
   * the alias, `AS "t"("a" integer)`; beside `withOrdinality` or `columns`, or
   * among several calls, each call carries its own inside `ROWS FROM (..)`.
   */
  columnDefinition(name: string, type: ColumnType): TableFunction;
  /** `WITH ORDINALITY`: a final `bigint` column numbering the rows from 1. */
  withOrdinality(): TableFunction;
  /** The columns' names in the alias, `AS "t"("a", "b")`, the ordinal last, replacing any given before. */
  columns(...names: string[]): TableFunction;
  /** The relation under `name`, as every FROM item that is not a table is. */
  alias(name: string): FromItem;
}

/**
 * One set-returning call read as a relation, `f(..)`: a {@link call} made,
 * `generate_series` and `unnest` among them, or one returning `record` with
 * the columns `columnDefinition` gives it; any other expression is a
 * {@link ConstructionError}.
 */
export declare function tableFunction(call: Expr): TableFunction;

/** A common table expression's column names and materialization. */
export interface CteOptions {
  readonly columns?: readonly string[];
  readonly materialized?: boolean;
}

/** What a common table expression's rows come from: a query, or a write's RETURNING list. */
export type CteBody = Select | Insert | Update | Delete | Merge;

/** A WITH clause: common table expressions a statement reads by name. */
export declare class With extends Builder {
  constructor(name: string, body: CteBody, options?: CteOptions);
  /** One more common table expression, which may read the ones before it. */
  cte(name: string, body: CteBody, options?: CteOptions): With;
  /**
   * `WITH RECURSIVE`, of exactly one common table expression, whose body may
   * read itself, with SEARCH and CYCLE when given.
   */
  static recursive(
    name: string,
    body: Select,
    options?: CteOptions & {
      readonly search?: { readonly order: "breadth" | "depth"; readonly by: Expr; readonly set: string };
      readonly cycle?: { readonly by: Expr; readonly set: string; readonly using: string };
    },
  ): With;
}
