//! Neon exports for building and calling [`BindingInventory`] over declared
//! models and registered Rust entities.
// [spec:pgorm:req:napi.personal-data]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use neon::prelude::*;
use pgorm::TableShape;
use pgorm::personal::{
    ChoiceReport, DisclosureRecord, DisposalReport, ErasureReport, Gap, Recipients, ScopeExport,
    SubjectExport, SweepReport,
};
use pgorm_bindings::personal::{
    BindingInventoryBuilder, BindingRegime, BuiltInRegime, period, pick_function_security,
};

use super::declare::{opt_string, opt_u32};
use super::regimes::PrecheckedHostRegime;
use super::{
    CustomerHandle, DisclosureHandle, ExportHandle, HoldHandle, InventoryHandle,
    PseudonymKeyHandle, SubjectValueHandle, gap_json, json_to_js, value_to_js,
};
use crate::{
    connect::DIALECT,
    connect::job::{JobHandle, Output, Settled},
    entities::EntityHandle,
    errors::throw,
    migration_file::FileHandle,
    models::shape_of_with_personal,
    scopes::context_values_at,
};

pub(super) const EXPORTS: &[(&str, super::NativeFn)] = &[
    ("personalInventoryExtractFacts", extract_facts),
    ("personalInventoryBuild", build_inventory),
    ("personalInventoryMeta", meta),
    ("personalInventoryCompleteness", completeness),
    ("personalInventoryVerifyJob", verify_job),
    ("personalInventoryMigrationFile", migration_file),
    ("personalInventoryAnonymizerFile", anonymizer_file),
    ("personalInventoryAccessRecordFile", access_record_file),
    ("personalInventoryCheckFrozen", check_frozen),
    ("personalInventoryCheckFrozenAnonymizer", check_frozen_anon),
    (
        "personalInventoryCheckFrozenAccessRecord",
        check_frozen_audit,
    ),
    ("personalInventoryExportJob", export_job),
    ("personalInventoryEraseJob", erase_job),
    ("personalInventorySweepJob", sweep_job),
    ("personalInventoryChoiceJob", choice_job),
    ("personalInventoryDiscloseJob", disclose_job),
    ("personalInventoryRecipientsJob", recipients_job),
    ("personalInventoryExportScopeJob", export_scope_job),
    ("personalInventoryDisposeScopeJob", dispose_scope_job),
    ("personalInventoryProcessorReport", processor_report),
    ("personalInventoryReport", inventory_report),
];

type InventoryInputs = (
    Vec<TableShape>,
    Vec<Arc<dyn pgorm_bindings::entity::EntityBackend>>,
);

/// Read an array of table descriptors (either `[tableDesc, relations]` for a
/// declared model, or an `EntityHandle` for a registered Rust entity).
fn read_tables(cx: &mut FunctionContext, index: usize) -> NeonResult<InventoryInputs> {
    let arr = cx.argument::<JsArray>(index)?;
    let mut shapes = Vec::new();
    let mut entities = Vec::new();
    for item in arr.to_vec(cx)? {
        if let Ok(entity) = item.downcast::<JsBox<EntityHandle>, _>(cx) {
            entities.push(entity.0.clone());
        } else {
            let pair = item.downcast_or_throw::<JsArray, _>(cx)?;
            let table: Handle<JsValue> = pair.get(cx, 0)?;
            let rels: Handle<JsArray> = pair.get(cx, 1)?;
            let shape = shape_of_with_personal(cx, table, Some(rels), false)?;
            shapes.push(shape);
        }
    }
    Ok((shapes, entities))
}

