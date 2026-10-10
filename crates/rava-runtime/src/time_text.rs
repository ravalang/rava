//! Locale-independent Gregorian and exact time text (Design 126).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Issue {
    Unexpected(usize),
    Cancelled,
    LeapSecond,
    OutOfRange,
}
pub(super) const NS: i128 = 1_000_000_000;
pub(super) const DAY: i128 = 86_400 * NS;
// Gregorian civil arithmetic, with an epoch at 1970-01-01; Euclidean division
// keeps the same definition for BCE dates and year zero.
pub(super) fn ordinal(y: i32, m: i8, d: i8) -> i64 {
    let y = i64::from(y) - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = i64::from(m) + if m > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
}
pub(super) fn date(day: i64) -> Result<jiff::civil::Date, Issue> {
    let z = day.checked_add(719468).ok_or(Issue::OutOfRange)?;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let y = y + i64::from(m <= 2);
    if !(-9999..=9999).contains(&y) {
        return Err(Issue::OutOfRange);
    }
    jiff::civil::Date::new(y as i16, m as i8, d as i8).map_err(|_| Issue::OutOfRange)
}
pub(super) fn write_date(d: jiff::civil::Date, w: &mut dyn std::fmt::Write) -> std::fmt::Result {
    write!(
        w,
        "{}{:04}-{:02}-{:02}",
        if d.year() < 0 { "-" } else { "" },
        d.year().unsigned_abs(),
        d.month(),
        d.day()
    )
}
pub(super) fn write_civil(
    d: jiff::civil::DateTime,
    w: &mut dyn std::fmt::Write,
) -> std::fmt::Result {
    write_date(d.date(), w)?;
    write!(w, "T{:02}:{:02}:{:02}", d.hour(), d.minute(), d.second())?;
    write_fraction(d.subsec_nanosecond() as i128, w)
}
fn write_fraction(mut n: i128, w: &mut dyn std::fmt::Write) -> std::fmt::Result {
    if n == 0 {
        return Ok(());
    }
    let mut width = 9;
    while n % 10 == 0 {
        n /= 10;
        width -= 1;
    }
    write!(w, ".{n:0width$}")
}
struct Parser<'a> {
    s: &'a str,
    i: usize,
}
impl Parser<'_> {
    fn bad(&self) -> Issue {
        // Every consumed grammar byte is ASCII; the first non-ASCII byte is unconsumed.
        Issue::Unexpected(self.i)
    }
    fn digits(&mut self, n: usize) -> Result<i32, Issue> {
        let mut v = 0;
        for _ in 0..n {
            let Some(b) = self.s.as_bytes().get(self.i).filter(|b| b.is_ascii_digit()) else {
                return Err(self.bad());
            };
            v = v * 10 + i32::from(*b - b'0');
            self.i += 1;
        }
        Ok(v)
    }
    fn one(&mut self, chars: &[u8]) -> Result<u8, Issue> {
        let Some(b) = self.s.as_bytes().get(self.i).filter(|b| chars.contains(b)) else {
            return Err(self.bad());
        };
        self.i += 1;
        Ok(*b)
    }
    fn end(&self) -> Result<(), Issue> {
        if self.i == self.s.len() {
            Ok(())
        } else {
            Err(self.bad())
        }
    }
}
pub(super) fn parse_date(s: &str) -> Result<jiff::civil::Date, Issue> {
    let mut p = Parser { s, i: 0 };
    let sign = if s.starts_with('-') {
        p.i += 1;
        -1
    } else {
        1
    };
    let y = p.digits(4)? * sign;
    p.one(b"-")?;
    let m = p.digits(2)?;
    p.one(b"-")?;
    let d = p.digits(2)?;
    p.end()?;
    jiff::civil::Date::new(y as i16, m as i8, d as i8).map_err(|_| Issue::OutOfRange)
}
pub(super) fn parse_instant(s: &str) -> Result<i128, Issue> {
    let mut p = Parser { s, i: 0 };
    let y = p.digits(4)?;
    p.one(b"-")?;
    let mo = p.digits(2)?;
    p.one(b"-")?;
    let d = p.digits(2)?;
    p.one(b"Tt")?;
    let h = p.digits(2)?;
    p.one(b":")?;
    let m = p.digits(2)?;
    p.one(b":")?;
    let sec = p.digits(2)?;
    let mut nanos = 0i32;
    if s.as_bytes().get(p.i) == Some(&b'.') {
        p.i += 1;
        let start = p.i;
        nanos = p.digits(1)?;
        while s.as_bytes().get(p.i).is_some_and(u8::is_ascii_digit) {
            if p.i - start == 9 {
                return Err(p.bad());
            }
            nanos = nanos * 10 + p.digits(1)?;
        }
        nanos *= 10i32.pow(9 - (p.i - start) as u32);
    }
    let marker = p.one(b"Zz+-")?;
    let (mut oh, mut om) = (0, 0);
    if marker == b'+' || marker == b'-' {
        oh = p.digits(2)?;
        p.one(b":")?;
        om = p.digits(2)?;
    }
    p.end()?;
    if sec == 60 {
        return Err(Issue::LeapSecond);
    }
    if h > 23
        || m > 59
        || sec > 59
        || oh > 23
        || om > 59
        || jiff::civil::Date::new(y as i16, mo as i8, d as i8).is_err()
    {
        return Err(Issue::OutOfRange);
    }
    let offset = (oh * 60 + om) * 60 * if marker == b'-' { -1 } else { 1 };
    Ok(i128::from(ordinal(y, mo as i8, d as i8)) * DAY
        + i128::from(h * 3600 + m * 60 + sec - offset) * NS
        + i128::from(nanos))
}
pub(super) fn instant_parts(n: i128) -> Result<(jiff::civil::Date, i128), Issue> {
    let day = i64::try_from(n.div_euclid(DAY)).map_err(|_| Issue::OutOfRange)?;
    let date = date(day)?;
    if date.year() < 0 {
        return Err(Issue::OutOfRange);
    }
    Ok((date, n.rem_euclid(DAY)))
}
pub(super) fn write_instant(
    date: jiff::civil::Date,
    rest: i128,
    w: &mut dyn std::fmt::Write,
) -> std::fmt::Result {
    write_date(date, w)?;
    let seconds = rest / NS;
    write!(
        w,
        "T{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )?;
    write_fraction(rest % NS, w)?;
    w.write_char('Z')
}
#[cfg(test)]
fn render_instant(n: i128) -> Result<String, Issue> {
    let (d, rest) = instant_parts(n)?;
    let mut s = String::new();
    write_instant(d, rest, &mut s).unwrap();
    Ok(s)
}
pub(super) const UNITS: [(&str, u64); 8] = [
    ("week", 604800000000000),
    ("day", 86400000000000),
    ("hour", 3600000000000),
    ("minute", 60000000000),
    ("second", 1000000000),
    ("millisecond", 1000000),
    ("microsecond", 1000),
    ("nanosecond", 1),
];
pub(super) fn duration_term_with<'a>(
    s: &'a str,
    cursor: &mut usize,
    mut cancelled: impl FnMut() -> bool,
) -> Result<Option<(&'a str, u64)>, Issue> {
    if cancelled() {
        return Err(Issue::Cancelled);
    }
    let mut p = Parser { s, i: *cursor };
    if p.i == s.len() && p.i != 0 {
        return Ok(None);
    }
    let start = p.i;
    p.digits(1)?;
    while s.as_bytes().get(p.i).is_some_and(u8::is_ascii_digit) {
        p.i += 1;
        if p.i.is_multiple_of(4096) && cancelled() {
            return Err(Issue::Cancelled);
        }
    }
    let number = &s[start..p.i];
    p.one(b" ")?;
    let unit_start = p.i;
    while s.as_bytes().get(p.i).is_some_and(u8::is_ascii_alphabetic) {
        p.i += 1;
        if p.i.is_multiple_of(4096) && cancelled() {
            return Err(Issue::Cancelled);
        }
    }
    let word = &s[unit_start..p.i];
    let found = UNITS
        .iter()
        .find(|(name, _)| word == *name || word.strip_suffix('s') == Some(*name));
    let Some((_, scale)) = found else {
        let prefix = UNITS
            .iter()
            .map(|(name, _)| {
                word.bytes()
                    .zip(name.bytes().chain(std::iter::once(b's')))
                    .take_while(|(a, b)| a == b)
                    .count()
            })
            .max()
            .unwrap_or(0);
        return Err(Issue::Unexpected(unit_start + prefix));
    };
    if p.i < s.len() {
        p.one(b" ")?;
        if p.i == s.len() {
            return Err(p.bad());
        }
    }
    if cancelled() {
        return Err(Issue::Cancelled);
    }
    *cursor = p.i;
    Ok(Some((number, *scale)))
}
#[cfg(test)]
fn duration_term<'a>(s: &'a str, cursor: &mut usize) -> Result<Option<(&'a str, u64)>, Issue> {
    duration_term_with(s, cursor, || false)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gregorian_epoch_and_every_day_roundtrip() {
        assert_eq!(ordinal(1970, 1, 1), 0);
        assert_eq!(ordinal(2000, 3, 1) - ordinal(2000, 2, 28), 2);
        assert_eq!(ordinal(1900, 3, 1) - ordinal(1900, 2, 28), 1);
        for day in ordinal(-9999, 1, 1)..=ordinal(9999, 12, 31) {
            let d = date(day).unwrap();
            assert_eq!(ordinal(d.year().into(), d.month(), d.day()), day);
        }
    }
    #[test]
    fn timestamps_exact_endpoints_and_error_precedence() {
        for s in [
            "0000-01-01T00:00:00Z",
            "1969-12-31T23:59:59.999999999Z",
            "2000-02-29T12:34:56.123456789Z",
            "9999-12-31T23:59:59.999999999Z",
        ] {
            assert_eq!(render_instant(parse_instant(s).unwrap()).unwrap(), s);
        }
        assert_eq!(parse_instant("1970-01-01t01:00:00+01:00"), Ok(0));
        assert_eq!(
            parse_instant("2026-13-01T00:00:60Z"),
            Err(Issue::LeapSecond)
        );
        for (s, i) in [
            ("2026-01-01T00:00:60Zx", 20),
            ("2026-01-01T00:00:00+99:99x", 25),
            ("2026-01-01T00:00:00.1234567890Z", 29),
            ("2026-01-01T00:00:00Zé", 20),
            ("é", 0),
        ] {
            assert_eq!(parse_instant(s), Err(Issue::Unexpected(i)), "{s}");
        }
        for s in ["0000-01-01T00:00:00+23:59", "9999-12-31T23:59:59-23:59"] {
            assert!(parse_instant(s).is_ok());
            assert_eq!(
                render_instant(parse_instant(s).unwrap()),
                Err(Issue::OutOfRange)
            );
        }
    }
    #[test]
    fn duration_grammar_positions() {
        let s = "12 weeks 1 nanosecond 2 days";
        let mut i = 0;
        assert_eq!(duration_term(s, &mut i), Ok(Some(("12", UNITS[0].1))));
        assert_eq!(duration_term(s, &mut i), Ok(Some(("1", 1))));
        assert_eq!(duration_term(s, &mut i), Ok(Some(("2", UNITS[1].1))));
        assert_eq!(duration_term(s, &mut i), Ok(None));
        for (s, at) in [
            ("", 0),
            ("-1 second", 0),
            ("1.2 seconds", 1),
            ("1  second", 2),
            ("1 second ", 9),
            ("1 secondsx", 9),
            ("1 é", 2),
        ] {
            assert_eq!(duration_term(s, &mut 0), Err(Issue::Unexpected(at)), "{s}");
        }
    }
}
#[cfg(test)]
mod cancellation_tests {
    use super::*;
    #[test]
    fn long_digit_and_invalid_unit_runs_poll_within_bounded_chunks() {
        for s in [
            format!("{} seconds", "0".repeat(100_000)),
            format!("1 {}", "x".repeat(100_000)),
        ] {
            let mut polls = 0;
            let mut cursor = 0;
            let result = duration_term_with(&s, &mut cursor, || {
                polls += 1;
                polls >= 3
            });
            assert_eq!(result, Err(Issue::Cancelled));
            assert_eq!(polls, 3);
            assert_eq!(cursor, 0);
        }
    }
}

#[cfg(test)]
mod position_tests {
    use super::*;
    #[test]
    fn long_ascii_prefix_reports_first_bad_scalar_without_recounting() {
        for suffix in ["?", "é"] {
            let input = format!("{}{suffix}", "0".repeat(100000));
            let mut polls = 0;
            let result = duration_term_with(&input, &mut 0, || {
                polls += 1;
                false
            });
            assert_eq!(result, Err(Issue::Unexpected(100000)));
            assert_eq!(polls, 25);
        }
    }
}
