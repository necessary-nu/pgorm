/**
 * Graphs over models, keyset cursors and pages.
 *
 * @module
 */

// [spec:pgorm:req:napi.typing+1]
// [spec:pgorm:req:bindings.graphs+2]

import type { Compiled, OrderBy, Predicate } from "./expressions.d.ts";
import type { Select } from "./select.d.ts";
import type { Connection, OperationOptions, Pool, ReadOnlyQueryable, RowStream } from "./index.d.ts";
import type { ColumnOf, Columns, ColumnsOf, FieldOf, FieldOperand, Model, Related, Relation, RowOf } from "./models.d.ts";

/** What a cursor's boundary gives for each of its order fields `F` of columns `C`. */
export type KeyInputs<C extends Columns, F extends readonly FieldOf<C>[]> = {
  [I in keyof F]: Exclude<FieldOperand<C[F[I]]>, import("./expressions.d.ts").Expr>;
};

/** What one row of a graph decodes as: the root's record alone, or a tuple of every source's. */
export type GraphItem<I extends readonly unknown[]> = I extends readonly [infer Only] ? Only : I;

type Indexes<S extends readonly unknown[]> = { [K in keyof S]: K extends `${infer N extends number}` ? N : never }[number];

/** How a graph joins a relation's far end. */
export interface GraphJoinOptions {
  /** The name the joined table answers to; a second table of one name needs one. */
  readonly alias?: string;
  /**
   * The decoded source the relation starts at — 0 the root, i the i-th slot
   * — when it is not the first table of its model the graph reads. A
   * relation's `fromAlias` names any table the graph reads, a `via` hop's
   * included, instead.
   */
  readonly from?: number;
}

/**
 * A model's rows with the rows its relations reach, as pgorm's `SelectGraph`
 * reads them: `S` the decoded sources' models and `I` the records each
 * contributes. The slot kind is the join type is the decode shape:
 * `joinOne` an INNER JOIN decoded as a record, `joinMaybe` a LEFT JOIN
 * decoded as a record or `null` where it matched nothing, and `via` a LEFT
 * JOIN of a table no record reads. A present slot whose record does not
 * decode is a {@link DecodeError}, never an absent one.
 *
 * `Sliced` records whether `limit` or `offset` has cut the read to a window
 * of rows: `false` until one is called, `true` after, whatever value it was
 * given. A sliced graph has no `count`, `allGrouped`, `cursor`, `cursorOn`
 * or `paginate`, the reads that decide the row range themselves, as pgorm's
 * `Sliced` graph has none of them: calling one is a type error, and a
 * {@link ConstructionError} where the types are not checked.
 */
export declare class Graph<S extends readonly Model<any>[], I extends readonly unknown[], Sliced extends boolean = false> {
  private constructor();
  /** Whether `limit` or `offset` has sliced it, for the type checker alone. */
  private readonly sliced: Sliced;
  /** A slot that must match. */
  joinOne<T extends Model<any>>(
    relation: Relation<any, T, any>,
    options?: GraphJoinOptions,
  ): Graph<[...S, T], [...I, RowOf<T>], Sliced>;
  /** A slot that may be absent. */
  joinMaybe<T extends Model<any>>(
    relation: Relation<any, T, any>,
    options?: GraphJoinOptions,
  ): Graph<[...S, T], [...I, RowOf<T> | null], Sliced>;
  /**
   * A slot that may be absent, `condition` — given the two ends as the join
   * names them — ANDed into the join's ON, as pgorm's `join_maybe_filtered`
   * adds it: it narrows which rows match, and a root with none keeps its row
   * with the slot `null`.
   */
  joinMaybeFiltered<F extends Model<any>, T extends Model<any>>(
    relation: Relation<F, T, any>,
    condition: (from: F, to: T) => Predicate,
    options?: GraphJoinOptions,
  ): Graph<[...S, T], [...I, RowOf<T> | null], Sliced>;
  /** A hop no record reads: a junction table, a step of a chain. */
  via(relation: Relation<any, any, any>, options?: GraphJoinOptions): Graph<S, I, Sliced>;
  /**
   * A slot that must match along `path`: a relation, as `joinOne` joins it,
   * or a related path, its junction INNER JOINed and its far end the slot,
   * as pgorm's `related_one` folds a `Related` path in.
   */
  relatedOne<T extends Model<any>>(path: Relation<any, T, any> | Related<any, T>): Graph<[...S, T], [...I, RowOf<T>], Sliced>;
  /**
   * A slot that may be absent along `path`: a relation, as `joinMaybe` joins
   * it, or a related path, its junction a `via` hop and its far end the
   * slot, as pgorm's `related_maybe` folds a `Related` path in.
   */
  relatedMaybe<T extends Model<any>>(
    path: Relation<any, T, any> | Related<any, T>,
  ): Graph<[...S, T], [...I, RowOf<T> | null], Sliced>;
  /** A column of decoded source `source` — 0 the root, i the i-th slot — qualified as it is named. */
  col<N extends Indexes<S>, F extends FieldOf<ColumnsOf<S[N]>>>(source: N, field: F): ColumnOf<ColumnsOf<S[N]>, F>;
  where(predicate: Predicate): Graph<S, I, Sliced>;
  orderBy(...orderings: OrderBy[]): Graph<S, I, Sliced>;
  /** At most `count` rows of the join, not roots, or with `null` no limit; either way sliced. */
  limit(count: number | bigint | null): Graph<S, I, true>;
  /** The rows of the join after the first `count`, or with `null` all; either way sliced. */
  offset(count: number | bigint | null): Graph<S, I, true>;
  /** The SELECT it runs, every source projected under its prefix: `s0_` the root, `s{i}_` the i-th slot. */
  readonly statement: Select;
  /** The SQL and values it runs, or the ones `count` or `allGrouped` runs, which a sliced graph refuses. */
  inspect(terminal?: "count" | "allGrouped"): Compiled;
  /** How many rows it reads. */
  count(this: Graph<S, I, false>, db: ReadOnlyQueryable, options?: OperationOptions): Promise<number>;
  all(db: ReadOnlyQueryable, options?: OperationOptions): Promise<GraphItem<I>[]>;
  one(db: ReadOnlyQueryable, options?: OperationOptions): Promise<GraphItem<I>>;
  optional(db: ReadOnlyQueryable, options?: OperationOptions): Promise<GraphItem<I> | null>;
  stream(db: ReadOnlyQueryable, options?: OperationOptions): RowStream<GraphItem<I>>;
  /**
   * Each root with the records its one slot holds for it, the root's
   * primary key ordered behind the graph's ordering and the rows grouped by
   * the decoded root's key.
   */
  allGrouped(
    this: Graph<S, I, false>,
    db: ReadOnlyQueryable,
    options?: OperationOptions,
  ): Promise<I extends readonly [infer R, infer T] ? [R, Exclude<T, null>[]][] : never>;
  /**
   * A keyset cursor ordered by `fields` of the root, the root's primary key
   * and each slot's following as tiebreaks.
   */
  cursor<const F extends readonly [FieldOf<ColumnsOf<S[0]>>, ...FieldOf<ColumnsOf<S[0]>>[]]>(
    this: Graph<S, I, false>,
    ...fields: F
  ): Cursor<GraphItem<I>, KeyInputs<ColumnsOf<S[0]>, F>>;
  /**
   * A keyset cursor ordered by `fields` of slot `source`, the first slot
   * `1`, as pgorm's `cursor_by_on` orders: the slot's primary key, then the
   * root's, then every other slot's are its tiebreaks.
   */
  cursorOn<
    N extends Exclude<Indexes<S>, 0>,
    const F extends readonly [FieldOf<ColumnsOf<S[N]>>, ...FieldOf<ColumnsOf<S[N]>>[]],
  >(this: Graph<S, I, false>, source: N, ...fields: F): Cursor<GraphItem<I>, KeyInputs<ColumnsOf<S[N]>, F>>;
  /** Pages of `pageSize` rows, a boundary falling between rows rather than roots. */
  paginate(this: Graph<S, I, false>, pageSize: number): Paginator<GraphItem<I>>;
}

