//! First-party regime fact parsers (`gdpr`, `ukGdpr`, `ccpa`, `app`), regime
//! reports (`gdpr.records`, `gdpr.processorRecords`, `gdpr.portable`,
//! `ccpa.disclosures`, `app.policyFacts`), and the prechecked host-regime
//! adapter for JavaScript regimes.
// [spec:pgorm:req:napi.personal-data]

use std::collections::BTreeMap;

use neon::prelude::*;
use pgorm::personal::{Declaration, InventoryReport};
use pgorm_bindings::personal::{
    AppActivityInput, AppCategoryInput, AppHoldInput, AppRecipientInput, CcpaActivityInput,
    CcpaCategoryInput, CcpaHoldInput, CcpaRecipientInput, GdprActivityInput, GdprCategoryInput,
    GdprGroundInput, GdprHoldInput, GdprRecipientInput, HostRegime, app_activity_facts,
    app_category_facts, app_hold_facts, app_policy_facts, app_recipient_facts, ccpa_activity_facts,
    ccpa_category_facts, ccpa_disclosures, ccpa_hold_facts, ccpa_recipient_facts,
    gdpr_activity_facts, gdpr_category_facts, gdpr_hold_facts, gdpr_portable,
    gdpr_processor_records, gdpr_recipient_facts, gdpr_records,
};
use serde_json::Value as Json;

use super::declare::{opt_string, string_vec};
use super::{CustomerHandle, ExportHandle, InventoryHandle, json_to_js, value_to_js};
use crate::{
    connect::DIALECT,
    errors::{Failure, throw},
};

pub(super) const EXPORTS: &[(&str, super::NativeFn)] = &[
    ("gdprRecipientFacts", gdpr_recipient),
    ("gdprActivityFacts", gdpr_activity),
    ("gdprCategoryFacts", gdpr_category),
    ("gdprHoldFacts", gdpr_hold),
    ("gdprRecords", gdpr_records_fn),
    ("gdprProcessorRecords", gdpr_processor_records_fn),
    ("gdprPortable", gdpr_portable_fn),
    ("ccpaRecipientFacts", ccpa_recipient),
    ("ccpaActivityFacts", ccpa_activity),
    ("ccpaCategoryFacts", ccpa_category),
    ("ccpaHoldFacts", ccpa_hold),
    ("ccpaDisclosures", ccpa_disclosures_fn),
    ("appRecipientFacts", app_recipient),
    ("appActivityFacts", app_activity),
    ("appCategoryFacts", app_category),
    ("appHoldFacts", app_hold),
    ("appPolicyFacts", app_policy_facts_fn),
];

fn opt_bool(cx: &mut FunctionContext, index: usize) -> NeonResult<Option<bool>> {
    let val = cx.argument::<JsValue>(index)?;
    if val.is_a::<JsNull, _>(cx) || val.is_a::<JsUndefined, _>(cx) {
        return Ok(None);
    }
    Ok(Some(val.downcast_or_throw::<JsBoolean, _>(cx)?.value(cx)))
}

fn string_pairs(cx: &mut FunctionContext, index: usize) -> NeonResult<Vec<(String, String)>> {
    let arr = cx.argument::<JsArray>(index)?;
    let mut out = Vec::with_capacity(arr.len(cx) as usize);
    for entry in arr.to_vec(cx)? {
        let pair = entry.downcast_or_throw::<JsArray, _>(cx)?;
        let a = pair.get::<JsString, _, _>(cx, 0)?.value(cx);
        let b = pair.get::<JsString, _, _>(cx, 1)?.value(cx);
        out.push((a, b));
    }
    Ok(out)
}

