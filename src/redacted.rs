//! Helpers for [`Redacted<T>`](crate::Redacted) columns: opt-in serde
//! serialization ([`expose`]), `TryGetable` / `IntoActiveValue` support, and
//! PostgreSQL error scrubbing.
//!
//! A `#[derive(Serialize)]` model containing a `Redacted<T>` field will not
//! compile unless the field chooses either `#[serde(skip)]` or
//! `#[serde(serialize_with = "pgorm::redacted::expose")]`:
//!
//! ```
//! # #[cfg(feature = "with-json")]
//! # {
//! use pgorm::Redacted;
//! use serde::Serialize;
//!
//! #[derive(Serialize)]
//! struct Exported {
//!     #[serde(serialize_with = "pgorm::redacted::expose")]
//!     api_key: Redacted<String>,
//!     #[serde(serialize_with = "pgorm::redacted::expose")]
//!     backup_key: Option<Redacted<String>>,
//! }
//!
//! let row = Exported {
//!     api_key: Redacted::new("sk_live_123".to_owned()),
//!     backup_key: Some(Redacted::new("sk_backup_456".to_owned())),
//! };
//! let json = serde_json::to_string(&row).expect("serializes");
//! assert_eq!(
//!     json,
//!     r#"{"api_key":"sk_live_123","backup_key":"sk_backup_456"}"#
//! );
//! # }
//! ```

use std::cmp::Reverse;
use std::fmt;
use std::ops::Bound;

use pgorm_driver::row::RowIndex;
use pgorm_driver::types::Type;
use pgorm_query::{Mask, Redacted, StaticName, Value};
use serde::{Serialize, Serializer};

use crate::{
    ActiveValue, Column, Entity, Error, IntoActiveValue, Iterable, QueryResult, TryGetError,
    TryGetable, ValueHolder,
};

mod sealed {
    pub trait Sealed {}
}

/// A redacted field that [`expose`] can serialize when the caller opts in via
/// `#[serde(serialize_with = "pgorm::redacted::expose")]`.
///
/// Implemented for [`Redacted<T>`] and [`Option`]`<`[`Redacted<T>`]`>`.
pub trait ExposeSerialize: sealed::Sealed {
    #[doc(hidden)]
    fn serialize_exposed<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error>;
}

impl<T: Serialize> sealed::Sealed for Redacted<T> {}
impl<T: Serialize> ExposeSerialize for Redacted<T> {
    fn serialize_exposed<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.expose().serialize(serializer)
    }
}

impl<T: Serialize> sealed::Sealed for Option<Redacted<T>> {}
impl<T: Serialize> ExposeSerialize for Option<Redacted<T>> {
    fn serialize_exposed<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Some(value) => serializer.serialize_some(value.expose()),
            None => serializer.serialize_none(),
        }
    }
}

/// Serialize a [`Redacted<T>`] or `Option<Redacted<T>>` field by exposing its
/// inner value.
///
/// Use with `#[serde(serialize_with = "pgorm::redacted::expose")]` on fields
/// of a `#[derive(Serialize)]` struct that deliberately emit the secret.
///
/// # Errors
///
/// Propagates any error returned by `serializer`.
pub fn expose<V, S>(value: &V, serializer: S) -> Result<S::Ok, S::Error>
where
    V: ExposeSerialize,
    S: Serializer,
{
    value.serialize_exposed(serializer)
}

/// Compile-time probe used by `#[derive(Entity)]` to mark `Redacted<T>` and
/// `Option<Redacted<T>>` columns automatically, including through type aliases
/// and qualified paths.
#[doc(hidden)]
#[allow(missing_docs)]
pub mod __private {
    use std::fmt;
    use std::marker::PhantomData;

    use pgorm_query::Redacted;

    /// Type-level probe resolved via inherent-vs-trait lookup.
    pub struct RedactedProbe<T: ?Sized>(PhantomData<fn() -> T>);

