//! A statement's rows handed to JavaScript a column at a time: each column an
//! array of its values in row order, which `lib/value-columns.js` finishes and
//! `lib/operations.js` makes rows of, each an object keyed by column name.
//!
//! A value made and placed in an array alone costs two Node-API calls, and a
//! `Decimal`, a `Uuid`, an instant or a JSON document a call into JavaScript
//! besides. So each column is decoded on the runtime thread into the form
//! JavaScript builds its values from; its values are handed to `gather` as
//! the arguments of one call per block, and built by `finish` in one loop per
//! column. A column of JSON crosses as the text of one array, which a single
//! `JSON.parse` reads.

use fallible_iterator::FallibleIterator;
use jiff::{
    Timestamp,
    civil::{Date, DateTime, Time},
};
use neon::{
    prelude::*,
    types::{JsBigInt, JsBigInt64Array, JsInt32Array, JsUint8Array},
};
use pgorm::pgorm_query::{ArrayType, Interval, base_type};
use pgorm_bindings::{ExactDecimalText, ExactJsonText};
use pgorm_driver::{
    Row,
    types::{FromSql, Kind, Type},
};
use uuid::Uuid;

use crate::{
    codec::{Codec, Columns},
    decode::{self, CodecError},
    errors::Failure,
    values::{Tag, Tagged, write},
};

/// How many values one call to `gather` takes, well inside the arguments a
/// call may carry.
const BLOCK: usize = 8192;

/// How long a column's JSON text grows before the next document starts
/// another, so that no one string nears the longest JavaScript holds.
const SEGMENT: usize = 1 << 24;

/// A result decoded on the runtime thread: its column names, each column's
/// kind and values, its row count, and whether its values read as tagged
/// `Value`s.
#[derive(Debug, Default)]
pub(crate) struct Decoded {
    names: Vec<String>,
    kinds: Vec<Tag>,
    columns: Vec<Column>,
    count: usize,
    tagged: bool,
}

/// One column's values, in the form they cross in.
#[derive(Debug)]
enum Column {
    /// Each value as the binding converts any value, or as a tagged `Value`.
    Values(Vec<Tagged>),
    Bools(Vec<Option<bool>>),
    Numbers(ArrayType, Vec<Option<f64>>),
    BigInts(Vec<Option<i64>>),
    /// The values' texts end to end, and where each ends, `None` for NULL.
    Texts {
        built: Built,
        text: String,
        ends: Vec<Option<usize>>,
    },
    /// Raw bytes end to end, and each value's byte length (`-1` for NULL).
    Bytes {
        data: Vec<u8>,
        lengths: Vec<i32>,
    },
    /// Packed `DATE` values: `(year << 9) | (month << 5) | day`, `0` for NULL
    /// because valid months are `1..=12`.
    Dates(Vec<i32>),
    /// Packed `TIME` pairs `[hms, usec]`, `hms = -1` for NULL.
    Times(Vec<i32>),
    /// Packed `TIMESTAMP` triples `[packed_date, hms, usec]`, `packed_date = 0`
    /// for NULL.
    DateTimes(Vec<i32>),
    /// Each instant's nanoseconds since the epoch.
    Instants(Vec<Option<i128>>),
    /// `INTERVAL` columns: `[present, months, days]` triples plus `microseconds`.
    Intervals {
        parts: Vec<i32>,
        microseconds: Vec<i64>,
    },
    /// The documents as the text of one JSON array per segment, NULL as
    /// `null`, and whether any holds an integer past 2^53 - 1.
    Json {
        segments: Vec<String>,
        wide: bool,
    },
    /// A 1D PostgreSQL array column: per-row lengths (`-1` for SQL NULL) over
    /// all non-NULL arrays' elements flattened into one inner column.
    Array {
        lengths: Vec<i32>,
        elements: Box<Column>,
    },
}