fn opt_ground(cx: &mut FunctionContext, index: usize) -> NeonResult<Option<GdprGroundInput>> {
    let val = cx.argument::<JsValue>(index)?;
    if val.is_a::<JsNull, _>(cx) || val.is_a::<JsUndefined, _>(cx) {
        return Ok(None);
    }
    if let Ok(text) = val.downcast::<JsString, _>(cx) {
        return Ok(Some(GdprGroundInput::Kind(text.value(cx))));
    }
    let arr = val.downcast_or_throw::<JsArray, _>(cx)?;
    let tag = arr.get::<JsString, _, _>(cx, 0)?.value(cx);
    let law = arr.get::<JsString, _, _>(cx, 1)?.value(cx);
    if tag == "authorisedByLaw" {
        Ok(Some(GdprGroundInput::AuthorisedByLaw(law)))
    } else {
        cx.throw_type_error("invalid GDPR ground descriptor")
    }
}

fn return_facts<'cx>(
    cx: &mut FunctionContext<'cx>,
    res: Result<String, Failure>,
) -> JsResult<'cx, JsValue> {
    match res {
        Ok(json) => Ok(cx.string(json).upcast()),
        Err(failure) => throw(cx, failure),
    }
}

fn return_rendered<'cx, T: std::fmt::Display>(
    cx: &mut FunctionContext<'cx>,
    rendered: pgorm_bindings::personal::RenderedReport<T>,
) -> JsResult<'cx, JsValue> {
    let data = json_to_js(cx, rendered.json)?;
    let markdown = cx.string(rendered.report.to_string());
    let pair = JsArray::new(cx, 2);
    pair.set(cx, 0, data)?;
    pair.set(cx, 1, markdown)?;
    Ok(pair.upcast())
}

/// `gdprRecipientFacts(uk, transfers, organisation)` -> canonical JSON string.
fn gdpr_recipient(mut cx: FunctionContext) -> JsResult<JsValue> {
    let uk = cx.argument::<JsBoolean>(0)?.value(&mut cx);
    let transfers = string_pairs(&mut cx, 1)?;
    let organisation = opt_string(&mut cx, 2)?;
    let res = gdpr_recipient_facts(
        &GdprRecipientInput {
            transfers,
            organisation,
        },
        uk,
        DIALECT,
    );
    return_facts(&mut cx, res)
}

/// `gdprActivityFacts(uk, basis, special, criminal, directMarketing, automated, restricted)`
fn gdpr_activity(mut cx: FunctionContext) -> JsResult<JsValue> {
    let uk = cx.argument::<JsBoolean>(0)?.value(&mut cx);
    let basis = opt_string(&mut cx, 1)?;
    let special = opt_string(&mut cx, 2)?;
    let criminal = opt_ground(&mut cx, 3)?;
    let direct_marketing = opt_bool(&mut cx, 4)?;
    let automated = opt_ground(&mut cx, 5)?;
    let restricted = opt_string(&mut cx, 6)?;
    let res = gdpr_activity_facts(
        &GdprActivityInput {
            basis,
            special,
            criminal,
            direct_marketing,
            automated,
            restricted,
        },
        uk,
        DIALECT,
    );
    return_facts(&mut cx, res)
}

/// `gdprCategoryFacts(special, criminal)`
fn gdpr_category(mut cx: FunctionContext) -> JsResult<JsValue> {
    let special = opt_string(&mut cx, 0)?;
    let criminal = cx.argument::<JsBoolean>(1)?.value(&mut cx);
    let res = gdpr_category_facts(&GdprCategoryInput { special, criminal }, DIALECT);
    return_facts(&mut cx, res)
}

/// `gdprHoldFacts(ground)`
fn gdpr_hold(mut cx: FunctionContext) -> JsResult<JsValue> {
    let ground = opt_string(&mut cx, 0)?;
    let res = gdpr_hold_facts(&GdprHoldInput { ground }, DIALECT);
    return_facts(&mut cx, res)
}

/// `gdprRecords(inventory)` -> `[data, markdown]`.
fn gdpr_records_fn(mut cx: FunctionContext) -> JsResult<JsValue> {
    let inv = cx.argument::<JsBox<InventoryHandle>>(0)?.0.clone();
    match gdpr_records(&inv, DIALECT) {
        Ok(rendered) => return_rendered(&mut cx, rendered),
        Err(failure) => throw(&mut cx, failure),
    }
}