/// `personalInventoryExtractFacts(tables, evidenceHold, hostRegimeNames)` ->
/// `[[regimeName, declKind, declName, rawJson], ...]` for every declaration
/// carrying facts under a custom JS regime.
fn extract_facts(mut cx: FunctionContext) -> JsResult<JsValue> {
    let (mut shapes, entities) = read_tables(&mut cx, 0)?;
    for entity in &entities {
        shapes.push(entity.table_shape());
    }
    let hold_val = cx.argument::<JsValue>(1)?;
    let evidence_hold =
        if hold_val.is_a::<JsNull, _>(&mut cx) || hold_val.is_a::<JsUndefined, _>(&mut cx) {
            None
        } else {
            Some(
                (*hold_val
                    .downcast_or_throw::<JsBox<HoldHandle>, _>(&mut cx)?
                    .0)
                    .clone(),
            )
        };
    let names_arr = cx.argument::<JsArray>(2)?;
    let mut wanted = Vec::new();
    for item in names_arr.to_vec(&mut cx)? {
        wanted.push(
            item.downcast_or_throw::<JsString, _>(&mut cx)?
                .value(&mut cx),
        );
    }
    let mut seen: BTreeSet<(String, String, String)> = BTreeSet::new();
    let mut found: Vec<(String, String, String, String)> = Vec::new();
    let mut collect = |kind: &str, name: &str, facts: &pgorm::personal::RegimeFacts| {
        for regime in &wanted {
            if let Some(raw) = facts.get(regime) {
                let key = (regime.clone(), kind.to_owned(), name.to_owned());
                if seen.insert(key) {
                    found.push((
                        regime.clone(),
                        kind.to_owned(),
                        name.to_owned(),
                        raw.to_owned(),
                    ));
                }
            }
        }
    };
    for shape in &shapes {
        for col in shape.columns() {
            if let Some(cat) = col.def().get_category() {
                collect("category", cat.name(), cat.facts());
                for act in cat.activities() {
                    collect("activity", act.name(), act.facts());
                    for rec in act.recipients() {
                        collect("recipient", rec.name(), rec.facts());
                    }
                }
                if let Some(hold) = cat.hold() {
                    collect("hold", hold.name(), hold.facts());
                }
            }
        }
    }
    if let Some(hold) = &evidence_hold {
        collect("hold", hold.name(), hold.facts());
    }
    let out = JsArray::new(&mut cx, found.len());
    for (i, (regime, kind, name, raw)) in found.into_iter().enumerate() {
        let tuple = JsArray::new(&mut cx, 4);
        let r = cx.string(regime);
        let k = cx.string(kind);
        let n = cx.string(name);
        let j = cx.string(raw);
        tuple.set(&mut cx, 0, r)?;
        tuple.set(&mut cx, 1, k)?;
        tuple.set(&mut cx, 2, n)?;
        tuple.set(&mut cx, 3, j)?;
        out.set(&mut cx, u32::try_from(i).unwrap_or(u32::MAX), tuple)?;
    }
    Ok(out.upcast())
}

type HostOverrides = BTreeMap<(String, String, String), String>;
type HostRefusals = BTreeMap<String, BTreeMap<(String, String), String>>;

fn read_host_results(
    cx: &mut FunctionContext,
    index: usize,
) -> NeonResult<(HostOverrides, HostRefusals)> {
    let val = cx.argument::<JsValue>(index)?;
    let mut overrides = HostOverrides::new();
    let mut refusals = HostRefusals::new();
    if val.is_a::<JsNull, _>(cx) || val.is_a::<JsUndefined, _>(cx) {
        return Ok((overrides, refusals));
    }
    let obj = val.downcast_or_throw::<JsObject, _>(cx)?;
    let ov_arr: Handle<JsArray> = obj.get(cx, "overrides")?;
    for entry in ov_arr.to_vec(cx)? {
        let tuple = entry.downcast_or_throw::<JsArray, _>(cx)?;
        let regime = tuple.get::<JsString, _, _>(cx, 0)?.value(cx);
        let kind = tuple.get::<JsString, _, _>(cx, 1)?.value(cx);
        let name = tuple.get::<JsString, _, _>(cx, 2)?.value(cx);
        let json = tuple.get::<JsString, _, _>(cx, 3)?.value(cx);
        overrides.insert((regime, kind, name), json);
    }
    let ref_arr: Handle<JsArray> = obj.get(cx, "refusals")?;
    for entry in ref_arr.to_vec(cx)? {
        let tuple = entry.downcast_or_throw::<JsArray, _>(cx)?;
        let regime = tuple.get::<JsString, _, _>(cx, 0)?.value(cx);
        let kind = tuple.get::<JsString, _, _>(cx, 1)?.value(cx);
        let name = tuple.get::<JsString, _, _>(cx, 2)?.value(cx);
        let msg = tuple.get::<JsString, _, _>(cx, 3)?.value(cx);
        refusals
            .entry(regime)
            .or_default()
            .insert((kind, name), msg);
    }
    Ok((overrides, refusals))
}