    impl<T: ?Sized> fmt::Debug for RedactedProbe<T> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("RedactedProbe")
        }
    }

    impl<T> RedactedProbe<Redacted<T>> {
        pub const IS_REDACTED: bool = true;
    }

    impl<T> RedactedProbe<Option<Redacted<T>>> {
        pub const IS_REDACTED: bool = true;
    }

    /// Fallback trait for non-redacted field types.
    pub trait NotRedacted {
        const IS_REDACTED: bool = false;
    }

    impl<T: ?Sized> NotRedacted for RedactedProbe<T> {}

    /// Formats a masked field as its [`Mask`](pgorm_query::Mask) label
    /// (`<personal>`, `<classified>`, `<redacted>`).
    // [spec:pgorm:req:personal.mask-debug]
    pub struct MaskedDebug(pub pgorm_query::Mask);

    impl fmt::Debug for MaskedDebug {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(self.0.label())
        }
    }

    /// Formats an [`ActiveValue`](crate::ActiveValue) of a masked field,
    /// preserving its state (`Set(<personal>)`, `Unchanged(<personal>)`,
    /// `NotSet`).
    // [spec:pgorm:req:personal.mask-debug]
    pub struct MaskedActiveValue<'a, V: Into<pgorm_query::Value>>(
        pub &'a crate::ActiveValue<V>,
        pub pgorm_query::Mask,
    );

    impl<V: Into<pgorm_query::Value>> fmt::Debug for MaskedActiveValue<'_, V> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            match self.0 {
                crate::ActiveValue::Set(_) => {
                    f.debug_tuple("Set").field(&MaskedDebug(self.1)).finish()
                }
                crate::ActiveValue::Unchanged(_) => f
                    .debug_tuple("Unchanged")
                    .field(&MaskedDebug(self.1))
                    .finish(),
                crate::ActiveValue::NotSet => f.write_str("NotSet"),
            }
        }
    }

    /// Wrap a bound `SimpleExpr::Value` in [`Value::masked`](pgorm_query::Value::masked)
    /// when `col` carries a mask and the value is non-NULL.
    // [spec:pgorm:req:personal.mask-values]
    pub fn mask_column_expr<C: crate::Column>(
        col: &C,
        val: pgorm_query::Expr,
    ) -> pgorm_query::Expr {
        crate::entity::mask_expr(col.def().mask(), val)
    }
}

impl<T: TryGetable> TryGetable for Redacted<T> {
    fn try_get_by<I: RowIndex + fmt::Display>(
        res: &QueryResult,
        index: I,
    ) -> Result<Self, TryGetError> {
        T::try_get_by(res, index).map(Redacted::new)
    }

    fn accepts(ty: &Type) -> bool {
        T::accepts(ty)
    }
}

impl<T: Into<Value>> IntoActiveValue<Redacted<T>> for Redacted<T> {
    fn into_active_value(self) -> ActiveValue<Redacted<T>> {
        ActiveValue::Set(self)
    }
}

impl From<&str> for ActiveValue<Redacted<String>> {
    fn from(value: &str) -> Self {
        ActiveValue::Set(Redacted::new(value.to_owned()))
    }
}

impl From<&str> for ActiveValue<Option<Redacted<String>>> {
    fn from(value: &str) -> Self {
        ActiveValue::Set(Some(Redacted::new(value.to_owned())))
    }
}

impl From<&[u8]> for ActiveValue<Redacted<Vec<u8>>> {
    fn from(value: &[u8]) -> Self {
        ActiveValue::Set(Redacted::new(value.to_vec()))
    }
}

#[doc(hidden)]
pub use crate::database::ScrubbedSql;

/// Scrub redacted parameters and masked-column `DETAIL` echoes out of a
/// PostgreSQL error for a caller holding raw [`Value`]s (such as a language
/// binding's declared-model queries).
// [spec:pgorm:req:personal.mask-errors]
#[doc(hidden)]
pub fn scrub_error_values(
    error: Error,
    values: &[Value],
    masked_columns: &[(String, Mask)],
) -> Error {
    let holders: Vec<ValueHolder> = values.iter().cloned().map(ValueHolder).collect();
    scrub_error(error, &holders, masked_columns)
}

