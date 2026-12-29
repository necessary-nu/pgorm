//! The native half of the models JavaScript declares.
//!
//! A model is JavaScript data lowered into the statement builders, as
//! pgorm-python's are Python data over its native builders; what it needs
//! from Rust is small and lives here: one spelling of a value's kind, which
//! a declared column and a decoded result column are compared by; the value
//! a created multirange's text, the form a model projects one in, spells;
//! the bounded composition of a prefixed result-column name pgorm's own
//! graph writer mints, so a model graph's aliases are the ones pgorm writes;
//! and the statement pgorm's paginator counts a query's rows with.

#[cfg(test)]
mod parity;
mod shape;

use neon::prelude::*;
use pgorm::pgorm_query::{Asterisk, Expr, Func, Name, Query, SelectStatement, Value};

use crate::{
    codec::Codec,
    errors::throw,
    statements::{self, Node},
    values::{Tag, Tagged, read, write},
};

pub(crate) use shape::{
    CastsHandle, columns, flag, names, property, shape_of_with_personal, table_name, text,
    unique_keys,
};

pub(crate) fn export(cx: &mut ModuleContext) -> NeonResult<()> {
    cx.export_function("modelKindKey", kind_key_of_kind)?;
    cx.export_function("modelValueKey", kind_key_of_value)?;
    cx.export_function("modelReadText", read_text)?;
    cx.export_function("modelResultName", result_name)?;
    cx.export_function("modelCount", count)?;
    cx.export_function("modelLinkedHopAliases", linked_hop_aliases)?;
    cx.export_function("modelValidateAttachAttr", validate_attach_attr)?;
    cx.export_function("modelValidatePerParent", validate_per_parent)?;
    cx.export_function("modelParseTreeStrategy", parse_tree_strategy)?;
    cx.export_function("modelValidateLateralJson", validate_lateral_json)?;
    cx.export_function("modelImmutableUpdate", immutable_update)?;
    cx.export_function("modelImmutableUpsert", immutable_upsert)?;
    shape::export(cx)
}

/// `modelKindKey(kind, array)`: the key of a declared column's kind, an
/// array of it when `array` is true.
fn kind_key_of_kind(mut cx: FunctionContext) -> JsResult<JsString> {
    let kind = cx.argument::<JsValue>(0)?;
    let array = cx.argument::<JsBoolean>(1)?.value(&mut cx);
    let codec = Codec::get(&mut cx)?;
    let tag = read::kind(&mut cx, codec, kind)?;
    let tag = if array {
        Tag::Array(Box::new(tag))
    } else {
        tag
    };
    Ok(cx.string(tag.key()))
}

/// `modelValueKey(value)`: the key of the kind a `Value` declares.
fn kind_key_of_value(mut cx: FunctionContext) -> JsResult<JsString> {
    let value = cx.argument::<JsValue>(0)?;
    let codec = Codec::get(&mut cx)?;
    match read::infer(&mut cx, codec, value)? {
        Some(tagged) => Ok(cx.string(tagged.tag.key())),
        None => read::refuse(&mut cx, "null declares no kind"),
    }
}

/// `modelReadText(kind, text)`: the value `text` spells as a created
/// multirange `kind`. The driver reports a created multirange with no
/// subtype to read its binary form by, so a model projects such a column
/// cast to `text`, as pgorm's `Column::select_as` reads an entity's,
/// and its record reads the text through the declared subtype, as a decoded
/// created range's is read: text the subtype does not read is a
/// `DecodeError`, never a value of another type.
// [spec:pgorm:req:bindings.model-records+2]
// [spec:pgorm:req:bindings.created-ranges+5]
fn read_text(mut cx: FunctionContext) -> JsResult<JsValue> {
    let kind = cx.argument::<JsValue>(0)?;
    let text = cx.argument::<JsString>(1)?.value(&mut cx);
    let codec = Codec::get(&mut cx)?;
    let tag = read::kind(&mut cx, codec, kind)?;
    if !matches!(&tag, Tag::Created(kind) if kind.multirange) {
        return cx.throw_type_error("only a created multirange is read from its text");
    }
    let tagged = Tagged {
        datum: Value::String(Some(Box::new(text))),
        tag,
    };
    write::plain(&mut cx, codec, &tagged)
}

