//! Neon exports for declaring subjects, classifications, recipients,
//! activities, holds, personal/classified categories, keys, disclosures, and
//! customers via `pgorm_bindings::personal`.
// [spec:pgorm:req:napi.personal-data]

use std::sync::Arc;

use neon::{prelude::*, types::buffer::TypedArray};
use pgorm::personal::{Customer, Erase, RegimeFacts, Retain, SubjectValue, WhenRestricted};
use pgorm_bindings::personal::{
    ActivitySpec, ClassifiedCategorySpec, HoldSpec, PersonalCategorySpec, RecipientSpec,
    SubjectSpec, build_activity, build_classification, build_classified_category, build_disclosure,
    build_hold, build_personal_category, build_recipient, build_subject, pick_erase, pick_gate,
    pick_recipient_kind, pick_retain, pick_source, pick_when_restricted, pseudonym_key,
    refuse_pseudonym_key_json, retain_for,
};

use super::{
    ActivityHandle, CategoryHandle, ClassificationHandle, CustomerHandle, DisclosureHandle,
    EraseHandle, HoldHandle, LevelHandle, PseudonymKeyHandle, RecipientHandle, RetainHandle,
    SubjectHandle, SubjectValueHandle,
};
use crate::{
    codec::Codec,
    connect::DIALECT,
    errors::throw,
    values::{Tag, read},
};

pub(super) const EXPORTS: &[(&str, super::NativeFn)] = &[
    ("personalSubject", declare_subject),
    ("personalSubjectValue", declare_subject_value),
    ("personalClassification", declare_classification),
    ("personalClassificationLevel", classification_level),
    ("personalRecipient", declare_recipient),
    ("personalActivity", declare_activity),
    ("personalHold", declare_hold),
    ("personalRetainFor", declare_retain_for),
    ("personalReplace", declare_replace),
    ("personalCategory", declare_personal_category),
    ("personalClassifiedCategory", declare_classified_category),
    ("personalPseudonymKey", declare_pseudonym_key),
    ("personalRefuseKeyJson", refuse_key_json),
    ("personalDisclosure", declare_disclosure),
    ("personalCustomer", declare_customer),
];

pub(super) fn opt_string(cx: &mut FunctionContext, index: usize) -> NeonResult<Option<String>> {
    let val = cx.argument::<JsValue>(index)?;
    if val.is_a::<JsNull, _>(cx) || val.is_a::<JsUndefined, _>(cx) {
        return Ok(None);
    }
    Ok(Some(val.downcast_or_throw::<JsString, _>(cx)?.value(cx)))
}

