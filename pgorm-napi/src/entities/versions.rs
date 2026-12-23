//! The registered entity's updates that read each written row's two
//! versions, reached as the statement terminals they are in Rust — no
//! `ActiveModelBehavior` hook runs around them: `UpdateOne`'s
//! `exec_returning_change` and `UpdateMany`'s `exec_returning_changes`. An
//! insert's, its upserts' among them, are in `inserts`.

use crate::errors::FailureJs as _;
use neon::prelude::*;

use pgorm_bindings::entity::{Active, Assignment, VersionWrite};

use super::{
    condition,
    convert::{VersionRows, column_value},
};
use crate::{
    connect::job::{Job, JobHandle, Output},
    statements::{self, Node},
};

pub(super) fn export(cx: &mut ModuleContext) -> NeonResult<()> {
    cx.export_function("entityChangeJob", change_job)?;
    cx.export_function("entityChangesJob", changes_job)?;
    cx.export_function("entityCheckUpdateActive", check_update_active)?;
    cx.export_function("entityCheckUpdateColumn", check_update_column)?;
    Ok(())
}

/// The job running `write` on the entity, its rows' versions its outcome.
fn versions_job(
    entity: std::sync::Arc<dyn super::EntityBackend>,
    write: VersionWrite,
    scoping: std::sync::Arc<pgorm_bindings::scope::Scoping>,
) -> JobHandle {
    let job: Job = Box::new(move |db, secrets| {
        Box::pin(async move {
            let versions = entity
                .versions(db, write, &scoping)
                .await
                .map_err(|error| crate::errors::failure(&error, secrets))?;
            Ok(Box::new(VersionRows(entity.info().clone(), versions)) as Output)
        })
    });
    JobHandle::new(job)
}

/// An ActiveModel the entity at index 0 made, refused if another
/// registration made it.
fn own_active(cx: &mut FunctionContext, index: usize) -> NeonResult<Active> {
    let entity = held!(cx, super::EntityHandle, 0);
    let active = held!(cx, super::ActiveHandle, index);
    if active.info().name != entity.info().name {
        return cx.throw_type_error(format!(
            "the ActiveModel is {}'s, not {}'s",
            active.info().name,
            entity.info().name
        ));
    }
    Ok(active)
}

/// `entityCheckUpdateActive(active)`: refuse an ActiveModel update
/// setting a scope or immutable column when the update is built.
fn check_update_active(mut cx: FunctionContext) -> JsResult<JsUndefined> {
    let active = held!(cx, super::ActiveHandle, 0);
    if let Err(failure) = active.info().check_update_active(&active) {
        let error = failure.into_js(&mut cx)?;
        return cx.throw(error);
    }
    Ok(cx.undefined())
}

/// `entityCheckUpdateColumn(entity, column)`: refuse an `updateMany().set`
/// naming an unknown, scope, or immutable column when it is built.
fn check_update_column(mut cx: FunctionContext) -> JsResult<JsUndefined> {
    let entity = held!(cx, super::EntityHandle, 0);
    let column = text!(cx, 1);
    if let Err(failure) = entity.info().check_update_column(&column) {
        let error = failure.into_js(&mut cx)?;
        return cx.throw(error);
    }
    Ok(cx.undefined())
}

/// `entityChangeJob(entity, active, scoping)`: `Update::one_for(scoping,
/// active).exec_returning_change`.
// [spec:pgorm:req:bindings.entity-versions+3]
fn change_job(mut cx: FunctionContext) -> JsResult<JsBox<JobHandle>> {
    let entity = held!(cx, super::EntityHandle, 0);
    let active = own_active(&mut cx, 1)?;
    let scoping = held!(cx, crate::scopes::ScopingHandle, 2);
    Ok(cx.boxed(versions_job(entity, VersionWrite::Change(active), scoping)))
}

/// `entityChangesJob(entity, assignments, predicate, scoping)`:
/// `Update::many_for`, each
/// assignment `[column, value]` written through the column's `save_as` or
/// an expression as written, filtered by the predicate, then
/// `exec_returning_changes`.
// [spec:pgorm:req:bindings.entity-versions+3]
fn changes_job(mut cx: FunctionContext) -> JsResult<JsBox<JobHandle>> {
    let entity = held!(cx, super::EntityHandle, 0);
    let pairs = cx.argument::<JsArray>(1)?.to_vec(&mut cx)?;
    let mut assignments = Vec::with_capacity(pairs.len());
    for pair in pairs {
        let pair = pair.downcast_or_throw::<JsArray, _>(&mut cx)?;
        let column = pair.get::<JsString, _, _>(&mut cx, 0)?.value(&mut cx);
        let data: Handle<JsValue> = pair.get(&mut cx, 1)?;
        let info = match entity.info().column(&column) {
            Ok(info) => info.clone(),
            Err(failure) => {
                let error = failure.into_js(&mut cx)?;
                return cx.throw(error);
            }
        };
        let assignment = match statements::node(&mut cx, data) {
            Some(Node::Expr(expr)) => Assignment::Expr(expr),
            _ => Assignment::Value(column_value(&mut cx, &info, data)?),
        };
        assignments.push((column, assignment));
    }
    let predicate = cx.argument::<JsValue>(2)?;
    let filter = condition(&mut cx, predicate)?;
    let scoping = held!(cx, crate::scopes::ScopingHandle, 3);
    Ok(cx.boxed(versions_job(
        entity,
        VersionWrite::Changes(assignments, filter),
        scoping,
    )))
}