/// `personalInventoryBuild(tables, regimes, context, functions, evidenceDays, evidenceMonths, evidenceYears, evidenceHold, pgcryptoSchema, restrictable, accessRecord, hostResults)`
fn build_inventory(mut cx: FunctionContext) -> JsResult<JsValue> {
    let (shapes, entities) = read_tables(&mut cx, 0)?;
    let regimes_arr = cx.argument::<JsArray>(1)?;
    let (_overrides, mut refusals) = read_host_results(&mut cx, 11)?;

    let mut builder = BindingInventoryBuilder::new(DIALECT);
    for shape in shapes {
        builder = builder.shape(shape);
    }
    for entity in &entities {
        builder = builder.entity(entity);
    }

    for item in regimes_arr.to_vec(&mut cx)? {
        let pair = item.downcast_or_throw::<JsArray, _>(&mut cx)?;
        let kind = pair.get::<JsString, _, _>(&mut cx, 0)?.value(&mut cx);
        let name = pair.get::<JsString, _, _>(&mut cx, 1)?.value(&mut cx);
        let regime = match kind.as_str() {
            "builtin" => match name.as_str() {
                "gdpr" => BindingRegime::BuiltIn(BuiltInRegime::Gdpr),
                "uk_gdpr" => BindingRegime::BuiltIn(BuiltInRegime::UkGdpr),
                "ccpa" => BindingRegime::BuiltIn(BuiltInRegime::Ccpa),
                "app" => BindingRegime::BuiltIn(BuiltInRegime::App),
                _ => return cx.throw_type_error(format!("unknown built-in regime {name:?}")),
            },
            "host" => {
                let my_refusals = refusals.remove(&name).unwrap_or_default();
                BindingRegime::Host(Arc::new(PrecheckedHostRegime {
                    name,
                    refusals: my_refusals,
                }))
            }
            _ => return cx.throw_type_error("unknown regime descriptor"),
        };
        builder = builder.regime(regime);
    }

    let ctx_val = cx.argument::<JsValue>(2)?;
    if !ctx_val.is_a::<JsNull, _>(&mut cx) && !ctx_val.is_a::<JsUndefined, _>(&mut cx) {
        let pair = ctx_val.downcast_or_throw::<JsArray, _>(&mut cx)?;
        let label = pair.get::<JsString, _, _>(&mut cx, 0)?.value(&mut cx);
        let scopes_arr: Handle<JsArray> = pair.get(&mut cx, 1)?;
        let mut scopes = Vec::with_capacity(scopes_arr.len(&mut cx) as usize);
        for s in scopes_arr.to_vec(&mut cx)? {
            scopes.push(s.downcast_or_throw::<JsString, _>(&mut cx)?.value(&mut cx));
        }
        builder = builder.context(label, scopes);
    }

    let fn_text = opt_string(&mut cx, 3)?;
    if let Some(text) = fn_text {
        match pick_function_security(Some(&text), DIALECT) {
            Ok(sec) => builder = builder.functions(sec),
            Err(failure) => return throw(&mut cx, failure),
        }
    }

    let ev_days = opt_u32(&mut cx, 4)?;
    let ev_months = opt_u32(&mut cx, 5)?;
    let ev_years = opt_u32(&mut cx, 6)?;
    let ev_hold_val = cx.argument::<JsValue>(7)?;
    let has_ev = ev_days.is_some()
        || ev_months.is_some()
        || ev_years.is_some()
        || (!ev_hold_val.is_a::<JsNull, _>(&mut cx)
            && !ev_hold_val.is_a::<JsUndefined, _>(&mut cx));
    if has_ev {
        let p = match period(ev_days, ev_months, ev_years, DIALECT) {
            Ok(p) => p,
            Err(failure) => return throw(&mut cx, failure),
        };
        let hold = (*ev_hold_val
            .downcast_or_throw::<JsBox<HoldHandle>, _>(&mut cx)?
            .0)
            .clone();
        builder = builder.evidence(p, hold);
    }

    if let Some(schema) = opt_string(&mut cx, 8)? {
        builder = builder.pgcrypto_schema(schema);
    }
    if cx.argument::<JsBoolean>(9)?.value(&mut cx) {
        builder = builder.restrictable();
    }
    if let Some(role) = opt_string(&mut cx, 10)? {
        builder = builder.access_record(role);
    }

    match builder.build() {
        Ok(inv) => Ok(cx.boxed(InventoryHandle(Arc::new(inv))).upcast()),
        Err(failure) => throw(&mut cx, failure),
    }
}

