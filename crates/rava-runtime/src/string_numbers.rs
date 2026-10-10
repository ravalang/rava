//! `Rava.String`'s number spellings (Design 72 decision 6): parsing under
//! the normative grammar and rendering with an
//! explicit base or number of places, codes 219–225.
//!
//! ```text
//! sign      := "+" | "-"
//! decimal   := DIGIT ("_"? DIGIT)*            DIGIT is U+0030–U+0039
//! hex       := HEX ("_"? HEX)*                HEX is 0–9, a–f, A–F
//! exponent  := ("e" | "E") sign? DIGIT+
//! integer   := sign? ( "0x" hex | decimal )
//! number    := sign? ( decimal "/" decimal
//!                    | decimal ("." decimal)? exponent? )
//! ```
//!
//! Every accepted scalar is ASCII, so the byte offset of the first scalar
//! that cannot continue the grammar is also its scalar index. A malformed
//! spelling is refused before its size is considered. A spelling's bits are
//! then estimated from its digit counts and checked against the `integer bit
//! length` budget before any conversion, and rendered sizes are checked
//! against the String ceiling before any digit is produced.
use super::string_unicode::Meter;
use super::*;
use num_rational::BigRational;
use num_traits::{One, Signed, ToPrimitive, Zero};

/// log2 10 × 10^27, rounded up, so `decimal_bits` never underestimates.
const LOG2_10: u128 = 3_321_928_094_887_362_347_870_319_430;
const LOG2_10_SCALE: u128 = 1_000_000_000_000_000_000_000_000_000;

/// ⌈digits × log2 10⌉: the bits a value spelled with `digits` decimal digits
/// may need.
fn decimal_bits(digits: u64) -> u64 {
    (digits as u128)
        .checked_mul(LOG2_10)
        .map_or(u64::MAX, |product| {
            u64::try_from(product.div_ceil(LOG2_10_SCALE)).unwrap_or(u64::MAX)
        })
}

/// A spelling the grammar refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Refusal {
    /// The scalar index of the first scalar that cannot continue the
    /// grammar, or the scalar count when the input ends early.
    Unexpected(usize),
    /// `parse number`'s zero denominator.
    ZeroDenominator,
}

/// Why a scan stopped: a refusal, or a scratch fault.
enum Stop {
    Refusal(Refusal),
    Fault(RuntimeError),
}
impl From<RuntimeError> for Stop {
    fn from(fault: RuntimeError) -> Self {
        Self::Fault(fault)
    }
}
fn unexpected(at: usize) -> Stop {
    Stop::Refusal(Refusal::Unexpected(at))
}

/// An exponent's sign (true when negative) and its digits.
type Exponent<'a> = Option<(bool, &'a [u8])>;

struct Scanner<'a> {
    bytes: &'a [u8],
    at: usize,
}
impl<'a> Scanner<'a> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }
    /// An optional sign; true when it is `-`.
    fn sign(&mut self) -> bool {
        match self.peek() {
            Some(b'-') => {
                self.at += 1;
                true
            }
            Some(b'+') => {
                self.at += 1;
                false
            }
            _ => false,
        }
    }
    /// `DIGIT ("_"? DIGIT)*` in the chosen alphabet, appending the digits
    /// without their separators to `digits`.
    fn digits(&mut self, hex: bool, digits: &mut Vec<u8>, m: &mut Meter<'_>) -> Result<(), Stop> {
        let digit = |byte: u8| {
            if hex {
                byte.is_ascii_hexdigit()
            } else {
                byte.is_ascii_digit()
            }
        };
        if !self.peek().is_some_and(digit) {
            return Err(unexpected(self.at));
        }
        loop {
            match self.peek() {
                Some(byte) if digit(byte) => {
                    m.push(digits, byte)?;
                    self.at += 1;
                }
                // A separator must be followed by a digit.
                Some(b'_') => {
                    if !self.bytes.get(self.at + 1).copied().is_some_and(digit) {
                        return Err(unexpected(self.at + 1));
                    }
                    self.at += 1;
                }
                _ => return Ok(()),
            }
        }
    }
    /// An optional `exponent`: its sign and its digits, which carry no
    /// separator.
    fn exponent(&mut self) -> Result<Exponent<'a>, Stop> {
        if !matches!(self.peek(), Some(b'e' | b'E')) {
            return Ok(None);
        }
        self.at += 1;
        let negative = self.sign();
        let start = self.at;
        while self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
            self.at += 1;
        }
        if self.at == start {
            return Err(unexpected(self.at));
        }
        Ok(Some((negative, &self.bytes[start..self.at])))
    }
    /// The end of the input; anything else cannot continue the grammar.
    fn end(&self) -> Result<(), Stop> {
        if self.at == self.bytes.len() {
            Ok(())
        } else {
            Err(unexpected(self.at))
        }
    }
}