/**
 * A keyset cursor over a model query's or a graph's rows `R`, its order
 * fields' boundary values `K`. Every method returns a new cursor.
 */
export declare class Cursor<
  R,
  K extends readonly unknown[] = readonly unknown[],
  DB extends ReadOnlyQueryable = ReadOnlyQueryable,
> {
  private constructor();
  /**
   * The cursor ordered by `field` of `model` after its key and the entries
   * before it: a column of the queried model or a table it joined, `model`
   * named as the query names it. `after` and `before` still take the key
   * alone; `afterWith` and `beforeWith` take the whole ordering.
   */
  addSecondaryOrderBy<M extends Model<any>>(model: M, field: FieldOf<ColumnsOf<M>>): Cursor<R, K, DB>;
  /** Rows past the one whose order-field values these are. */
  after(...values: K): Cursor<R, K, DB>;
  /** Rows short of the one whose order-field values these are. */
  before(...values: K): Cursor<R, K, DB>;
  /**
   * Rows past the one whose whole key this is — the order fields, then each
   * tiebreak — so a page that ended inside a run of equal order values
   * resumes inside it.
   */
  afterWith(...values: readonly unknown[]): Cursor<R, K, DB>;
  beforeWith(...values: readonly unknown[]): Cursor<R, K, DB>;
  /** The first `rows` rows in the cursor's order, replacing any window. */
  first(rows: number): Cursor<R, K, DB>;
  /** The last `rows` rows in the cursor's order, read backwards and returned forwards. */
  last(rows: number): Cursor<R, K, DB>;
  asc(): Cursor<R, K, DB>;
  desc(): Cursor<R, K, DB>;
  /** The SELECT it runs: its order replacing the query's, its window and boundaries applied. */
  readonly statement: Select;
  inspect(): Compiled;
  all(db: DB, options?: OperationOptions): Promise<R[]>;
}

/**
 * Pages of a model query's or a graph's rows `R`, `pageSize` at a time,
 * numbered from 0: each a limit and offset over the query, which should be
 * ordered for its pages to be stable.
 */
export declare class Paginator<R, DB extends ReadOnlyQueryable = ReadOnlyQueryable> {
  private constructor();
  readonly pageSize: number;
  /** The SQL and values reading page `page`, or with `"count"` the ones counting its rows. */
  inspect(page: number | "count"): Compiled;
  fetchPage(db: DB, page: number, options?: OperationOptions): Promise<R[]>;
  /** How many rows the pages hold, counted as pgorm's paginator counts. */
  numItems(db: DB, options?: OperationOptions): Promise<number>;
  numPages(db: DB, options?: OperationOptions): Promise<number>;
  numItemsAndPages(db: DB, options?: OperationOptions): Promise<{ readonly items: number; readonly pages: number }>;
  /** Each page in turn from the first, ending at the first empty one. */
  pages(db: DB, options?: OperationOptions): AsyncGenerator<R[], void, undefined>;
}

// A declaration file with no `export {}` exports every declaration in it, so
// the helpers above without `export` would be the package's exports too.
export {};
