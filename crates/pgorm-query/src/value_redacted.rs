//! Redacted values: [`Redacted<T>`] keeps a secret out of `Debug`, `Display`,
//! `Serialize` and rendered SQL, and [`Mask`] names the label a redacted
//! [`Value`] prints in its place.

use std::fmt;

use crate::{ArrayType, ColumnType, Nullable, Value, ValueType, ValueTypeError, value::with_array};

/// The mask label a redacted [`Value`] prints in place of its inner value.
///
/// The three labels partition the kinds of masked data pgorm writes: a secret
/// held in [`Redacted<T>`] prints `<redacted>`, a personal-data column prints
/// `<personal>`, and a classified-data column prints `<classified>`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Mask {
    /// A secret value, printed as `<redacted>`.
    #[default]
    Redacted,
    /// Personal data, printed as `<personal>`.
    Personal,
    /// Classified data, printed as `<classified>`.
    Classified,
}

impl Mask {
    /// The placeholder text written in place of a masked value.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Redacted => "<redacted>",
            Self::Personal => "<personal>",
            Self::Classified => "<classified>",
        }
    }

    /// The stricter of two masks when a value carries more than one: a secret
    /// (`Redacted`) always stays `<redacted>` even on a personal or classified
    /// column, and `Classified` beats `Personal`.
    pub const fn stricter(self, other: Self) -> Self {
        match (self, other) {
            (Self::Redacted, _) | (_, Self::Redacted) => Self::Redacted,
            (Self::Classified, _) | (_, Self::Classified) => Self::Classified,
            (Self::Personal, Self::Personal) => Self::Personal,
        }
    }
}

impl fmt::Display for Mask {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// A value whose contents stay out of every text pgorm writes: `Debug`,
/// [`Value`], [`Values`](crate::Values), built statements, inline SQL and
/// database errors.
///
/// Reading the inner value takes an explicit [`expose`](Self::expose) or
/// [`into_inner`](Self::into_inner) call. There is deliberately no `Display`,
/// no `Deref` (auto-deref would reach the secret without `expose()`), and no
/// `Serialize` (a `#[derive(Serialize)]` model must opt in per field with
/// `#[serde(skip)]` or `#[serde(serialize_with = "pgorm::redacted::expose")]`).
/// `Deserialize` is implemented when the `serde` feature is enabled so
/// incoming payloads can be decoded straight into a `Redacted<T>`.
///
/// `Clone`, `PartialEq`, `Eq` and `Hash` delegate to `T`; equality is not
/// constant-time.
///
/// # Boundaries outside pgorm
///
/// - Selecting a redacted column into a plain type (a tuple, `serde_json::Value`,
///   or a `FromQueryResult` struct with a `String` field) reads an unmasked
///   value.
/// - PostgreSQL's own server logs are configured on the server: set
///   `log_parameter_max_length = 0` and `log_parameter_max_length_on_error = 0`
///   to keep bound parameters out of server logs.
/// - Inner memory is not zeroized on drop.
///
/// ```
/// use pgorm_query::{Redacted, Value};
///
/// let key = Redacted::new("sk_live_secret".to_owned());
/// assert_eq!(format!("{key:?}"), "<redacted>");
/// assert_eq!(key.expose(), "sk_live_secret");
///
/// let value = Value::from(key);
/// assert_eq!(format!("{value:?}"), "<redacted>");
/// assert_eq!(value.to_string(), "<redacted>");
/// ```
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Redacted<T>(T);

impl<T> Redacted<T> {
    /// Wrap `value` so it prints `<redacted>` everywhere until exposed.
    pub const fn new(value: T) -> Self {
        Self(value)
    }

    /// Borrow the inner value explicitly.
    pub const fn expose(&self) -> &T {
        &self.0
    }

    /// Unwrap and return the inner value explicitly.
    pub fn into_inner(self) -> T {
        self.0
    }
}

impl<T> fmt::Debug for Redacted<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(Mask::Redacted.label())
    }
}

impl<T> From<T> for Redacted<T> {
    fn from(value: T) -> Self {
        Self(value)
    }
}

#[cfg(feature = "serde")]
impl<'de, T> serde::Deserialize<'de> for Redacted<T>
where
    T: serde::Deserialize<'de>,
{
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        T::deserialize(deserializer).map(Self)
    }
}

impl<T> From<Redacted<T>> for Value
where
    T: Into<Value>,
{
    fn from(value: Redacted<T>) -> Value {
        Value::redacted(value.0)
    }
}

impl<T> Nullable for Redacted<T>
where
    T: Nullable,
{
    fn null() -> Value {
        T::null()
    }
}

impl<T> ValueType for Redacted<T>
where
    T: ValueType,
{
    fn from_value(v: Value) -> Result<Self, ValueTypeError> {
        T::from_value(v.into_unmasked()).map(Self)
    }

    fn type_name() -> String {
        format!("Redacted<{}>", T::type_name())
    }

    fn array_type() -> ArrayType {
        T::array_type()
    }

    fn column_type() -> ColumnType {
        T::column_type()
    }
}

