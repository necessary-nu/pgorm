// @ts-check

// pgorm from Node.js and Deno. This module loads the native addon, hands it
// the error and value classes it rejects with and builds values from, and
// makes every export an application imports through index.js.
// [spec:pgorm:def:bindings.api]
// [spec:pgorm:req:bindings.surface+2]
// [spec:pgorm:req:napi.naming+5]
// [spec:pgorm:def:napi.api+1]

import { loadAddon } from "./native.js";
import { installConnections } from "./operations.js";
import { makeError, registerFingerprintBuilder } from "./errors.js";
import { QueryFingerprint } from "./metrics.js";
import { TRUSTED } from "./operations.js";
import { finish, gather } from "./value-columns.js";
import { install } from "./values.js";

// Dates and times are Temporal's, which Node.js carries from version 26.
// [spec:pgorm:req:napi.runtimes+2]
if (typeof globalThis.Temporal !== "object") {
  throw new Error(
    "pgorm-napi needs a runtime with Temporal as a global: Node.js 26 or later, or a Deno that carries it",
  );
}

const native = loadAddon();

native.setErrorFactory(makeError);
registerFingerprintBuilder((hex) => new QueryFingerprint(BigInt(`0x${hex}`), TRUSTED));
install(native, gather, finish);
installConnections(native);

