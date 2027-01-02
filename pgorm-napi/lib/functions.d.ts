// [spec:pgorm:req:db-fn.bindings]

import type { Compiled, OperationOptions, Queryable, ReadOnlyQueryable } from "./index.d.ts";
import type { Scope, ScopeContext } from "./scopes.d.ts";

export type DbFunctionAccess = "reads" | "writes";
export type DbFunctionReturns = "void" | "scalar" | "opt_scalar" | "row" | "opt_row" | "rows";

export interface DbParamSpec {
  readonly name: string;
  readonly cast?: string | null;
  readonly scope?: Scope<any> | string | null;
  readonly optional?: boolean;
  readonly redacted?: boolean;
}

export interface DbFunctionSpec {
  readonly name: string;
  readonly schema?: string | null;
  readonly params?: readonly DbParamSpec[];
  readonly access?: DbFunctionAccess;
  readonly returns?: DbFunctionReturns;
}

export declare class DbFunctionCall<R = unknown> {
  private constructor();
  readonly statement: unknown;
  readonly access: DbFunctionAccess;
  readonly returns: DbFunctionReturns;
  inspect(): Compiled;
  run(db: ReadOnlyQueryable | Queryable, options?: OperationOptions): Promise<R>;
}

export declare class DbFunction<R = unknown> {
  private constructor();
  readonly name: string;
  readonly schema: string | null;
  readonly params: readonly DbParamSpec[];
  readonly access: DbFunctionAccess;
  readonly returns: DbFunctionReturns;
  readonly isScoped: boolean;
  readonly isReads: boolean;
  prepare(...args: unknown[]): DbFunctionCall<R>;
  prepareFor(cx: ScopeContext, ...args: unknown[]): DbFunctionCall<R>;
  call(db: ReadOnlyQueryable | Queryable, ...args: unknown[]): Promise<R>;
  callFor(db: ReadOnlyQueryable | Queryable, cx: ScopeContext, ...args: unknown[]): Promise<R>;
}

export declare function dbFunction<R = unknown>(spec: DbFunctionSpec): DbFunction<R>;