/// `modelResultName(prefix, column)`: the result-set name of `column` under
/// `prefix`, composed by pgorm's own `result_column_name`, so a model graph's
/// aliases are the ones `SelectGraph` writes.
// [spec:pgorm:req:bindings.graphs+2]
fn result_name(mut cx: FunctionContext) -> JsResult<JsString> {
    let prefix = cx.argument::<JsString>(0)?.value(&mut cx);
    let column = cx.argument::<JsString>(1)?.value(&mut cx);
    Ok(cx.string(pgorm::result_column_name(&prefix, &column)))
}

// [spec:pgorm:req:n-plus-one.batch-primitives.bindings]
fn linked_hop_aliases(mut cx: FunctionContext) -> JsResult<JsArray> {
    let raw = cx.argument::<JsNumber>(0)?.value(&mut cx);
    if !raw.is_finite() || raw.fract() != 0.0 || raw < 0.0 {
        return cx.throw_type_error("a hop count is a non-negative integer");
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let count = raw as usize;
    let aliases = match pgorm_bindings::linked_hop_aliases(count) {
        Ok(list) => list,
        Err(failure) => return throw(&mut cx, failure),
    };
    let out = cx.empty_array();
    for (idx, alias) in aliases.into_iter().enumerate() {
        let s = cx.string(alias);
        #[allow(clippy::cast_possible_truncation)]
        out.set(&mut cx, idx as u32, s)?;
    }
    Ok(out)
}

// [spec:pgorm:req:n-plus-one.batch-primitives.bindings]
fn validate_attach_attr(mut cx: FunctionContext) -> JsResult<JsString> {
    let name = cx.argument::<JsString>(0)?.value(&mut cx);
    match pgorm_bindings::validate_attach_attribute(&name) {
        Ok(valid) => Ok(cx.string(valid)),
        Err(failure) => throw(&mut cx, failure),
    }
}

fn optional_js_int(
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

// [spec:pgorm:req:n-plus-one.per-parent-limit.bindings]
fn validate_per_parent(mut cx: FunctionContext) -> JsResult<JsArray> {
    let limit_val = cx.argument::<JsValue>(0)?;
    let offset_val = cx.argument::<JsValue>(1)?;
    let has_whole_batch = cx.argument::<JsBoolean>(2)?.value(&mut cx);
    let is_to_many = cx.argument::<JsBoolean>(3)?.value(&mut cx);
    let limit = optional_js_int(&mut cx, limit_val, "limitPerParent")?;
    let offset = optional_js_int(&mut cx, offset_val, "offsetPerParent")?;
    let (lim, off) = match pgorm_bindings::validate_per_parent_slice(
        limit,
        offset,
        has_whole_batch,
        is_to_many,
        pgorm_bindings::Dialect::JavaScript,
    ) {
        Ok(pair) => pair,
        Err(failure) => return throw(&mut cx, failure),
    };
    let out = cx.empty_array();
    #[allow(clippy::cast_precision_loss)]
    let lim_js: Handle<JsValue> = match lim {
        Some(v) => cx.number(v as f64).upcast(),
        None => cx.null().upcast(),
    };
    #[allow(clippy::cast_precision_loss)]
    let off_js: Handle<JsValue> = match off {
        Some(v) => cx.number(v as f64).upcast(),
        None => cx.null().upcast(),
    };
    out.set(&mut cx, 0, lim_js)?;
    out.set(&mut cx, 1, off_js)?;
    Ok(out)
}

// [spec:pgorm:req:n-plus-one.tree.bindings]
fn parse_tree_strategy(mut cx: FunctionContext) -> JsResult<JsString> {
    let raw = cx.argument::<JsValue>(0)?;
    let Ok(str_val) = raw.downcast::<JsString, _>(&mut cx) else {
        return cx.throw_type_error("strategy must be a string");
    };
    let name = str_val.value(&mut cx);
    match pgorm_bindings::parse_tree_strategy(&name, pgorm_bindings::Dialect::JavaScript) {
        Ok(valid) => Ok(cx.string(valid)),
        Err(failure) => throw(&mut cx, failure),
    }
}

// [spec:pgorm:req:n-plus-one.tree.bindings]
fn validate_lateral_json(mut cx: FunctionContext) -> JsResult<JsUndefined> {
    let entries = cx.argument::<JsArray>(0)?.to_vec(&mut cx)?;
    let mut columns = Vec::with_capacity(entries.len());
    for entry in entries {
        let arr = entry.downcast_or_throw::<JsArray, _>(&mut cx)?;
        let field = arr.get::<JsString, _, _>(&mut cx, 0)?.value(&mut cx);
        let kind = arr.get::<JsString, _, _>(&mut cx, 1)?.value(&mut cx);
        let masked = arr.get::<JsBoolean, _, _>(&mut cx, 2)?.value(&mut cx);
        columns.push((field, kind, masked));
    }
    match pgorm_bindings::validate_lateral_json_columns(&columns) {
        Ok(()) => Ok(cx.undefined()),
        Err(failure) => throw(&mut cx, failure),
    }
}

fn immutable_pairs(cx: &mut FunctionContext, index: usize) -> NeonResult<Vec<(String, String)>> {
    let mut pairs = Vec::new();
    for entry in cx.argument::<JsArray>(index)?.to_vec(cx)? {
        let parts = entry.downcast_or_throw::<JsArray, _>(cx)?.to_vec(cx)?;
        let [field, column] = parts.as_slice() else {
            return cx.throw_type_error("an immutable column entry is [field, column]");
        };
        pairs.push((text(cx, *field, "field")?, text(cx, *column, "column")?));
    }
    Ok(pairs)
}

/// `modelImmutableUpdate(table, immutables, fields)`: refuse an update setting
/// an immutable column, matching Rust's `Error::ImmutableColumn`.
fn immutable_update(mut cx: FunctionContext) -> JsResult<JsUndefined> {
    let table = cx.argument::<JsString>(0)?.value(&mut cx);
    let immutables = immutable_pairs(&mut cx, 1)?;
    for field in cx.argument::<JsArray>(2)?.to_vec(&mut cx)? {
        let field = text(&mut cx, field, "field")?;
        if let Some((_, column)) = immutables.iter().find(|(f, _)| f == &field) {
            return throw(&mut cx, pgorm_bindings::scope::immutable(&table, column));
        }
    }
    Ok(cx.undefined())
}

/// `modelImmutableUpsert(table, immutables, action)`: refuse an
/// `ON CONFLICT .. DO UPDATE SET` assigning an immutable column.
fn immutable_upsert(mut cx: FunctionContext) -> JsResult<JsUndefined> {
    let table = cx.argument::<JsString>(0)?.value(&mut cx);
    let immutables = immutable_pairs(&mut cx, 1)?;
    let action = cx.argument::<JsValue>(2)?;
    let clause = statements::conflict_clause(&mut cx, action)?;
    for name in clause.updated_columns() {
        let name = name.to_string();
        if immutables.iter().any(|(_, column)| column == &name) {
            return throw(&mut cx, pgorm_bindings::scope::immutable(&table, &name));
        }
    }
    Ok(cx.undefined())
}

/// The statement counting the rows `query` reads, as pgorm's paginator
/// counts them: its limit, offset and ordering dropped, and the rest read as
/// a subquery, `SELECT COUNT(*) AS "num_items" FROM (..) AS "sub_query"`.
// [spec:pgorm:req:bindings.pagination]
pub(crate) fn counted(mut query: SelectStatement) -> SelectStatement {
    query.reset_limit().reset_offset().clear_order_by();
    Query::select()
        .expr_as(Func::count(Expr::col(Asterisk)), Name::runtime("num_items"))
        .from_subquery(query, Name::runtime("sub_query"))
        .to_owned()
}

/// `modelCount(select)`: the counting statement of a `Select`.
fn count(mut cx: FunctionContext) -> JsResult<JsBox<Node>> {
    let value = cx.argument::<JsValue>(0)?;
    match statements::node(&mut cx, value) {
        Some(Node::Select(select)) => Ok(cx.boxed(Node::Select(counted(select)))),
        _ => cx.throw_type_error("only a Select's rows are counted"),
    }
}
