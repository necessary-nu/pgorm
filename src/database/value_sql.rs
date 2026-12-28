use super::connection::{SqlText, Writes, private};
use crate::ValueHolder;
use pgorm_driver::{Error, types::Type};
use pgorm_query::{ArrayType, RangeType, Value};

/// Borrow the values before ToSql erases their variants. PostgreSQL never
/// resolves these hints, retaining its context inference and cache keys.
// [spec:pgorm:req:turso.parameters]
#[derive(Debug)]
pub struct ValueSql<'a, P = ValueHolder> {
    sql: &'a str,
    values: &'a [P],
    value: for<'v> fn(&'v P) -> Option<&'v Value>,
}

impl<'a> ValueSql<'a> {
    /// Retain SQL and borrowed values until the connection selects its backend.
    pub fn new(sql: &'a str, values: &'a [ValueHolder]) -> Self {
        Self {
            sql,
            values,
            value: |value| Some(&value.0),
        }
    }
}

impl<'a, P> ValueSql<'a, P> {
    /// Borrow parameters without replacing their encoders. An absent value
    /// has no native type; PostgreSQL never calls the mapper.
    pub fn mapped(
        sql: &'a str,
        values: &'a [P],
        value: for<'v> fn(&'v P) -> Option<&'v Value>,
    ) -> Self {
        Self { sql, values, value }
    }
}

// [spec:pgorm:def:conn.sql-text+7]
// [spec:pgorm:def:read-only.kinds]    text a program holds at run time
impl<P> SqlText for ValueSql<'_, P> {
    type Kind = Writes;

    fn sql_text(&self) -> &str {
        self.sql
    }
}

// [spec:pgorm:req:turso.parameters] typed nulls retain the variant's scalar type
impl<P> private::Sealed for ValueSql<'_, P> {
    fn native_parameter_types(&self) -> Result<Vec<Type>, Error> {
        self.values
            .iter()
            .enumerate()
            .map(|(index, value)| {
                (self.value)(value)
                    .ok_or("untyped NULL")
                    .and_then(native_type)
                    .map_err(|kind| {
                        Error::to_sql(
                            format!("native Turso does not support {kind} parameters").into(),
                            index,
                        )
                    })
            })
            .collect()
    }
}

fn native_type(value: &Value) -> Result<Type, &'static str> {
    Ok(match value.unmasked() {
        Value::Bool(_) => Type::BOOL,
        Value::TinyInt(_) | Value::SmallInt(_) => Type::INT2,
        Value::Int(_) => Type::INT4,
        Value::BigInt(_) | Value::Unsigned(_) | Value::BigUnsigned(_) => Type::INT8,
        Value::Float(_) => Type::FLOAT4,
        Value::Double(_) => Type::FLOAT8,
        Value::String(_) | Value::Char(_) => Type::TEXT,
        Value::Bytes(_) => Type::BYTEA,
        Value::Json(_) => Type::JSONB,
        Value::Date(_) => Type::DATE,
        Value::Time(_) => Type::TIME,
        Value::DateTime(_) => Type::TIMESTAMP,
        Value::DateTimeWithTimeZone(_) => Type::TIMESTAMPTZ,
        Value::Uuid(_) => Type::UUID,
        Value::Decimal(_) => Type::NUMERIC,
        Value::IpNetwork(_) => Type::INET,
        Value::MacAddress(_) => Type::MACADDR,
        Value::Interval(_) => Type::INTERVAL,
        Value::Array(array_type, _) => native_array_type(array_type)?,
        Value::Range(range_type, _) => native_range_type(*range_type)?,
        Value::Multirange(range_type, _) => native_multirange_type(*range_type)?,
        Value::Vector(_) => return Err("vector"),
        _ => return Err("unknown Value"),
    })
}

fn native_array_type(array_type: &ArrayType) -> Result<Type, &'static str> {
    Ok(match array_type {
        ArrayType::Bool => Type::BOOL_ARRAY,
        ArrayType::TinyInt | ArrayType::SmallInt => Type::INT2_ARRAY,
        ArrayType::Int => Type::INT4_ARRAY,
        ArrayType::BigInt | ArrayType::Unsigned | ArrayType::BigUnsigned => Type::INT8_ARRAY,
        ArrayType::Float => Type::FLOAT4_ARRAY,
        ArrayType::Double => Type::FLOAT8_ARRAY,
        ArrayType::String | ArrayType::Char => Type::TEXT_ARRAY,
        ArrayType::Bytes => Type::BYTEA_ARRAY,
        ArrayType::Json => Type::JSONB_ARRAY,
        ArrayType::Date => Type::DATE_ARRAY,
        ArrayType::Time => Type::TIME_ARRAY,
        ArrayType::DateTime => Type::TIMESTAMP_ARRAY,
        ArrayType::DateTimeWithTimeZone => Type::TIMESTAMPTZ_ARRAY,
        ArrayType::Uuid => Type::UUID_ARRAY,
        ArrayType::Decimal => Type::NUMERIC_ARRAY,
        ArrayType::IpNetwork => Type::INET_ARRAY,
        ArrayType::MacAddress => Type::MACADDR_ARRAY,
        ArrayType::Interval => Type::INTERVAL_ARRAY,
        ArrayType::Range(range_type) => match range_type {
            RangeType::Int4 => Type::INT4_RANGE_ARRAY,
            RangeType::Int8 => Type::INT8_RANGE_ARRAY,
            RangeType::Numeric => Type::NUM_RANGE_ARRAY,
            RangeType::Date => Type::DATE_RANGE_ARRAY,
            RangeType::Timestamp => Type::TS_RANGE_ARRAY,
            RangeType::TimestampTz => Type::TSTZ_RANGE_ARRAY,
            _ => return Err("unknown range array"),
        },
        ArrayType::Vector => return Err("vector array"),
        _ => return Err("unknown array"),
    })
}

fn native_range_type(range_type: RangeType) -> Result<Type, &'static str> {
    Ok(match range_type {
        RangeType::Int4 => Type::INT4_RANGE,
        RangeType::Int8 => Type::INT8_RANGE,
        RangeType::Numeric => Type::NUM_RANGE,
        RangeType::Date => Type::DATE_RANGE,
        RangeType::Timestamp => Type::TS_RANGE,
        RangeType::TimestampTz => Type::TSTZ_RANGE,
        _ => return Err("unknown range"),
    })
}

fn native_multirange_type(range_type: RangeType) -> Result<Type, &'static str> {
    Ok(match range_type {
        RangeType::Int4 => Type::INT4MULTI_RANGE,
        RangeType::Int8 => Type::INT8MULTI_RANGE,
        RangeType::Numeric => Type::NUMMULTI_RANGE,
        RangeType::Date => Type::DATEMULTI_RANGE,
        RangeType::Timestamp => Type::TSMULTI_RANGE,
        RangeType::TimestampTz => Type::TSTZMULTI_RANGE,
        _ => return Err("unknown multirange"),
    })
}