/// `gdprProcessorRecords(inventory, customers)` -> `[data, markdown]`.
fn gdpr_processor_records_fn(mut cx: FunctionContext) -> JsResult<JsValue> {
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
    match gdpr_processor_records(&inv, &customers, DIALECT) {
        Ok(rendered) => return_rendered(&mut cx, rendered),
        Err(failure) => throw(&mut cx, failure),
    }
}

/// `gdprPortable(exportHandle)` -> `[newExportHandle, data]`.
fn gdpr_portable_fn(mut cx: FunctionContext) -> JsResult<JsValue> {
    let export = cx.argument::<JsBox<ExportHandle>>(0)?;
    let filtered = gdpr_portable(&export.0);
    let data = value_to_js(
        &mut cx,
        serde_json::to_value(&filtered),
        &["facts", "key", "value", "scopes"],
    )?;
    let handle = cx.boxed(ExportHandle(filtered));
    let pair = JsArray::new(&mut cx, 2);
    pair.set(&mut cx, 0, handle)?;
    pair.set(&mut cx, 1, data)?;
    Ok(pair.upcast())
}

/// `ccpaRecipientFacts(kind)`
fn ccpa_recipient(mut cx: FunctionContext) -> JsResult<JsValue> {
    let kind = opt_string(&mut cx, 0)?;
    let res = ccpa_recipient_facts(&CcpaRecipientInput { kind }, DIALECT);
    return_facts(&mut cx, res)
}

/// `ccpaActivityFacts(businessPurposes, commercialPurposes, sold, shared, sensitiveUse, significantDecisions, appeal)`
fn ccpa_activity(mut cx: FunctionContext) -> JsResult<JsValue> {
    let business_purposes = string_vec(&mut cx, 0)?;
    let commercial_purposes = string_vec(&mut cx, 1)?;
    let sold = opt_bool(&mut cx, 2)?;
    let shared = opt_bool(&mut cx, 3)?;
    let sensitive_use = opt_string(&mut cx, 4)?;
    let significant_decisions = string_pairs(&mut cx, 5)?;
    let appeal = cx.argument::<JsBoolean>(6)?.value(&mut cx);
    let res = ccpa_activity_facts(
        &CcpaActivityInput {
            business_purposes,
            commercial_purposes,
            sold,
            shared,
            sensitive_use,
            significant_decisions,
            appeal,
        },
        DIALECT,
    );
    return_facts(&mut cx, res)
}

/// `ccpaCategoryFacts(category, sensitive, retentionCriteria)`
fn ccpa_category(mut cx: FunctionContext) -> JsResult<JsValue> {
    let category = opt_string(&mut cx, 0)?;
    let sensitive = opt_string(&mut cx, 1)?;
    let retention_criteria = opt_string(&mut cx, 2)?;
    let res = ccpa_category_facts(
        &CcpaCategoryInput {
            category,
            sensitive,
            retention_criteria,
        },
        DIALECT,
    );
    return_facts(&mut cx, res)
}

/// `ccpaHoldFacts(exception)`
fn ccpa_hold(mut cx: FunctionContext) -> JsResult<JsValue> {
    let exception = opt_string(&mut cx, 0)?;
    let res = ccpa_hold_facts(&CcpaHoldInput { exception }, DIALECT);
    return_facts(&mut cx, res)
}

/// `ccpaDisclosures(inventory)` -> `[data, markdown]`.
fn ccpa_disclosures_fn(mut cx: FunctionContext) -> JsResult<JsValue> {
    let inv = cx.argument::<JsBox<InventoryHandle>>(0)?.0.clone();
    match ccpa_disclosures(&inv, DIALECT) {
        Ok(rendered) => return_rendered(&mut cx, rendered),
        Err(failure) => throw(&mut cx, failure),
    }
}