fn pack_date(date: Date) -> i32 {
    (i32::from(date.year()) << 9) | (i32::from(date.month()) << 5) | i32::from(date.day())
}

fn pack_time(hour: i8, minute: i8, second: i8, subsec_nanosecond: i32) -> (i32, i32) {
    let hms = (i32::from(hour) << 12) | (i32::from(minute) << 6) | i32::from(second);
    (hms, subsec_nanosecond / 1_000)
}

/// What JavaScript makes of a text column's values.
#[derive(Debug, Clone, Copy)]
enum Built {
    String,
    Label,
    Decimal,
    Uuid,
}

impl Column {
    /// The column a result column of `kind` decodes into, its values plain
    /// unless `tagged`.
    fn of(kind: &Tag, tagged: bool, rows: usize) -> Self {
        let texts = |built| Self::Texts {
            built,
            text: String::new(),
            ends: Vec::with_capacity(rows),
        };
        match kind {
            _ if tagged => Self::Values(Vec::with_capacity(rows)),
            Tag::Enum(_) => texts(Built::Label),
            Tag::Scalar(ArrayType::String) => texts(Built::String),
            Tag::Scalar(ArrayType::Decimal) => texts(Built::Decimal),
            Tag::Scalar(ArrayType::Uuid) => texts(Built::Uuid),
            Tag::Scalar(ArrayType::Bool) => Self::Bools(Vec::with_capacity(rows)),
            Tag::Scalar(
                kind @ (ArrayType::TinyInt
                | ArrayType::SmallInt
                | ArrayType::Int
                | ArrayType::Unsigned
                | ArrayType::Float
                | ArrayType::Double),
            ) => Self::Numbers(kind.clone(), Vec::with_capacity(rows)),
            Tag::Scalar(ArrayType::BigInt) => Self::BigInts(Vec::with_capacity(rows)),
            Tag::Scalar(ArrayType::Bytes) => Self::Bytes {
                data: Vec::new(),
                lengths: Vec::with_capacity(rows),
            },
            Tag::Scalar(ArrayType::Date) => Self::Dates(Vec::with_capacity(rows)),
            Tag::Scalar(ArrayType::Time) => Self::Times(Vec::with_capacity(rows.saturating_mul(2))),
            Tag::Scalar(ArrayType::DateTime) => {
                Self::DateTimes(Vec::with_capacity(rows.saturating_mul(3)))
            }
            Tag::Scalar(ArrayType::DateTimeWithTimeZone) => {
                Self::Instants(Vec::with_capacity(rows))
            }
            Tag::Scalar(ArrayType::Interval) => Self::Intervals {
                parts: Vec::with_capacity(rows.saturating_mul(3)),
                microseconds: Vec::with_capacity(rows),
            },
            Tag::Scalar(ArrayType::Json) => Self::Json {
                segments: vec![String::from("[")],
                wide: false,
            },
            Tag::Array(element) => Self::Array {
                lengths: Vec::with_capacity(rows),
                elements: Box::new(Self::of(element, false, 0)),
            },
            _ => Self::Values(Vec::with_capacity(rows)),
        }
    }

    /// Close open JSON array segments after all rows have been read.
    fn close(&mut self) {
        match self {
            Self::Json { segments, .. } => {
                if let Some(last) = segments.last_mut() {
                    last.push(']');
                }
            }
            Self::Array { elements, .. } => elements.close(),
            _ => {}
        }
    }

