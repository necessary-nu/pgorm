//! The types `JSON_VALUE` can return its scalar as.

use crate::{ColumnType, IntervalSpec, Name, RangeType, StringLen, TypeName};
use std::sync::Arc;

/// The type [`JsonValue::returning`](crate::JsonValue::returning) returns the
/// scalar as: [`ColumnType`]'s vocabulary, each variant converting into the
/// [`ColumnType`] of the same name.
///
/// PostgreSQL 19.0 carries the fix for bug #19695 (where PostgreSQL 18 left
/// `JSON_VALUE .. RETURNING json` and `RETURNING jsonb` stuck at `NULL` after
/// one `NULL` evaluation), so [`Json`](Self::Json) and
/// [`JsonBinary`](Self::JsonBinary) are available alongside every other scalar
/// type:
///
/// ```
/// use pgorm_query::*;
///
/// let expr = Func::json_value(Expr::col(Name::runtime("doc")), "$.a")
///     .returning(JsonValueType::JsonBinary);
/// assert_eq!(
///     Query::select().expr(expr).to_string(),
///     r#"SELECT JSON_VALUE("doc", CAST('$.a' AS jsonpath) RETURNING jsonb)"#
/// );
/// assert_eq!(
///     JsonValueType::try_from(ColumnType::JsonBinary),
///     Ok(JsonValueType::JsonBinary)
/// );
/// assert_eq!(
///     JsonValueType::try_from(ColumnType::Json),
///     Ok(JsonValueType::Json)
/// );
/// assert_eq!(
///     JsonValueType::try_from(ColumnType::Integer),
///     Ok(JsonValueType::Integer)
/// );
/// ```
// [spec:pgorm:def:sql.ast.expr.sql-json+3]
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum JsonValueType {
    Char(Option<u32>),
    String(StringLen),
    Text,
    Bytea,
    SmallInteger,
    Integer,
    BigInteger,
    Float,
    Double,
    Decimal(Option<(u32, u32)>),
    Timestamp,
    TimestampWithTimeZone,
    Time,
    Date,
    Interval(IntervalSpec),
    Bit(Option<u32>),
    VarBit(u32),
    Boolean,
    Money,
    Json,
    JsonBinary,
    Uuid,
    Named(TypeName),
    Enum {
        name: Name,
        schema: Option<Name>,
        variants: Vec<Name>,
    },
    /// An array, read from a JSON string in the array's text form. Its
    /// element may be `json` or `jsonb`: an array is converted by the step
    /// that resets the flag.
    Array(Arc<ColumnType>),
    Vector(Option<u32>),
    Cidr,
    Inet,
    MacAddr,
    LTree,
    Range(RangeType),
    Multirange(RangeType),
    CreatedRange {
        name: Name,
        schema: Option<Name>,
        subtype: Arc<ColumnType>,
    },
    CreatedMultirange {
        name: Name,
        schema: Option<Name>,
        subtype: Arc<ColumnType>,
    },
    /// A domain, whose conversion clears the flag whatever its base, a
    /// domain over `jsonb` included.
    Domain {
        name: Name,
        schema: Option<Name>,
        base: Arc<ColumnType>,
    },
}

