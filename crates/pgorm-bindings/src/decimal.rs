//! A `numeric` column read as the text of the `Decimal` pgorm reads it as,
//! for a binding whose language builds its decimals from text.
//!
//! Reading through [`ExactDecimal`] decodes through rust_decimal, writes the
//! value back and compares, and leaves a `Decimal` still to format. A value
//! as the server writes one — no zero digit group at either end, no digit
//! past its scale — is held to the same range from its base-10000 digits
//! alone, its coefficient counted as the digits are, and its text written
//! from them. Any other value, and every value outside that range, is read
//! through `ExactDecimal` itself, so what it refuses and how it words the
//! refusal are `ExactDecimal`'s own.

use std::{error::Error, fmt::Write as _};

use pgorm::ExactDecimal;
use pgorm_driver::types::{FromSql, Type};

type CodecError = Box<dyn Error + Send + Sync>;

/// The largest coefficient a `Decimal` holds, 2^96 - 1.
const MAX_COEFFICIENT: u128 = (1 << 96) - 1;

/// The most fractional digits a `Decimal` holds.
const MAX_SCALE: u16 = 28;

/// The sign word of a negative `numeric`.
const NEGATIVE: u16 = 0x4000;

/// The text of the `Decimal` [`ExactDecimal`] reads a `numeric` as, held to
/// the same rule: its scale kept, with no exponent.
// [spec:pgorm:req:bindings.values]
// [spec:pgorm:req:exec.decode.decimal-exact]
#[derive(Debug, Clone)]
pub struct ExactDecimalText<'a>(Form<'a>);

#[derive(Debug, Clone)]
enum Form<'a> {
    /// A value the server writes, which a `Decimal` holds: its digit groups,
    /// big-endian in pairs of bytes with no zero group at either end, and the
    /// weight of the first, or no groups for zero.
    Digits {
        negative: bool,
        weight: i32,
        scale: u16,
        digits: &'a [u8],
    },
    /// Any other value `ExactDecimal` reads, as its `Decimal` writes itself.
    Written(String),
}

impl ExactDecimalText<'_> {
    /// Append the value's text to `out`, as `Decimal`'s `Display` writes the
    /// value [`ExactDecimal`] reads.
    pub fn push_to(&self, out: &mut String) {
        let Form::Digits {
            negative,
            weight,
            scale,
            digits,
        } = self.0
        else {
            if let Form::Written(text) = &self.0 {
                out.push_str(text);
            }
            return;
        };
        // A sign, 29 digits and a point at most: the coefficient is under
        // 2^96 and the fraction its last `scale` digits.
        let mut text = [0u8; 64];
        let mut at = 0;
        let mut put = |byte: u8| {
            if let Some(slot) = text.get_mut(at) {
                *slot = byte;
                at += 1;
            }
        };
        if negative {
            put(b'-');
        }
        let group = |index: i32| -> u16 {
            usize::try_from(index)
                .ok()
                .and_then(|index| digits.get(index * 2..index * 2 + 2))
                .map_or(0, |pair| u16::from_be_bytes([pair[0], pair[1]]))
        };
        if weight < 0 {
            put(b'0');
        } else {
            for index in 0..=weight {
                let decimals = decimals(group(index));
                // The first group starts at its first digit, or is zero.
                let skip = if index == 0 {
                    decimals[..3]
                        .iter()
                        .take_while(|digit| **digit == b'0')
                        .count()
                } else {
                    0
                };
                for digit in &decimals[skip..] {
                    put(*digit);
                }
            }
        }
        if scale > 0 {
            put(b'.');
            let mut left = usize::from(scale);
            let mut index = weight + 1;
            while left > 0 {
                let decimals = decimals(group(index));
                let take = left.min(4);
                for digit in &decimals[..take] {
                    put(*digit);
                }
                left -= take;
                index += 1;
            }
        }
        if let Ok(written) = std::str::from_utf8(&text[..at]) {
            out.push_str(written);
        }
    }
}