    /// Decode one value of a column of type `ty` into the column, by the
    /// codec `decode::decode` reads a value of its kind with.
    fn read(&mut self, ty: &Type, raw: Option<&[u8]>) -> Result<(), CodecError> {
        let base = base_type(ty);
        match self {
            Self::Values(values) => values.push(decode::decode(ty, raw)?),
            Self::Bools(values) => {
                values.push(raw.map(|raw| bool::from_sql(base, raw)).transpose()?)
            }
            Self::Numbers(kind, values) => {
                let kind = &*kind;
                values.push(raw.map(|raw| number(base, kind, raw)).transpose()?);
            }
            Self::BigInts(values) => {
                values.push(raw.map(|raw| i64::from_sql(base, raw)).transpose()?)
            }
            Self::Bytes { data, lengths } => match raw {
                Some(raw) => {
                    let bytes = <&[u8]>::from_sql(base, raw)?;
                    let len =
                        i32::try_from(bytes.len()).map_err(|_| "bytea value exceeds 2 GiB")?;
                    data.extend_from_slice(bytes);
                    lengths.push(len);
                }
                None => lengths.push(-1),
            },
            Self::Dates(values) => match raw {
                Some(raw) => values.push(pack_date(Date::from_sql(base, raw)?)),
                None => values.push(0),
            },
            Self::Times(values) => match raw {
                Some(raw) => {
                    let time = Time::from_sql(base, raw)?;
                    let (hms, usec) = pack_time(
                        time.hour(),
                        time.minute(),
                        time.second(),
                        time.subsec_nanosecond(),
                    );
                    values.extend_from_slice(&[hms, usec]);
                }
                None => values.extend_from_slice(&[-1, 0]),
            },
            Self::DateTimes(values) => match raw {
                Some(raw) => {
                    let dt = DateTime::from_sql(base, raw)?;
                    let (hms, usec) =
                        pack_time(dt.hour(), dt.minute(), dt.second(), dt.subsec_nanosecond());
                    values.extend_from_slice(&[pack_date(dt.date()), hms, usec]);
                }
                None => values.extend_from_slice(&[0, 0, 0]),
            },
            Self::Instants(values) => values.push(
                raw.map(|raw| {
                    Timestamp::from_sql(base, raw).map(|instant| instant.as_nanosecond())
                })
                .transpose()?,
            ),
            Self::Intervals {
                parts,
                microseconds,
            } => match raw {
                Some(raw) => {
                    let interval = Interval::from_sql(base, raw)?;
                    parts.extend_from_slice(&[1, interval.months, interval.days]);
                    microseconds.push(interval.microseconds);
                }
                None => {
                    parts.extend_from_slice(&[0, 0, 0]);
                    microseconds.push(0);
                }
            },
            Self::Texts { built, text, ends } => {
                let Some(raw) = raw else {
                    ends.push(None);
                    return Ok(());
                };
                match built {
                    Built::String => text.push_str(<&str>::from_sql(base, raw)?),
                    Built::Label => text.push_str(decode::label(raw)?),
                    Built::Decimal => ExactDecimalText::from_sql(base, raw)?.push_to(text),
                    Built::Uuid => text.push_str(
                        Uuid::from_sql(base, raw)?
                            .hyphenated()
                            .encode_lower(&mut Uuid::encode_buffer()),
                    ),
                }
                ends.push(Some(text.len()));
            }
            Self::Json { segments, wide } => {
                let json = raw
                    .map(|raw| ExactJsonText::from_sql(base, raw))
                    .transpose()?;
                if segments
                    .last()
                    .is_none_or(|segment| segment.len() > SEGMENT)
                {
                    if let Some(full) = segments.last_mut() {
                        full.push(']');
                    }
                    segments.push(String::from("["));
                }
                let Some(segment) = segments.last_mut() else {
                    return Ok(());
                };
                if segment.len() > 1 {
                    segment.push(',');
                }
                match json {
                    Some(json) => {
                        json.push_to(segment);
                        *wide |= json.wide_integers();
                    }
                    None => segment.push_str("null"),
                }
            }
            Self::Array { lengths, elements } => {
                let Kind::Array(member) = base.kind() else {
                    return Err("expected an array".into());
                };
                let member = base_type(member);
                let Some(raw) = raw else {
                    lengths.push(-1);
                    return Ok(());
                };
                let array = pgorm_bindings::one_dimensional(raw)?;
                let mut count: i32 = 0;
                let mut items = array.values();
                while let Some(item) = items.next()? {
                    elements.read(member, item)?;
                    count = count
                        .checked_add(1)
                        .ok_or("array has more elements than fit in i32")?;
                }
                lengths.push(count);
            }
        }
        Ok(())
    }
}