/// `personalInventoryMeta(inv)` -> `[regimes, digest]`.
fn meta(mut cx: FunctionContext) -> JsResult<JsValue> {
    let inv = cx.argument::<JsBox<InventoryHandle>>(0)?.0.clone();
    let regimes = JsArray::new(&mut cx, inv.regimes().len());
    for (i, name) in inv.regimes().into_iter().enumerate() {
        let s = cx.string(name);
        regimes.set(&mut cx, u32::try_from(i).unwrap_or(u32::MAX), s)?;
    }
    let digest = cx.string(inv.digest());
    let pair = JsArray::new(&mut cx, 2);
    pair.set(&mut cx, 0, regimes)?;
    pair.set(&mut cx, 1, digest)?;
    Ok(pair.upcast())
}

fn gaps_to_js<'cx>(cx: &mut Cx<'cx>, gaps: Vec<Gap>) -> JsResult<'cx, JsValue> {
    let arr = JsArray::new(cx, gaps.len());
    for (i, gap) in gaps.iter().enumerate() {
        let val = json_to_js(cx, gap_json(gap))?;
        arr.set(cx, u32::try_from(i).unwrap_or(u32::MAX), val)?;
    }
    Ok(arr.upcast())
}

fn completeness(mut cx: FunctionContext) -> JsResult<JsValue> {
    let inv = cx.argument::<JsBox<InventoryHandle>>(0)?.0.clone();
    gaps_to_js(&mut cx, inv.completeness())
}

struct GapsOutput(Vec<Gap>);
impl Settled for GapsOutput {
    fn into_js<'cx>(self: Box<Self>, cx: &mut Cx<'cx>) -> JsResult<'cx, JsValue> {
        gaps_to_js(cx, self.0)
    }
}

fn verify_job(mut cx: FunctionContext) -> JsResult<JsValue> {
    let inv = cx.argument::<JsBox<InventoryHandle>>(0)?.0.clone();
    let job: crate::connect::job::Job = Box::new(move |db, secrets| {
        Box::pin(async move {
            let gaps = inv.verify(db, secrets).await?;
            Ok(Box::new(GapsOutput(gaps)) as Output)
        })
    });
    Ok(cx.boxed(JobHandle::new(job)).upcast())
}

fn migration_file(mut cx: FunctionContext) -> JsResult<JsValue> {
    let inv = cx.argument::<JsBox<InventoryHandle>>(0)?.0.clone();
    let name = cx.argument::<JsString>(1)?.value(&mut cx);
    Ok(cx
        .boxed(FileHandle::new(inv.migration_file(&name)))
        .upcast())
}

fn anonymizer_file(mut cx: FunctionContext) -> JsResult<JsValue> {
    let inv = cx.argument::<JsBox<InventoryHandle>>(0)?.0.clone();
    let name = cx.argument::<JsString>(1)?.value(&mut cx);
    Ok(cx
        .boxed(FileHandle::new(inv.anonymizer_file(&name)))
        .upcast())
}