/// A digit group's four decimal digits, as ASCII.
fn decimals(group: u16) -> [u8; 4] {
    let digit = |value: u16| b'0' + u8::try_from(value % 10).unwrap_or(0);
    [
        digit(group / 1000),
        digit(group / 100),
        digit(group / 10),
        digit(group),
    ]
}

/// The digit groups of `raw`, a `numeric`'s binary form, when it is one the
/// server writes and a `Decimal` holds: its sign, weight, scale and digit
/// bytes. `None` leaves the value to [`ExactDecimal`].
fn digits(raw: &[u8]) -> Option<Form<'_>> {
    let word = |at: usize| raw.get(at..at + 2).map(|pair| [pair[0], pair[1]]);
    let count = usize::from(u16::from_be_bytes(word(0)?));
    let weight = i32::from(i16::from_be_bytes(word(2)?));
    let sign = u16::from_be_bytes(word(4)?);
    let scale = u16::from_be_bytes(word(6)?);
    let digits = raw.get(8..)?;
    if digits.len() != count * 2 || scale > MAX_SCALE || !matches!(sign, 0 | NEGATIVE) {
        return None;
    }
    if count == 0 {
        // The server writes zero with no sign and weight 0.
        return (sign == 0 && weight == 0).then_some(Form::Digits {
            negative: false,
            weight: 0,
            scale,
            digits,
        });
    }
    let mut whole: u128 = 0;
    let mut last = 0;
    for group in digits
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_be_bytes(*pair))
    {
        if group >= 10_000 || (whole == 0 && group == 0) {
            return None;
        }
        // Past 2^96 × 10^3 the coefficient is past 2^96 whatever the scale
        // leaves of the last group.
        whole = whole * 10_000 + u128::from(group);
        if whole > MAX_COEFFICIENT * 1_000 {
            return None;
        }
        last = group;
    }
    if last == 0 {
        return None;
    }
    // The coefficient is the digits as one integer, shifted by the places
    // between the last group's last digit and the scale's.
    let places = 4 * (weight - i32::try_from(count).ok()? + 1) + i32::from(scale);
    let coefficient = if places >= 0 {
        let mut coefficient = whole;
        for _ in 0..places {
            coefficient = coefficient.checked_mul(10)?;
            if coefficient > MAX_COEFFICIENT {
                return None;
            }
        }
        coefficient
    } else {
        // Digits past the scale: a `Decimal` holds the value only if they
        // are zeros.
        let dropped = 10u128.checked_pow(places.unsigned_abs())?;
        if places < -3 || !whole.is_multiple_of(dropped) {
            return None;
        }
        whole / dropped
    };
    (coefficient <= MAX_COEFFICIENT).then_some(Form::Digits {
        negative: sign == NEGATIVE,
        weight,
        scale,
        digits,
    })
}

impl<'a> FromSql<'a> for ExactDecimalText<'a> {
    fn from_sql(ty: &Type, raw: &'a [u8]) -> Result<Self, CodecError> {
        if let Some(form) = digits(raw) {
            return Ok(Self(form));
        }
        let exact = ExactDecimal::from_sql(ty, raw)?;
        let mut text = String::new();
        write!(text, "{}", exact.0)?;
        Ok(Self(Form::Written(text)))
    }

    fn accepts(ty: &Type) -> bool {
        <ExactDecimal as FromSql>::accepts(ty)
    }
}

#[cfg(test)]
mod tests {
    use bytes::BytesMut;
    use pgorm::prelude::Decimal;
    use pgorm_driver::types::ToSql;

    use super::*;

    /// What `ExactDecimal` reads `raw` as, as `Decimal` writes itself, or its
    /// refusal: what [`ExactDecimalText`] is held to.
    fn through_decimal(raw: &[u8]) -> Result<String, String> {
        ExactDecimal::from_sql(&Type::NUMERIC, raw)
            .map(|exact| exact.0.to_string())
            .map_err(|error| error.to_string())
    }

    fn through_text(raw: &[u8]) -> Result<String, String> {
        ExactDecimalText::from_sql(&Type::NUMERIC, raw)
            .map(|text| {
                let mut out = String::new();
                text.push_to(&mut out);
                out
            })
            .map_err(|error| error.to_string())
    }

