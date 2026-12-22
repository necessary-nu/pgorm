//! Personal and classified data declarations, first-party and host-language
//! regimes, inventories, statement gates, and record/error masking for
//! JavaScript, delegating every rule and SQL operation to
//! `pgorm_bindings::personal`.
// [spec:pgorm:req:napi.personal-data]

mod declare;
mod gate;
mod inventory;
mod regimes;

use std::sync::Arc;

use neon::{prelude::*, types::Finalize};
use pgorm::personal::{
    ActivityDef, CategoryDef, ClassificationDef, Customer, Disclosure, Erase, Gap, HoldDef, Level,
    PseudonymKey, RecipientDef, Retain, SubjectDef, SubjectExport, SubjectValue,
};
use pgorm::pgorm_query::Value;
use pgorm_bindings::Dialect;
use pgorm_bindings::personal::{BindingInventory, ModelGate, dialect_json};
use serde_json::Value as Json;

use crate::{codec::Codec, connect::DIALECT, errors::Failure, values};

pub(super) type NativeFn = fn(FunctionContext) -> JsResult<JsValue>;

pub(crate) fn export(cx: &mut ModuleContext) -> NeonResult<()> {
    for group in [
        declare::EXPORTS,
        regimes::EXPORTS,
        inventory::EXPORTS,
        gate::EXPORTS,
    ] {
        for &(name, func) in group {
            cx.export_function(name, func)?;
        }
    }
    Ok(())
}

/// Boxed [`SubjectDef`].
#[derive(Debug)]
pub(crate) struct SubjectHandle(pub(crate) Arc<SubjectDef>);
impl Finalize for SubjectHandle {}

/// Boxed [`SubjectValue`].
#[derive(Debug)]
pub(crate) struct SubjectValueHandle(pub(crate) SubjectValue);
impl Finalize for SubjectValueHandle {}

/// Boxed [`ClassificationDef`].
#[derive(Debug)]
pub(crate) struct ClassificationHandle(pub(crate) Arc<ClassificationDef>);
impl Finalize for ClassificationHandle {}

/// Boxed [`Level`].
#[derive(Debug)]
pub(crate) struct LevelHandle(pub(crate) Level);
impl Finalize for LevelHandle {}

/// Boxed [`RecipientDef`].
#[derive(Debug)]
pub(crate) struct RecipientHandle(pub(crate) Arc<RecipientDef>);
impl Finalize for RecipientHandle {}

/// Boxed [`ActivityDef`].
#[derive(Debug)]
pub(crate) struct ActivityHandle(pub(crate) Arc<ActivityDef>);
impl Finalize for ActivityHandle {}

/// Boxed [`HoldDef`].
#[derive(Debug)]
pub(crate) struct HoldHandle(pub(crate) Arc<HoldDef>);
impl Finalize for HoldHandle {}

/// Boxed [`CategoryDef`] (personal or classified).
#[derive(Debug)]
pub(crate) struct CategoryHandle(pub(crate) Arc<CategoryDef>);
impl Finalize for CategoryHandle {}

/// Boxed timed [`Retain`] from `retainFor(...)`.
#[derive(Debug)]
pub(crate) struct RetainHandle(pub(crate) Retain);
impl Finalize for RetainHandle {}

/// Boxed [`Erase::Replace`] from `replace(...)`.
#[derive(Debug)]
pub(crate) struct EraseHandle(pub(crate) Erase);
impl Finalize for EraseHandle {}

/// Boxed [`PseudonymKey`].
#[derive(Debug)]
pub(crate) struct PseudonymKeyHandle(pub(crate) PseudonymKey);
impl Finalize for PseudonymKeyHandle {}

/// Boxed [`Disclosure`].
#[derive(Debug)]
pub(crate) struct DisclosureHandle(pub(crate) Disclosure);
impl Finalize for DisclosureHandle {}

/// Boxed [`Customer`].
#[derive(Debug)]
pub(crate) struct CustomerHandle(pub(crate) Customer);
impl Finalize for CustomerHandle {}

/// Boxed [`BindingInventory`].
#[derive(Debug)]
pub(crate) struct InventoryHandle(pub(crate) Arc<BindingInventory>);
impl Finalize for InventoryHandle {}

/// Boxed [`ModelGate`].
#[derive(Debug)]
pub(crate) struct ModelGateHandle(pub(crate) ModelGate);
impl Finalize for ModelGateHandle {}

/// Boxed [`SubjectExport`] kept behind the JS export object for `gdpr.portable`.
#[derive(Debug)]
pub(crate) struct ExportHandle(pub(crate) SubjectExport);
impl Finalize for ExportHandle {}

/// Convert a [`serde_json::Value`] to JavaScript using the same exact JSON
/// decoding path as a `json` column (preserving integers beyond
/// `Number.MAX_SAFE_INTEGER` as `bigint`).
pub(crate) fn json_to_js<'cx>(cx: &mut Cx<'cx>, json: Json) -> JsResult<'cx, JsValue> {
    let codec = Codec::get(cx)?;
    let datum = Value::Json(Some(Box::new(json)));
    values::write::value(cx, codec, &datum)
}