fn access_record_file(mut cx: FunctionContext) -> JsResult<JsValue> {
    let inv = cx.argument::<JsBox<InventoryHandle>>(0)?.0.clone();
    let name = cx.argument::<JsString>(1)?.value(&mut cx);
    match inv.access_record_file(&name) {
        Ok(file) => Ok(cx.boxed(FileHandle::new(file)).upcast()),
        Err(failure) => throw(&mut cx, failure),
    }
}

fn check_frozen(mut cx: FunctionContext) -> JsResult<JsValue> {
    let inv = cx.argument::<JsBox<InventoryHandle>>(0)?.0.clone();
    let dir = cx.argument::<JsString>(1)?.value(&mut cx);
    match inv.check_frozen(&dir) {
        Ok(()) => Ok(cx.undefined().upcast()),
        Err(failure) => throw(&mut cx, failure),
    }
}

fn check_frozen_anon(mut cx: FunctionContext) -> JsResult<JsValue> {
    let inv = cx.argument::<JsBox<InventoryHandle>>(0)?.0.clone();
    let dir = cx.argument::<JsString>(1)?.value(&mut cx);
    match inv.check_frozen_anonymizer(&dir) {
        Ok(()) => Ok(cx.undefined().upcast()),
        Err(failure) => throw(&mut cx, failure),
    }
}

fn check_frozen_audit(mut cx: FunctionContext) -> JsResult<JsValue> {
    let inv = cx.argument::<JsBox<InventoryHandle>>(0)?.0.clone();
    let dir = cx.argument::<JsString>(1)?.value(&mut cx);
    match inv.check_frozen_access_record(&dir) {
        Ok(()) => Ok(cx.undefined().upcast()),
        Err(failure) => throw(&mut cx, failure),
    }
}

struct ExportOutput(SubjectExport);
impl Settled for ExportOutput {
    fn into_js<'cx>(self: Box<Self>, cx: &mut Cx<'cx>) -> JsResult<'cx, JsValue> {
        let data = value_to_js(
            cx,
            serde_json::to_value(&self.0),
            &["facts", "key", "value", "scopes"],
        )?;
        let handle = cx.boxed(ExportHandle(self.0));
        let pair = JsArray::new(cx, 2);
        pair.set(cx, 0, handle)?;
        pair.set(cx, 1, data)?;
        Ok(pair.upcast())
    }
}

struct JsonOutput(serde_json::Value, &'static [&'static str]);
impl Settled for JsonOutput {
    fn into_js<'cx>(self: Box<Self>, cx: &mut Cx<'cx>) -> JsResult<'cx, JsValue> {
        value_to_js(cx, Ok(self.0), self.1)
    }
}

fn json_output(
    raw: Result<serde_json::Value, serde_json::Error>,
    preserve: &'static [&'static str],
) -> Result<Output, crate::errors::Failure> {
    let val = raw
        .map_err(|err| crate::errors::Failure::Internal(format!("serialization failed: {err}")))?;
    Ok(Box::new(JsonOutput(val, preserve)) as Output)
}

/// `personalInventoryExportJob(inv, context | null, subjectValue)`
fn export_job(mut cx: FunctionContext) -> JsResult<JsValue> {
    let inv = cx.argument::<JsBox<InventoryHandle>>(0)?.0.clone();
    let ctx = context_values_at(&mut cx, 1)?;
    let subject = cx.argument::<JsBox<SubjectValueHandle>>(2)?.0.clone();
    let job: crate::connect::job::Job = Box::new(move |db, secrets| {
        Box::pin(async move {
            let exported = run_in_place(async {
                match ctx {
                    Some(ref c) => inv.export_for(db, c, &subject, secrets).await,
                    None => inv.export(db, &subject, secrets).await,
                }
            })?;
            Ok(Box::new(ExportOutput(exported)) as Output)
        })
    });
    Ok(cx.boxed(JobHandle::new(job)).upcast())
}

fn opt_key(
    cx: &mut FunctionContext,
    index: usize,
) -> NeonResult<Option<pgorm::personal::PseudonymKey>> {
    let val = cx.argument::<JsValue>(index)?;
    if val.is_a::<JsNull, _>(cx) || val.is_a::<JsUndefined, _>(cx) {
        return Ok(None);
    }
    Ok(Some(
        val.downcast_or_throw::<JsBox<PseudonymKeyHandle>, _>(cx)?
            .0
            .clone(),
    ))
}

