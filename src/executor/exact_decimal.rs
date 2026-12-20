//! A `numeric` read only when a [`Decimal`] holds it exactly.

use pgorm_driver::row::RowIndex;
use pgorm_driver::types::{FromSql, Type};
use rust_decimal::Decimal;

use crate::{QueryResult, TryGetError, TryGetable};

type WireError = Box<dyn std::error::Error + Sync + Send>;

/// The largest coefficient a `Decimal` holds, 2^96 - 1.
const MAX_COEFFICIENT: u128 = (1 << 96) - 1;

/// The most fractional digits a `Decimal` holds.
const MAX_SCALE: u16 = 28;

/// The sign word of a negative `numeric`.
const NEGATIVE: u16 = 0x4000;

const PAST_96_BITS: &str = "the numeric has no exact decimal: its coefficient exceeds 96 bits";

const PAST_SCALE: &str = "the numeric has no exact decimal: it has digits past its scale";

/// A `numeric` that [`Decimal`] holds exactly, its scale included, or a
/// decode error. rust_decimal's own decoder rounds a value with more than 28
/// fractional digits, keeps no coefficient past 96 bits, and panics on one
/// whose last digit group stands for 10,000^8 or 10,000^9 (`1e32` among
/// them), so this never runs it: the value is [`ExactNumeric`]'s, counted from
/// the digit groups the server sent. Every `Decimal` pgorm decodes reads
/// through this: a `Decimal` or `Vec<Decimal>` field or tuple element, a
/// `numrange`'s bounds, a range type a schema created
/// ([`CreatedRangeCodec`](crate::CreatedRangeCodec)), a binary COPY's rows,
/// and the language bindings' `numeric` values.
// [spec:pgorm:req:bindings.values]
// [spec:pgorm:req:exec.decode.decimal-exact+2]
#[derive(Debug)]
pub struct ExactDecimal(pub Decimal);

/// A `numeric` read only where a `Decimal` holds it exactly: one past 28
/// fractional digits or a 96-bit coefficient fails to decode rather than
/// coming back rounded, as COPY rows and the bindings read it.
// [spec:pgorm:req:exec.decode.decimal-exact+2]
impl TryGetable for Decimal {
    fn try_get_by<I: RowIndex + std::fmt::Display>(
        res: &QueryResult,
        idx: I,
    ) -> Result<Self, TryGetError> {
        let result: ExactDecimal = res.row.try_get(idx).map_err(TryGetError::postgres)?;
        Ok(result.0)
    }

    // [spec:pgorm:sem:exec.verify.accepts+1]
    fn accepts(ty: &Type) -> bool {
        <Decimal as FromSql>::accepts(ty)
    }
}

impl From<ExactDecimal> for Decimal {
    fn from(exact: ExactDecimal) -> Self {
        exact.0
    }
}

// [spec:pgorm:req:exec.decode.decimal-exact+2]
impl<'a> FromSql<'a> for ExactDecimal {
    fn from_sql(_: &Type, raw: &'a [u8]) -> Result<Self, WireError> {
        ExactNumeric::read(raw).map(|numeric| Self(numeric.decimal()))
    }

    fn accepts(ty: &Type) -> bool {
        <Decimal as FromSql>::accepts(ty)
    }
}

/// A `numeric`'s binary form that a [`Decimal`] holds exactly: its sign, its
/// display scale and its base-10,000 digit groups from the first nonzero one
/// to the last, the coefficient they make at that scale counted as they are
/// read. [`ExactDecimal`] is its [`decimal`](Self::decimal); a reader that
/// builds its decimals from text writes them from its groups.
#[derive(Debug, Clone, Copy)]
pub struct ExactNumeric<'a> {
    negative: bool,
    /// The power of 10,000 the first group stands for, 0 for zero.
    weight: i32,
    scale: u16,
    /// The groups, big-endian in pairs of bytes, none zero at either end.
    groups: &'a [[u8; 2]],
    coefficient: u128,
}