/// Convert a `serde_json::to_value` result to a JavaScript object with
/// camelCase keys, preserving opaque map keys in `preserve_map_keys`.
pub(crate) fn value_to_js<'cx>(
    cx: &mut Cx<'cx>,
    raw: Result<Json, serde_json::Error>,
    preserve_map_keys: &[&str],
) -> JsResult<'cx, JsValue> {
    let raw = raw
        .map_err(|err| Failure::Internal(format!("serialization failed: {err}")).into_js_err(cx))?;
    let shaped = dialect_json(raw, DIALECT, preserve_map_keys);
    json_to_js(cx, shaped)
}

trait FailureExt {
    fn into_js_err<'cx>(self, cx: &mut Cx<'cx>) -> neon::result::Throw;
}

impl FailureExt for Failure {
    fn into_js_err<'cx>(self, cx: &mut Cx<'cx>) -> neon::result::Throw {
        match crate::errors::throw::<()>(cx, self) {
            Err(thrown) => thrown,
            Ok(()) => unreachable!("throw always returns Err"),
        }
    }
}

/// Convert a [`Gap`] into a plain camelCase JSON object `{ kind, message, ... }`.
pub(crate) fn gap_json(gap: &Gap) -> Json {
    let message = gap.to_string();
    let mut map = serde_json::Map::new();
    map.insert("message".to_owned(), Json::String(message));
    let mut put = |k: &str, v: Json| {
        map.insert(Dialect::JavaScript.option(k), v);
    };
    match gap {
        Gap::Unreviewed { table, subjects } => {
            put("kind", "unreviewed".into());
            put("table", table.clone().into());
            put("subjects", subjects.clone().into());
        }
        Gap::UntypedLink {
            table,
            relation,
            column,
            home,
            subject,
        } => {
            put("kind", "untypedLink".into());
            put("table", table.clone().into());
            put("relation", relation.clone().into());
            put("column", column.clone().into());
            put("home", home.clone().into());
            put("subject", subject.clone().into());
        }
        Gap::Unlevelled { category, scheme } => {
            put("kind", "unlevelled".into());
            put("category", category.clone().into());
            put("scheme", scheme.clone().into());
        }
        Gap::NoLayer { schema, current } => {
            put("kind", "noLayer".into());
            put("schema", schema.clone().into());
            put("current", current.clone().into());
        }
        Gap::LayerDigest { frozen, current } => {
            put("kind", "layerDigest".into());
            put("frozen", frozen.clone().into());
            put("current", current.clone().into());
        }
        Gap::UnlistedTable {
            table,
            constraint,
            home,
            subject,
        } => {
            put("kind", "unlistedTable".into());
            put("table", table.clone().into());
            put("constraint", constraint.clone().into());
            put("home", home.clone().into());
            put("subject", subject.clone().into());
        }
        Gap::MissingColumn {
            table,
            column,
            category,
        } => {
            put("kind", "missingColumn".into());
            put("table", table.clone().into());
            put("column", column.clone().into());
            put("category", category.clone().into());
        }
        Gap::ColumnType {
            table,
            column,
            declared,
            found,
        } => {
            put("kind", "columnType".into());
            put("table", table.clone().into());
            put("column", column.clone().into());
            put("declared", declared.clone().into());
            put("found", found.clone().into());
        }
        Gap::UndeclaredForeignKey {
            table,
            constraint,
            references,
            on_delete,
        } => {
            put("kind", "undeclaredForeignKey".into());
            put("table", table.clone().into());
            put("constraint", constraint.clone().into());
            put("references", references.clone().into());
            put("on_delete", on_delete.clone().into());
        }
        Gap::ForeignKeyAction {
            table,
            constraint,
            references,
            declared,
            found,
        } => {
            put("kind", "foreignKeyAction".into());
            put("table", table.clone().into());
            put("constraint", constraint.clone().into());
            put("references", references.clone().into());
            put("declared", declared.clone().into());
            put("found", found.clone().into());
        }
        Gap::Pgcrypto { schema, found } => {
            put("kind", "pgcrypto".into());
            put("schema", schema.clone().into());
            put("found", found.clone().into());
        }
        Gap::PgauditMissing { role } => {
            put("kind", "pgauditMissing".into());
            put("role", role.clone().into());
        }
        Gap::PgauditRole { role, found } => {
            put("kind", "pgauditRole".into());
            put("role", role.clone().into());
            put("found", found.clone().into());
        }
        Gap::AccessRecordRoleMissing { role } => {
            put("kind", "accessRecordRoleMissing".into());
            put("role", role.clone().into());
        }
        Gap::AccessRecordRoleCanLogin { role } => {
            put("kind", "accessRecordRoleCanLogin".into());
            put("role", role.clone().into());
        }
        Gap::PgauditLogParameter => {
            put("kind", "pgauditLogParameter".into());
        }
        other => {
            put("kind", format!("{other:?}").into());
        }
    }
    Json::Object(map)
}
