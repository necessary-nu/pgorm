//! Statement gating, derived consent, restriction, and purpose limitation for
//! declared models, backed by `pgorm_bindings::personal::ModelGate` and
//! `check_statement_sql`.
// [spec:pgorm:req:napi.personal-data]

use neon::prelude::*;
use pgorm::TableShape;
use pgorm::pgorm_query::Name;
use pgorm_bindings::personal::{ModelGate, check_statement_sql};

use super::ModelGateHandle;
use crate::{
    connect::DIALECT,
    entities::EntityHandle,
    errors::throw,
    models::shape_of_with_personal,
    scopes::context_values_at,
    statements::{self, Node, pipeline::Part as PipelinePart},
};

pub(super) const EXPORTS: &[(&str, super::NativeFn)] = &[
    ("personalModelGate", model_gate),
    ("personalGateIsGated", gate_is_gated),
    ("personalGateCheckContext", gate_check_context),
    ("personalGateCondition", gate_condition),
    ("personalGateJoinCondition", gate_join_condition),
    ("personalGatePipeline", gate_pipeline),
    ("personalGateJoinPipeline", gate_join_pipeline),
    ("personalGateCheckWholeModel", gate_check_whole_model),
    ("personalGateCheckColumns", gate_check_columns),
    ("personalGateCheckSql", gate_check_sql),
    ("entityMasks", entity_masks),
];

/// `personalModelGate(table, relations, viaTargets)` -> `ModelGateHandle | null`.
/// Each entry in `viaTargets` is `[tableDesc, relations]`.
fn model_gate(mut cx: FunctionContext) -> JsResult<JsValue> {
    let table = cx.argument::<JsValue>(0)?;
    let rels = cx.argument::<JsArray>(1)?;
    let via_arr = cx.argument::<JsArray>(2)?;
    let shape = shape_of_with_personal(&mut cx, table, Some(rels), false)?;
    let mut via_shapes: Vec<TableShape> = Vec::with_capacity(via_arr.len(&mut cx) as usize);
    for entry in via_arr.to_vec(&mut cx)? {
        let pair = entry.downcast_or_throw::<JsArray, _>(&mut cx)?;
        let vt: Handle<JsValue> = pair.get(&mut cx, 0)?;
        let vr: Handle<JsArray> = pair.get(&mut cx, 1)?;
        via_shapes.push(shape_of_with_personal(&mut cx, vt, Some(vr), false)?);
    }
    let via_refs: Vec<&TableShape> = via_shapes.iter().collect();
    match ModelGate::new(&shape, &via_refs) {
        Some(gate) => Ok(cx.boxed(ModelGateHandle(gate)).upcast()),
        None => Ok(cx.null().upcast()),
    }
}

fn gate_is_gated(mut cx: FunctionContext) -> JsResult<JsValue> {
    let gate = cx.argument::<JsBox<ModelGateHandle>>(0)?;
    Ok(cx.boolean(gate.0.is_gated()).upcast())
}

/// `personalGateCheckContext(gate, context | null)`
fn gate_check_context(mut cx: FunctionContext) -> JsResult<JsValue> {
    let gate = cx.argument::<JsBox<ModelGateHandle>>(0)?;
    let ctx = context_values_at(&mut cx, 1)?;
    match gate.0.check_context(ctx.as_ref(), DIALECT) {
        Ok(()) => Ok(cx.undefined().upcast()),
        Err(failure) => throw(&mut cx, failure),
    }
}

/// `personalGateCondition(gate, context | null, qualifier)` -> `Node::Condition | null`.
fn gate_condition(mut cx: FunctionContext) -> JsResult<JsValue> {
    let gate = cx.argument::<JsBox<ModelGateHandle>>(0)?;
    let ctx = context_values_at(&mut cx, 1)?;
    let qualifier = cx.argument::<JsString>(2)?.value(&mut cx);
    match gate
        .0
        .gate_condition(ctx.as_ref(), Name::runtime(qualifier), DIALECT)
    {
        Ok(Some(cond)) => Ok(cx.boxed(Node::Condition(cond)).upcast()),
        Ok(None) => Ok(cx.null().upcast()),
        Err(failure) => throw(&mut cx, failure),
    }
}

/// `personalGateJoinCondition(gate, context | null, qualifier)` -> `Node::Condition | null`.
fn gate_join_condition(mut cx: FunctionContext) -> JsResult<JsValue> {
    let gate = cx.argument::<JsBox<ModelGateHandle>>(0)?;
    let ctx = context_values_at(&mut cx, 1)?;
    let qualifier = cx.argument::<JsString>(2)?.value(&mut cx);
    match gate
        .0
        .join_condition(ctx.as_ref(), Name::runtime(qualifier), DIALECT)
    {
        Ok(Some(cond)) => Ok(cx.boxed(Node::Condition(cond)).upcast()),
        Ok(None) => Ok(cx.null().upcast()),
        Err(failure) => throw(&mut cx, failure),
    }
}

/// `personalGatePipeline(gate, pipelineNode, context | null, qualifier)` -> `Node::Pipeline`.
fn gate_pipeline(mut cx: FunctionContext) -> JsResult<JsValue> {
    let gate = cx.argument::<JsBox<ModelGateHandle>>(0)?;
    let node_box = cx.argument::<JsBox<Node>>(1)?;
    let pipeline = match &**node_box {
        Node::Pipeline(part) => match part.as_ref() {
            PipelinePart::Pipeline(p) => match p.clone().into_unlocked() {
                Ok(unlocked) => unlocked,
                Err(failure) => return throw(&mut cx, failure),
            },
            _ => return cx.throw_type_error("expected a Pipeline node"),
        },
        _ => return cx.throw_type_error("expected a Pipeline node"),
    };
    let ctx = context_values_at(&mut cx, 2)?;
    let qualifier = cx.argument::<JsString>(3)?.value(&mut cx);
    match gate
        .0
        .filter_pipeline(pipeline, ctx.as_ref(), &qualifier, DIALECT)
    {
        Ok(filtered) => Ok(cx.boxed(Node::from(filtered)).upcast()),
        Err(failure) => throw(&mut cx, failure),
    }
}