// [spec:pgorm:req:exec.decode.decimal-exact+2]
impl<'a> ExactNumeric<'a> {
    /// `raw`, a `numeric`'s binary form, or why no `Decimal` holds it exactly:
    /// NaN or an infinity, more than 28 fractional digits, a coefficient past
    /// 96 bits at its scale, a nonzero digit past its scale, or bytes that are
    /// no `numeric`.
    pub fn read(raw: &'a [u8]) -> Result<Self, WireError> {
        let sent = header(raw)?;
        let nonzero = |group: &[u8; 2]| *group != [0, 0];
        let (Some(first), Some(last)) = (
            sent.groups.iter().position(nonzero),
            sent.groups.iter().rposition(nonzero),
        ) else {
            return Ok(Self {
                weight: 0,
                groups: &[],
                ..sent
            });
        };
        let groups = sent.groups.get(first..=last).unwrap_or_default();
        let weight = sent.weight - i32::try_from(first)?;
        Ok(Self {
            weight,
            groups,
            coefficient: coefficient(weight, sent.scale, groups)?,
            ..sent
        })
    }

    /// Whether the value is negative; a zero is when its sign word says so.
    pub fn is_negative(&self) -> bool {
        self.negative
    }

    /// The display scale: the decimal digits written past the point.
    pub fn scale(&self) -> u16 {
        self.scale
    }

    /// The power of 10,000 the first nonzero digit group stands for, or 0 for
    /// zero.
    pub fn weight(&self) -> i32 {
        self.weight
    }

    /// The digit group standing for 10,000^`power`, 0 past the first and last
    /// nonzero ones.
    pub fn group(&self, power: i32) -> u16 {
        usize::try_from(self.weight - power)
            .ok()
            .and_then(|index| self.groups.get(index))
            .map_or(0, |group| u16::from_be_bytes(*group))
    }

    /// The `Decimal` that holds the value, as rust_decimal's decoder reads a
    /// value it holds: its scale kept and its sign word's sign, a zero's
    /// included.
    pub fn decimal(&self) -> Decimal {
        let word = |shift: u32| u32::try_from((self.coefficient >> shift) & 0xFFFF_FFFF);
        let mut decimal = Decimal::from_parts(
            word(0).unwrap_or(0),
            word(32).unwrap_or(0),
            word(64).unwrap_or(0),
            false,
            u32::from(self.scale),
        );
        decimal.set_sign_negative(self.negative);
        decimal
    }
}

/// A `numeric`'s binary form as sent, its groups not yet trimmed nor its
/// coefficient counted, refused unless a `Decimal` could hold such a form:
/// the sign of a number, at most 28 fractional digits, every group a
/// base-10,000 digit.
fn header(raw: &[u8]) -> Result<ExactNumeric<'_>, WireError> {
    let invalid = || -> WireError { "invalid numeric binary representation".into() };
    let ([c0, c1, w0, w1, s0, s1, d0, d1], digits) =
        raw.split_first_chunk::<8>().ok_or_else(invalid)?;
    let (groups, []) = digits.as_chunks::<2>() else {
        return Err(invalid());
    };
    if usize::from(u16::from_be_bytes([*c0, *c1])) != groups.len() {
        return Err("invalid numeric digit count".into());
    }
    let sign = u16::from_be_bytes([*s0, *s1]);
    if !matches!(sign, 0 | NEGATIVE) {
        return Err("the numeric is NaN or infinite, which a decimal cannot hold".into());
    }
    if groups
        .iter()
        .any(|group| u16::from_be_bytes(*group) >= 10_000)
    {
        return Err("invalid numeric digit".into());
    }
    let scale = u16::from_be_bytes([*d0, *d1]);
    if scale > MAX_SCALE {
        return Err("the numeric has more than 28 fractional digits, a decimal's most".into());
    }
    Ok(ExactNumeric {
        negative: sign == NEGATIVE,
        weight: i32::from(i16::from_be_bytes([*w0, *w1])),
        scale,
        groups,
        coefficient: 0,
    })
}

/// The coefficient of the value `groups` make at `scale`, the first nonzero
/// group standing for 10,000^`weight` and the last nonzero, or a refusal: a
/// nonzero digit past the scale, or a coefficient past 96 bits.
fn coefficient(weight: i32, scale: u16, groups: &[[u8; 2]]) -> Result<u128, WireError> {
    // The decimal places the coefficient runs past the last group's last
    // digit, short of it where the scale ends inside that group.
    let places = 4 * (weight - i32::try_from(groups.len())? + 1) + i32::from(scale);
    if places < -3 {
        return Err(PAST_SCALE.into());
    }
    let mut whole: u128 = 0;
    for group in groups {
        whole = whole * 10_000 + u128::from(u16::from_be_bytes(*group));
        // Even with three digits past the scale dropped, past this the
        // coefficient is past 96 bits.
        if whole > MAX_COEFFICIENT * 1_000 {
            return Err(PAST_96_BITS.into());
        }
    }
    let coefficient = if places >= 0 {
        10u128
            .checked_pow(places.unsigned_abs())
            .and_then(|shift| whole.checked_mul(shift))
    } else {
        let dropped = 10u128.pow(places.unsigned_abs());
        if !whole.is_multiple_of(dropped) {
            return Err(PAST_SCALE.into());
        }
        Some(whole / dropped)
    };
    coefficient
        .filter(|coefficient| *coefficient <= MAX_COEFFICIENT)
        .ok_or_else(|| PAST_96_BITS.into())
}