/// Every masked column of `E`, paired with its [`Mask`].
pub(crate) fn masked_columns<E: Entity>() -> Vec<(String, Mask)> {
    E::Column::iter()
        .filter_map(|col| col.def().mask().map(|mask| (col.as_str().to_owned(), mask)))
        .collect()
}

/// Scrub redacted parameters and masked-column `DETAIL` echoes out of a
/// PostgreSQL error, keeping `as_db_error()` untouched as the explicit raw
/// route.
// [spec:pgorm:req:personal.mask-errors]
pub(crate) fn scrub_error(
    error: Error,
    params: &[ValueHolder],
    masked_columns: &[(String, Mask)],
) -> Error {
    let Error::Postgres(driver_err) = error else {
        return error;
    };

    let has_redacted_params = params.iter().any(|p| p.0.contains_redacted());
    if !has_redacted_params && masked_columns.is_empty() {
        return Error::Postgres(driver_err);
    }

    let param_redactions = if has_redacted_params {
        collect_param_redactions(params)
    } else {
        Vec::new()
    };

    if let Some(db) = driver_err.as_db_error() {
        let message = apply_redactions(db.message(), &param_redactions);
        let hint = db.hint().map(|h| apply_redactions(h, &param_redactions));
        let where_ = db.where_().map(|w| apply_redactions(w, &param_redactions));
        let detail = db.detail().and_then(|d| {
            scrub_detail(
                d,
                &param_redactions,
                masked_columns,
                has_redacted_params || !masked_columns.is_empty(),
            )
        });

        let changed = message != db.message()
            || detail.as_deref() != db.detail()
            || hint.as_deref() != db.hint()
            || where_.as_deref() != db.where_();

        if changed {
            let scrubbed = db.with_scrubbed_fields(message, detail, hint, where_);
            return Error::Postgres(driver_err.with_scrubbed_db(scrubbed));
        }
        return Error::Postgres(driver_err);
    }

    if !param_redactions.is_empty()
        && let Some(source) = std::error::Error::source(&driver_err)
    {
        let raw = source.to_string();
        let scrubbed = apply_redactions(&raw, &param_redactions);
        if scrubbed != raw {
            return Error::Postgres(driver_err.with_scrubbed_cause(scrubbed));
        }
    }

    Error::Postgres(driver_err)
}

/// Scrub a client-side `ToSql` bind refusal message produced while encoding a
/// redacted parameter.
pub(crate) fn scrub_bind_text(text: &str, value: &Value, mask: Mask) -> String {
    let mut redactions = Vec::new();
    collect_value_texts(value, Some(mask), &mut redactions);
    normalize_redactions(&mut redactions);
    apply_redactions(text, &redactions)
}

fn collect_param_redactions(params: &[ValueHolder]) -> Vec<(String, Mask)> {
    let mut out = Vec::new();
    for param in params {
        collect_value_texts(&param.0, None, &mut out);
    }
    normalize_redactions(&mut out);
    out
}

fn normalize_redactions(entries: &mut Vec<(String, Mask)>) {
    entries.retain(|(text, _)| !text.is_empty());
    // Longest first so a shorter secret inside a longer one is never left
    // half-written, keeping the strictest mask for duplicate strings.
    entries.sort_by(|a, b| {
        Reverse(a.0.len())
            .cmp(&Reverse(b.0.len()))
            .then(a.0.cmp(&b.0))
    });
    let mut deduped: Vec<(String, Mask)> = Vec::with_capacity(entries.len());
    for (text, mask) in entries.drain(..) {
        if let Some(last) = deduped.last_mut()
            && last.0 == text
        {
            last.1 = last.1.stricter(mask);
        } else {
            deduped.push((text, mask));
        }
    }
    *entries = deduped;
}

