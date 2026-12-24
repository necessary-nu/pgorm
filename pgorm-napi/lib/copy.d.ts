/**
 * COPY: `COPY … FROM STDIN` and `COPY … TO STDOUT`, built over pgorm-query's
 * statements and run by `copyIn` and `copyOut` on a pool, a connection or a
 * transaction.
 *
 * A COPY's format is named as it is made, and is the statement's type
 * parameter: an option its format does not take — a quote on a text COPY, a
 * header on a binary one — is no method of its type, and called anyway it is
 * refused with a `ConstructionError`, as is one its direction does not
 * take. COPY takes no bind parameters, so `inspect()` gives the statement's
 * SQL, every value in its `WHERE` or its query a literal, and no values.
 *
 * @module
 */

// [spec:pgorm:req:napi.typing+1]
// [spec:pgorm:req:bindings.copy+1]
// [spec:pgorm:req:bindings.copy-rows+3]

import type { Builder, Expr, Predicate } from "./expressions.d.ts";
import type { Param, PlainValue, TypeName } from "./index.d.ts";
import type { ColumnsOf, FieldInput, Model, RowOf } from "./models.d.ts";
import type { Merge } from "./merge.d.ts";
import type { TableRef } from "./schema.d.ts";
import type { Select } from "./select.d.ts";
import type { Delete, Insert, Update } from "./writes.d.ts";

/** COPY's three bidirectional data formats: PostgreSQL's own lines of text, CSV, and its binary tuple format. */
export type CopyFormat = "text" | "csv" | "binary";

/** COPY TO's data formats: the three bidirectional formats plus PostgreSQL 19's JSON output format. */
export type CopyToFormat = CopyFormat | "json";

/** The formats that are lines of delimited text, and take a delimiter, a NULL string, a header and an encoding. */
export type CopyDelimitedFormat = "text" | "csv";

/** The COPY TO formats that take a character `ENCODING`. */
export type CopyEncodedFormat = CopyDelimitedFormat | "json";

/**
 * `ON_ERROR ignore`'s options: `rejectLimit`, a whole number from 1, fails the
 * COPY once more rows than it have been skipped; `logVerbosity` is how much
 * the server reports about them.
 */
export interface CopyIgnoreOptions {
  readonly rejectLimit?: number | bigint;
  readonly logVerbosity?: "verbose" | "silent";
}

/**
 * `ON_ERROR set_null`'s options: `logVerbosity` is how much the server
 * reports about fields set to NULL.
 */
export interface CopySetNullOptions {
  readonly logVerbosity?: "verbose" | "silent";
}

/**
 * What a COPY TO reads: a table, or the rows of a `Select`, or of an INSERT,
 * UPDATE, DELETE or MERGE through its RETURNING list. A write without one is
 * refused with a `ConstructionError` when the COPY is built.
 */
export type CopyToSource = TableRef | Select | Insert | Update | Delete | Merge;

/**
 * A `COPY table [(columns)] FROM STDIN`, run by `copyIn`; every method
 * returns a new statement.
 */