#[cfg(test)]
mod tests {
    use bytes::BytesMut;
    use pgorm_driver::types::ToSql;

    use super::*;

    fn numeric(text: &str) -> Result<Vec<u8>, WireError> {
        let mut out = BytesMut::new();
        Decimal::from_str_exact(text)?.to_sql(&Type::NUMERIC, &mut out)?;
        Ok(out.to_vec())
    }

    fn wire(weight: i16, sign: u16, scale: u16, groups: &[u16]) -> Vec<u8> {
        let count = u16::try_from(groups.len()).unwrap_or(u16::MAX);
        let mut raw = Vec::with_capacity(8 + groups.len() * 2);
        for word in [count, weight.cast_unsigned(), sign, scale] {
            raw.extend_from_slice(&word.to_be_bytes());
        }
        for group in groups {
            raw.extend_from_slice(&group.to_be_bytes());
        }
        raw
    }

    fn exact(raw: &[u8]) -> Result<Decimal, String> {
        ExactDecimal::from_sql(&Type::NUMERIC, raw)
            .map(|exact| exact.0)
            .map_err(|error| error.to_string())
    }

    // [spec:pgorm:req:bindings.values/test]
    #[test]
    fn numerics_decode_exactly_or_not_at_all() -> Result<(), WireError> {
        assert_eq!(
            ExactDecimal::from_sql(&Type::NUMERIC, &numeric("19.9900")?)?
                .0
                .to_string(),
            "19.9900"
        );
        // NaN: no digits, the NaN sign word.
        let nan = [0, 0, 0, 0, 0xC0, 0, 0, 0];
        assert!(ExactDecimal::from_sql(&Type::NUMERIC, &nan).is_err());
        // Scale 29, one digit group: more fractional digits than a decimal keeps.
        let fine = [0, 1, 0xFF, 0xF8, 0, 0, 0, 29, 0, 1];
        assert!(ExactDecimal::from_sql(&Type::NUMERIC, &fine).is_err());
        assert!(ExactDecimal::from_sql(&Type::NUMERIC, &[0; 7]).is_err());
        Ok(())
    }

    // [spec:pgorm:req:bindings.values/test]
    #[test]
    fn an_exact_numeric_keeps_rust_decimal_bytes() -> Result<(), WireError> {
        for text in [
            "0.0000",
            "1.2300",
            "-42.001",
            "79228162514264337593543950335",
        ] {
            let raw = numeric(text)?;
            // The Rust encoder canonicalizes zero scale on the wire.
            let rust = Decimal::from_sql(&Type::NUMERIC, &raw)?;
            let exact = ExactDecimal::from_sql(&Type::NUMERIC, &raw)?.0;
            assert_eq!(exact.serialize(), rust.serialize());
        }
        Ok(())
    }

    // [spec:pgorm:req:bindings.values/test]
    #[test]
    fn a_rounded_numeric_is_refused() {
        // 1 + 1e-32 in base-10000 groups, which rust_decimal's decoder rounds.
        let words: [u16; 13] = [9, 0, 0, 32, 1, 0, 0, 0, 0, 0, 0, 0, 1];
        let raw: Vec<_> = words.iter().flat_map(|word| word.to_be_bytes()).collect();
        assert!(Decimal::from_sql(&Type::NUMERIC, &raw).is_ok());
        assert!(ExactDecimal::from_sql(&Type::NUMERIC, &raw).is_err());
    }

    /// A wire form read through `ExactDecimal`, beside the text of the
    /// decimal it should read as, or a word of its refusal.
    struct Read {
        form: String,
        read: Result<Decimal, String>,
        expected: Result<&'static str, &'static str>,
    }

    fn read(
        (weight, sign, scale): (i16, u16, u16),
        groups: &[u16],
        expected: Result<&'static str, &'static str>,
    ) -> Read {
        Read {
            form: format!("{groups:?} at weight {weight}, sign {sign:#x}, scale {scale}"),
            read: exact(&wire(weight, sign, scale, groups)),
            expected,
        }
    }