/// `appRecipientFacts(overseas)`
fn app_recipient(mut cx: FunctionContext) -> JsResult<JsValue> {
    let overseas = string_pairs(&mut cx, 0)?;
    let res = app_recipient_facts(&AppRecipientInput { overseas }, DIALECT);
    return_facts(&mut cx, res)
}

/// `appActivityFacts(purpose, expectedRelation, directMarketing)`
fn app_activity(mut cx: FunctionContext) -> JsResult<JsValue> {
    let purpose = opt_string(&mut cx, 0)?;
    let expected_relation = opt_string(&mut cx, 1)?;
    let direct_marketing = opt_bool(&mut cx, 2)?;
    let res = app_activity_facts(
        &AppActivityInput {
            purpose,
            expected_relation,
            direct_marketing,
        },
        DIALECT,
    );
    return_facts(&mut cx, res)
}

/// `appCategoryFacts(sensitive, sensitiveCollectionKind, sensitiveCollectionException, collectedFrom)`
fn app_category(mut cx: FunctionContext) -> JsResult<JsValue> {
    let sensitive = opt_string(&mut cx, 0)?;
    let sc_kind = opt_string(&mut cx, 1)?;
    let sc_exc = opt_string(&mut cx, 2)?;
    let sensitive_collection = match sc_kind.as_deref() {
        None => None,
        Some("consent") => Some(None),
        Some("exception") => Some(Some(sc_exc.unwrap_or_default())),
        Some(other) => {
            return throw(
                &mut cx,
                Failure::Construction(format!(
                    "sensitiveCollection must be \"consent\" or {{ exception }}, got {other:?}"
                )),
            );
        }
    };
    let collected_from = opt_string(&mut cx, 3)?;
    let res = app_category_facts(
        &AppCategoryInput {
            sensitive,
            sensitive_collection,
            collected_from,
        },
        DIALECT,
    );
    return_facts(&mut cx, res)
}

/// `appHoldFacts(reason)`
fn app_hold(mut cx: FunctionContext) -> JsResult<JsValue> {
    let reason = opt_string(&mut cx, 0)?;
    let res = app_hold_facts(&AppHoldInput { reason }, DIALECT);
    return_facts(&mut cx, res)
}

/// `appPolicyFacts(inventory)` -> `[data, markdown]`.
fn app_policy_facts_fn(mut cx: FunctionContext) -> JsResult<JsValue> {
    let inv = cx.argument::<JsBox<InventoryHandle>>(0)?.0.clone();
    match app_policy_facts(&inv, DIALECT) {
        Ok(rendered) => return_rendered(&mut cx, rendered),
        Err(failure) => throw(&mut cx, failure),
    }
}

/// A host-language regime whose JavaScript `readFacts` ran on the JS thread
/// right before `BindingInventoryBuilder::build()`, forwarding any per-declaration
/// refusal into pgorm's own refusal collector under the regime's name.
#[derive(Debug)]
pub(super) struct PrecheckedHostRegime {
    pub(super) name: String,
    pub(super) refusals: BTreeMap<(String, String), String>,
}

impl HostRegime for PrecheckedHostRegime {
    fn name(&self) -> &str {
        &self.name
    }

    fn read_facts(&self, declaration: Declaration<'_>, facts: &Json) -> Result<Json, Failure> {
        let key = (declaration.kind().to_owned(), declaration.name().to_owned());
        if let Some(msg) = self.refusals.get(&key) {
            return Err(Failure::Construction(msg.clone()));
        }
        if !facts.is_object() {
            return Err(Failure::Construction(format!(
                "the {} `{}`'s facts under `{}` must be a JSON object",
                declaration.kind(),
                declaration.name(),
                self.name
            )));
        }
        Ok(facts.clone())
    }

    fn check(&self, _report: &InventoryReport) -> Result<(), Failure> {
        // Whole-inventory JS check runs immediately after build() on the JS thread.
        Ok(())
    }
}
