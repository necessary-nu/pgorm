//! Neon bridge for single-connection pipelined `batch(operations)` backed by
//! [`pgorm_bindings::execute_batch`].
// [spec:pgorm:req:n-plus-one.wire-pipeline.bindings]

use neon::prelude::*;
use pgorm_bindings::{BatchItem, BatchMode, BatchResult, execute_batch, parse_batch_mode};

use super::{
    DIALECT,
    job::{JobHandle, Output, Settled},
};
use crate::{
    codec::Codec,
    errors::{Failure, throw},
    params::{self, Param},
    rows::{self, Decoded},
    statements,
    values::read,
};

pub(super) fn export(cx: &mut ModuleContext) -> NeonResult<()> {
    cx.export_function("batchJob", batch_job)?;
    Ok(())
}

#[derive(Debug)]
enum DecodedBatchItem {
    Rows(Decoded),
    Row(Decoded),
    OptionalRow(Option<Decoded>),
    Affected(u64),
}

struct BatchOutput(Vec<DecodedBatchItem>);

impl Settled for BatchOutput {
    fn into_js<'cx>(self: Box<Self>, cx: &mut Cx<'cx>) -> JsResult<'cx, JsValue> {
        let out = cx.empty_array();
        for (idx, item) in self.0.into_iter().enumerate() {
            let pair = cx.empty_array();
            match item {
                DecodedBatchItem::Rows(decoded) => {
                    let tag = cx.string("all");
                    let val = rows::to_js(cx, decoded)?;
                    pair.set(cx, 0, tag)?;
                    pair.set(cx, 1, val)?;
                }
                DecodedBatchItem::Row(decoded) => {
                    let tag = cx.string("one");
                    let val = rows::to_js(cx, decoded)?;
                    pair.set(cx, 0, tag)?;
                    pair.set(cx, 1, val)?;
                }
                DecodedBatchItem::OptionalRow(Some(decoded)) => {
                    let tag = cx.string("optional");
                    let val = rows::to_js(cx, decoded)?;
                    pair.set(cx, 0, tag)?;
                    pair.set(cx, 1, val)?;
                }
                DecodedBatchItem::OptionalRow(None) => {
                    let tag = cx.string("optional_none");
                    let val = cx.null();
                    pair.set(cx, 0, tag)?;
                    pair.set(cx, 1, val)?;
                }
                DecodedBatchItem::Affected(count) => {
                    let tag = cx.string("execute");
                    #[allow(clippy::cast_precision_loss)]
                    if count > (1 << 53) - 1 {
                        return throw(
                            cx,
                            Failure::Decode(format!(
                                "{count} rows is past the integers a number holds exactly"
                            )),
                        );
                    }
                    #[allow(clippy::cast_precision_loss)]
                    let val = cx.number(count as f64);
                    pair.set(cx, 0, tag)?;
                    pair.set(cx, 1, val)?;
                }
            }
            #[allow(clippy::cast_possible_truncation)]
            out.set(cx, idx as u32, pair)?;
        }
        Ok(out.upcast())
    }
}

fn compile_entry<'a>(
    cx: &mut FunctionContext<'a>,
    codec: Codec<'a>,
    entry: Handle<'a, JsValue>,
) -> NeonResult<BatchItem<Param>> {
    let arr = entry.downcast_or_throw::<JsArray, _>(cx)?;
    let mode_str = arr
        .get::<JsString, _, _>(cx, 0)?
        .value(cx);
    let mode: BatchMode = match parse_batch_mode(&mode_str) {
        Ok(m) => m,
        Err(failure) => return throw(cx, failure),
    };
    let sql_val = arr.get::<JsValue, _, _>(cx, 1)?;
    let (sql, params) = if let Ok(node) = sql_val.downcast::<JsBox<statements::Node>, _>(cx) {
        let (sql, values) = statements::compile(cx, &node)?;
        if sql.contains('\0') {
            return read::refuse(cx, "statement text cannot contain NUL");
        }
        let params = values
            .0
            .into_iter()
            .map(|value| Param::Value(pgorm::ValueHolder(value)))
            .collect();
        (sql, params)
    } else {
        let sql = read::sql(cx, sql_val)?;
        let values = arr.get::<JsArray, _, _>(cx, 2)?;
        let params = params::read(cx, codec, values)?;
        (sql, params)
    };
    Ok(BatchItem { sql, params, mode })
}

/// `batchJob(entries, tagged)`: build a single [`JobHandle`] running all
/// `entries` via [`pgorm_bindings::execute_batch`] over one connection or
/// transaction handle.
fn batch_job(mut cx: FunctionContext) -> JsResult<JsBox<JobHandle>> {
    let entries = cx.argument::<JsArray>(0)?.to_vec(&mut cx)?;
    let tagged = cx.argument::<JsBoolean>(1)?.value(&mut cx);
    let codec = Codec::get(&mut cx)?;
    let mut items = Vec::with_capacity(entries.len());
    for entry in entries {
        items.push(compile_entry(&mut cx, codec, entry)?);
    }
    let job: super::job::Job = Box::new(move |db, secrets| {
        Box::pin(async move {
            let results = execute_batch(db, items, secrets, DIALECT).await?;
            let mut decoded = Vec::with_capacity(results.len());
            for outcome in results {
                match outcome {
                    BatchResult::Rows(rows) => {
                        decoded.push(DecodedBatchItem::Rows(rows::decode(&rows, tagged)?));
                    }
                    BatchResult::Row(row) => {
                        decoded.push(DecodedBatchItem::Row(rows::decode(&[row], tagged)?));
                    }
                    BatchResult::OptionalRow(Some(row)) => {
                        decoded.push(DecodedBatchItem::OptionalRow(Some(rows::decode(
                            &[row],
                            tagged,
                        )?)));
                    }
                    BatchResult::OptionalRow(None) => {
                        decoded.push(DecodedBatchItem::OptionalRow(None));
                    }
                    BatchResult::Affected(count) => {
                        decoded.push(DecodedBatchItem::Affected(count));
                    }
                }
            }
            Ok(Box::new(BatchOutput(decoded)) as Output)
        })
    });
    Ok(cx.boxed(JobHandle::new(job)))
}