impl From<JsonValueType> for ColumnType {
    fn from(ty: JsonValueType) -> Self {
        match ty {
            JsonValueType::Char(n) => Self::Char(n),
            JsonValueType::String(len) => Self::String(len),
            JsonValueType::Text => Self::Text,
            JsonValueType::Bytea => Self::Bytea,
            JsonValueType::SmallInteger => Self::SmallInteger,
            JsonValueType::Integer => Self::Integer,
            JsonValueType::BigInteger => Self::BigInteger,
            JsonValueType::Float => Self::Float,
            JsonValueType::Double => Self::Double,
            JsonValueType::Decimal(precision) => Self::Decimal(precision),
            JsonValueType::Timestamp => Self::Timestamp,
            JsonValueType::TimestampWithTimeZone => Self::TimestampWithTimeZone,
            JsonValueType::Time => Self::Time,
            JsonValueType::Date => Self::Date,
            JsonValueType::Interval(spec) => Self::Interval(spec),
            JsonValueType::Bit(n) => Self::Bit(n),
            JsonValueType::VarBit(n) => Self::VarBit(n),
            JsonValueType::Boolean => Self::Boolean,
            JsonValueType::Money => Self::Money,
            JsonValueType::Json => Self::Json,
            JsonValueType::JsonBinary => Self::JsonBinary,
            JsonValueType::Uuid => Self::Uuid,
            JsonValueType::Named(name) => Self::Named(name),
            JsonValueType::Enum {
                name,
                schema,
                variants,
            } => Self::Enum {
                name,
                schema,
                variants,
            },
            JsonValueType::Array(element) => Self::Array(element),
            JsonValueType::Vector(n) => Self::Vector(n),
            JsonValueType::Cidr => Self::Cidr,
            JsonValueType::Inet => Self::Inet,
            JsonValueType::MacAddr => Self::MacAddr,
            JsonValueType::LTree => Self::LTree,
            JsonValueType::Range(range) => Self::Range(range),
            JsonValueType::Multirange(range) => Self::Multirange(range),
            JsonValueType::CreatedRange {
                name,
                schema,
                subtype,
            } => Self::CreatedRange {
                name,
                schema,
                subtype,
            },
            JsonValueType::CreatedMultirange {
                name,
                schema,
                subtype,
            } => Self::CreatedMultirange {
                name,
                schema,
                subtype,
            },
            JsonValueType::Domain { name, schema, base } => Self::Domain { name, schema, base },
        }
    }
}

impl TryFrom<ColumnType> for JsonValueType {
    type Error = ColumnType;

    fn try_from(ty: ColumnType) -> Result<Self, ColumnType> {
        Ok(match ty {
            ColumnType::Json => Self::Json,
            ColumnType::JsonBinary => Self::JsonBinary,
            ColumnType::Char(n) => Self::Char(n),
            ColumnType::String(len) => Self::String(len),
            ColumnType::Text => Self::Text,
            ColumnType::Bytea => Self::Bytea,
            ColumnType::SmallInteger => Self::SmallInteger,
            ColumnType::Integer => Self::Integer,
            ColumnType::BigInteger => Self::BigInteger,
            ColumnType::Float => Self::Float,
            ColumnType::Double => Self::Double,
            ColumnType::Decimal(precision) => Self::Decimal(precision),
            ColumnType::Timestamp => Self::Timestamp,
            ColumnType::TimestampWithTimeZone => Self::TimestampWithTimeZone,
            ColumnType::Time => Self::Time,
            ColumnType::Date => Self::Date,
            ColumnType::Interval(spec) => Self::Interval(spec),
            ColumnType::Bit(n) => Self::Bit(n),
            ColumnType::VarBit(n) => Self::VarBit(n),
            ColumnType::Boolean => Self::Boolean,
            ColumnType::Money => Self::Money,
            ColumnType::Uuid => Self::Uuid,
            ColumnType::Named(name) => Self::Named(name),
            ColumnType::Enum {
                name,
                schema,
                variants,
            } => Self::Enum {
                name,
                schema,
                variants,
            },
            ColumnType::Array(element) => Self::Array(element),
            ColumnType::Vector(n) => Self::Vector(n),
            ColumnType::Cidr => Self::Cidr,
            ColumnType::Inet => Self::Inet,
            ColumnType::MacAddr => Self::MacAddr,
            ColumnType::LTree => Self::LTree,
            ColumnType::Range(range) => Self::Range(range),
            ColumnType::Multirange(range) => Self::Multirange(range),
            ColumnType::CreatedRange {
                name,
                schema,
                subtype,
            } => Self::CreatedRange {
                name,
                schema,
                subtype,
            },
            ColumnType::CreatedMultirange {
                name,
                schema,
                subtype,
            } => Self::CreatedMultirange {
                name,
                schema,
                subtype,
            },
            ColumnType::Domain { name, schema, base } => Self::Domain { name, schema, base },
        })
    }
}