/// A number of `kind` as JavaScript's number, which holds each exactly.
fn number(ty: &Type, kind: &ArrayType, raw: &[u8]) -> Result<f64, CodecError> {
    Ok(match kind {
        ArrayType::TinyInt => f64::from(i8::from_sql(ty, raw)?),
        ArrayType::SmallInt => f64::from(i16::from_sql(ty, raw)?),
        ArrayType::Int => f64::from(i32::from_sql(ty, raw)?),
        ArrayType::Unsigned => f64::from(u32::from_sql(ty, raw)?),
        ArrayType::Float => f64::from(f32::from_sql(ty, raw)?),
        _ => f64::from_sql(ty, raw)?,
    })
}

/// A statement's rows decoded, each value plain or, where `tagged`, a value
/// with its kind.
// [spec:pgorm:req:bindings.rows]
pub(crate) fn decode(rows: &[Row], tagged: bool) -> Result<Decoded, Failure> {
    let Some(first) = rows.first() else {
        return Ok(Decoded::default());
    };
    let names = decode::names(first)?;
    let mut kinds = Vec::with_capacity(names.len());
    let mut columns: Vec<Column> = Vec::with_capacity(names.len());
    for (at, row) in rows.iter().enumerate() {
        for (index, description) in row.columns().iter().enumerate() {
            let ty = description.type_();
            let undecodable = |error| decode::undecodable(row, index, &error);
            if at == 0 {
                let kind = decode::kind(ty).map_err(undecodable)?;
                columns.push(Column::of(&kind, tagged, rows.len()));
                kinds.push(kind);
            }
            let raw = decode::raw(row, index)?;
            if let Some(column) = columns.get_mut(index) {
                column.read(ty, raw).map_err(undecodable)?;
            }
        }
    }
    for column in &mut columns {
        column.close();
    }
    Ok(Decoded {
        names,
        kinds,
        columns,
        count: rows.len(),
        tagged,
    })
}

fn index(index: usize) -> u32 {
    u32::try_from(index).unwrap_or(u32::MAX)
}

/// One value as JavaScript: plain, or the module's `Value` when the caller
/// asked for tagged rows.
pub(crate) fn value<'cx>(
    cx: &mut Cx<'cx>,
    codec: Codec<'cx>,
    value: Tagged,
    tagged: bool,
) -> JsResult<'cx, JsValue> {
    if tagged {
        let boxed = cx.boxed(value);
        codec.make(cx, ("value", boxed))
    } else {
        write::plain(cx, codec, &value)
    }
}

/// Each column's kind as `Tag::key` spells it, read off the first
/// row: every row of a column holds its type's kind, NULLs included.
pub(crate) fn kinds<'cx>(cx: &mut Cx<'cx>, row: Option<&[Tagged]>) -> JsResult<'cx, JsArray> {
    let row = row.unwrap_or_default();
    let kinds = JsArray::new(cx, row.len());
    for (at, value) in row.iter().enumerate() {
        let kind = value.tag.key();
        let kind = cx.string(kind);
        kinds.set(cx, index(at), kind)?;
    }
    Ok(kinds)
}

/// An array built a block of values at a time by `gather`.
struct Gathered<'cx> {
    gather: Handle<'cx, JsFunction>,
    /// The array so far, `null` before the first block, then the block.
    args: Vec<Handle<'cx, JsValue>>,
}

impl<'cx> Gathered<'cx> {
    fn new(cx: &mut Cx<'cx>, gather: Handle<'cx, JsFunction>, values: usize) -> Self {
        let mut args = Vec::with_capacity(values.min(BLOCK) + 1);
        args.push(cx.null().upcast());
        Self { gather, args }
    }