/// The value of the `integer` production. Its bits, ⌈d × log2 10⌉ for d
/// decimal digits or 4d for hexadecimal, are checked against `bits` before
/// conversion.
fn parse_integer(
    text: &str,
    bits: u64,
    m: &mut Meter<'_>,
) -> Result<Result<BigInt, Refusal>, RuntimeError> {
    m.ticks(text.len())?;
    let mut scanner = Scanner {
        bytes: text.as_bytes(),
        at: 0,
    };
    let negative = scanner.sign();
    let hex = scanner.bytes[scanner.at..].starts_with(b"0x");
    if hex {
        scanner.at += 2;
    }
    let mut digits = m.vector(0)?;
    match scanner
        .digits(hex, &mut digits, m)
        .and_then(|()| scanner.end())
    {
        Ok(()) => {}
        Err(Stop::Refusal(refusal)) => return Ok(Err(refusal)),
        Err(Stop::Fault(fault)) => return Err(fault),
    }
    let count = digits.len() as u64;
    let estimate = if hex {
        count.saturating_mul(4)
    } else {
        decimal_bits(count)
    };
    if estimate > bits {
        return Err(RuntimeError::budget(
            "integer bit length",
            bits,
            Some(estimate),
        ));
    }
    let magnitude =
        BigInt::parse_bytes(&digits, if hex { 16 } else { 10 }).ok_or(RuntimeError::InvalidKind)?;
    Ok(Ok(if negative { -magnitude } else { magnitude }))
}

/// The `number` production after its sign: the mantissa's whole digits, then
/// a denominator (true) or fraction digits in `rest`, and the exponent.
fn scan_number<'a>(
    scanner: &mut Scanner<'a>,
    whole: &mut Vec<u8>,
    rest: &mut Vec<u8>,
    m: &mut Meter<'_>,
) -> Result<(bool, Exponent<'a>), Stop> {
    scanner.digits(false, whole, m)?;
    let scanned = match scanner.peek() {
        Some(b'/') => {
            scanner.at += 1;
            scanner.digits(false, rest, m)?;
            (true, None)
        }
        Some(b'.') => {
            scanner.at += 1;
            scanner.digits(false, rest, m)?;
            (false, scanner.exponent()?)
        }
        _ => (false, scanner.exponent()?),
    };
    scanner.end()?;
    Ok(scanned)
}