impl<T> with_array::NotU8 for Redacted<T> where T: with_array::NotU8 {}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bool(v) => f.debug_tuple("Bool").field(v).finish(),
            Self::TinyInt(v) => f.debug_tuple("TinyInt").field(v).finish(),
            Self::SmallInt(v) => f.debug_tuple("SmallInt").field(v).finish(),
            Self::Int(v) => f.debug_tuple("Int").field(v).finish(),
            Self::BigInt(v) => f.debug_tuple("BigInt").field(v).finish(),
            Self::Unsigned(v) => f.debug_tuple("Unsigned").field(v).finish(),
            Self::BigUnsigned(v) => f.debug_tuple("BigUnsigned").field(v).finish(),
            Self::Float(v) => f.debug_tuple("Float").field(v).finish(),
            Self::Double(v) => f.debug_tuple("Double").field(v).finish(),
            Self::String(v) => f.debug_tuple("String").field(v).finish(),
            Self::Char(v) => f.debug_tuple("Char").field(v).finish(),
            Self::Bytes(v) => f.debug_tuple("Bytes").field(v).finish(),
            Self::Json(v) => f.debug_tuple("Json").field(v).finish(),
            Self::Date(v) => f.debug_tuple("Date").field(v).finish(),
            Self::Time(v) => f.debug_tuple("Time").field(v).finish(),
            Self::DateTime(v) => f.debug_tuple("DateTime").field(v).finish(),
            Self::DateTimeWithTimeZone(v) => {
                f.debug_tuple("DateTimeWithTimeZone").field(v).finish()
            }
            Self::Uuid(v) => f.debug_tuple("Uuid").field(v).finish(),
            Self::Decimal(v) => f.debug_tuple("Decimal").field(v).finish(),
            Self::Array(ty, v) => f.debug_tuple("Array").field(ty).field(v).finish(),
            Self::Vector(v) => f.debug_tuple("Vector").field(v).finish(),
            Self::IpNetwork(v) => f.debug_tuple("IpNetwork").field(v).finish(),
            Self::MacAddress(v) => f.debug_tuple("MacAddress").field(v).finish(),
            Self::Interval(v) => f.debug_tuple("Interval").field(v).finish(),
            Self::Range(ty, v) => f.debug_tuple("Range").field(ty).field(v).finish(),
            Self::Multirange(ty, v) => f.debug_tuple("Multirange").field(ty).field(v).finish(),
            Self::Redacted(mask, _) => f.write_str(mask.label()),
        }
    }
}

impl Value {
    /// Wrap `value` as a redacted [`Value`] printing `<redacted>`.
    ///
    /// If `value` is already redacted, its mask is upgraded to
    /// [`Mask::Redacted`] without double-wrapping.
    pub fn redacted(value: impl Into<Value>) -> Self {
        Self::masked(Mask::Redacted, value)
    }

    /// Wrap `value` as a redacted [`Value`] printing `mask.label()`.
    ///
    /// If `value` is already redacted, the stricter mask wins without
    /// double-wrapping.
    pub fn masked(mask: Mask, value: impl Into<Value>) -> Self {
        match value.into() {
            Self::Redacted(existing, inner) => Self::Redacted(existing.stricter(mask), inner),
            inner => Self::Redacted(mask, Box::new(inner)),
        }
    }

    /// The [`Mask`] on this value when it is [`Value::Redacted`], or `None`.
    pub fn mask(&self) -> Option<Mask> {
        match self {
            Self::Redacted(mask, _) => Some(*mask),
            _ => None,
        }
    }

    /// Whether this value is [`Value::Redacted`].
    pub fn is_redacted(&self) -> bool {
        matches!(self, Self::Redacted(..))
    }

    /// The inner value underneath any [`Value::Redacted`] wrapper.
    pub fn unmasked(&self) -> &Value {
        let mut current = self;
        while let Self::Redacted(_, inner) = current {
            current = inner;
        }
        current
    }

    /// Unwrap any [`Value::Redacted`] wrapper, returning the inner value.
    pub fn into_unmasked(self) -> Value {
        let mut current = self;
        while let Self::Redacted(_, inner) = current {
            current = *inner;
        }
        current
    }

    /// Whether this value is [`Value::Redacted`] or contains one inside an
    /// array, range or multirange.
    pub fn contains_redacted(&self) -> bool {
        match self {
            Self::Redacted(..) => true,
            Self::Array(_, Some(items)) => items.iter().any(Self::contains_redacted),
            Self::Range(_, Some(range)) => [range.lower(), range.upper()]
                .into_iter()
                .flatten()
                .any(bound_contains_redacted),
            Self::Multirange(_, Some(ranges)) => ranges.iter().any(|range| {
                [range.lower(), range.upper()]
                    .into_iter()
                    .flatten()
                    .any(bound_contains_redacted)
            }),
            _ => false,
        }
    }
}