export declare class CopyFrom<F extends CopyFormat = CopyFormat> extends Builder {
  private constructor();
  readonly format: F;
  /**
   * The columns each row supplies, in order, added to those named before; a column left out takes its default.
   * A generated column takes no data: a list naming one is refused when the COPY starts, closing its connection.
   * With no list, the generated columns are left out.
   */
  columns(columns: readonly string[]): CopyFrom<F>;
  /** `FREEZE`: write the rows already frozen; the server refuses it unless the table was made or truncated in this transaction. */
  freeze(): CopyFrom<F>;
  /** Only the rows `predicate` holds for, ANDed to a condition already there. */
  where(predicate: Predicate): CopyFrom<F>;
  /** `DELIMITER`, a one-character string: tab in text and comma in CSV by default. */
  delimiter(this: CopyFrom<CopyDelimitedFormat>, delimiter: string): CopyFrom<F>;
  /** `NULL`: the field that reads as SQL NULL. */
  nullString(this: CopyFrom<CopyDelimitedFormat>, text: string): CopyFrom<F>;
  /** `DEFAULT`: the field that reads as the column's default. */
  defaultString(this: CopyFrom<CopyDelimitedFormat>, text: string): CopyFrom<F>;
  /** `HEADER true`: the first line is a header, and is skipped. */
  header(this: CopyFrom<CopyDelimitedFormat>): CopyFrom<F>;
  /** `HEADER match`: the first line is a header naming the columns in order, or the COPY fails. */
  headerMatch(this: CopyFrom<CopyDelimitedFormat>): CopyFrom<F>;
  /** `HEADER n`: the first `lines` lines are headers, and are skipped. */
  headerLines(this: CopyFrom<CopyDelimitedFormat>, lines: number | bigint): CopyFrom<F>;
  /** `ENCODING`: the data's encoding, by the server's name for it, when it is not the client's. */
  encoding(this: CopyFrom<CopyDelimitedFormat>, encoding: string): CopyFrom<F>;
  /** `ON_ERROR ignore`: skip a row whose field does not convert rather than fail the COPY. */
  onErrorIgnore(this: CopyFrom<CopyDelimitedFormat>, options?: CopyIgnoreOptions): CopyFrom<F>;
  /** `ON_ERROR set_null`: set a field that does not convert to NULL rather than fail the COPY. */
  onErrorSetNull(this: CopyFrom<CopyDelimitedFormat>, options?: CopySetNullOptions): CopyFrom<F>;
  /** `QUOTE`, a one-character string, `"` by default. */
  quote(this: CopyFrom<"csv">, quote: string): CopyFrom<F>;
  /** `ESCAPE`, a one-character string, the quote by default. */
  escape(this: CopyFrom<"csv">, escape: string): CopyFrom<F>;
  /** `FORCE_NOT_NULL`: these columns' fields never read as NULL; an empty list forces none. */
  forceNotNull(this: CopyFrom<"csv">, columns: readonly string[]): CopyFrom<F>;
  forceNotNullAll(this: CopyFrom<"csv">): CopyFrom<F>;
  /** `FORCE_NULL`: these columns' fields matching the NULL string read as NULL even quoted; an empty list forces none. */
  forceNull(this: CopyFrom<"csv">, columns: readonly string[]): CopyFrom<F>;
  forceNullAll(this: CopyFrom<"csv">): CopyFrom<F>;
}

/**
 * A `COPY { table | (query) } TO STDOUT`, run by `copyOut`; every method
 * returns a new statement. It has no column list: a subset of a table's
 * columns is a `Select` of them.
 */
export declare class CopyTo<F extends CopyToFormat = CopyToFormat> extends Builder {
  private constructor();
  readonly format: F;
  /** `DELIMITER`, a one-character string: tab in text and comma in CSV by default. */
  delimiter(this: CopyTo<CopyDelimitedFormat>, delimiter: string): CopyTo<F>;
  /** `NULL`: the field written for SQL NULL. */
  nullString(this: CopyTo<CopyDelimitedFormat>, text: string): CopyTo<F>;
  /** `HEADER true`: write the column names as the first line. */
  header(this: CopyTo<CopyDelimitedFormat>): CopyTo<F>;
  /** `ENCODING`: the encoding to write in, by the server's name for it. */
  encoding(this: CopyTo<CopyEncodedFormat>, encoding: string): CopyTo<F>;
  /** `QUOTE`, a one-character string, `"` by default. */
  quote(this: CopyTo<"csv">, quote: string): CopyTo<F>;
  /** `ESCAPE`, a one-character string, the quote by default. */
  escape(this: CopyTo<"csv">, escape: string): CopyTo<F>;
  /** `FORCE_QUOTE`: quote every non-NULL value of these columns; an empty list forces none. */
  forceQuote(this: CopyTo<"csv">, columns: readonly string[]): CopyTo<F>;
  forceQuoteAll(this: CopyTo<"csv">): CopyTo<F>;
  /** `FORCE_ARRAY true`: wrap JSON rows in a single JSON array rather than one object per line. */
  forceArray(this: CopyTo<"json">): CopyTo<F>;
}