/// `personalGateJoinPipeline(gate, pipelineNode, kind, sourceNode, onExpr, scope | undefined, context | null, qualifier)` -> `Node::Pipeline`.
// [spec:pgorm:req:pipeline-ext.bindings]
fn gate_join_pipeline(mut cx: FunctionContext) -> JsResult<JsValue> {
    let gate = cx.argument::<JsBox<ModelGateHandle>>(0)?;
    let pipeline = statements::pipeline::pipeline_at(&mut cx, 1)?;
    let side = statements::pipeline::join_side_at(&mut cx, 2)?;
    let source = statements::pipeline::relation_at(&mut cx, 3)?.source();
    let plan = statements::pipeline::single_plan_at(&mut cx, 4, 5)?;
    let ctx = context_values_at(&mut cx, 6)?;
    let qualifier = cx.argument::<JsString>(7)?.value(&mut cx);
    match gate.0.join_pipeline(
        pipeline,
        side,
        source,
        plan,
        ctx.as_ref(),
        &qualifier,
        DIALECT,
    ) {
        Ok(joined) => Ok(cx.boxed(Node::from(joined)).upcast()),
        Err(failure) => throw(&mut cx, failure),
    }
}

/// `personalGateCheckWholeModel(gate, context | null)`
fn gate_check_whole_model(mut cx: FunctionContext) -> JsResult<JsValue> {
    let gate = cx.argument::<JsBox<ModelGateHandle>>(0)?;
    let ctx = context_values_at(&mut cx, 1)?;
    match gate.0.check_whole_model(ctx.as_ref()) {
        Ok(()) => Ok(cx.undefined().upcast()),
        Err(failure) => throw(&mut cx, failure),
    }
}

/// `personalGateCheckColumns(gate, context | null, columns)`
fn gate_check_columns(mut cx: FunctionContext) -> JsResult<JsValue> {
    let gate = cx.argument::<JsBox<ModelGateHandle>>(0)?;
    let ctx = context_values_at(&mut cx, 1)?;
    let arr = cx.argument::<JsArray>(2)?;
    let mut cols = Vec::with_capacity(arr.len(&mut cx) as usize);
    for item in arr.to_vec(&mut cx)? {
        cols.push(
            item.downcast_or_throw::<JsString, _>(&mut cx)?
                .value(&mut cx),
        );
    }
    let refs: Vec<&str> = cols.iter().map(String::as_str).collect();
    match gate.0.check_columns(ctx.as_ref(), &refs) {
        Ok(()) => Ok(cx.undefined().upcast()),
        Err(failure) => throw(&mut cx, failure),
    }
}

/// `personalGateCheckSql(entries, statementNode)` where `entries` is
/// `[[gateHandle, context | null, alias | null], ...]`: validates the compiled
/// SQL against each entry's `PurposeCheck` via `check_statement_sql`.
fn gate_check_sql(mut cx: FunctionContext) -> JsResult<JsValue> {
    let entries = cx.argument::<JsArray>(0)?;
    let mut checks = Vec::new();
    for item in entries.to_vec(&mut cx)? {
        let tuple = item.downcast_or_throw::<JsArray, _>(&mut cx)?;
        let gate = tuple.get::<JsBox<ModelGateHandle>, _, _>(&mut cx, 0)?;
        let ctx_val: Handle<JsValue> = tuple.get(&mut cx, 1)?;
        let ctx = crate::scopes::context_values_from(&mut cx, ctx_val)?;
        let alias_val: Handle<JsValue> = tuple.get(&mut cx, 2)?;
        let alias =
            if alias_val.is_a::<JsNull, _>(&mut cx) || alias_val.is_a::<JsUndefined, _>(&mut cx) {
                None
            } else {
                Some(
                    alias_val
                        .downcast_or_throw::<JsString, _>(&mut cx)?
                        .value(&mut cx),
                )
            };
        if ctx.as_ref().and_then(|c| c.activity()).is_some() {
            checks.push(gate.0.purpose_check(ctx.as_ref(), alias));
        }
    }
    if checks.is_empty() {
        return Ok(cx.undefined().upcast());
    }
    let node = cx.argument::<JsBox<Node>>(1)?;
    let (sql, _) = statements::compile(&mut cx, &node)?;
    for check in &checks {
        if let Err(failure) = check_statement_sql(check, &sql) {
            return throw(&mut cx, failure);
        }
    }
    Ok(cx.undefined().upcast())
}

/// `entityMasks(entity)` -> `[[columnName, maskLabel], ...]` for registered
/// entity record inspection masking.
fn entity_masks(mut cx: FunctionContext) -> JsResult<JsValue> {
    let entity = cx.argument::<JsBox<EntityHandle>>(0)?.0.clone();
    let masks = &entity.info().masked_columns;
    let out = JsArray::new(&mut cx, masks.len());
    for (i, (col, mask)) in masks.iter().enumerate() {
        let pair = JsArray::new(&mut cx, 2);
        let c = cx.string(col);
        let l = cx.string(mask.label());
        pair.set(&mut cx, 0, c)?;
        pair.set(&mut cx, 1, l)?;
        out.set(&mut cx, u32::try_from(i).unwrap_or(u32::MAX), pair)?;
    }
    Ok(out.upcast())
}