    fn wire(count: u16, weight: i16, sign: u16, scale: u16, groups: &[u16]) -> Vec<u8> {
        let mut raw = Vec::with_capacity(8 + groups.len() * 2);
        for word in [count, weight.cast_unsigned(), sign, scale] {
            raw.extend_from_slice(&word.to_be_bytes());
        }
        for group in groups {
            raw.extend_from_slice(&group.to_be_bytes());
        }
        raw
    }

    /// `numeric_send`'s form of the value `digits` (decimal digits, most
    /// significant first) × 10^-`scale`: base-10000 groups aligned to the
    /// point, no zero group at either end, zero as no groups at weight 0.
    fn server(negative: bool, digits: &[u8], scale: u16) -> Vec<u8> {
        let scale_digits = usize::from(scale);
        // Pad on the left to a group boundary of the integer part and on the
        // right to one of the fraction.
        let integer = digits.len().saturating_sub(scale_digits);
        let lead = (4 - integer % 4) % 4;
        let fraction_pad = (4 - scale_digits % 4) % 4;
        let mut padded = vec![0u8; lead + scale_digits.saturating_sub(digits.len())];
        padded.extend_from_slice(digits);
        padded.extend(std::iter::repeat_n(0, fraction_pad));
        let groups: Vec<u16> = padded
            .chunks(4)
            .map(|chunk| {
                chunk
                    .iter()
                    .fold(0, |group, digit| group * 10 + u16::from(*digit))
            })
            .collect();
        let integer_groups = (integer + lead) / 4;
        let first = groups.iter().position(|group| *group != 0);
        let last = groups.iter().rposition(|group| *group != 0);
        let (Some(first), Some(last)) = (first, last) else {
            return wire(0, 0, 0, scale, &[]);
        };
        let weight = i16::try_from(integer_groups).unwrap_or(i16::MAX)
            - 1
            - i16::try_from(first).unwrap_or(i16::MAX);
        let kept = &groups[first..=last];
        wire(
            u16::try_from(kept.len()).unwrap_or(u16::MAX),
            weight,
            if negative { NEGATIVE } else { 0 },
            scale,
            kept,
        )
    }

    fn decimal_digits(text: &str) -> Vec<u8> {
        text.bytes()
            .filter(u8::is_ascii_digit)
            .map(|byte| byte - b'0')
            .collect()
    }

    /// `text`'s value in the server's form, at the scale its fraction shows.
    fn server_text(text: &str) -> Vec<u8> {
        let scale = text
            .split_once('.')
            .map_or(0, |(_, fraction)| fraction.len());
        server(
            text.starts_with('-'),
            &decimal_digits(text),
            u16::try_from(scale).unwrap_or(u16::MAX),
        )
    }

    /// A xorshift generator, so the walk is the same on every run.
    struct Walk(u64);

    impl Walk {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn below(&mut self, bound: u64) -> u64 {
            self.next() % bound
        }
    }

    /// A `numeric`'s binary form read as text and through `ExactDecimal`.
    struct Read {
        raw: Vec<u8>,
        /// Whether `raw` is in the form the server writes.
        server: bool,
        text: Result<String, String>,
        decimal: Result<String, String>,
        /// Whether the text came from the digits rather than through
        /// `ExactDecimal`.
        from_digits: bool,
    }

    fn read(raw: Vec<u8>, server: bool) -> Read {
        Read {
            text: through_text(&raw),
            decimal: through_decimal(&raw),
            from_digits: matches!(digits(&raw), Some(Form::Digits { .. })),
            raw,
            server,
        }
    }

    /// Each text is what `ExactDecimal` reads, written, or its refusal, and a
    /// value in the server's form that it reads was written from its digits.
    fn agree(reads: Vec<Read>) -> Result<(), String> {
        for Read {
            raw,
            server,
            text,
            decimal,
            from_digits,
        } in reads
        {
            if text != decimal {
                return Err(format!(
                    "{raw:?} is {text:?} as text, {decimal:?} as a decimal"
                ));
            }
            if server && decimal.is_ok() && !from_digits {
                return Err(format!("{raw:?} was read through ExactDecimal"));
            }
        }
        Ok(())
    }