/// Run an inventory future (some internal pgorm helpers take `&dyn
/// DynScopeContext`, which is `!Sync`) safely on the current multi-threaded
/// Tokio runtime via `block_in_place`.
fn run_in_place<F: std::future::Future>(fut: F) -> F::Output {
    tokio::task::block_in_place(|| tokio::runtime::Handle::current().block_on(fut))
}

/// `personalInventoryEraseJob(inv, context | null, subjectValue, key | null)`
fn erase_job(mut cx: FunctionContext) -> JsResult<JsValue> {
    let inv = cx.argument::<JsBox<InventoryHandle>>(0)?.0.clone();
    let ctx = context_values_at(&mut cx, 1)?;
    let subject = cx.argument::<JsBox<SubjectValueHandle>>(2)?.0.clone();
    let key = opt_key(&mut cx, 3)?;
    let job: crate::connect::job::Job = Box::new(move |db, secrets| {
        Box::pin(async move {
            let report: ErasureReport = run_in_place(async {
                match (key, ctx) {
                    (Some(ref k), Some(ref c)) => {
                        inv.key(k).erase_for(db, c, &subject, secrets).await
                    }
                    (Some(ref k), None) => inv.key(k).erase(db, &subject, secrets).await,
                    (None, Some(ref c)) => inv.erase_for(db, c, &subject, secrets).await,
                    (None, None) => inv.erase(db, &subject, secrets).await,
                }
            })?;
            json_output(serde_json::to_value(&report), &["facts", "scopes"])
        })
    });
    Ok(cx.boxed(JobHandle::new(job)).upcast())
}