/// The exact, reduced value of the `number` production. Its bits,
/// ⌈(d + e) × log2 10⌉ with `d` the mantissa's digits on both sides of the
/// point, or the numerator's and the denominator's, and `e` the exponent's
/// magnitude, are checked against `bits` before conversion. An exponent with
/// more than six significant digits faults from its digit count alone.
fn parse_number(
    text: &str,
    bits: u64,
    m: &mut Meter<'_>,
) -> Result<Result<BigRational, Refusal>, RuntimeError> {
    m.ticks(text.len())?;
    let mut scanner = Scanner {
        bytes: text.as_bytes(),
        at: 0,
    };
    let negative = scanner.sign();
    let (mut whole, mut rest) = (m.vector(0)?, m.vector(0)?);
    let (fraction, exponent) = match scan_number(&mut scanner, &mut whole, &mut rest, m) {
        Ok(scanned) => scanned,
        Err(Stop::Refusal(refusal)) => return Ok(Err(refusal)),
        Err(Stop::Fault(fault)) => return Err(fault),
    };
    let (exponent_negative, magnitude) = match exponent {
        None => (false, 0u64),
        Some((negative, digits)) => {
            let significant = digits
                .iter()
                .position(|digit| *digit != b'0')
                .map_or(&[][..], |first| &digits[first..]);
            if significant.len() > 6 {
                return Err(RuntimeError::budget("integer bit length", bits, None));
            }
            let magnitude = significant
                .iter()
                .fold(0u64, |value, digit| value * 10 + u64::from(digit - b'0'));
            (negative, magnitude)
        }
    };
    let count = (whole.len() as u64)
        .saturating_add(rest.len() as u64)
        .saturating_add(magnitude);
    let estimate = decimal_bits(count);
    if estimate > bits {
        return Err(RuntimeError::budget(
            "integer bit length",
            bits,
            Some(estimate),
        ));
    }
    let integer = |digits: &[u8]| BigInt::parse_bytes(digits, 10).ok_or(RuntimeError::InvalidKind);
    let value = if fraction {
        let denominator = integer(&rest)?;
        if denominator.is_zero() {
            return Ok(Err(Refusal::ZeroDenominator));
        }
        BigRational::new(integer(&whole)?, denominator)
    } else {
        let places = rest.len() as i128;
        for digit in rest {
            m.push(&mut whole, digit)?;
        }
        let mantissa = integer(&whole)?;
        let power = if exponent_negative {
            -(magnitude as i128) - places
        } else {
            magnitude as i128 - places
        };
        let ten = |power: i128| num_traits::pow(BigInt::from(10), power as usize);
        if power >= 0 {
            BigRational::from_integer(mantissa * ten(power))
        } else {
            BigRational::new(mantissa, ten(-power))
        }
    };
    Ok(Ok(if negative { -value } else { value }))
}

/// The spelling of `value` in `hex` or decimal: an optional `-`, `0x` for
/// hexadecimal, and lowercase digits without grouping.
fn integer_spelling(value: &BigInt, hex: bool) -> String {
    let sign = if value.is_negative() { "-" } else { "" };
    if hex {
        format!("{sign}0x{}", value.magnitude().to_str_radix(16))
    } else {
        format!("{sign}{}", value.magnitude())
    }
}

/// The fewest bytes the spelling of a value of `bits` bits can take, so a
/// spelling that cannot fit the ceiling is refused before conversion.
fn spelling_floor(bits: u64, hex: bool) -> u64 {
    match bits {
        0 => 1,
        bits if hex => (bits - 1) / 4 + 3,
        // A value of `bits` bits is at least 2^(bits - 1), which has
        // ⌊(bits - 1) × log10 2⌋ + 1 digits; 0.30102 is slightly below
        // log10 2, so the floor never overstates.
        bits => ((bits - 1) as u128 * 30_102 / 100_000) as u64 + 1,
    }
}

/// The decimal places `denominator` needs: the larger of its exponents of 2
/// and 5, or `None` when another prime divides it.
fn places_needed(denominator: &BigInt) -> Option<u64> {
    let twos = denominator.trailing_zeros().unwrap_or(0);
    let mut rest = denominator >> twos;
    let mut fives = 0u64;
    let five = BigInt::from(5);
    while (&rest % &five).is_zero() {
        rest /= &five;
        fives += 1;
    }
    rest.is_one().then_some(twos.max(fives))
}

impl Runtime {
    /// A rendered spelling as a new String, refused when it exceeds the
    /// ceiling; its bytes are charged as output.
    fn spelling(&mut self, text: String) -> Result<u64, RuntimeError> {
        self.codec_work(text.len())?;
        self.allocate_string(text)
    }

    /// Refuse a spelling of at least `floor` bytes beyond the String ceiling
    /// before any digit is produced.
    fn spelling_fits(&self, floor: u64) -> Result<(), RuntimeError> {
        let ceiling = self.budgets.string_bytes as u64;
        if floor > ceiling {
            return Err(RuntimeError::budget("String bytes", ceiling, Some(floor)));
        }
        Ok(())
    }

