//! Declared models generated from DDL: pgorm-codegen's TypeScript writer,
//! the one reader and model the Rust entities are generated from, behind
//! the `modelsFromSql` that `lib/codegen.js` wraps.

use neon::prelude::*;
use pgorm_codegen::{
    FunctionWriterContext, ModelWriterOptions, TableIdent, UnkindedDisjoint,
    typescript_functions_from_sql, typescript_models_from_sql,
};

use crate::errors::{Failure, throw};

pub(crate) fn export(cx: &mut ModuleContext) -> NeonResult<()> {
    cx.export_function("modelsFromSql", models_from_sql)?;
    cx.export_function("functionsFromSql", functions_from_sql)
}

/// A table as `lib/codegen.js` passes it: `[schema, name]`, the schema
/// `null` where it names none.
fn table<'cx>(
    cx: &mut FunctionContext<'cx>,
    value: Handle<'cx, JsValue>,
) -> NeonResult<TableIdent> {
    let pair = value.downcast_or_throw::<JsArray, _>(cx)?;
    let schema = pair.get_value(cx, 0)?;
    let schema = match schema.downcast::<JsString, _>(cx) {
        Ok(schema) => Some(schema.value(cx)),
        Err(_) => None,
    };
    let name = pair.get::<JsString, _, _>(cx, 1)?.value(cx);
    Ok(TableIdent {
        table: name,
        schema,
    })
}

/// `modelsFromSql(ddl, schemaName, unkindedDisjoint)`: the module
/// pgorm-codegen's TypeScript writer writes for `ddl`, each unkinded set
/// `[base, kinds, unit]`; a refusal is a `ConstructionError` with
/// pgorm-codegen's message.
// [spec:pgorm:req:bindings.models-from-sql]
fn models_from_sql(mut cx: FunctionContext) -> JsResult<JsValue> {
    let ddl = cx.argument::<JsString>(0)?.value(&mut cx);
    let schema = cx.argument::<JsValue>(1)?;
    let schema_name = match schema.downcast::<JsString, _>(&mut cx) {
        Ok(schema) => Some(schema.value(&mut cx)),
        Err(_) => None,
    };
    let sets = cx.argument::<JsArray>(2)?.to_vec(&mut cx)?;
    let mut unkinded_disjoint = Vec::with_capacity(sets.len());
    for set in sets {
        let set = set.downcast_or_throw::<JsArray, _>(&mut cx)?;
        let base = set.get_value(&mut cx, 0)?;
        let base = table(&mut cx, base)?;
        let mut kinds = Vec::new();
        for kind in set.get::<JsArray, _, _>(&mut cx, 1)?.to_vec(&mut cx)? {
            kinds.push(table(&mut cx, kind)?);
        }
        let unit = set.get_value(&mut cx, 2)?;
        let unit = match unit.downcast::<JsString, _>(&mut cx) {
            Ok(unit) => Some(unit.value(&mut cx)),
            Err(_) => None,
        };
        unkinded_disjoint.push(UnkindedDisjoint { base, kinds, unit });
    }
    let options = ModelWriterOptions {
        schema_name,
        unkinded_disjoint,
    };
    match typescript_models_from_sql(&ddl, options) {
        Ok(output) => {
            let source: String = output.files.into_iter().map(|file| file.content).collect();
            Ok(cx.string(source).upcast())
        }
        Err(error) => throw(&mut cx, Failure::Construction(error.to_string())),
    }
}

/// `functionsFromSql(ddl, readOnlyFunctions, paramScopes, paramNameScopes, redactedParams, redactedParamNames)`:
/// TypeScript `dbFunction(...)` descriptors emitted from PostgreSQL `CREATE FUNCTION` DDL.
// [spec:pgorm:req:db-fn.bindings]
fn functions_from_sql(mut cx: FunctionContext) -> JsResult<JsValue> {
    let ddl = cx.argument::<JsString>(0)?.value(&mut cx);
    let mut ctx = FunctionWriterContext::new();
    for item in cx.argument::<JsArray>(1)?.to_vec(&mut cx)? {
        ctx.read_only_functions.insert(
            item.downcast_or_throw::<JsString, _>(&mut cx)?
                .value(&mut cx),
        );
    }
    for entry in cx.argument::<JsArray>(2)?.to_vec(&mut cx)? {
        let triple = entry.downcast_or_throw::<JsArray, _>(&mut cx)?;
        let func = triple.get::<JsString, _, _>(&mut cx, 0)?.value(&mut cx);
        let param = triple.get::<JsString, _, _>(&mut cx, 1)?.value(&mut cx);
        let scope = triple.get::<JsString, _, _>(&mut cx, 2)?.value(&mut cx);
        ctx.param_scopes.insert((func, param), scope);
    }
    for entry in cx.argument::<JsArray>(3)?.to_vec(&mut cx)? {
        let pair = entry.downcast_or_throw::<JsArray, _>(&mut cx)?;
        let param = pair.get::<JsString, _, _>(&mut cx, 0)?.value(&mut cx);
        let scope = pair.get::<JsString, _, _>(&mut cx, 1)?.value(&mut cx);
        ctx.param_name_scopes.insert(param, scope);
    }
    for entry in cx.argument::<JsArray>(4)?.to_vec(&mut cx)? {
        let pair = entry.downcast_or_throw::<JsArray, _>(&mut cx)?;
        let func = pair.get::<JsString, _, _>(&mut cx, 0)?.value(&mut cx);
        let param = pair.get::<JsString, _, _>(&mut cx, 1)?.value(&mut cx);
        ctx.redacted_params.insert((func, param));
    }
    for item in cx.argument::<JsArray>(5)?.to_vec(&mut cx)? {
        ctx.redacted_param_names.insert(
            item.downcast_or_throw::<JsString, _>(&mut cx)?
                .value(&mut cx),
        );
    }
    match typescript_functions_from_sql(&ddl, &ctx) {
        Ok(output) => {
            let source: String = output.files.into_iter().map(|file| file.content).collect();
            Ok(cx.string(source).upcast())
        }
        Err(error) => throw(&mut cx, Failure::Construction(error.to_string())),
    }
}
