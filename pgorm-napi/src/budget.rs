//! Neon bridge for [`pgorm_bindings::SharedBudget`]: budget creation,
//! reports, scoped exemptions, and attaching budgets to pools, connections,
//! and transactions without mutating the underlying handles.
// [spec:pgorm:req:n-plus-one.budget.bindings]

use std::sync::{
    Arc, Mutex, PoisonError,
    atomic::{AtomicBool, Ordering},
};

use neon::{prelude::*, types::Finalize};
use pgorm::metric::{BudgetExemptionGuard, BudgetReport};
use pgorm_bindings::{BudgetReportData, Dialect, SharedBudget, parse_policy, policy_name};

use crate::{
    connect::{ConnectionHandle, Lender, PoolHandle, TransactionHandle},
    errors::throw,
};

pub(crate) fn export(cx: &mut ModuleContext) -> NeonResult<()> {
    cx.export_function("budgetNew", budget_new)?;
    cx.export_function("budgetPolicy", budget_policy)?;
    cx.export_function("budgetMaxQueries", budget_max_queries)?;
    cx.export_function(
        "budgetMaxRepeatedFingerprint",
        budget_max_repeated_fingerprint,
    )?;
    cx.export_function("budgetReport", budget_report)?;
    cx.export_function("budgetReportAssertWithin", budget_report_assert_within)?;
    cx.export_function("budgetAssertWithin", budget_assert_within)?;
    cx.export_function("budgetAllowRepeated", budget_allow_repeated)?;
    cx.export_function("budgetWithHigherBudget", budget_with_higher_budget)?;
    cx.export_function("budgetExemptionRelease", budget_exemption_release)?;
    cx.export_function("poolWithBudget", pool_with_budget)?;
    cx.export_function("poolDetach", pool_detach)?;
    cx.export_function("connectionWithBudget", connection_with_budget)?;
    cx.export_function("connectionDetach", connection_detach)?;
    cx.export_function("transactionWithBudget", transaction_with_budget)?;
    cx.export_function("transactionDetach", transaction_detach)?;
    Ok(())
}

#[derive(Debug, Clone)]
pub(crate) struct BudgetHandle(pub(crate) SharedBudget);

impl Finalize for BudgetHandle {}

#[derive(Debug)]
struct ExemptionHandle(Mutex<Option<BudgetExemptionGuard>>);

impl Finalize for ExemptionHandle {}

#[derive(Debug)]
struct ReportHandle(BudgetReport);

impl Finalize for ReportHandle {}

fn read_optional_int(
    cx: &mut FunctionContext,
    value: Handle<JsValue>,
    name: &str,
) -> NeonResult<Option<i64>> {
    if value.is_a::<JsUndefined, _>(cx) || value.is_a::<JsNull, _>(cx) {
        return Ok(None);
    }
    if let Ok(num) = value.downcast::<JsNumber, _>(cx) {
        let f = num.value(cx);
        if !f.is_finite() || f.fract() != 0.0 || f < (i64::MIN as f64) || f > (i64::MAX as f64) {
            return cx.throw_type_error(format!("{name} must be an integer"));
        }
        #[allow(clippy::cast_possible_truncation)]
        return Ok(Some(f as i64));
    }
    cx.throw_type_error(format!("{name} must be an integer"))
}

fn read_required_int(
    cx: &mut FunctionContext,
    value: Handle<JsValue>,
    name: &str,
) -> NeonResult<i64> {
    read_optional_int(cx, value, name)?
        .ok_or_else(|| ())
        .or_else(|()| cx.throw_type_error(format!("{name} must be an integer")))
}

fn budget_new(mut cx: FunctionContext) -> JsResult<JsBox<BudgetHandle>> {
    let policy_str = cx.argument::<JsString>(0)?.value(&mut cx);
    let max_queries_val = cx.argument::<JsValue>(1)?;
    let max_rep_val = cx.argument::<JsValue>(2)?;
    let max_queries = read_optional_int(&mut cx, max_queries_val, "maxQueries")?;
    let max_rep = read_optional_int(&mut cx, max_rep_val, "maxRepeatedFingerprint")?;
    let policy = match parse_policy(&policy_str, Dialect::JavaScript) {
        Ok(p) => p,
        Err(f) => return throw(&mut cx, f),
    };
    match SharedBudget::new(policy, max_queries, max_rep, Dialect::JavaScript) {
        Ok(budget) => Ok(cx.boxed(BudgetHandle(budget))),
        Err(f) => throw(&mut cx, f),
    }
}

fn budget_policy(mut cx: FunctionContext) -> JsResult<JsString> {
    let handle = cx.argument::<JsBox<BudgetHandle>>(0)?;
    Ok(cx.string(policy_name(handle.0.policy())))
}