    /// `Unexpected` with `UnexpectedScalar { at }` in the issue family of
    /// `out`'s failure case.
    fn number_refusal(
        &mut self,
        out: u32,
        refusal: Refusal,
        zero_denominator_case: usize,
    ) -> Result<u64, RuntimeError> {
        let issue = self.payload_kind(out, 1)?;
        let reason = match refusal {
            Refusal::Unexpected(at) => {
                let scalar = self.payload_kind(issue, 0)?;
                let at = self.string_new_index(self.field_kind(scalar, 0)?, at)?;
                let scalar = self.build_record(scalar, &[at])?;
                self.tagged(issue, 0, scalar)?
            }
            Refusal::ZeroDenominator => self.tagged(issue, zero_denominator_case, 0)?,
        };
        self.tagged(out, 1, reason)
    }

    pub(super) fn string_number_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        let (a, kind) = args[0];
        let bits = self.limits.bits;
        match code {
            // parse integer, parse natural
            219 | 220 => {
                let parsed = self.string_read(a, None, |s, _, m| parse_integer(s, bits, m))?;
                let value = match parsed {
                    Ok(value) => value,
                    Err(refusal) => return self.number_refusal(out, refusal, 1),
                };
                if code == 219 {
                    let value = self.allocate(value)?;
                    return self.tagged(out, 0, value);
                }
                if value.is_negative() {
                    let issue = self.payload_kind(out, 1)?;
                    let negative = self.tagged(issue, 1, 0)?;
                    return self.tagged(out, 1, negative);
                }
                let natural = self.payload_kind(out, 0)?;
                let value = self.wrapped_int(natural, value)?;
                self.tagged(out, 0, value)
            }
            // parse number
            221 => {
                let parsed = self.string_read(a, None, |s, _, m| parse_number(s, bits, m))?;
                match parsed {
                    Ok(value) => {
                        let value = self.allocate_number(value)?;
                        self.tagged(out, 0, value)
                    }
                    Err(refusal) => self.number_refusal(out, refusal, 1),
                }
            }
            // render integer, render natural
            222 | 223 => {
                let value = if code == 222 {
                    self.get(a)?.clone()
                } else {
                    self.ri(a, kind)?
                };
                let hex = self.variant(args[1].0, args[1].1)?.case == 1;
                self.spelling_fits(spelling_floor(value.bits(), hex))?;
                self.spelling(integer_spelling(&value, hex))
            }
            // render fraction
            224 => {
                let value = self.get_number(a)?.clone();
                let floor = spelling_floor(value.numer().bits(), false)
                    + if value.is_integer() {
                        0
                    } else {
                        1 + spelling_floor(value.denom().bits(), false)
                    };
                self.spelling_fits(floor)?;
                let text = if value.is_integer() {
                    integer_spelling(value.numer(), false)
                } else {
                    format!(
                        "{}/{}",
                        integer_spelling(value.numer(), false),
                        value.denom()
                    )
                };
                self.spelling(text)
            }
            // render decimal
            225 => {
                let value = self.get_number(a)?.clone();
                let places = self.ri(args[1].0, args[1].1)?;
                // The typed failures are decided from the denominator first.
                let issue = self.payload_kind(out, 1)?;
                let Some(needed) = places_needed(value.denom()) else {
                    let reason = self.tagged(issue, 0, 0)?;
                    return self.tagged(out, 1, reason);
                };
                if BigInt::from(needed) > places {
                    let payload = self.payload_kind(issue, 1)?;
                    let needed =
                        self.wrapped_int(self.field_kind(payload, 0)?, BigInt::from(needed))?;
                    let payload = self.build_record(payload, &[needed])?;
                    let reason = self.tagged(issue, 1, payload)?;
                    return self.tagged(out, 1, reason);
                }
                // Then the output size: the places, a point and the integer
                // part, which is at least 2^(p - q - 1) for numerator and
                // denominator bit lengths p and q.
                let places = places.to_u64().unwrap_or(u64::MAX);
                let whole = value.numer().bits().saturating_sub(value.denom().bits());
                let floor = places
                    .saturating_add(u64::from(places > 0))
                    .saturating_add(spelling_floor(whole, false));
                self.spelling_fits(floor)?;
                // Then the product value × 10^places, as for multiplication.
                let scale = decimal_bits(places);
                let magnitude = value.numer().bits();
                if magnitude != 0 && magnitude.saturating_add(scale) > bits.saturating_add(1) {
                    return Err(RuntimeError::budget(
                        "integer multiplication work bits",
                        bits.saturating_add(1),
                        magnitude.checked_add(scale),
                    ));
                }
                let scaled = value.numer().magnitude()
                    * num_traits::pow(num_bigint::BigUint::from(10u8), places as usize)
                    / value.denom().magnitude();
                let mut digits = scaled.to_string();
                let places = places as usize;
                if digits.len() <= places {
                    digits.insert_str(0, &"0".repeat(places + 1 - digits.len()));
                }
                let point = digits.len() - places;
                let sign = if value.is_negative() { "-" } else { "" };
                let text = if places == 0 {
                    format!("{sign}{digits}")
                } else {
                    format!("{sign}{}.{}", &digits[..point], &digits[point..])
                };
                let text = self.spelling(text)?;
                self.tagged(out, 0, text)
            }
            _ => Err(RuntimeError::InvalidKind),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meter<T>(f: impl FnOnce(&mut Meter<'_>) -> T) -> T {
        let mut steps = 0;
        f(&mut Meter {
            steps: &mut steps,
            maximum_steps: None,
            available: 64 * 1024 * 1024,
            scratch: 0,
            string_bytes: MAX_STRING_BYTES,
            cancellation: None,
        })
    }
    fn integer(text: &str) -> Result<BigInt, Refusal> {
        meter(|m| parse_integer(text, 1_048_576, m)).unwrap()
    }
    fn number(text: &str) -> Result<BigRational, Refusal> {
        meter(|m| parse_number(text, 1_048_576, m)).unwrap()
    }
    fn ratio(numerator: i64, denominator: i64) -> BigRational {
        BigRational::new(numerator.into(), denominator.into())
    }

    #[test]
    fn integers_follow_the_grammar_and_report_the_first_scalar_that_cannot_continue() {
        for (text, value) in [
            ("+5", 5),
            ("-0", 0),
            ("1_000", 1000),
            ("0xFF", 255),
            ("0xff", 255),
            ("-0x1_f", -31),
            ("007", 7),
        ] {
            assert_eq!(integer(text), Ok(value.into()), "{text}");
        }
        for (text, at) in [
            ("", 0),
            ("12_", 3),
            ("-", 1),
            ("1__0", 2),
            ("_1", 0),
            ("1_", 2),
            (" 5", 0),
            ("\u{665}", 0),
            ("0x", 2),
            ("0X1", 1),
            ("0x_1", 2),
            ("1e3", 1),
            ("5 ", 1),
            ("1.0", 1),
        ] {
            assert_eq!(integer(text), Err(Refusal::Unexpected(at)), "{text}");
        }
        // A 5,000-digit spelling is accepted although the source lexer stops
        // at 4,096 characters.
        assert_eq!(
            integer(&"9".repeat(5_000)).unwrap().to_string().len(),
            5_000
        );
    }

    #[test]
    fn numbers_are_exact_and_reduced() {
        for (text, value) in [
            ("1e3", ratio(1000, 1)),
            ("1e+3", ratio(1000, 1)),
            ("1E3", ratio(1000, 1)),
            ("1.5e3", ratio(1500, 1)),
            ("1.5e-2", ratio(3, 200)),
            ("1_0e5", ratio(1_000_000, 1)),
            ("2/4", ratio(1, 2)),
            ("-3/4", ratio(-3, 4)),
            ("1.0", ratio(1, 1)),
            ("-0.25", ratio(-1, 4)),
            ("+5", ratio(5, 1)),
            ("1e0000003", ratio(1000, 1)),
        ] {
            assert_eq!(number(text), Ok(value), "{text}");
        }
        for (text, at) in [
            ("", 0),
            ("0x10", 1),
            (".5", 0),
            ("12.", 3),
            ("1e1_0", 3),
            ("1e", 2),
            ("1e+", 3),
            ("1/2e3", 3),
            ("1.5/2", 3),
            ("3/-4", 2),
            ("1/", 2),
        ] {
            assert_eq!(number(text), Err(Refusal::Unexpected(at)), "{text}");
        }
        assert_eq!(number("1/0"), Err(Refusal::ZeroDenominator));
        assert_eq!(number("-0/00"), Err(Refusal::ZeroDenominator));
    }

    #[test]
    fn spellings_beyond_the_bit_budget_fault_before_conversion() {
        fn bits<T: std::fmt::Debug>(
            result: Result<T, RuntimeError>,
        ) -> (&'static str, Option<u64>) {
            match result {
                Err(RuntimeError::Limit(limit)) => (limit.resource, limit.observed),
                other => panic!("{other:?}"),
            }
        }
        let estimate = decimal_bits(400_000);
        assert_eq!(
            bits(meter(|m| parse_integer(&"1".repeat(400_000), 1_048_576, m))),
            ("integer bit length", Some(estimate))
        );
        assert_eq!(
            bits(meter(|m| parse_number("1e400000", 1_048_576, m))),
            ("integer bit length", Some(decimal_bits(400_001)))
        );
        // Seven significant exponent digits fault from the count alone.
        assert_eq!(
            bits(meter(|m| parse_number("1e1000000", 1_048_576, m))),
            ("integer bit length", None)
        );
        // 315,652 digits are the most whose estimate fits 1,048,576 bits.
        assert_eq!(decimal_bits(315_652), 1_048_574);
        assert_eq!(decimal_bits(315_653), 1_048_577);
        assert_eq!(decimal_bits(400_000), 1_328_772);
        // A malformed spelling is refused before its size is considered.
        assert_eq!(
            meter(|m| parse_integer(&format!("{}x", "1".repeat(400_000)), 1_048_576, m)).unwrap(),
            Err(Refusal::Unexpected(400_000))
        );
    }

    #[test]
    fn decimal_places_come_from_the_denominator() {
        assert_eq!(places_needed(&BigInt::from(1)), Some(0));
        assert_eq!(places_needed(&BigInt::from(8)), Some(3));
        assert_eq!(places_needed(&BigInt::from(2)), Some(1));
        assert_eq!(places_needed(&BigInt::from(40)), Some(3));
        assert_eq!(places_needed(&BigInt::from(625)), Some(4));
        assert_eq!(places_needed(&BigInt::from(3)), None);
        assert_eq!(places_needed(&BigInt::from(30)), None);
        assert_eq!(integer_spelling(&BigInt::from(-255), true), "-0xff");
        assert_eq!(integer_spelling(&BigInt::from(0), true), "0x0");
        assert_eq!(integer_spelling(&BigInt::from(-12), false), "-12");
        for value in [0i64, 1, -1, 9, 10, 99, 100, 255, 256, -65_536, i64::MAX] {
            let value = BigInt::from(value);
            for hex in [false, true] {
                let length = integer_spelling(&value, hex).len() as u64;
                assert!(spelling_floor(value.bits(), hex) <= length, "{value} {hex}");
            }
        }
    }

    #[test]
    fn long_spellings_parse_and_hexadecimal_stays_linear() {
        // Design 72 test 12: decimal conversion is quadratic in the digit
        // count and hexadecimal linear; both complete at 10^5 digits.
        for digits in [1_000usize, 10_000, 100_000] {
            let nines = integer(&"9".repeat(digits)).unwrap();
            assert_eq!(nines.bits(), decimal_bits(digits as u64));
            let hex = integer(&format!("0x{}", "f".repeat(digits))).unwrap();
            assert_eq!(hex.bits(), 4 * digits as u64);
        }
        let seconds = |run: &dyn Fn()| {
            let mut times = (0..3)
                .map(|_| {
                    let start = std::time::Instant::now();
                    run();
                    start.elapsed().as_secs_f64()
                })
                .collect::<Vec<_>>();
            times.sort_by(f64::total_cmp);
            times[1]
        };
        let hex = |n: usize| format!("0x{}", "f".repeat(n));
        let (small, large) = (hex(25_000), hex(100_000));
        let a = seconds(&|| {
            integer(&small).unwrap();
        });
        let b = seconds(&|| {
            integer(&large).unwrap();
        });
        assert!(b <= a * 10.0 + 0.02, "hexadecimal: {a:.4} s, then {b:.4} s");
    }
}