    fn push(&mut self, cx: &mut Cx<'cx>, value: Handle<'cx, JsValue>) -> NeonResult<()> {
        self.args.push(value);
        if self.args.len() > BLOCK {
            self.flush(cx)?;
        }
        Ok(())
    }

    fn flush(&mut self, cx: &mut Cx<'cx>) -> NeonResult<()> {
        let this = cx.undefined();
        let array = self.gather.call(cx, this, &self.args)?;
        self.args.clear();
        self.args.push(array);
        Ok(())
    }

    fn finish(mut self, cx: &mut Cx<'cx>) -> JsResult<'cx, JsValue> {
        self.flush(cx)?;
        Ok(self.args[0])
    }
}

pub(crate) fn names<'cx>(cx: &mut Cx<'cx>, names: &[String]) -> JsResult<'cx, JsArray> {
    let list = JsArray::new(cx, names.len());
    for (at, name) in names.iter().enumerate() {
        let name = cx.string(name);
        list.set(cx, index(at), name)?;
    }
    Ok(list)
}

/// One row's values as an array, in column order.
pub(crate) fn values<'cx>(
    cx: &mut Cx<'cx>,
    codec: Codec<'cx>,
    row: Vec<Tagged>,
    tagged: bool,
) -> JsResult<'cx, JsArray> {
    let values = JsArray::new(cx, row.len());
    for (column, item) in row.into_iter().enumerate() {
        let item = value(cx, codec, item, tagged)?;
        values.set(cx, index(column), item)?;
    }
    Ok(values)
}

/// Each of `values` made by `make`, or `null`, gathered into one array.
fn each<'cx, T>(
    cx: &mut Cx<'cx>,
    gather: Handle<'cx, JsFunction>,
    values: Vec<Option<T>>,
    make: impl Fn(&mut Cx<'cx>, T) -> Handle<'cx, JsValue>,
) -> NeonResult<Gathered<'cx>> {
    let mut array = Gathered::new(cx, gather, values.len());
    let null = cx.null().upcast();
    for value in values {
        let value = match value {
            Some(value) => make(cx, value),
            None => null,
        };
        array.push(cx, value)?;
    }
    Ok(array)
}