fn budget_max_queries(mut cx: FunctionContext) -> JsResult<JsValue> {
    let handle = cx.argument::<JsBox<BudgetHandle>>(0)?;
    match handle.0.max_queries() {
        #[allow(clippy::cast_precision_loss)]
        Some(n) => Ok(cx.number(n as f64).upcast()),
        None => Ok(cx.null().upcast()),
    }
}

fn budget_max_repeated_fingerprint(mut cx: FunctionContext) -> JsResult<JsValue> {
    let handle = cx.argument::<JsBox<BudgetHandle>>(0)?;
    match handle.0.max_repeated_fingerprint() {
        #[allow(clippy::cast_precision_loss)]
        Some(n) => Ok(cx.number(n as f64).upcast()),
        None => Ok(cx.null().upcast()),
    }
}

fn budget_report(mut cx: FunctionContext) -> JsResult<JsObject> {
    let handle = cx.argument::<JsBox<BudgetHandle>>(0)?;
    let report = handle.0.report();
    let data = BudgetReportData::from_report(&report);

    let obj = cx.empty_object();
    #[allow(clippy::cast_precision_loss)]
    let total = cx.number(data.total_queries as f64);
    obj.prop(&mut cx, "totalQueries").set(total)?;

    let fps = cx.empty_array();
    for (idx, entry) in data.fingerprints.iter().enumerate() {
        let item = cx.empty_object();
        let fp_val: Handle<JsValue> = match entry.fingerprint_value {
            Some(v) => cx.string(format!("{v:016x}")).upcast(),
            None => cx.null().upcast(),
        };
        item.prop(&mut cx, "fingerprintHex").set(fp_val)?;
        let preview = cx.string(&entry.sql_preview);
        item.prop(&mut cx, "sqlPreview").set(preview)?;
        #[allow(clippy::cast_precision_loss)]
        let count = cx.number(entry.count as f64);
        item.prop(&mut cx, "count").set(count)?;
        #[allow(clippy::cast_possible_truncation)]
        fps.set(&mut cx, idx as u32, item)?;
    }
    obj.prop(&mut cx, "fingerprints").set(fps)?;

    let viols = cx.empty_array();
    for (idx, v) in data.violations.iter().enumerate() {
        let item = cx.empty_object();
        let kind = cx.string(v.kind);
        item.prop(&mut cx, "kind").set(kind)?;
        #[allow(clippy::cast_precision_loss)]
        let observed = cx.number(v.observed as f64);
        item.prop(&mut cx, "observed").set(observed)?;
        #[allow(clippy::cast_precision_loss)]
        let limit = cx.number(v.limit as f64);
        item.prop(&mut cx, "limit").set(limit)?;
        let op = cx.string(&v.operation);
        item.prop(&mut cx, "operation").set(op)?;
        let fp_val: Handle<JsValue> = match v.fingerprint_value {
            Some(fp) => cx.string(format!("{fp:016x}")).upcast(),
            None => cx.null().upcast(),
        };
        item.prop(&mut cx, "fingerprintHex").set(fp_val)?;
        let preview: Handle<JsValue> = match &v.sql_preview {
            Some(p) => cx.string(p).upcast(),
            None => cx.null().upcast(),
        };
        item.prop(&mut cx, "sqlPreview").set(preview)?;
        #[allow(clippy::cast_possible_truncation)]
        viols.set(&mut cx, idx as u32, item)?;
    }
    obj.prop(&mut cx, "violations").set(viols)?;

    let boxed = cx.boxed(ReportHandle(report));
    obj.prop(&mut cx, "handle").set(boxed)?;
    Ok(obj)
}

fn budget_report_assert_within(mut cx: FunctionContext) -> JsResult<JsUndefined> {
    let report = cx.argument::<JsBox<ReportHandle>>(0)?;
    let max_q_val = cx.argument::<JsValue>(1)?;
    let max_rep_val = cx.argument::<JsValue>(2)?;
    let max_q = match pgorm_bindings::validate_limit(
        read_optional_int(&mut cx, max_q_val, "maxQueries")?,
        "max_queries",
        Dialect::JavaScript,
    ) {
        Ok(v) => v,
        Err(f) => return throw(&mut cx, f),
    };
    let max_rep = match pgorm_bindings::validate_limit(
        read_optional_int(&mut cx, max_rep_val, "maxRepeatedFingerprint")?,
        "max_repeated_fingerprint",
        Dialect::JavaScript,
    ) {
        Ok(v) => v,
        Err(f) => return throw(&mut cx, f),
    };
    match BudgetReportData::assert_within(&report.0, max_q, max_rep) {
        Ok(()) => Ok(cx.undefined()),
        Err(f) => throw(&mut cx, f),
    }
}