/** `COPY table FROM STDIN` in `format`, the table a name or a `Table` without an alias. */
export declare function copyFrom<F extends CopyFormat>(table: TableRef, format: F): CopyFrom<F>;

/** `COPY … TO STDOUT` in `format`, reading a table or a statement's rows; a write needs a RETURNING list. */
export declare function copyTo<F extends CopyToFormat>(source: CopyToSource, format: F): CopyTo<F>;

/**
 * What `copyIn` writes: the bytes of the rows in the statement's format,
 * split anywhere — a `Uint8Array`, or an iterable or async iterable of them,
 * a web `ReadableStream<Uint8Array>` or a Node.js stream of buffers among
 * them. A string is refused with a `TypeError`.
 */
export type CopySource = Uint8Array | Iterable<Uint8Array> | AsyncIterable<Uint8Array>;

/**
 * A COPY TO's data as an async iterator of `Uint8Array` chunks, one per pull,
 * so the server is held back while nothing asks. The chunks are pieces of one
 * byte stream in the statement's format, none promised to end at a row. It
 * holds what the COPY runs on until its end, which frees it, or until
 * `close()`, `return()` — a `for await` loop leaving early — or a failed
 * pull, which discard the connection if data remained. A second pull while
 * one is pending is a `LifecycleError`.
 */
export declare class CopyOutStream implements AsyncIterableIterator<Uint8Array>, AsyncDisposable {
  private constructor();
  readonly closed: boolean;
  next(): Promise<IteratorResult<Uint8Array, undefined>>;
  return(): Promise<IteratorResult<Uint8Array, undefined>>;
  close(): Promise<void>;
  [Symbol.asyncIterator](): AsyncIterableIterator<Uint8Array>;
  [Symbol.asyncDispose](): Promise<void>;
}

// [spec:pgorm:req:bindings.copy-rows.typed]
/**
 * One value of a row `copyInRows` writes: a parameter, or any value a row
 * `copyOutRows` read holds, a range, a multirange, an empty array and a
 * vector's `Float32Array` among them, which is read as its column's type
 * where inference cannot say what it is.
 */
export type CopyValue = Param | PlainValue;

/**
 * What `copyInRows` writes: rows, each an array of its columns' values in
 * the order the server describes the statement's columns, from an iterable
 * or async iterable, a {@link CopyRowStream} included.
 */
export type CopyRows = Iterable<readonly CopyValue[]> | AsyncIterable<readonly CopyValue[]>;

/**
 * A binary COPY TO's rows as an async iterator of arrays of values, one row
 * per pull, each field decoded by its column's type as a result column of
 * that type is. `columns` names the columns each row holds. It holds what the
 * COPY runs on until its end, which frees it, or until `close()`, `return()`
 * or a failed pull — a field that does not decode among them, a
 * `DecodeError` — which discard the connection if data remained.
 */
export declare class CopyRowStream implements AsyncIterableIterator<PlainValue[]>, AsyncDisposable {
  private constructor();
  readonly columns: readonly string[];
  readonly closed: boolean;
  /**
   * The rows still to come as records of `model`, pulled from this stream:
   * each field found by its column among the COPY's, which may hold columns
   * no field reads, and held to its declaration as a model's reads hold it.
   * A field the COPY lacks, or a column of another kind, is a `DecodeError`
   * that closes the stream.
   */
  models<M extends Model<any>>(model: M): AsyncGenerator<RowOf<M>, void, undefined>;
  next(): Promise<IteratorResult<PlainValue[], undefined>>;
  return(): Promise<IteratorResult<PlainValue[], undefined>>;
  close(): Promise<void>;
  [Symbol.asyncIterator](): AsyncIterableIterator<PlainValue[]>;
  [Symbol.asyncDispose](): Promise<void>;
}

/** The options a {@link CopyColumn} a program makes takes. */
export interface CopyColumnOptions {
  /** The places a `money` column's currency is written to, which no other type takes. */
  readonly moneyPlaces?: number;
}