fn collect_value_texts(value: &Value, inherited: Option<Mask>, out: &mut Vec<(String, Mask)>) {
    match value {
        Value::Redacted(mask, inner) => {
            let effective = match inherited {
                Some(existing) => existing.stricter(*mask),
                None => *mask,
            };
            collect_value_texts(inner, Some(effective), out);
        }
        Value::Array(_, Some(items)) => {
            for item in items.iter() {
                collect_value_texts(item, inherited, out);
            }
        }
        Value::Range(_, Some(range)) => {
            for bound in [range.lower(), range.upper()].into_iter().flatten() {
                if let Bound::Included(v) | Bound::Excluded(v) = bound {
                    collect_value_texts(v, inherited, out);
                }
            }
        }
        Value::Multirange(_, Some(ranges)) => {
            for range in ranges.iter() {
                for bound in [range.lower(), range.upper()].into_iter().flatten() {
                    if let Bound::Included(v) | Bound::Excluded(v) = bound {
                        collect_value_texts(v, inherited, out);
                    }
                }
            }
        }
        other => {
            let Some(mask) = inherited else {
                return;
            };
            push_scalar_texts(other, mask, out);
        }
    }
}

fn push_scalar_texts(value: &Value, mask: Mask, out: &mut Vec<(String, Mask)>) {
    match value {
        Value::String(Some(s)) if !s.is_empty() => out.push((s.as_ref().clone(), mask)),
        Value::Char(Some(c)) => out.push((c.to_string(), mask)),
        Value::Bytes(Some(bytes)) if !bytes.is_empty() => {
            let mut hex = String::with_capacity(2 + bytes.len() * 2);
            hex.push_str("\\x");
            for byte in bytes.iter() {
                use fmt::Write as _;
                let _ = write!(hex, "{byte:02x}");
            }
            out.push((hex, mask));
        }
        Value::TinyInt(Some(v)) => out.push((v.to_string(), mask)),
        Value::SmallInt(Some(v)) => out.push((v.to_string(), mask)),
        Value::Int(Some(v)) => out.push((v.to_string(), mask)),
        Value::BigInt(Some(v)) => out.push((v.to_string(), mask)),
        Value::Unsigned(Some(v)) => out.push((v.to_string(), mask)),
        Value::BigUnsigned(Some(v)) => out.push((v.to_string(), mask)),
        Value::Float(Some(v)) => out.push((v.to_string(), mask)),
        Value::Double(Some(v)) => out.push((v.to_string(), mask)),
        Value::Decimal(Some(v)) => out.push((v.to_string(), mask)),
        Value::Uuid(Some(v)) => out.push((v.to_string(), mask)),
        Value::Json(Some(v)) => out.push((v.to_string(), mask)),
        Value::Date(Some(v)) => out.push((v.to_string(), mask)),
        Value::Time(Some(v)) => out.push((v.to_string(), mask)),
        Value::DateTime(Some(v)) => {
            out.push((v.strftime("%Y-%m-%d %H:%M:%S%.f").to_string(), mask));
            out.push((v.to_string(), mask));
        }
        Value::DateTimeWithTimeZone(Some(v)) => {
            out.push((v.strftime("%Y-%m-%d %H:%M:%S%.f").to_string(), mask));
            out.push((v.to_string(), mask));
        }
        Value::IpNetwork(Some(v)) => {
            out.push((v.to_string(), mask));
            out.push((v.ip().to_string(), mask));
        }
        Value::MacAddress(Some(v)) => {
            let upper = v.to_string();
            let lower = upper.to_ascii_lowercase();
            out.push((lower, mask));
            out.push((upper, mask));
        }
        Value::Interval(Some(v)) => out.push((v.to_string(), mask)),
        _ => {}
    }
}

fn apply_redactions(input: &str, redactions: &[(String, Mask)]) -> String {
    redactions
        .iter()
        .fold(input.to_owned(), |text, (secret, mask)| {
            text.replace(secret, mask.label())
        })
}