/// A column as the array `finish` builds its values in, and what it builds
/// them as: nothing, `decimal`, `uuid`, `instant`, or `json`, `json-wide`
/// where a document holds an integer past 2^53 - 1.
fn column<'cx>(
    cx: &mut Cx<'cx>,
    codec: Codec<'cx>,
    gather: Handle<'cx, JsFunction>,
    column: Column,
    tagged: bool,
) -> NeonResult<(Handle<'cx, JsValue>, &'static str)> {
    let (array, built) = match column {
        Column::Values(values) => {
            let mut array = Gathered::new(cx, gather, values.len());
            for item in values {
                let item = value(cx, codec, item, tagged)?;
                array.push(cx, item)?;
            }
            (array, "")
        }
        Column::Bools(values) => {
            let (yes, no) = (cx.boolean(true).upcast(), cx.boolean(false).upcast());
            (
                each(
                    cx,
                    gather,
                    values,
                    move |_, flag| if flag { yes } else { no },
                )?,
                "",
            )
        }
        Column::Numbers(_, values) => (
            each(cx, gather, values, |cx, number| cx.number(number).upcast())?,
            "",
        ),
        Column::BigInts(values) => (
            each(cx, gather, values, |cx, number| {
                JsBigInt::from_i64(cx, number).upcast()
            })?,
            "",
        ),
        Column::Bytes { data, lengths } => {
            let pair = JsArray::new(cx, 2);
            let bytes = JsUint8Array::from_slice(cx, &data)?;
            let lengths = JsInt32Array::from_slice(cx, &lengths)?;
            pair.set(cx, 0, bytes)?;
            pair.set(cx, 1, lengths)?;
            return Ok((pair.upcast(), "bytes"));
        }
        Column::Dates(packed) => {
            return Ok((JsInt32Array::from_slice(cx, &packed)?.upcast(), "date"));
        }
        Column::Times(packed) => {
            return Ok((JsInt32Array::from_slice(cx, &packed)?.upcast(), "time"));
        }
        Column::DateTimes(packed) => {
            return Ok((JsInt32Array::from_slice(cx, &packed)?.upcast(), "datetime"));
        }
        Column::Instants(values) => (
            each(cx, gather, values, |cx, nanoseconds| {
                JsBigInt::from_i128(cx, nanoseconds).upcast()
            })?,
            "instant",
        ),
        Column::Intervals {
            parts,
            microseconds,
        } => {
            let pair = JsArray::new(cx, 2);
            let parts = JsInt32Array::from_slice(cx, &parts)?;
            let micros = JsBigInt64Array::from_slice(cx, &microseconds)?;
            pair.set(cx, 0, parts)?;
            pair.set(cx, 1, micros)?;
            return Ok((pair.upcast(), "interval"));
        }
        Column::Texts { built, text, ends } => {
            let mut array = Gathered::new(cx, gather, ends.len());
            let null = cx.null().upcast();
            let mut start = 0;
            for end in ends {
                let item = match end {
                    Some(end) => {
                        let item = cx.string(text.get(start..end).unwrap_or_default());
                        start = end;
                        item.upcast()
                    }
                    None => null,
                };
                array.push(cx, item)?;
            }
            let built = match built {
                Built::String | Built::Label => "",
                Built::Decimal => "decimal",
                Built::Uuid => "uuid",
            };
            (array, built)
        }
        Column::Json { segments, wide } => {
            let array = JsArray::new(cx, segments.len());
            for (at, segment) in segments.iter().enumerate() {
                let segment = cx.string(segment);
                array.set(cx, index(at), segment)?;
            }
            return Ok((array.upcast(), if wide { "json-wide" } else { "json" }));
        }
        Column::Array { lengths, elements } => {
            let (inner, inner_built) = self::column(cx, codec, gather, *elements, false)?;
            let triple = JsArray::new(cx, 3);
            let lengths = JsInt32Array::from_slice(cx, &lengths)?;
            let inner_built = cx.string(inner_built);
            triple.set(cx, 0, lengths)?;
            triple.set(cx, 1, inner)?;
            triple.set(cx, 2, inner_built)?;
            return Ok((triple.upcast(), "array"));
        }
    };
    Ok((array.finish(cx)?, built))
}