    /// Each form reads as the decimal expected of it, or is refused so.
    fn as_expected(reads: Vec<Read>) -> Result<(), String> {
        for Read {
            form,
            read,
            expected,
        } in reads
        {
            match (&read, expected) {
                (Ok(value), Ok(text)) if value.to_string() == text => {}
                (Err(error), Err(reason)) if error.contains(reason) => {}
                _ => return Err(format!("{form} is {read:?}, not {expected:?}")),
            }
        }
        Ok(())
    }

    // [spec:pgorm:req:exec.decode.decimal-exact+2/test]
    #[test]
    fn a_numeric_past_range_by_exponent_is_refused() -> Result<(), String> {
        fn reads() -> Vec<Read> {
            let mut reads = Vec::new();
            // Each last digit group stands for 10,000^8 or 10,000^9, which
            // rust_decimal's decoder panics on, or past them.
            for (weight, groups) in [
                (8, &[1][..]),
                (9, &[1]),
                (9, &[1000]),
                (9, &[1, 1]),
                (9, &[1, 0]),
                (10, &[9999, 9999, 9999]),
                (11, &[9999, 9999, 9999]),
                (12, &[1]),
                (i16::MAX, &[1]),
            ] {
                for scale in [0, 2, 28] {
                    for sign in [0, NEGATIVE] {
                        reads.push(read((weight, sign, scale), groups, Err("96 bits")));
                    }
                }
            }
            // A zero is one whatever weight its groups are written at.
            for (weight, groups) in [(7, &[][..]), (8, &[0]), (9, &[0, 0]), (i16::MAX, &[])] {
                reads.push(read((weight, 0, 2), groups, Ok("0.00")));
            }
            reads
        }
        as_expected(reads())
    }

    // [spec:pgorm:req:exec.decode.decimal-exact+2/test]
    #[test]
    fn a_digit_past_the_scale_is_refused() -> Result<(), String> {
        fn reads() -> Vec<Read> {
            vec![
                // 1.5 written at scale 0, and 0.00005 at scale 4.
                read((0, 0, 0), &[1, 5000], Err("past its scale")),
                read((-2, 0, 4), &[5000], Err("past its scale")),
                // Zeros past the scale are no digit: 1.5000 at scale 1, 1 at 0.
                read((0, 0, 1), &[1, 5000], Ok("1.5")),
                read((0, 0, 0), &[1, 0, 0], Ok("1")),
            ]
        }
        as_expected(reads())
    }

    /// A xorshift generator, so a walk is the same on every run.
    struct Walk(u64);

    impl Walk {
        fn below(&mut self, bound: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % bound
        }

        fn pick<T: Copy>(&mut self, choices: &[T]) -> T {
            let index = self.below(u64::try_from(choices.len()).unwrap_or(1));
            choices[usize::try_from(index).unwrap_or(0)]
        }
    }

