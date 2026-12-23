// @ts-check

// Reads the addon builds, run on whichever database a caller passes: a
// built statement's rows as the addon gives them, a registered entity's job,
// and a stream of rows the addon decodes itself.

import { assertReadStatement, statementArgs } from "./builder.js";
import {
  Connection,
  connectionHandle,
  lentStream,
  Pool,
  Transaction,
  transactionHandle,
} from "./connections.js";
import { Queryable, ReadOnlyQueryable } from "./queryable.js";
import {
  ReadOnlyConnection,
  readOnlyConnectionHandle,
  ReadOnlyPool,
  ReadOnlyTransaction,
  readOnlyTransactionHandle,
} from "./read-only.js";
import { abortable, JOB, LATE, native, queryOptions, RUN, TRUSTED } from "./operations.js";
import { RowStream } from "./streams.js";

/**
 * Require a writable database handle (`Pool`, `Connection`, or `Transaction`),
 * refusing read-only handles and non-database values with `TypeError` before
 * any SQL is sent.
 *
 * @param {unknown} db
 * @param {string} [message]
 * @returns {Queryable}
 */
export function requireWritable(db, message = "a write runs on a writable Pool, Connection or Transaction") {
  if (!(db instanceof Queryable)) {
    if (db instanceof ReadOnlyQueryable) {
      throw new TypeError("a read-only Pool, Connection or Transaction refuses writes");
    }
    throw new TypeError(message);
  }
  return db;
}

/**
 * Run a built statement and resolve with its result as the addon gives it,
 * `[names, columns, kinds, count]` — each column an array of its values in
 * row order, each column's kind, and the row count — for a model to decode
 * against its declaration. Refuses write/locking statements on read-only
 * handles before sending SQL.
 * [spec:pgorm:req:bindings.model-records+2]
 *
 * @param {unknown} db
 * @param {"execute" | "all" | "one" | "optional"} terminal
 * @param {unknown} statement A builder's, or SQL text a raw read holds.
 * @param {unknown} options
 * @param {readonly [string, "personal" | "classified" | "redacted"][]} [masks]
 * @returns {Promise<any>}
 */
export async function runStatement(db, terminal, statement, options, masks) {
  if (!(db instanceof ReadOnlyQueryable)) {
    throw new TypeError("a model's statement runs on a Pool, a Connection or a Transaction");
  }
  if (!(db instanceof Queryable)) {
    if (terminal === "execute") {
      throw new TypeError("a read-only Pool, Connection or Transaction refuses writes");
    }
    assertReadStatement(statement);
  }
  const [handle, values, rest] = statementArgs(statement, options, undefined);
  const { signal } = queryOptions(rest);
  return await abortable(signal, (token) => db[RUN](terminal, handle, values, false, token, masks), () => db[LATE]());
}

/**
 * Run a write statement, requiring a writable handle before sending SQL.
 *
 * @param {unknown} db
 * @param {"execute" | "all" | "one" | "optional"} terminal
 * @param {unknown} statement
 * @param {unknown} options
 * @param {readonly [string, "personal" | "classified" | "redacted"][]} [masks]
 * @returns {Promise<any>}
 */
export async function runWriteStatement(db, terminal, statement, options, masks) {
  requireWritable(db);
  return await runStatement(db, terminal, statement, options, masks);
}

/**
 * The rows of `statement`, the native half of a `Select`, as a stream on a
 * pool's connection of its own, on a connection, or, where `transactions`
 * says so, in a transaction, each row read by `decoder`: a disjoint read's
 * codec, or a registered read's selector. `what` names the read in the
 * refusal of any other database.
 * [spec:pgorm:req:bindings.disjoint+2]
 * [spec:pgorm:req:bindings.streams+3]
 *
 * @param {unknown} db
 * @param {unknown} statement
 * @param {unknown} decoder
 * @param {unknown} options
 * @param {string} what
 * @param {boolean} [transactions]
 * @returns {RowStream}
 */
export function decodedStream(db, statement, decoder, options, what, transactions = false) {
  if (db instanceof Pool || db instanceof ReadOnlyPool) {
    return new RowStream(
      (token) => lentStream(db, token, (lent) => native.connectionStream(lent, statement, [], token, decoder)),
      options ?? {},
      TRUSTED,
    );
  }
  if (db instanceof Connection || db instanceof ReadOnlyConnection) {
    const handle = db instanceof Connection ? connectionHandle(db) : readOnlyConnectionHandle(db);
    return new RowStream(
      async (token) => [await native.connectionStream(handle, statement, [], token, decoder), undefined],
      options ?? {},
      TRUSTED,
    );
  }
  if (transactions && (db instanceof Transaction || db instanceof ReadOnlyTransaction)) {
    const handle = db instanceof Transaction ? transactionHandle(db) : readOnlyTransactionHandle(db);
    return new RowStream(
      async (token) => [await native.transactionStream(handle, statement, [], token, decoder), undefined],
      options ?? {},
      TRUSTED,
    );
  }
  throw new TypeError(`${what}'s rows stream from a Pool${transactions ? ", a Connection or a Transaction" : " or a Connection"}`);
}

/**
 * Run a read job — one of pgorm's own terminals, built by the addon — on a
 * pool's connection, a connection or a transaction (writable or read-only).
 * [spec:pgorm:req:bindings.entities+6]
 * [spec:pgorm:req:bindings.registered-pools]
 *
 * @param {unknown} db
 * @param {unknown} job
 * @param {unknown} options
 * @returns {Promise<any>}
 */
export async function runJob(db, job, options) {
  if (
    !(db instanceof Pool || db instanceof Connection || db instanceof Transaction ||
      db instanceof ReadOnlyPool || db instanceof ReadOnlyConnection || db instanceof ReadOnlyTransaction)
  ) {
    throw new TypeError("a registered entity runs on a Pool, a Connection or a Transaction");
  }
  const { signal } = queryOptions(options ?? {});
  return await abortable(signal, (token) => db[JOB](job, token), () => db[LATE]());
}

/**
 * Run a write job, refusing read-only handles before sending SQL.
 *
 * @param {unknown} db
 * @param {unknown} job
 * @param {unknown} options
 * @returns {Promise<any>}
 */
export async function runWriteJob(db, job, options) {
  requireWritable(db, "a registered entity write runs on a Pool, a Connection or a Transaction");
  return await runJob(db, job, options);
}