fn scrub_detail(
    detail: &str,
    param_redactions: &[(String, Mask)],
    masked_columns: &[(String, Mask)],
    drop_row_echo: bool,
) -> Option<String> {
    if drop_row_echo && detail.contains("Failing row contains ") {
        return None;
    }
    let after_keys = if masked_columns.is_empty() {
        detail.to_owned()
    } else {
        mask_key_detail(detail, masked_columns)
    };
    Some(apply_redactions(&after_keys, param_redactions))
}

fn mask_key_detail(detail: &str, masked_columns: &[(String, Mask)]) -> String {
    let Some((prefix, rest)) = detail
        .strip_prefix("Key ")
        .map(|r| ("Key ", r))
        .or_else(|| {
            detail
                .strip_prefix("Conflicting key value is ")
                .map(|r| ("Conflicting key value is ", r))
        })
    else {
        return detail.to_owned();
    };

    if !rest.starts_with('(') {
        return detail.to_owned();
    }

    let Some(close_cols) = find_matching_paren(rest) else {
        return detail.to_owned();
    };
    let Some(after_eq) = rest[close_cols + 1..].strip_prefix("=(") else {
        return detail.to_owned();
    };

    let close_vals = after_eq
        .rfind(") already exists.")
        .or_else(|| after_eq.rfind(") is not present in table "))
        .or_else(|| after_eq.rfind(") is still referenced from table "))
        .or_else(|| after_eq.strip_suffix(").").map(str::len))
        .or_else(|| after_eq.rfind(')'));
    let Some(close_vals) = close_vals else {
        return detail.to_owned();
    };

    let cols_part = &rest[1..close_cols];
    let vals_part = &after_eq[..close_vals];
    let tail = &after_eq[close_vals..];

    let cols = split_top_level(cols_part);
    let col_masks: Vec<Option<Mask>> = cols
        .iter()
        .map(|expr| column_expr_mask(expr, masked_columns))
        .collect();

    let Some(strictest) = col_masks.iter().flatten().copied().reduce(Mask::stricter) else {
        return detail.to_owned();
    };

    let masked_vals = if col_masks.len() == 1 {
        strictest.label().to_owned()
    } else {
        let val_parts: Vec<&str> = vals_part.split(", ").collect();
        if val_parts.len() == col_masks.len() {
            val_parts
                .into_iter()
                .zip(col_masks)
                .map(|(val, mask)| match mask {
                    Some(mask) => mask.label(),
                    None => val,
                })
                .collect::<Vec<_>>()
                .join(", ")
        } else {
            // A value itself contained ", ", so individual slot boundaries are
            // ambiguous; mask the whole value tuple rather than risk a partial
            // leak.
            strictest.label().to_owned()
        }
    };

    format!("{prefix}({cols_part})=({masked_vals}{tail}")
}

/// Byte index of the `)` matching the leading `(` of `s`, skipping nested
/// parentheses and double-quoted identifiers.
fn find_matching_paren(s: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut in_quotes = false;
    let mut chars = s.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek().is_some_and(|(_, next)| *next == '"') {
                    chars.next();
                } else {
                    in_quotes = false;
                }
            }
            continue;
        }
        match ch {
            '"' => in_quotes = true,
            '(' => depth += 1,
            ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(idx);
                }
            }
            _ => {}
        }
    }
    None
}

/// Split `s` on top-level `,`, respecting nested parentheses and double quotes.
fn split_top_level(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut in_quotes = false;
    let mut start = 0usize;
    let mut chars = s.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek().is_some_and(|(_, next)| *next == '"') {
                    chars.next();
                } else {
                    in_quotes = false;
                }
            }
            continue;
        }
        match ch {
            '"' => in_quotes = true,
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                out.push(s[start..idx].trim());
                start = idx + 1;
            }
            _ => {}
        }
    }
    out.push(s[start..].trim());
    out
}