fn bound_contains_redacted(bound: &std::ops::Bound<Value>) -> bool {
    match bound {
        std::ops::Bound::Included(value) | std::ops::Bound::Excluded(value) => {
            value.contains_redacted()
        }
        std::ops::Bound::Unbounded => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ColumnDef, Expr, Expression, LikeExpr, Name, Query, Table, Values};

    #[test]
    fn value_size_stays_compact() {
        assert_eq!(std::mem::size_of::<Value>(), 24);
    }

    #[test]
    fn redacted_masks_debug_value_values_and_inline_sql() {
        let secret = "sk_live_super_secret_987654";
        let r = Redacted::new(secret.to_owned());
        assert_eq!(format!("{r:?}"), "<redacted>");
        assert_eq!(r.expose(), secret);
        assert_eq!(r.clone().into_inner(), secret);

        let v: Value = r.into();
        assert_eq!(format!("{v:?}"), "<redacted>");
        assert_eq!(v.to_string(), "<redacted>");
        assert!(!format!("{v:?}").contains(secret));
        assert!(!v.to_string().contains(secret));

        let values = Values(vec![Value::from(1_i32), v.clone()]);
        assert_eq!(format!("{values:?}"), "Values([Int(Some(1)), <redacted>])");
        assert!(!format!("{values:?}").contains(secret));

        let query = Query::select()
            .column(Name::runtime("id"))
            .from(Name::runtime("account"))
            .and_where(Expr::col(Name::runtime("api_key")).eq(v))
            .to_owned();
        assert_eq!(
            query.to_string(),
            r#"SELECT "id" FROM "account" WHERE "api_key" = <redacted>"#
        );
        assert!(!format!("{query:?}").contains(secret));
        let (sql, bound) = query.build();
        assert_eq!(sql, r#"SELECT "id" FROM "account" WHERE "api_key" = $1"#);
        assert_eq!(format!("{bound:?}"), "Values([<redacted>])");
    }

    #[test]
    fn mask_labels_and_precedence() {
        let personal = Value::masked(Mask::Personal, "alice@example.com");
        assert_eq!(format!("{personal:?}"), "<personal>");
        assert_eq!(personal.to_string(), "<personal>");

        let classified = Value::masked(Mask::Classified, "internal-plan");
        assert_eq!(format!("{classified:?}"), "<classified>");
        assert_eq!(classified.to_string(), "<classified>");

        // A secret stays `<redacted>` even when wrapped with a weaker mask,
        // and no double-boxing occurs.
        let secret = Value::from(Redacted::new("ssn-123".to_owned()));
        let combined = Value::masked(Mask::Personal, secret);
        assert_eq!(combined.mask(), Some(Mask::Redacted));
        assert_eq!(combined.to_string(), "<redacted>");
        assert!(matches!(
            combined,
            Value::Redacted(Mask::Redacted, ref inner) if matches!(**inner, Value::String(_))
        ));
    }

    #[test]
    fn like_expr_masked_hides_pattern() {
        let secret = "sk_prefix_999";
        let query = Query::select()
            .column(Name::runtime("id"))
            .from(Name::runtime("account"))
            .and_where(
                Expr::col(Name::runtime("api_key"))
                    .like(LikeExpr::starting_with(secret).masked(Mask::Redacted)),
            )
            .to_owned();
        assert!(!format!("{query:?}").contains(secret));
        assert!(!query.to_string().contains(secret));
        assert_eq!(
            query.to_string(),
            r#"SELECT "id" FROM "account" WHERE "api_key" LIKE <redacted>"#
        );
        let (_, values) = query.build();
        assert_eq!(format!("{values:?}"), "Values([<redacted>])");
        assert_eq!(values.0[0].unmasked(), &Value::from("sk\\_prefix\\_999%"));
    }

    #[test]
    fn ddl_refuses_redacted_values() {
        let table = Table::create(Name::runtime("account"))
            .col(
                ColumnDef::new(Name::runtime("api_key"))
                    .text()
                    .default(Redacted::new("sk_default".to_owned())),
            )
            .to_owned();
        assert_eq!(
            table.try_to_string(),
            Err(crate::error::Error::RedactedInDdl)
        );

        let alter = Table::alter(Name::runtime("account"))
            .add_column(
                ColumnDef::new(Name::runtime("api_key"))
                    .text()
                    .default(Redacted::new("sk_default".to_owned())),
            )
            .to_owned();
        assert_eq!(
            alter.try_to_string(),
            Err(crate::error::Error::RedactedInDdl)
        );
    }

    #[test]
    #[should_panic(expected = "a redacted value cannot appear in DDL")]
    fn ddl_display_panics_on_redacted_default() {
        let table = Table::create(Name::runtime("account"))
            .col(
                ColumnDef::new(Name::runtime("api_key"))
                    .text()
                    .default(Redacted::new("sk_default".to_owned())),
            )
            .to_owned();
        let _ = table.to_string();
    }
}