    // [spec:pgorm:req:bindings.values/test]
    #[test]
    fn text_is_the_decimals_for_server_written_values() -> Result<(), String> {
        fn reads() -> Vec<Read> {
            let mut walk = Walk(0x9e37_79b9_7f4a_7c15);
            (0..200_000)
                .map(|_| {
                    // Up to 31 digits, so coefficients either side of 2^96
                    // (29 digits) arise, at every scale to 30, past the most.
                    let length = usize::try_from(walk.below(32)).unwrap_or(0);
                    let mut digits: Vec<u8> = (0..length)
                        .map(|_| u8::try_from(walk.below(10)).unwrap_or(0))
                        .collect();
                    // Runs of zeros, which leave whole groups zero.
                    if walk.below(4) == 0 {
                        let bound = u64::try_from(length).unwrap_or(0) + 1;
                        let from = usize::try_from(walk.below(bound)).unwrap_or(0);
                        let to = usize::try_from(walk.below(bound)).unwrap_or(0);
                        for digit in &mut digits[from.min(to)..from.max(to)] {
                            *digit = 0;
                        }
                    }
                    let scale = u16::try_from(walk.below(31)).unwrap_or(0);
                    read(server(walk.below(2) == 0, &digits, scale), true)
                })
                .collect()
        }
        agree(reads())
    }

    // [spec:pgorm:req:bindings.values/test]
    #[test]
    fn text_is_the_decimals_at_the_range_edges() -> Result<(), String> {
        fn reads() -> Vec<Read> {
            let mut reads = Vec::new();
            for text in [
                "79228162514264337593543950335",
                "79228162514264337593543950336",
                "1",
                "10000",
                "99999999999999999999999999999",
            ] {
                let digits = decimal_digits(text);
                // The same digits with trailing zeros, which raise the
                // coefficient past the most at some scale.
                let mut longer = digits.clone();
                longer.extend([0, 0, 0, 0, 0]);
                for scale in 0..=30 {
                    for negative in [false, true] {
                        reads.push(read(server(negative, &digits, scale), true));
                        reads.push(read(server(negative, &longer, scale), true));
                    }
                }
            }
            // Each power of ten as an integer and as a fraction, short of
            // 10^32, past which rust_decimal's decoder panics through both
            // paths.
            for places in 0..32 {
                let mut digits = vec![1u8];
                digits.extend(std::iter::repeat_n(0, places));
                for scale in [0, 1, 4, 28] {
                    reads.push(read(server(false, &digits, scale), true));
                }
                let scale = u16::try_from(places).unwrap_or(0);
                reads.push(read(server(true, &[1], scale), true));
            }
            reads
        }
        agree(reads())
    }

    // [spec:pgorm:req:bindings.values/test]
    #[test]
    fn text_is_the_decimals_for_any_wire_form() -> Result<(), String> {
        fn reads() -> Vec<Read> {
            // Forms the server does not write — zero groups at either end, a
            // signed or weighted zero, digits past the scale, NaN,
            // infinities, a group past 9999, a short or long body — as
            // `ExactDecimal` reads or refuses each. Weights stay under 7:
            // past it rust_decimal's decoder can panic on a power of 10,000
            // past 96 bits, which both paths reach alike, through
            // `ExactDecimal`.
            let mut walk = Walk(0x2545_f491_4f6c_dd1d);
            let mut reads: Vec<Read> = (0..100_000)
                .map(|_| {
                    let count = walk.below(6);
                    let groups: Vec<u16> = (0..count)
                        .map(|_| match walk.below(4) {
                            0 => 0,
                            1 => u16::try_from(walk.below(10)).unwrap_or(0),
                            2 => 9_999,
                            _ => u16::try_from(walk.below(10_001)).unwrap_or(0),
                        })
                        .collect();
                    let weight = i16::try_from(walk.below(15)).unwrap_or(0) - 8;
                    let sign = [0, NEGATIVE, 0xC000, 0xD000, 0xF000, 1]
                        [usize::try_from(walk.below(6)).unwrap_or(0)];
                    let scale = u16::try_from(walk.below(33)).unwrap_or(0);
                    let declared = match walk.below(8) {
                        0 => count + 1,
                        1 => count.saturating_sub(1),
                        _ => count,
                    };
                    let declared = u16::try_from(declared).unwrap_or(0);
                    read(wire(declared, weight, sign, scale, &groups), false)
                })
                .collect();
            for short in [
                &[][..],
                &[0, 0, 0, 0, 0, 0, 0],
                &[0, 1, 0, 0, 0, 0, 0, 0, 0],
            ] {
                reads.push(read(short.to_vec(), false));
            }
            reads
        }
        agree(reads())
    }