fn budget_assert_within(mut cx: FunctionContext) -> JsResult<JsUndefined> {
    let budget = cx.argument::<JsBox<BudgetHandle>>(0)?;
    let max_q_val = cx.argument::<JsValue>(1)?;
    let max_rep_val = cx.argument::<JsValue>(2)?;
    let max_q = read_optional_int(&mut cx, max_q_val, "maxQueries")?;
    let max_rep = read_optional_int(&mut cx, max_rep_val, "maxRepeatedFingerprint")?;
    match budget.0.assert_within(max_q, max_rep, Dialect::JavaScript) {
        Ok(()) => Ok(cx.undefined()),
        Err(f) => throw(&mut cx, f),
    }
}

fn budget_allow_repeated(mut cx: FunctionContext) -> JsResult<JsBox<ExemptionHandle>> {
    let budget = cx.argument::<JsBox<BudgetHandle>>(0)?;
    let max_rep_val = cx.argument::<JsValue>(1)?;
    let max_rep = read_required_int(&mut cx, max_rep_val, "maxRepeated")?;
    match budget.0.allow_repeated(max_rep, Dialect::JavaScript) {
        Ok(guard) => Ok(cx.boxed(ExemptionHandle(Mutex::new(Some(guard))))),
        Err(f) => throw(&mut cx, f),
    }
}

fn budget_with_higher_budget(mut cx: FunctionContext) -> JsResult<JsBox<ExemptionHandle>> {
    let budget = cx.argument::<JsBox<BudgetHandle>>(0)?;
    let max_q_val = cx.argument::<JsValue>(1)?;
    let max_rep_val = cx.argument::<JsValue>(2)?;
    let max_q = read_optional_int(&mut cx, max_q_val, "maxQueries")?;
    let max_rep = read_optional_int(&mut cx, max_rep_val, "maxRepeatedFingerprint")?;
    match budget
        .0
        .with_higher_budget(max_q, max_rep, Dialect::JavaScript)
    {
        Ok(guard) => Ok(cx.boxed(ExemptionHandle(Mutex::new(Some(guard))))),
        Err(f) => throw(&mut cx, f),
    }
}

fn budget_exemption_release(mut cx: FunctionContext) -> JsResult<JsUndefined> {
    let guard = cx.argument::<JsBox<ExemptionHandle>>(0)?;
    drop(
        guard
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take(),
    );
    Ok(cx.undefined())
}

fn pool_with_budget(mut cx: FunctionContext) -> JsResult<JsBox<PoolHandle>> {
    let pool = cx.argument::<JsBox<PoolHandle>>(0)?;
    let budget = cx.argument::<JsBox<BudgetHandle>>(1)?;
    if let Err(f) = pool.0.ensure_attached() {
        return throw(&mut cx, f);
    }
    if let Err(f) = pool.0.state.ensure_open() {
        return throw(&mut cx, f);
    }
    Ok(cx.boxed(PoolHandle(Lender {
        state: pool.0.state.clone(),
        metered: pool.0.metered.clone(),
        budget: Some(budget.0.inner().clone()),
        detached: Arc::new(AtomicBool::new(false)),
    })))
}

fn pool_detach(mut cx: FunctionContext) -> JsResult<JsUndefined> {
    let pool = cx.argument::<JsBox<PoolHandle>>(0)?;
    pool.0.detached.store(true, Ordering::SeqCst);
    Ok(cx.undefined())
}

fn connection_with_budget(mut cx: FunctionContext) -> JsResult<JsBox<ConnectionHandle>> {
    let conn = cx.argument::<JsBox<ConnectionHandle>>(0)?;
    let budget = cx.argument::<JsBox<BudgetHandle>>(1)?;
    if let Err(f) = conn.ensure_attached() {
        return throw(&mut cx, f);
    }
    if let Err(f) = conn.state.ensure_open() {
        return throw(&mut cx, f);
    }
    Ok(cx.boxed(ConnectionHandle::budgeted(
        conn.state.clone(),
        budget.0.inner().clone(),
    )))
}

fn connection_detach(mut cx: FunctionContext) -> JsResult<JsUndefined> {
    let conn = cx.argument::<JsBox<ConnectionHandle>>(0)?;
    conn.detached.store(true, Ordering::SeqCst);
    Ok(cx.undefined())
}

fn transaction_with_budget(mut cx: FunctionContext) -> JsResult<JsBox<TransactionHandle>> {
    let tx = cx.argument::<JsBox<TransactionHandle>>(0)?;
    let budget = cx.argument::<JsBox<BudgetHandle>>(1)?;
    if let Err(f) = tx.ensure_attached() {
        return throw(&mut cx, f);
    }
    if let Err(f) = tx.state.ensure_open() {
        return throw(&mut cx, f);
    }
    Ok(cx.boxed(TransactionHandle::budgeted(
        tx.state.clone(),
        budget.0.inner().clone(),
    )))
}

fn transaction_detach(mut cx: FunctionContext) -> JsResult<JsUndefined> {
    let tx = cx.argument::<JsBox<TransactionHandle>>(0)?;
    tx.detached.store(true, Ordering::SeqCst);
    Ok(cx.undefined())
}