export { connect, Connection, Pool, Queryable, ReadOnlyQueryable, Transaction } from "./connections.js";
export { connectReadOnly, ReadOnlyConnection, ReadOnlyPool, ReadOnlyTransaction } from "./read-only.js";
/** Optional native features included in the loaded addon. */
// [spec:pgorm:req:turso.javascript+1]
export const features = Object.freeze([...native.features]);
export { HookConnection } from "./hooks.js";
export { MultiPool } from "./multi-pool.js";
export { RowStream } from "./streams.js";
export { connectListener, Listener } from "./listen.js";
export {
  BudgetPolicy,
  BudgetReport,
  QueryBudget,
} from "./budget.js";
export { BatchLoader } from "./dataloader.js";
export {
  InstrumentedPool,
  InstrumentedReadOnlyPool,
  LoggingMetrics,
  NoOpMetrics,
  QueryContext,
  QueryFingerprint,
} from "./metrics.js";
export { CopyFrom, copyFrom, CopyOutStream, CopyTo, copyTo } from "./copy.js";
export { CopyColumn, CopyRowDecoder, CopyRowEncoder } from "./copy-columns.js";
export { CopyRowStream } from "./copy-rows.js";
export { CopyRowSink } from "./copy-sink.js";
export { CaseOperand, caseOf, caseWhen, Condition, SearchedCase, SimpleCase } from "./conditions.js";
export {
  Aliased,
  all,
  any,
  array,
  bind,
  call,
  col,
  currentDate,
  currentTime,
  currentTimestamp,
  exists,
  Expr,
  func,
  literal,
  OrderBy,
  Quantified,
  scalar,
  setweight,
  showTrgm,
  similarity,
  strictWordSimilarity,
  template,
  tsHeadline,
  tuple,
  wordSimilarity,
} from "./expressions.js";
export { prql, sql } from "./raw-sql.js";
export { fromStatement, SelectorRaw } from "./raw.js";
export { Builder } from "./builder.js";
export { Every, every, Scope, scope, ScopeValue } from "./scopes.js";
export {
  Activity,
  activity,
  Classification,
  classification,
  ClassificationLevel,
  ClassifiedCategory,
  classifiedData,
  Hold,
  hold,
  PersonalCategory,
  personalData,
  Recipient,
  recipient,
  replace,
  ReplaceValue,
  retainFor,
  RetainFor,
  Subject,
  subject,
  SubjectValue,
} from "./personal-declarations.js";
export { allOf, anyOf, Disclosure, disclosure, SubjectLink, via } from "./personal-links.js";
export { Customer, customer, PseudonymKey, pseudonymKey } from "./personal-masking.js";
export * as personal from "./personal.js";
export { app, ccpa, gdpr, ukGdpr } from "./personal-regimes.js";
export { LikeExpr, likeExpr } from "./predicates.js";
export { FromItem, Select, select, Table, With } from "./select.js";
export { GroupingElement } from "./grouping.js";
export { TableFunction, tableFunction } from "./table-function.js";
export { Delete, deleteFrom, Insert, insert, ReturningRow, Update, update } from "./writes.js";
export { Conflict, ConflictSelect, ConflictTarget, ConflictUpdate } from "./conflicts.js";
export { Merge, merge, MergeAction, MergeInsert, MergeUpdate, PendingMerge } from "./merge.js";
export { DataType } from "./data-type.js";
export {
  formatJson,
  isJson,
  isNotJson,
  jsonArray,
  jsonArrayagg,
  jsonArrayQuery,
  JsonDefault,
  jsonDefault,
  jsonExists,
  JsonInput,
  jsonObject,
  jsonObjectagg,
  jsonParse,
  jsonQuery,
  jsonScalar,
  jsonSerialize,
  jsonValue,
} from "./json.js";
export { jsonTable, JsonTableColumn } from "./json-table.js";
export {
  ExtendedWindow,
  Frame,
  FrameCurrentRowStart,
  FrameFollowingStart,
  FramePrecedingStart,
  FrameType,
  Window,
  Windowed,
  WindowFunction,
  windowFunction,
} from "./windows.js";
export { Column, column, ModelColumn } from "./model-columns.js";
export { immutable, key, nullable, numeric, redacted, retainFrom, scoped, varchar } from "./model-helpers.js";
export { Model, model } from "./models.js";
export { ModelQuery } from "./model-queries.js";
export {
  FromExpr,
  fromExpr,
  ModelProjection,
  ModelSelector,
  PartialModel,
  partialModel,
  Skip,
  skip,
} from "./model-projections.js";
export { ModelRows } from "./model-rows.js";
export { ModelDelete, ModelInsert, ModelInsertMany, ModelUpdate } from "./model-writes.js";
export { ModelTryInsert, ModelTryInsertMany, ModelTryRow, ModelTryRows } from "./model-try-inserts.js";
export { Linked, Related, Relation } from "./relations.js";
export { ModelActive } from "./model-active.js";
export { Graph } from "./graphs.js";
export { Cursor, Paginator } from "./cursors.js";
export { createDisjoint, disjoint, Disjoint, DisjointEntity, disjointEntities, disjointEntity } from "./disjoint.js";
export {
  addDisjointKind,
  addDisjointKindRecreating,
  addDisjointKindTable,
  removeDisjointKind,
  removeDisjointKindTable,
} from "./disjoint-schema.js";
export { MigrationFile, migrationFile, migrationFiles } from "./migration-file.js";
export { Migrations, migrations, SqlMigration, sqlMigration } from "./migrations.js";
export { functionsFromSql, modelsFromSql } from "./codegen.js";
export { DbFunction, DbFunctionCall, dbFunction } from "./functions.js";
export { createOneOf, OneOf, oneOf, OneOfEntity, oneOfEntities, oneOfEntity } from "./one-of.js";
export { DisjointCursor, DisjointPaginator, DisjointQuery, DisjointWrite } from "./disjoint-query.js";
export { ActiveModel, entities, Entity, entity } from "./entities.js";
export { EntitySchema, fromEntity, fromModel } from "./entity-schema.js";
export { EntityColumn, EntityQuery } from "./entity-queries.js";
export { EntityCursor, EntityPaginator, EntityRelation, EntitySelection } from "./entity-reads.js";
export { EntityInsert, EntityInsertMany } from "./entity-inserts.js";
export { EntityTryInsert, EntityTryInsertMany } from "./entity-try-inserts.js";
export { EntityUpdate, EntityUpdateMany } from "./entity-versions.js";
export { EntityGraph, EntityGraphCursor, EntityGraphQuery, graph, graphs } from "./entity-graphs.js";
export {
  ColumnDef,
  commentOnColumn,
  commentOnTable,
  createTable,
  CreateTable,
  DDL,
  dropTable,
  renameColumn,
  renameConstraint,
  renameTable,
  truncateTable,
} from "./schema.js";
export { AlterTable, alterTable, PendingAlterTable } from "./schema-alter.js";
export {
  AlterComposite,
  alterType,
  createType,
  CreateType,
  dropType,
  PendingAlterType,
  RenameAttribute,
} from "./schema-types.js";
export {
  alterDomain,
  createDomain,
  CreateDomain,
  domainValue,
  dropDomain,
  PendingAlterDomain,
} from "./schema-domains.js";
export {
  AlterSequence,
  alterSequence,
  createExtension,
  createIndex,
  CreateIndex,
  createSchema,
  createSequence,
  CreateSequence,
  dropExtension,
  dropIndex,
  dropSchema,
  dropSequence,
  PendingAlterSequence,
  renameSchema,
  renameSequence,
} from "./schema-objects.js";
export {
  CreateMaterializedView,
  createMaterializedView,
  CreateRecursiveView,
  createRecursiveView,
  CreateTableAs,
  createTableAs,
  CreateView,
  createView,
  dropMaterializedView,
  dropView,
  refreshMaterializedView,
} from "./schema-views.js";
export * as pipeline from "./pipeline.js";
export {
  CheckViolationError,
  ConnectionError,
  ConstructionError,
  DatabaseError,
  DecodeError,
  ExclusionViolationError,
  ForeignKeyViolationError,
  InternalError,
  LifecycleError,
  NotNullViolationError,
  PgormError,
  QueryBudgetError,
  TimeoutError,
  UniqueViolationError,
} from "./errors.js";
export {
  CreatedMultirange,
  CreatedRange,
  Decimal,
  dec,
  Interval,
  Multirange,
  Range,
  Redacted,
  TypeName,
  Uuid,
  Value,
} from "./values.js";

/** @type {string} */
export const version = native.version;

/** @type {string} */
export const STATEMENT_CACHE_CHANNEL = native.statementCacheChannel;