    // [spec:pgorm:req:exec.decode.decimal-exact+2/test]
    #[test]
    fn reads_as_rust_decimal_reads_exactly_or_refuses() -> Result<(), String> {
        /// A value's weight, sign and digit groups from the first nonzero one to
        /// the last, or zero's.
        fn canonical(weight: i16, sign: u16, groups: &[u16]) -> (i32, u16, Vec<u16>) {
            match (
                groups.iter().position(|group| *group != 0),
                groups.iter().rposition(|group| *group != 0),
            ) {
                (Some(first), Some(last)) => (
                    i32::from(weight) - i32::try_from(first).unwrap_or(i32::MAX),
                    sign,
                    groups[first..=last].to_vec(),
                ),
                _ => (0, 0, Vec::new()),
            }
        }

        /// What reading through rust_decimal's decoder and keeping only a value
        /// that writes back as it was sent, its scale included, gives: for a form
        /// whose last group stands below 10,000^8, the ones it reads without
        /// panicking. Past that, the value is zero or is past 2^96.
        fn written_back(weight: i16, sign: u16, scale: u16, groups: &[u16]) -> Option<Decimal> {
            if scale > 28 {
                return None;
            }
            if i32::from(weight) - i32::try_from(groups.len()).unwrap_or(0) + 1 >= 8 {
                return groups.iter().all(|group| *group == 0).then(|| {
                    let mut zero = Decimal::new(0, u32::from(scale));
                    zero.set_sign_negative(sign == NEGATIVE);
                    zero
                });
            }
            let raw = wire(weight, sign, scale, groups);
            let value = Decimal::from_sql(&Type::NUMERIC, &raw).ok()?;
            let mut encoded = BytesMut::new();
            value.to_sql(&Type::NUMERIC, &mut encoded).ok()?;
            let words: Vec<u16> = encoded
                .chunks(2)
                .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
                .collect();
            let back = canonical(words[1].cast_signed(), words[2], &words[4..]);
            (value.scale() == u32::from(scale) && back == canonical(weight, sign, groups))
                .then_some(value)
        }

        /// A wire form as `ExactDecimal` reads it and as [`written_back`]
        /// does, each as its decimal's bytes, or `None` where refused.
        struct Compared {
            form: String,
            exact: Option<[u8; 16]>,
            written_back: Option<[u8; 16]>,
        }

        fn agree(compared: Vec<Compared>) -> Result<(), String> {
            for Compared {
                form,
                exact,
                written_back,
            } in compared
            {
                if exact != written_back {
                    return Err(format!("{form} is {exact:?}, not {written_back:?}"));
                }
            }
            Ok(())
        }

        fn compared() -> Vec<Compared> {
            let mut walk = Walk(0x9e37_79b9_7f4a_7c15);
            (0..200_000)
                .map(|_| {
                    let count = walk.below(9);
                    let groups: Vec<u16> = (0..count)
                        .map(|_| match walk.below(4) {
                            0 => 0,
                            1 => u16::try_from(walk.below(10)).unwrap_or(0),
                            2 => 9_999,
                            _ => u16::try_from(walk.below(10_000)).unwrap_or(0),
                        })
                        .collect();
                    let weight = i16::try_from(walk.below(30)).unwrap_or(0) - 14;
                    let sign = walk.pick(&[0, NEGATIVE]);
                    let scale = u16::try_from(walk.below(31)).unwrap_or(0);
                    Compared {
                        form: format!(
                            "{groups:?} at weight {weight}, sign {sign:#x}, scale {scale}"
                        ),
                        exact: exact(&wire(weight, sign, scale, &groups))
                            .ok()
                            .map(|value| value.serialize()),
                        written_back: written_back(weight, sign, scale, &groups)
                            .map(|value| value.serialize()),
                    }
                })
                .collect()
        }
        agree(compared())
    }

    // [spec:pgorm:req:exec.decode.decimal-exact+2/test]
    #[test]
    fn every_decimal_reads_back_as_itself() -> Result<(), String> {
        /// A decimal sent as rust_decimal's encoder writes it, the bytes of
        /// the decimal it should read back as, and those of what
        /// `ExactDecimal` reads.
        struct Sent {
            decimal: Decimal,
            expected: [u8; 16],
            back: Result<[u8; 16], String>,
        }

        fn read_back(sent: Vec<Sent>) -> Result<(), String> {
            for Sent {
                decimal,
                expected,
                back,
            } in sent
            {
                if back.as_ref() != Ok(&expected) {
                    return Err(format!("{decimal} reads back as {back:?}"));
                }
            }
            Ok(())
        }

        fn sent() -> Vec<Sent> {
            let mut walk = Walk(0x2545_f491_4f6c_dd1d);
            (0..200_000)
                .map(|_| {
                    let digits = walk.below(30);
                    let coefficient = (0..digits).fold(0u128, |coefficient, _| {
                        coefficient * 10 + u128::from(walk.below(10))
                    });
                    let coefficient = i128::try_from(coefficient.min(MAX_COEFFICIENT))
                        .expect("a 96-bit coefficient is an i128");
                    let places = u32::try_from(walk.below(29)).unwrap_or(0);
                    let decimal =
                        Decimal::from_i128_with_scale(walk.pick(&[1, -1]) * coefficient, places);
                    let mut raw = BytesMut::new();
                    decimal
                        .to_sql(&Type::NUMERIC, &mut raw)
                        .expect("a decimal writes as a numeric");
                    // rust_decimal's encoder writes every zero at scale 0.
                    let expected = if decimal.is_zero() {
                        Decimal::ZERO
                    } else {
                        decimal
                    };
                    Sent {
                        decimal,
                        expected: expected.serialize(),
                        back: exact(&raw).map(|back| back.serialize()),
                    }
                })
                .collect()
        }
        read_back(sent())
    }
}
