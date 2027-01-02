// [spec:pgorm:req:db-fn.bindings]

import type { Compiled, OperationOptions, Queryable, ReadOnlyQueryable, ReadStatement, Statement } from "./index.d.ts";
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

export interface DbFunctionSpec<A extends DbFunctionAccess = DbFunctionAccess> {
  readonly name: string;
  readonly schema?: string | null;
  readonly params?: readonly DbParamSpec[];
  readonly access?: A;
  readonly returns?: DbFunctionReturns;
}

export declare class DbFunctionCall<R = unknown, A extends DbFunctionAccess = DbFunctionAccess> {
  private constructor();
  readonly statement: A extends "reads" ? ReadStatement : Statement;
  readonly access: A;
  readonly returns: DbFunctionReturns;
  inspect(): Compiled;
  run(db: A extends "reads" ? ReadOnlyQueryable : Queryable, options?: OperationOptions): Promise<R>;
}

export declare class DbFunction<R = unknown, A extends DbFunctionAccess = DbFunctionAccess> {
  private constructor();
  readonly name: string;
  readonly schema: string | null;
  readonly params: readonly DbParamSpec[];
  readonly access: A;
  readonly returns: DbFunctionReturns;
  readonly isScoped: boolean;
  readonly isReads: boolean;
  prepare(...args: unknown[]): DbFunctionCall<R, A>;
  prepareFor(cx: ScopeContext, ...args: unknown[]): DbFunctionCall<R, A>;
  call(db: A extends "reads" ? ReadOnlyQueryable : Queryable, ...args: unknown[]): Promise<R>;
  callFor(db: A extends "reads" ? ReadOnlyQueryable : Queryable, cx: ScopeContext, ...args: unknown[]): Promise<R>;
}

export declare function dbFunction<R = unknown>(
  spec: DbFunctionSpec<"reads"> & { readonly access: "reads" },
): DbFunction<R, "reads">;
export declare function dbFunction<R = unknown>(
  spec: DbFunctionSpec<"writes">,
): DbFunction<R, "writes">;