/// Strictest [`Mask`] of any masked column referenced by `expr` (a bare
/// identifier, a quoted identifier, or an index expression such as
/// `lower(api_key)`).
fn column_expr_mask(expr: &str, masked_columns: &[(String, Mask)]) -> Option<Mask> {
    let mut result: Option<Mask> = None;
    let mut update = |ident: &str| {
        for (col, mask) in masked_columns {
            if col == ident {
                result = Some(match result {
                    Some(existing) => existing.stricter(*mask),
                    None => *mask,
                });
            }
        }
    };

    let bytes = expr.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let rest = &expr[i..];
        let Some(ch) = rest.chars().next() else {
            break;
        };
        if ch == '"' {
            let mut ident = String::new();
            i += 1;
            while i < bytes.len() {
                let Some(c) = expr[i..].chars().next() else {
                    break;
                };
                i += c.len_utf8();
                if c == '"' {
                    if expr[i..].starts_with('"') {
                        ident.push('"');
                        i += 1;
                    } else {
                        break;
                    }
                } else {
                    ident.push(c);
                }
            }
            update(&ident);
        } else if ch.is_alphabetic() || ch == '_' {
            let start = i;
            i += ch.len_utf8();
            while i < bytes.len() {
                let Some(c) = expr[i..].chars().next() else {
                    break;
                };
                if c.is_alphanumeric() || c == '_' || c == '$' {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
            let raw = &expr[start..i];
            update(raw);
            let lower = raw.to_ascii_lowercase();
            if lower != raw {
                update(&lower);
            }
        } else {
            i += ch.len_utf8();
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_single_and_composite_key_details() {
        let cols = vec![
            ("api_key".to_owned(), Mask::Redacted),
            ("email".to_owned(), Mask::Personal),
        ];
        assert_eq!(
            mask_key_detail("Key (api_key)=(sk_live_123) already exists.", &cols),
            "Key (api_key)=(<redacted>) already exists."
        );
        assert_eq!(
            mask_key_detail(
                "Key (tenant_id, api_key)=(7, sk_live_123) already exists.",
                &cols
            ),
            "Key (tenant_id, api_key)=(7, <redacted>) already exists."
        );
        assert_eq!(
            mask_key_detail(
                "Key (tenant_id, email)=(7, alice@example.com) is not present in table \"users\".",
                &cols
            ),
            "Key (tenant_id, email)=(7, <personal>) is not present in table \"users\"."
        );
        // Secret containing a closing parenthesis.
        assert_eq!(
            mask_key_detail("Key (api_key)=(p@ss)word) already exists.", &cols),
            "Key (api_key)=(<redacted>) already exists."
        );
        // Secret containing ", " in a composite key falls back to masking the whole tuple.
        assert_eq!(
            mask_key_detail(
                "Key (tenant_id, api_key)=(7, part1, part2) already exists.",
                &cols
            ),
            "Key (tenant_id, api_key)=(<redacted>) already exists."
        );
        // Functional index expression.
        assert_eq!(
            mask_key_detail("Key (lower(api_key))=(sk_live_123) already exists.", &cols),
            "Key (lower(api_key))=(<redacted>) already exists."
        );
        // Exclusion constraint detail.
        assert_eq!(
            mask_key_detail("Conflicting key value is (api_key)=(sk_live_123).", &cols),
            "Conflicting key value is (api_key)=(<redacted>)."
        );
        // Unmasked column is untouched.
        assert_eq!(
            mask_key_detail("Key (slug)=(bakery-1) already exists.", &cols),
            "Key (slug)=(bakery-1) already exists."
        );
    }

    #[test]
    fn drops_failing_row_detail() {
        let cols = vec![("api_key".to_owned(), Mask::Redacted)];
        assert_eq!(
            scrub_detail(
                "Failing row contains (1, sk_live_123, null).",
                &[],
                &cols,
                true
            ),
            None
        );
    }

    #[test]
    fn applies_longest_redaction_first() {
        let mut entries = vec![
            ("secret".to_owned(), Mask::Redacted),
            ("super_secret_token".to_owned(), Mask::Redacted),
        ];
        normalize_redactions(&mut entries);
        assert_eq!(
            apply_redactions("bad value super_secret_token and secret", &entries),
            "bad value <redacted> and <redacted>"
        );
    }
}