/// `[names, columns, kinds, count]`: each column an array of its values in
/// row order, and each column's kind for a model to hold to its declaration.
// [spec:pgorm:req:bindings.rows]
// [spec:pgorm:req:napi.records]
// [spec:pgorm:req:bindings.model-records+2]
pub(crate) fn to_js<'cx>(cx: &mut Cx<'cx>, decoded: Decoded) -> JsResult<'cx, JsValue> {
    let codec = Codec::get(cx)?;
    let Columns { gather, finish } = Columns::get(cx)?;
    let names = names(cx, &decoded.names)?;
    let kinds = JsArray::new(cx, decoded.kinds.len());
    for (at, kind) in decoded.kinds.iter().enumerate() {
        let kind = cx.string(kind.key());
        kinds.set(cx, index(at), kind)?;
    }
    let columns = JsArray::new(cx, decoded.columns.len());
    let mut builds = Vec::with_capacity(decoded.columns.len());
    for (at, item) in decoded.columns.into_iter().enumerate() {
        let (item, built) = column(cx, codec, gather, item, decoded.tagged)?;
        columns.set(cx, index(at), item)?;
        builds.push(built);
    }
    if builds.iter().any(|built| !built.is_empty()) {
        let built = JsArray::new(cx, builds.len());
        for (at, item) in builds.into_iter().enumerate() {
            let item = cx.string(item);
            built.set(cx, index(at), item)?;
        }
        let this = cx.undefined();
        let args: [Handle<JsValue>; 2] = [columns.upcast(), built.upcast()];
        finish.call(cx, this, args)?;
    }
    #[allow(clippy::cast_precision_loss)]
    let count = cx.number(decoded.count as f64);
    let result = JsArray::new(cx, 4);
    result.set(cx, 0, names)?;
    result.set(cx, 1, columns)?;
    result.set(cx, 2, kinds)?;
    result.set(cx, 3, count)?;
    Ok(result.upcast())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(column: &mut Column, ty: &Type, values: &[Option<&[u8]>]) -> Result<(), CodecError> {
        for raw in values {
            column.read(ty, *raw)?;
        }
        Ok(())
    }

    // [spec:pgorm:req:bindings.rows/test]
    #[test]
    fn a_json_column_crosses_as_one_array() -> Result<(), CodecError> {
        let mut column = Column::of(&Tag::Scalar(ArrayType::Json), false, 3);
        read(
            &mut column,
            &Type::JSONB,
            &[
                Some(b"\x01{\"b\": 1, \"a\": [2]}"),
                None,
                Some(b"\x0118446744073709551615"),
            ],
        )?;
        let Column::Json { segments, wide } = column else {
            return Err("not a JSON column".into());
        };
        assert_eq!(segments, ["[{\"a\":[2],\"b\":1},null,18446744073709551615"]);
        assert!(wide);
        Ok(())
    }

    // [spec:pgorm:req:bindings.rows/test]
    #[test]
    fn a_text_column_holds_values_end_to_end() -> Result<(), CodecError> {
        let mut column = Column::of(&Tag::Scalar(ArrayType::Uuid), false, 2);
        let uuid = Uuid::from_u128(0xa0ee_bc99_9c0b_4ef8_bb6d_6bb9_bd38_0a11);
        read(&mut column, &Type::UUID, &[Some(uuid.as_bytes()), None])?;
        let Column::Texts { text, ends, .. } = column else {
            return Err("not a text column".into());
        };
        assert_eq!(text, "a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11");
        assert_eq!(ends, [Some(36), None]);
        let mut tagged = Column::of(&Tag::Scalar(ArrayType::Uuid), true, 1);
        read(&mut tagged, &Type::UUID, &[Some(uuid.as_bytes())])?;
        assert!(matches!(tagged, Column::Values(values) if values.len() == 1));
        Ok(())
    }

    #[test]
    fn temporal_and_interval_columns_pack_without_values_fallback() -> Result<(), CodecError> {
        use bytes::BytesMut;
        use pgorm_protocol::types as wire;

        let mut date_col = Column::of(&Tag::Scalar(ArrayType::Date), false, 3);
        let mut d1 = BytesMut::new();
        wire::date_to_sql(0, &mut d1); // 2000-01-01
        let mut d2 = BytesMut::new();
        // 0101-01-01 BC -> year -100, month 1, day 1
        let bc_days = (Date::constant(-100, 1, 1) - Date::constant(2000, 1, 1)).get_days();
        wire::date_to_sql(bc_days, &mut d2);
        read(&mut date_col, &Type::DATE, &[Some(&d1), None, Some(&d2)])?;
        let Column::Dates(dates) = date_col else {
            return Err("not a Dates column".into());
        };
        assert_eq!(dates.len(), 3);
        assert_eq!(dates[0] >> 9, 2000);
        assert_eq!((dates[0] >> 5) & 15, 1);
        assert_eq!(dates[0] & 31, 1);
        assert_eq!(dates[1], 0);
        assert_eq!(dates[2] >> 9, -100);
        assert_eq!((dates[2] >> 5) & 15, 1);
        assert_eq!(dates[2] & 31, 1);

        let mut time_col = Column::of(&Tag::Scalar(ArrayType::Time), false, 3);
        let mut t1 = BytesMut::new();
        wire::time_to_sql(0, &mut t1); // 00:00:00.000000
        let mut t2 = BytesMut::new();
        wire::time_to_sql(86_399_999_999, &mut t2); // 23:59:59.999999
        read(&mut time_col, &Type::TIME, &[Some(&t1), None, Some(&t2)])?;
        let Column::Times(times) = time_col else {
            return Err("not a Times column".into());
        };
        assert_eq!(times[0], 0);
        assert_eq!(times[1], 0);
        assert_eq!(times[2], -1);
        assert_eq!(times[4] >> 12, 23);
        assert_eq!((times[4] >> 6) & 63, 59);
        assert_eq!(times[4] & 63, 59);
        assert_eq!(times[5], 999_999);

        let mut ts_col = Column::of(&Tag::Scalar(ArrayType::DateTime), false, 2);
        let mut ts1 = BytesMut::new();
        wire::timestamp_to_sql(1_000_001, &mut ts1); // 2000-01-01 00:00:01.000001
        read(&mut ts_col, &Type::TIMESTAMP, &[Some(&ts1), None])?;
        let Column::DateTimes(dts) = ts_col else {
            return Err("not a DateTimes column".into());
        };
        assert_eq!(dts[0] >> 9, 2000);
        assert_eq!(dts[1] & 63, 1);
        assert_eq!(dts[2], 1);
        assert_eq!(dts[3], 0);

        let mut iv_col = Column::of(&Tag::Scalar(ArrayType::Interval), false, 2);
        let mut iv1 = BytesMut::new();
        iv1.extend_from_slice(&(-5_i64).to_be_bytes());
        iv1.extend_from_slice(&(-2_i32).to_be_bytes());
        iv1.extend_from_slice(&1_i32.to_be_bytes());
        read(&mut iv_col, &Type::INTERVAL, &[Some(&iv1), None])?;
        let Column::Intervals {
            parts,
            microseconds,
        } = iv_col
        else {
            return Err("not an Intervals column".into());
        };
        assert_eq!(parts, [1, 1, -2, 0, 0, 0]);
        assert_eq!(microseconds, [-5, 0]);
        Ok(())
    }

    #[test]
    fn array_column_flattens_elements_and_closes_json() -> Result<(), CodecError> {
        use bytes::BytesMut;
        use pgorm_protocol::{
            IsNull,
            types::{ArrayDimension, array_to_sql},
        };

        let encode_jsonb_array = |items: &[Option<&[u8]>]| -> Result<BytesMut, CodecError> {
            let mut buf = BytesMut::new();
            let dims = if items.is_empty() {
                vec![]
            } else {
                vec![ArrayDimension {
                    len: i32::try_from(items.len()).unwrap_or(0),
                    lower_bound: 1,
                }]
            };
            array_to_sql(
                dims,
                Type::JSONB.oid(),
                items.iter().copied(),
                |item, out| match item {
                    Some(raw) => {
                        out.extend_from_slice(raw);
                        Ok(IsNull::No)
                    }
                    None => Ok(IsNull::Yes),
                },
                &mut buf,
            )?;
            Ok(buf)
        };

        let a1 = encode_jsonb_array(&[Some(b"\x01{\"a\":1}"), None])?;
        let a2 = encode_jsonb_array(&[])?;
        let mut col = Column::of(
            &Tag::Array(Box::new(Tag::Scalar(ArrayType::Json))),
            false,
            3,
        );
        read(&mut col, &Type::JSONB_ARRAY, &[Some(&a1), None, Some(&a2)])?;
        col.close();
        let Column::Array { lengths, elements } = col else {
            return Err("not an Array column".into());
        };
        assert_eq!(lengths, [2, -1, 0]);
        let Column::Json { segments, wide } = *elements else {
            return Err("inner column is not Json".into());
        };
        assert_eq!(segments, ["[{\"a\":1},null]"]);
        assert!(!wide);
        Ok(())
    }
}