/// `personalInventorySweepJob(inv, context | null, batch, key | null)`
fn sweep_job(mut cx: FunctionContext) -> JsResult<JsValue> {
    let inv = cx.argument::<JsBox<InventoryHandle>>(0)?.0.clone();
    let ctx = context_values_at(&mut cx, 1)?;
    let batch_n = cx.argument::<JsNumber>(2)?.value(&mut cx);
    if !batch_n.is_finite()
        || batch_n.fract() != 0.0
        || batch_n < 0.0
        || batch_n > f64::from(u32::MAX)
    {
        return crate::values::read::refuse(&mut cx, "sweep batch size is a positive integer");
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let batch = batch_n as u32;
    let key = opt_key(&mut cx, 3)?;
    let job: crate::connect::job::Job = Box::new(move |db, secrets| {
        Box::pin(async move {
            let report: SweepReport = run_in_place(async {
                match (key, ctx) {
                    (Some(ref k), Some(ref c)) => inv.key(k).sweep_for(db, c, batch, secrets).await,
                    (Some(ref k), None) => inv.key(k).sweep(db, batch, secrets).await,
                    (None, Some(ref c)) => inv.sweep_for(db, c, batch, secrets).await,
                    (None, None) => inv.sweep(db, batch, secrets).await,
                }
            })?;
            json_output(serde_json::to_value(&report), &[])
        })
    });
    Ok(cx.boxed(JobHandle::new(job)).upcast())
}

/// `personalInventoryChoiceJob(inv, op, context | null, subjectValue, activity | null, statement | null, by | null)`
fn choice_job(mut cx: FunctionContext) -> JsResult<JsValue> {
    let inv = cx.argument::<JsBox<InventoryHandle>>(0)?.0.clone();
    let op = cx.argument::<JsString>(1)?.value(&mut cx);
    let ctx = context_values_at(&mut cx, 2)?;
    let subject = cx.argument::<JsBox<SubjectValueHandle>>(3)?.0.clone();
    let activity = opt_string(&mut cx, 4)?;
    let statement = opt_string(&mut cx, 5)?;
    let by = opt_string(&mut cx, 6)?;
    let job: crate::connect::job::Job = Box::new(move |db, secrets| {
        Box::pin(async move {
            let has_view = statement.is_some() || by.is_some();
            let report: ChoiceReport = run_in_place(async {
                match op.as_str() {
                    "optOut" => {
                        let act = activity.as_deref().unwrap_or_default();
                        match (has_view, ctx) {
                            (true, Some(ref c)) => {
                                inv.choice(statement.as_deref(), by.as_deref())
                                    .opt_out_for(db, c, &subject, act, secrets)
                                    .await
                            }
                            (true, None) => {
                                inv.choice(statement.as_deref(), by.as_deref())
                                    .opt_out(db, &subject, act, secrets)
                                    .await
                            }
                            (false, Some(ref c)) => {
                                inv.opt_out_for(db, c, &subject, act, secrets).await
                            }
                            (false, None) => inv.opt_out(db, &subject, act, secrets).await,
                        }
                    }
                    "optIn" => {
                        let act = activity.as_deref().unwrap_or_default();
                        match (has_view, ctx) {
                            (true, Some(ref c)) => {
                                inv.choice(statement.as_deref(), by.as_deref())
                                    .opt_in_for(db, c, &subject, act, secrets)
                                    .await
                            }
                            (true, None) => {
                                inv.choice(statement.as_deref(), by.as_deref())
                                    .opt_in(db, &subject, act, secrets)
                                    .await
                            }
                            (false, Some(ref c)) => {
                                inv.opt_in_for(db, c, &subject, act, secrets).await
                            }
                            (false, None) => inv.opt_in(db, &subject, act, secrets).await,
                        }
                    }
                    "restrict" => match (has_view, ctx) {
                        (true, Some(ref c)) => {
                            inv.choice(statement.as_deref(), by.as_deref())
                                .restrict_for(db, c, &subject, secrets)
                                .await
                        }
                        (true, None) => {
                            inv.choice(statement.as_deref(), by.as_deref())
                                .restrict(db, &subject, secrets)
                                .await
                        }
                        (false, Some(ref c)) => inv.restrict_for(db, c, &subject, secrets).await,
                        (false, None) => inv.restrict(db, &subject, secrets).await,
                    },
                    "unrestrict" => match (has_view, ctx) {
                        (true, Some(ref c)) => {
                            inv.choice(statement.as_deref(), by.as_deref())
                                .unrestrict_for(db, c, &subject, secrets)
                                .await
                        }
                        (true, None) => {
                            inv.choice(statement.as_deref(), by.as_deref())
                                .unrestrict(db, &subject, secrets)
                                .await
                        }
                        (false, Some(ref c)) => inv.unrestrict_for(db, c, &subject, secrets).await,
                        (false, None) => inv.unrestrict(db, &subject, secrets).await,
                    },
                    other => Err(crate::errors::Failure::Internal(format!(
                        "unknown choice operation {other:?}"
                    ))),
                }
            })?;
            json_output(serde_json::to_value(&report), &["facts", "scopes"])
        })
    });
    Ok(cx.boxed(JobHandle::new(job)).upcast())
}

/// `personalInventoryDiscloseJob(inv, context | null, subjectValue, disclosure)`
fn disclose_job(mut cx: FunctionContext) -> JsResult<JsValue> {
    let inv = cx.argument::<JsBox<InventoryHandle>>(0)?.0.clone();
    let ctx = context_values_at(&mut cx, 1)?;
    let subject = cx.argument::<JsBox<SubjectValueHandle>>(2)?.0.clone();
    let disclosure = cx.argument::<JsBox<DisclosureHandle>>(3)?.0.clone();
    let job: crate::connect::job::Job = Box::new(move |db, secrets| {
        Box::pin(async move {
            let rec: DisclosureRecord = run_in_place(async {
                match ctx {
                    Some(ref c) => {
                        inv.disclose_for(db, c, &subject, &disclosure, secrets)
                            .await
                    }
                    None => inv.disclose(db, &subject, &disclosure, secrets).await,
                }
            })?;
            json_output(serde_json::to_value(&rec), &["scopes"])
        })
    });
    Ok(cx.boxed(JobHandle::new(job)).upcast())
}

/// `personalInventoryRecipientsJob(inv, context | null, subjectValue)`
fn recipients_job(mut cx: FunctionContext) -> JsResult<JsValue> {
    let inv = cx.argument::<JsBox<InventoryHandle>>(0)?.0.clone();
    let ctx = context_values_at(&mut cx, 1)?;
    let subject = cx.argument::<JsBox<SubjectValueHandle>>(2)?.0.clone();
    let job: crate::connect::job::Job = Box::new(move |db, secrets| {
        Box::pin(async move {
            let rec: Recipients = run_in_place(async {
                match ctx {
                    Some(ref c) => inv.recipients_for(db, c, &subject, secrets).await,
                    None => inv.recipients(db, &subject, secrets).await,
                }
            })?;
            json_output(serde_json::to_value(&rec), &["facts"])
        })
    });
    Ok(cx.boxed(JobHandle::new(job)).upcast())
}

/// `personalInventoryExportScopeJob(inv, context)`
fn export_scope_job(mut cx: FunctionContext) -> JsResult<JsValue> {
    let inv = cx.argument::<JsBox<InventoryHandle>>(0)?.0.clone();
    let Some(ctx) = context_values_at(&mut cx, 1)? else {
        return cx.throw_type_error("exportScope requires a scope context");
    };
    let job: crate::connect::job::Job = Box::new(move |db, secrets| {
        Box::pin(async move {
            let exported: ScopeExport =
                run_in_place(async { inv.export_scope(db, &ctx, secrets).await })?;
            json_output(serde_json::to_value(&exported), &["scopes", "rows"])
        })
    });
    Ok(cx.boxed(JobHandle::new(job)).upcast())
}

/// `personalInventoryDisposeScopeJob(inv, context, key | null)`
fn dispose_scope_job(mut cx: FunctionContext) -> JsResult<JsValue> {
    let inv = cx.argument::<JsBox<InventoryHandle>>(0)?.0.clone();
    let Some(ctx) = context_values_at(&mut cx, 1)? else {
        return cx.throw_type_error("disposeScope requires a scope context");
    };
    let key = opt_key(&mut cx, 2)?;
    let job: crate::connect::job::Job = Box::new(move |db, secrets| {
        Box::pin(async move {
            let report: DisposalReport = run_in_place(async {
                match key {
                    Some(ref k) => inv.key(k).dispose_scope(db, &ctx, secrets).await,
                    None => inv.dispose_scope(db, &ctx, secrets).await,
                }
            })?;
            json_output(serde_json::to_value(&report), &["scopes"])
        })
    });
    Ok(cx.boxed(JobHandle::new(job)).upcast())
}

/// `personalInventoryProcessorReport(inv, customers)` -> `[data, markdown]`.
fn processor_report(mut cx: FunctionContext) -> JsResult<JsValue> {
    let inv = cx.argument::<JsBox<InventoryHandle>>(0)?.0.clone();
    let arr = cx.argument::<JsArray>(1)?;
    let mut customers = Vec::with_capacity(arr.len(&mut cx) as usize);
    for item in arr.to_vec(&mut cx)? {
        customers.push(
            item.downcast_or_throw::<JsBox<CustomerHandle>, _>(&mut cx)?
                .0
                .clone(),
        );
    }
    let report = inv.processor_report(&customers);
    let data = value_to_js(&mut cx, serde_json::to_value(&report), &["facts"])?;
    let md = cx.string(report.to_string());
    let pair = JsArray::new(&mut cx, 2);
    pair.set(&mut cx, 0, data)?;
    pair.set(&mut cx, 1, md)?;
    Ok(pair.upcast())
}

/// `personalInventoryReport(inv)` -> `[data, markdown]`.
fn inventory_report(mut cx: FunctionContext) -> JsResult<JsValue> {
    let inv = cx.argument::<JsBox<InventoryHandle>>(0)?.0.clone();
    let report = inv.report();
    let data = value_to_js(&mut cx, serde_json::to_value(&report), &["facts"])?;
    let md = cx.string(report.to_string());
    let pair = JsArray::new(&mut cx, 2);
    pair.set(&mut cx, 0, data)?;
    pair.set(&mut cx, 1, md)?;
    Ok(pair.upcast())
}