    // [spec:pgorm:req:bindings.values/test]
    #[test]
    fn text_refuses_what_no_decimal_holds() -> Result<(), String> {
        /// A value past a `Decimal`'s range, read as text, and what its
        /// refusal says.
        struct Refused {
            value: &'static str,
            text: Result<String, String>,
            reason: &'static str,
        }
        fn refusals() -> Vec<Refused> {
            // rust_decimal refuses an integer past 2^96 itself, in words of
            // its own; `ExactDecimal` refuses a fraction that is.
            let scale = "more than 28 fractional digits";
            let coefficient = "exceeds";
            [
                ("0.00000000000000000000000000001", scale),
                ("1.00000000000000000000000000000", scale),
                ("-12.345678901234567890123456789012", scale),
                ("79228162514264337593543950336", coefficient),
                ("-7.9228162514264337593543950336", coefficient),
                ("100000000000000000000000000000.0", coefficient),
            ]
            .into_iter()
            .map(|(value, reason)| Refused {
                value,
                text: through_text(&server_text(value)),
                reason,
            })
            .collect()
        }
        fn refused(refusals: Vec<Refused>) -> Result<(), String> {
            for Refused {
                value,
                text,
                reason,
            } in refusals
            {
                match text {
                    Err(error) if error.contains(reason) => {}
                    Err(error) => return Err(format!("{value} is refused as {error:?}")),
                    Ok(text) => return Err(format!("{value} is read as {text}")),
                }
            }
            Ok(())
        }
        refused(refusals())
    }

    // [spec:pgorm:req:bindings.values/test]
    #[test]
    fn text_keeps_the_scale_and_the_sign() -> Result<(), String> {
        /// A value's text, read from one binary form of it.
        struct Written {
            value: &'static str,
            form: &'static str,
            text: Result<String, String>,
        }
        fn written() -> Vec<Written> {
            let mut written = Vec::new();
            for value in [
                "19.9900",
                "-0.001",
                "1536.123456",
                "100000000",
                "0.0000000000000000000000000001",
                "-79228162514264337593543950335",
                "7.9228162514264337593543950335",
                "0.000",
                "0",
            ] {
                written.push(Written {
                    value,
                    form: "the server's",
                    text: through_text(&server_text(value)),
                });
                // rust_decimal keeps zero groups at the end of an integer,
                // and writes every zero at scale 0.
                if value.bytes().any(|digit| matches!(digit, b'1'..=b'9')) {
                    let mut rust = BytesMut::new();
                    let text = Decimal::from_str_exact(value)
                        .map_err(|error| error.to_string())
                        .and_then(|decimal| {
                            decimal
                                .to_sql(&Type::NUMERIC, &mut rust)
                                .map_err(|error| error.to_string())
                        })
                        .and_then(|_| through_text(&rust));
                    written.push(Written {
                        value,
                        form: "rust_decimal's",
                        text,
                    });
                }
            }
            written
        }
        fn kept(written: Vec<Written>) -> Result<(), String> {
            for Written { value, form, text } in written {
                if text.as_deref() != Ok(value) {
                    return Err(format!("{value} is {text:?} from {form} form"));
                }
            }
            Ok(())
        }
        kept(written())
    }
}