pub(super) fn opt_u32(cx: &mut FunctionContext, index: usize) -> NeonResult<Option<u32>> {
    let val = cx.argument::<JsValue>(index)?;
    if val.is_a::<JsNull, _>(cx) || val.is_a::<JsUndefined, _>(cx) {
        return Ok(None);
    }
    let n = val.downcast_or_throw::<JsNumber, _>(cx)?.value(cx);
    if !n.is_finite() || n.fract() != 0.0 || n < 0.0 || n > f64::from(u32::MAX) {
        return read::refuse(cx, "a period count is a positive 32-bit integer");
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    Ok(Some(n as u32))
}

pub(super) fn string_vec(cx: &mut FunctionContext, index: usize) -> NeonResult<Vec<String>> {
    let arr = cx.argument::<JsArray>(index)?;
    let mut out = Vec::with_capacity(arr.len(cx) as usize);
    for item in arr.to_vec(cx)? {
        out.push(item.downcast_or_throw::<JsString, _>(cx)?.value(cx));
    }
    Ok(out)
}

/// Read `[[regimeName, jsonString], ...]` into [`RegimeFacts`].
fn read_facts(cx: &mut FunctionContext, index: usize) -> NeonResult<RegimeFacts> {
    let val = cx.argument::<JsValue>(index)?;
    if val.is_a::<JsNull, _>(cx) || val.is_a::<JsUndefined, _>(cx) {
        return Ok(RegimeFacts::new());
    }
    let arr = val.downcast_or_throw::<JsArray, _>(cx)?;
    let mut facts = RegimeFacts::new();
    for entry in arr.to_vec(cx)? {
        let pair = entry.downcast_or_throw::<JsArray, _>(cx)?;
        let regime = pair.get::<JsString, _, _>(cx, 0)?.value(cx);
        let json = pair.get::<JsString, _, _>(cx, 1)?.value(cx);
        facts = facts.with(regime, json);
    }
    Ok(facts)
}

/// `personalSubject(name, keyKind, label, layer)` -> `SubjectHandle`.
fn declare_subject(mut cx: FunctionContext) -> JsResult<JsValue> {
    let name = cx.argument::<JsString>(0)?.value(&mut cx);
    let key_kind = cx.argument::<JsValue>(1)?;
    let label = opt_string(&mut cx, 2)?;
    let layer = opt_string(&mut cx, 3)?;
    let codec = Codec::get(&mut cx)?;
    let tag = read::kind(&mut cx, codec, key_kind)?;
    let key_type = match tag.column_type(&[], None) {
        Ok(ty) => ty,
        Err(failure) => return throw(&mut cx, failure),
    };
    let spec = SubjectSpec {
        name,
        key_type,
        label,
        layer,
    };
    match build_subject(spec) {
        Ok(def) => Ok(cx.boxed(SubjectHandle(Arc::new(def))).upcast()),
        Err(failure) => throw(&mut cx, failure),
    }
}

/// `personalSubjectValue(subjectHandle, value)` -> `SubjectValueHandle`.
fn declare_subject_value(mut cx: FunctionContext) -> JsResult<JsValue> {
    let subject = cx.argument::<JsBox<SubjectHandle>>(0)?.0.clone();
    let raw = cx.argument::<JsValue>(1)?;
    let codec = Codec::get(&mut cx)?;
    let datum = match Tag::of_column(subject.key_type()) {
        Some(tag) => read::tagged(&mut cx, codec, raw, &tag)?.datum,
        None => match read::infer(&mut cx, codec, raw)? {
            Some(tagged) => tagged.datum,
            None => return read::refuse(&mut cx, "a subject value cannot be null"),
        },
    };
    if datum.is_null() {
        return read::refuse(&mut cx, "a subject value cannot be null");
    }
    Ok(cx
        .boxed(SubjectValueHandle(SubjectValue::new(
            subject.name().to_owned(),
            datum,
        )))
        .upcast())
}

/// `personalClassification(name, [[levelName, label | null], ...])` -> `ClassificationHandle`.
fn declare_classification(mut cx: FunctionContext) -> JsResult<JsValue> {
    let name = cx.argument::<JsString>(0)?.value(&mut cx);
    let arr = cx.argument::<JsArray>(1)?;
    let mut levels = Vec::with_capacity(arr.len(&mut cx) as usize);
    for entry in arr.to_vec(&mut cx)? {
        let pair = entry.downcast_or_throw::<JsArray, _>(&mut cx)?;
        let lvl = pair.get::<JsString, _, _>(&mut cx, 0)?.value(&mut cx);
        let lbl_val: Handle<JsValue> = pair.get(&mut cx, 1)?;
        let lbl = if lbl_val.is_a::<JsNull, _>(&mut cx) || lbl_val.is_a::<JsUndefined, _>(&mut cx) {
            None
        } else {
            Some(
                lbl_val
                    .downcast_or_throw::<JsString, _>(&mut cx)?
                    .value(&mut cx),
            )
        };
        levels.push((lvl, lbl));
    }
    match build_classification(name, levels) {
        Ok(def) => Ok(cx.boxed(ClassificationHandle(Arc::new(def))).upcast()),
        Err(failure) => throw(&mut cx, failure),
    }
}

/// `personalClassificationLevel(scheme, levelName)` -> `LevelHandle`.
fn classification_level(mut cx: FunctionContext) -> JsResult<JsValue> {
    let scheme = cx.argument::<JsBox<ClassificationHandle>>(0)?.0.clone();
    let level_name = cx.argument::<JsString>(1)?.value(&mut cx);
    match scheme.level(&level_name) {
        Some(level) => Ok(cx.boxed(LevelHandle(level)).upcast()),
        None => read::refuse(
            &mut cx,
            format!(
                "classification `{}` has no level `{level_name}`",
                scheme.name()
            ),
        ),
    }
}

/// `personalRecipient(name, kind, countries, label, facts)` -> `RecipientHandle`.
fn declare_recipient(mut cx: FunctionContext) -> JsResult<JsValue> {
    let name = cx.argument::<JsString>(0)?.value(&mut cx);
    let kind_text = opt_string(&mut cx, 1)?;
    let kind = match pick_recipient_kind(kind_text.as_deref(), DIALECT) {
        Ok(k) => k,
        Err(failure) => return throw(&mut cx, failure),
    };
    let countries = string_vec(&mut cx, 2)?;
    let label = opt_string(&mut cx, 3)?;
    let facts = read_facts(&mut cx, 4)?;
    let spec = RecipientSpec {
        name,
        label,
        kind,
        countries,
        facts,
    };
    match build_recipient(spec) {
        Ok(def) => Ok(cx.boxed(RecipientHandle(Arc::new(def))).upcast()),
        Err(failure) => throw(&mut cx, failure),
    }
}

/// `personalActivity(name, purposes, recipients, gate, automatedDecisions, label, whenRestricted, processor, facts)`
fn declare_activity(mut cx: FunctionContext) -> JsResult<JsValue> {
    let name = cx.argument::<JsString>(0)?.value(&mut cx);
    let purposes = string_vec(&mut cx, 1)?;
    let rec_arr = cx.argument::<JsArray>(2)?;
    let mut recipients = Vec::with_capacity(rec_arr.len(&mut cx) as usize);
    for item in rec_arr.to_vec(&mut cx)? {
        let handle = item.downcast_or_throw::<JsBox<RecipientHandle>, _>(&mut cx)?;
        recipients.push((*handle.0).clone());
    }
    let gate_text = opt_string(&mut cx, 3)?;
    let gate = match pick_gate(gate_text.as_deref(), DIALECT) {
        Ok(g) => g,
        Err(failure) => return throw(&mut cx, failure),
    };
    let automated_decisions = string_vec(&mut cx, 4)?;
    let label = opt_string(&mut cx, 5)?;
    let restricted_text = opt_string(&mut cx, 6)?;
    let when_restricted = match restricted_text.as_deref() {
        None => WhenRestricted::Stop,
        Some(text) => match pick_when_restricted(Some(text), DIALECT) {
            Ok(w) => w,
            Err(failure) => return throw(&mut cx, failure),
        },
    };
    let processor = cx.argument::<JsBoolean>(7)?.value(&mut cx);
    let facts = read_facts(&mut cx, 8)?;
    let spec = ActivitySpec {
        name,
        label,
        purposes,
        recipients,
        gate,
        automated_decisions,
        when_restricted,
        processor,
        facts,
    };
    match build_activity(spec) {
        Ok(def) => Ok(cx.boxed(ActivityHandle(Arc::new(def))).upcast()),
        Err(failure) => throw(&mut cx, failure),
    }
}

/// `personalHold(name, label, facts)` -> `HoldHandle`.
fn declare_hold(mut cx: FunctionContext) -> JsResult<JsValue> {
    let name = cx.argument::<JsString>(0)?.value(&mut cx);
    let label = opt_string(&mut cx, 1)?;
    let facts = read_facts(&mut cx, 2)?;
    match build_hold(HoldSpec { name, label, facts }) {
        Ok(def) => Ok(cx.boxed(HoldHandle(Arc::new(def))).upcast()),
        Err(failure) => throw(&mut cx, failure),
    }
}

/// `personalRetainFor(days, months, years, from)` -> `RetainHandle`.
fn declare_retain_for(mut cx: FunctionContext) -> JsResult<JsValue> {
    let days = opt_u32(&mut cx, 0)?;
    let months = opt_u32(&mut cx, 1)?;
    let years = opt_u32(&mut cx, 2)?;
    let from = opt_string(&mut cx, 3)?;
    match retain_for(days, months, years, from, DIALECT) {
        Ok(retain) => Ok(cx.boxed(RetainHandle(retain)).upcast()),
        Err(failure) => throw(&mut cx, failure),
    }
}

/// `personalReplace(value)` -> `EraseHandle`.
fn declare_replace(mut cx: FunctionContext) -> JsResult<JsValue> {
    let value = cx.argument::<JsValue>(0)?;
    let codec = Codec::get(&mut cx)?;
    let datum = match read::infer(&mut cx, codec, value)? {
        Some(tagged) => tagged.datum,
        None => return read::refuse(&mut cx, "replace(value) takes a non-null value"),
    };
    Ok(cx.boxed(EraseHandle(Erase::Replace(datum))).upcast())
}

fn read_retain(cx: &mut FunctionContext, index: usize, personal: bool) -> NeonResult<Retain> {
    let val = cx.argument::<JsValue>(index)?;
    if let Ok(handle) = val.downcast::<JsBox<RetainHandle>, _>(cx) {
        return Ok(handle.0.clone());
    }
    let text = if val.is_a::<JsNull, _>(cx) || val.is_a::<JsUndefined, _>(cx) {
        None
    } else {
        Some(val.downcast_or_throw::<JsString, _>(cx)?.value(cx))
    };
    match pick_retain(text.as_deref(), personal, DIALECT) {
        Ok(r) => Ok(r),
        Err(failure) => throw(cx, failure),
    }
}

fn read_erase(cx: &mut FunctionContext, index: usize) -> NeonResult<Erase> {
    let val = cx.argument::<JsValue>(index)?;
    if let Ok(handle) = val.downcast::<JsBox<EraseHandle>, _>(cx) {
        return Ok(handle.0.clone());
    }
    let text = if val.is_a::<JsNull, _>(cx) || val.is_a::<JsUndefined, _>(cx) {
        None
    } else {
        Some(val.downcast_or_throw::<JsString, _>(cx)?.value(cx))
    };
    match pick_erase(text.as_deref(), DIALECT) {
        Ok(e) => Ok(e),
        Err(failure) => throw(cx, failure),
    }
}

/// `personalCategory(name, activities, retain, erase, label, sourceChoice, sourceThirdParty, hold, level, anon, facts)`
fn declare_personal_category(mut cx: FunctionContext) -> JsResult<JsValue> {
    let name = cx.argument::<JsString>(0)?.value(&mut cx);
    let act_arr = cx.argument::<JsArray>(1)?;
    let mut activities = Vec::with_capacity(act_arr.len(&mut cx) as usize);
    for item in act_arr.to_vec(&mut cx)? {
        let handle = item.downcast_or_throw::<JsBox<ActivityHandle>, _>(&mut cx)?;
        activities.push((*handle.0).clone());
    }
    let retain = read_retain(&mut cx, 2, true)?;
    let erase = read_erase(&mut cx, 3)?;
    let label = opt_string(&mut cx, 4)?;
    let source_choice = opt_string(&mut cx, 5)?;
    let source_third_party = opt_string(&mut cx, 6)?;
    let source = if source_choice.is_none() && source_third_party.is_none() {
        pgorm::personal::Source::Subject
    } else {
        match pick_source(source_choice.as_deref(), source_third_party, DIALECT) {
            Ok(s) => s,
            Err(failure) => return throw(&mut cx, failure),
        }
    };
    let hold_val = cx.argument::<JsValue>(7)?;
    let hold = if hold_val.is_a::<JsNull, _>(&mut cx) || hold_val.is_a::<JsUndefined, _>(&mut cx) {
        None
    } else {
        Some(
            (*hold_val
                .downcast_or_throw::<JsBox<HoldHandle>, _>(&mut cx)?
                .0)
                .clone(),
        )
    };
    let level_val = cx.argument::<JsValue>(8)?;
    let level = if level_val.is_a::<JsNull, _>(&mut cx) || level_val.is_a::<JsUndefined, _>(&mut cx)
    {
        None
    } else {
        Some(
            level_val
                .downcast_or_throw::<JsBox<LevelHandle>, _>(&mut cx)?
                .0
                .clone(),
        )
    };
    let anon = opt_string(&mut cx, 9)?;
    let facts = read_facts(&mut cx, 10)?;
    let spec = PersonalCategorySpec {
        name,
        label,
        activities,
        retain,
        erase,
        hold,
        level,
        source,
        anon,
        facts,
    };
    match build_personal_category(spec) {
        Ok(def) => Ok(cx.boxed(CategoryHandle(Arc::new(def))).upcast()),
        Err(failure) => throw(&mut cx, failure),
    }
}

/// `personalClassifiedCategory(name, retain, erase, label, level, anon)`
fn declare_classified_category(mut cx: FunctionContext) -> JsResult<JsValue> {
    let name = cx.argument::<JsString>(0)?.value(&mut cx);
    let retain = read_retain(&mut cx, 1, false)?;
    let erase = read_erase(&mut cx, 2)?;
    let label = opt_string(&mut cx, 3)?;
    let level_val = cx.argument::<JsValue>(4)?;
    let level = if level_val.is_a::<JsNull, _>(&mut cx) || level_val.is_a::<JsUndefined, _>(&mut cx)
    {
        None
    } else {
        Some(
            level_val
                .downcast_or_throw::<JsBox<LevelHandle>, _>(&mut cx)?
                .0
                .clone(),
        )
    };
    let anon = opt_string(&mut cx, 5)?;
    let spec = ClassifiedCategorySpec {
        name,
        label,
        retain,
        erase,
        level,
        anon,
    };
    match build_classified_category(spec) {
        Ok(def) => Ok(cx.boxed(CategoryHandle(Arc::new(def))).upcast()),
        Err(failure) => throw(&mut cx, failure),
    }
}

/// `personalPseudonymKey(bytes)` -> `PseudonymKeyHandle`.
fn declare_pseudonym_key(mut cx: FunctionContext) -> JsResult<JsValue> {
    let bytes = cx.argument::<JsUint8Array>(0)?.as_slice(&cx).to_vec();
    match pseudonym_key(bytes) {
        Ok(key) => Ok(cx.boxed(PseudonymKeyHandle(key)).upcast()),
        Err(failure) => throw(&mut cx, failure),
    }
}

/// `personalRefuseKeyJson()`: throw the exact refusal for serializing a `PseudonymKey`.
fn refuse_key_json(mut cx: FunctionContext) -> JsResult<JsValue> {
    throw(&mut cx, refuse_pseudonym_key_json())
}

/// `personalDisclosure(activity, recipient, categories, source, authority)` -> `DisclosureHandle`.
fn declare_disclosure(mut cx: FunctionContext) -> JsResult<JsValue> {
    let activity = cx.argument::<JsString>(0)?.value(&mut cx);
    let recipient = cx.argument::<JsString>(1)?.value(&mut cx);
    let categories = string_vec(&mut cx, 2)?;
    let source = opt_string(&mut cx, 3)?;
    let authority = opt_string(&mut cx, 4)?;
    match build_disclosure(&activity, &recipient, categories, source, authority) {
        Ok(d) => Ok(cx.boxed(DisclosureHandle(d)).upcast()),
        Err(failure) => throw(&mut cx, failure),
    }
}

/// `personalCustomer(name, contact, context)` -> `CustomerHandle`.
fn declare_customer(mut cx: FunctionContext) -> JsResult<JsValue> {
    let name = cx.argument::<JsString>(0)?.value(&mut cx);
    let contact = cx.argument::<JsString>(1)?.value(&mut cx);
    let context = cx.argument::<JsString>(2)?.value(&mut cx);
    Ok(cx
        .boxed(CustomerHandle(Customer::new(name, contact, context)))
        .upcast())
}