/**
 * One column of a COPY: its name, its type as a `TypeName` qualified by the
 * schema the server names it in — `pg_catalog` for a built-in type, whose
 * array is named `_` and its element's name — and for a `money` column the
 * places its currency is written to, `null` for any other.
 *
 * A description gives a column of any type. A program makes one of a
 * built-in type, named as `pg_type` names it (`"int4"`, `"varchar"`,
 * `"_text"`) or as its element's name followed by `[]` (`"text[]"`), or by a
 * `TypeName` in `pg_catalog`; any other type is a `ConstructionError` that
 * says to describe the COPY instead, and a `money` column needs its
 * `moneyPlaces`.
 */
export declare class CopyColumn {
  constructor(name: string, type: string | TypeName, options?: CopyColumnOptions);
  readonly name: string;
  readonly type: TypeName;
  readonly moneyPlaces: number | null;
  /** Whether `other` has the same name and type, counting `money` in the same places. */
  equals(other: CopyColumn): boolean;
}

/** A record of model `M` as a COPY's sink writes it: any of its fields, each as a write takes it but an expression. */
export type CopyRecordOf<M> = { readonly [F in keyof ColumnsOf<M>]?: Exclude<FieldInput<ColumnsOf<M>[F]>, Expr> };

/**
 * A binary `COPY … FROM STDIN` the program writes a row at a time, from
 * `copyInRows(statement)` with no rows, holding what it runs on until it
 * ends. Each row is checked against `columns`, as the server describes them:
 * one the columns refuse is a `ConstructionError` before anything of it is
 * queued, and the sink goes on taking rows. Rows are sent in the order they
 * are given, the sender held back while the connection is busy.
 */
export declare class CopyRowSink implements AsyncDisposable {
  private constructor();
  readonly columns: readonly CopyColumn[];
  readonly closed: boolean;
  /** Write one row: a value for each column in order, each read as a {@link Param} is. */
  send(row: readonly CopyValue[]): Promise<void>;
  /**
   * Write a record of `model` as one row, each of the COPY's columns from
   * the field whose column it is; a column no field of the model reads is a
   * `ConstructionError`.
   */
  sendModel<M extends Model<any>>(record: CopyRecordOf<M>, model: M): Promise<void>;
  /** Write a record keyed by column name, as a query's row is, each of the COPY's columns from its property of that name. */
  sendModel(record: { readonly [column: string]: Param }): Promise<void>;
  /** Complete the COPY, and resolve with the rows it wrote once the connection is free again. */
  finish(): Promise<number>;
  /** Abandon the COPY unless it has finished, so that nothing is written. */
  close(): Promise<void>;
  [Symbol.asyncDispose](): Promise<void>;
}

/**
 * The binary format's writing side over a COPY's columns, for a program
 * that moves the bytes itself: the `header()`, each row's `encode(row)`, read
 * and checked as a {@link CopyRowSink} reads and checks one, and the
 * `trailer()`.
 */
export declare class CopyRowEncoder {
  constructor(columns: readonly CopyColumn[]);
  readonly columns: readonly CopyColumn[];
  /** The signature, flags and extension area that come once, before the first row. */
  static header(): Uint8Array;
  /** The field count of -1 that comes once, after the last row. */
  static trailer(): Uint8Array;
  encode(row: readonly CopyValue[]): Uint8Array;
}

/**
 * The binary format's reading side over a COPY's columns: `push` takes the
 * data in chunks split anywhere, `nextRow` gives each row once all of it has
 * arrived — `null` until then, and after the trailer — each field decoded as
 * `copyOutRows` decodes it, and `finish` refuses data that ended part way
 * through a row or before the trailer. Each refusal is a `DecodeError`.
 */
export declare class CopyRowDecoder {
  constructor(columns: readonly CopyColumn[]);
  readonly columns: readonly CopyColumn[];
  push(chunk: Uint8Array): void;
  nextRow(): PlainValue[] | null;
  finish(): void;
}
