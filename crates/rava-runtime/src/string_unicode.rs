//! Unicode 16 adapters with explicit traversal and fallible scratch budgets.
#[cfg(test)]
use super::MAX_STRING_BYTES;
use super::string_data as data;
use super::{RuntimeError, budgets::CANCELLATION_POLL_TICKS};
use caseless::Caseless;
use std::ops::Range;

/// The meter of one String kernel. Its work follows from the String ceiling,
/// so it has no per-call maximum (Design 75 decision 5): ticks count toward
/// the execution-step budget, and task cancellation is polled once per
/// started `CANCELLATION_POLL_TICKS`.
pub(super) struct Meter<'a> {
    pub steps: &'a mut u64,
    pub maximum_steps: Option<u64>,
    pub available: usize,
    pub scratch: usize,
    /// `String bytes`, `RAVA_MAX_STRING_BYTES`.
    pub string_bytes: usize,
    pub cancellation: Option<&'a rava_host::transport::Cancellation>,
}
impl Meter<'_> {
    pub fn tick(&mut self) -> Result<(), RuntimeError> {
        self.ticks(1)
    }
    pub fn ticks(&mut self, count: usize) -> Result<(), RuntimeError> {
        let next = self
            .steps
            .checked_add(count as u64)
            .ok_or(RuntimeError::budget("execution step", u64::MAX, None))?;
        if let Some(max) = self.maximum_steps
            && next > max
        {
            return Err(RuntimeError::budget("execution step", max, Some(next)));
        }
        if *self.steps / CANCELLATION_POLL_TICKS != next / CANCELLATION_POLL_TICKS
            && self.cancellation.is_some_and(|c| c.is_cancelled())
        {
            return Err(RuntimeError::TaskCancelled);
        }
        *self.steps = next;
        Ok(())
    }
    pub fn reserve(&mut self, bytes: usize) -> Result<(), RuntimeError> {
        let next = self.scratch.checked_add(bytes).ok_or(RuntimeError::budget(
            "String scratch bytes",
            self.available as u64,
            None,
        ))?;
        if next > self.available {
            return Err(RuntimeError::budget(
                "String scratch bytes",
                self.available as u64,
                Some(next as u64),
            ));
        }
        self.scratch = next;
        Ok(())
    }
    pub fn vector<T>(&mut self, length: usize) -> Result<Vec<T>, RuntimeError> {
        self.reserve(
            length
                .checked_mul(std::mem::size_of::<T>())
                .ok_or(RuntimeError::budget(
                    "String scratch bytes",
                    self.available as u64,
                    None,
                ))?,
        )?;
        let mut result = Vec::new();
        result
            .try_reserve_exact(length)
            .map_err(|_| RuntimeError::allocation("String scratch bytes", Some(length as u64)))?;
        Ok(result)
    }
    pub fn push<T>(&mut self, values: &mut Vec<T>, value: T) -> Result<(), RuntimeError> {
        if values.len() == values.capacity() {
            let capacity = values.capacity().saturating_mul(2).max(8);
            self.reserve(
                (capacity - values.capacity())
                    .checked_mul(std::mem::size_of::<T>())
                    .ok_or(RuntimeError::budget(
                        "String scratch bytes",
                        self.available as u64,
                        None,
                    ))?,
            )?;
            values
                .try_reserve_exact(capacity - values.len())
                .map_err(|_| {
                    RuntimeError::allocation("String scratch bytes", Some(capacity as u64))
                })?;
        }
        values.push(value);
        Ok(())
    }
    fn scalar(&mut self, output: &mut String, c: char) -> Result<(), RuntimeError> {
        self.tick()?;
        let length = output
            .len()
            .checked_add(c.len_utf8())
            .ok_or(RuntimeError::budget(
                "String bytes",
                self.string_bytes as u64,
                None,
            ))?;
        if length > self.string_bytes {
            return Err(RuntimeError::budget(
                "String bytes",
                self.string_bytes as u64,
                Some(length as u64),
            ));
        }
        if length > output.capacity() {
            let next = output
                .capacity()
                .saturating_mul(2)
                .max(16)
                .max(length)
                .min(self.string_bytes);
            self.reserve(next - output.capacity())?;
            output
                .try_reserve_exact(next - output.len())
                .map_err(|_| RuntimeError::allocation("String bytes", Some(next as u64)))?;
        }
        output.push(c);
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(super) enum Unit {
    Scalar,
    Grapheme,
    Word,
}

pub(super) fn walk(
    input: &str,
    unit: Unit,
    meter: &mut Meter<'_>,
    mut visit: impl FnMut(Range<usize>, &mut Meter<'_>) -> Result<(), RuntimeError>,
) -> Result<(), RuntimeError> {
    match unit {
        Unit::Scalar => {
            for (offset, c) in input.char_indices() {
                meter.tick()?;
                visit(offset..offset + c.len_utf8(), meter)?;
            }
        }
        Unit::Grapheme => walk_graphemes(input, meter, visit)?,
        Unit::Word => walk_words(input, meter, visit)?,
    }
    Ok(())
}

// UAX #29, Unicode 16 default extended clusters (GB1–GB999). Context is
// accumulated forward, including GB9c and GB11, so a cluster of arbitrary
// length needs constant state and one admission check per scalar.
fn walk_graphemes(
    input: &str,
    meter: &mut Meter<'_>,
    mut visit: impl FnMut(Range<usize>, &mut Meter<'_>) -> Result<(), RuntimeError>,
) -> Result<(), RuntimeError> {
    use data::Grapheme as G;
    let mut previous = G::Other;
    let mut regional_odd = false;
    let mut pictographic_extend = false;
    let mut pictographic_zwj = false;
    // 0: no consonant; 1: consonant plus extends; 2: a linker also occurred.
    let mut indic = 0;
    let mut start = 0;
    for (offset, c) in input.char_indices() {
        meter.tick()?;
        let category = data::grapheme(c);
        let pictographic = data::extended_pictographic(c);
        let consonant = data::incb_consonant(c);
        let boundary = if previous == G::Cr && category == G::Lf {
            false
        } else if matches!(previous, G::Cr | G::Lf | G::Control)
            || matches!(category, G::Cr | G::Lf | G::Control)
        {
            true
        } else {
            !(matches!(previous, G::L) && matches!(category, G::L | G::V | G::Lv | G::Lvt)
                || matches!(previous, G::Lv | G::V) && matches!(category, G::V | G::T)
                || matches!(previous, G::Lvt | G::T) && category == G::T
                || matches!(category, G::Extend | G::Zwj | G::SpacingMark)
                || previous == G::Prepend
                || consonant && indic == 2
                || pictographic_zwj && pictographic
                || previous == G::RegionalIndicator
                    && category == G::RegionalIndicator
                    && regional_odd)
        };
        if offset != 0 && boundary {
            visit(start..offset, meter)?;
            start = offset;
        }
        regional_odd = category == G::RegionalIndicator && !regional_odd;
        pictographic_zwj = category == G::Zwj && pictographic_extend;
        pictographic_extend = pictographic || category == G::Extend && pictographic_extend;
        indic = if consonant {
            1
        } else if data::incb_linker(c) && indic != 0 {
            2
        } else if data::incb_extend(c) {
            indic
        } else {
            0
        };
        previous = category;
    }
    if !input.is_empty() {
        visit(start..input.len(), meter)?;
    }
    Ok(())
}

impl data::Word {
    fn ignored(self) -> bool {
        matches!(self, Self::Extend | Self::Format | Self::Zwj)
    }
    fn newline(self) -> bool {
        matches!(self, Self::Cr | Self::Lf | Self::Newline)
    }
    fn letter(self) -> bool {
        matches!(self, Self::ALetter | Self::HebrewLetter)
    }
    fn mid_letter(self) -> bool {
        matches!(self, Self::MidLetter | Self::MidNumLet | Self::SingleQuote)
    }
    fn mid_number(self) -> bool {
        matches!(self, Self::MidNum | Self::MidNumLet | Self::SingleQuote)
    }
    fn extendable(self) -> bool {
        self.letter() || matches!(self, Self::Numeric | Self::Katakana)
    }
}

// UAX #29 default word boundaries (WB1–WB999). WB4 keeps two significant
// predecessors. Only a significant midpoint can need lookahead; its following
// ignored run is read at most once here and once by the main cursor. Thus the
// iterator has constant scratch, O(b) work, and checks inside every long run.
fn walk_words(
    input: &str,
    meter: &mut Meter<'_>,
    mut visit: impl FnMut(Range<usize>, &mut Meter<'_>) -> Result<(), RuntimeError>,
) -> Result<(), RuntimeError> {
    use data::Word as W;
    let (mut raw, mut previous, mut before) = (W::Other, W::Other, W::Other);
    let mut regional_odd = false;
    let mut start = 0;
    let mut cursor = input.char_indices();
    while let Some((offset, c)) = cursor.next() {
        meter.tick()?;
        let category = data::word(c);
        let mut following = W::Other;
        if previous.letter() && category.mid_letter()
            || previous == W::HebrewLetter && category == W::DoubleQuote
            || previous == W::Numeric && category.mid_number()
        {
            for (_, next) in cursor.clone() {
                meter.tick()?;
                let next = data::word(next);
                if !next.ignored() {
                    following = next;
                    break;
                }
            }
        }
        let boundary = if raw == W::Cr && category == W::Lf {
            false
        } else if raw.newline() || category.newline() {
            true
        } else if raw == W::Zwj && data::extended_pictographic(c)
            || raw == W::WSegSpace && category == W::WSegSpace
            || category.ignored()
        {
            false
        } else {
            !(previous.letter() && category.letter()
                || previous.letter() && category.mid_letter() && following.letter()
                || before.letter() && previous.mid_letter() && category.letter()
                || previous == W::HebrewLetter && category == W::SingleQuote
                || previous == W::HebrewLetter
                    && category == W::DoubleQuote
                    && following == W::HebrewLetter
                || before == W::HebrewLetter
                    && previous == W::DoubleQuote
                    && category == W::HebrewLetter
                || previous == W::Numeric && category == W::Numeric
                || previous.letter() && category == W::Numeric
                || previous == W::Numeric && category.letter()
                || before == W::Numeric && previous.mid_number() && category == W::Numeric
                || previous == W::Numeric && category.mid_number() && following == W::Numeric
                || previous == W::Katakana && category == W::Katakana
                || (previous.extendable() || previous == W::ExtendNumLet)
                    && category == W::ExtendNumLet
                || previous == W::ExtendNumLet && category.extendable()
                || previous == W::RegionalIndicator
                    && category == W::RegionalIndicator
                    && regional_odd)
        };
        if offset != 0 && boundary {
            visit(start..offset, meter)?;
            start = offset;
        }
        if offset == 0 || !category.ignored() || boundary {
            before = previous;
            previous = category;
            regional_odd = category == W::RegionalIndicator && !regional_odd;
        }
        raw = category;
    }
    if !input.is_empty() {
        visit(start..input.len(), meter)?;
    }
    Ok(())
}

pub(super) fn count(input: &str, unit: Unit, meter: &mut Meter<'_>) -> Result<usize, RuntimeError> {
    let mut n = 0;
    walk(input, unit, meter, |_, _| {
        n += 1;
        Ok(())
    })?;
    Ok(n)
}
pub(super) fn coordinates(
    input: &str,
    unit: Unit,
    start: usize,
    until: usize,
    meter: &mut Meter<'_>,
) -> Result<(usize, Option<Range<usize>>), RuntimeError> {
    let mut n = 0;
    let mut first = None;
    let mut last = None;
    walk(input, unit, meter, |r, _| {
        if n == start {
            first = Some(r.start);
        }
        if n == until {
            last = Some(r.start);
        }
        n += 1;
        Ok(())
    })?;
    if n == start {
        first = Some(input.len());
    }
    if n == until {
        last = Some(input.len());
    }
    Ok((n, first.zip(last).map(|(a, b)| a..b)))
}
pub(super) fn segments(
    input: &str,
    unit: Unit,
    words: bool,
    meter: &mut Meter<'_>,
) -> Result<Vec<Range<usize>>, RuntimeError> {
    let mut result = Vec::new();
    walk(input, unit, meter, |range, m| {
        let mut include = !words;
        if words {
            for c in input[range.clone()].chars() {
                m.tick()?;
                if data::alphabetic(c) || data::decimal_number(c) {
                    include = true;
                }
            }
        }
        if include {
            m.push(&mut result, range)?;
        }
        Ok(())
    })?;
    Ok(result)
}
pub(super) fn find(
    input: &str,
    needle: &str,
    start: usize,
    meter: &mut Meter<'_>,
) -> Result<Option<Range<usize>>, RuntimeError> {
    let mut start_byte = input.len();
    for (scalar, (byte, _)) in input.char_indices().enumerate() {
        meter.tick()?;
        if scalar == start {
            start_byte = byte;
            break;
        }
    }
    if needle.is_empty() {
        return Ok(Some(start..start));
    }
    let pattern = needle.as_bytes();
    let mut prefix = meter.vector(pattern.len())?;
    prefix.resize(pattern.len(), 0usize);
    let mut matched = 0;
    for i in 1..pattern.len() {
        meter.tick()?;
        while matched > 0 && pattern[i] != pattern[matched] {
            meter.tick()?;
            matched = prefix[matched - 1];
        }
        if pattern[i] == pattern[matched] {
            matched += 1;
        }
        prefix[i] = matched;
    }
    matched = 0;
    let mut found = None;
    for (i, &byte) in input.as_bytes()[start_byte..].iter().enumerate() {
        meter.tick()?;
        while matched > 0 && byte != pattern[matched] {
            meter.tick()?;
            matched = prefix[matched - 1];
        }
        if byte == pattern[matched] {
            matched += 1;
        }
        if matched == pattern.len() {
            found = Some(start_byte + i + 1 - pattern.len());
            break;
        }
    }
    let Some(byte) = found else { return Ok(None) };
    let mut begin = 0;
    for _ in input[..byte].chars() {
        meter.tick()?;
        begin += 1;
    }
    let mut length = 0;
    for _ in needle.chars() {
        meter.tick()?;
        length += 1;
    }
    Ok(Some(begin..begin + length))
}

pub(super) fn casing(
    input: &str,
    mode: u32,
    meter: &mut Meter<'_>,
) -> Result<String, RuntimeError> {
    let mut result = String::new();
    if mode == 132 {
        for c in input.chars().default_case_fold() {
            meter.scalar(&mut result, c)?;
        }
        return Ok(result);
    }
    let mut following = Vec::new();
    if mode == 131 {
        let mut next_cased = false;
        for c in input.chars().rev() {
            meter.tick()?;
            meter.push(&mut following, next_cased)?;
            if !data::case_ignorable(c) {
                next_cased = data::cased(c);
            }
        }
        following.reverse();
    }
    let mut previous_cased = false;
    for (i, c) in input.chars().enumerate() {
        meter.tick()?;
        if mode == 131 && c == '\u{03a3}' && previous_cased && !following[i] {
            meter.scalar(&mut result, '\u{03c2}')?;
        } else {
            let mapping = if mode == 130 {
                unicode_case_mapping::to_uppercase(c)
            } else {
                let m = unicode_case_mapping::to_lowercase(c);
                [m[0], m[1], 0]
            };
            if mapping[0] == 0 {
                meter.scalar(&mut result, c)?;
            } else {
                for point in mapping.into_iter().take_while(|v| *v != 0) {
                    meter.scalar(
                        &mut result,
                        char::from_u32(point).ok_or(RuntimeError::InvalidKind)?,
                    )?;
                }
            }
        }
        if !data::case_ignorable(c) {
            previous_cased = data::cased(c);
        }
    }
    Ok(result)
}

pub(super) fn normalize(
    input: &str,
    form: usize,
    meter: &mut Meter<'_>,
) -> Result<String, RuntimeError> {
    use unicode_normalization::char::{
        canonical_combining_class as ccc, compose, decompose_canonical, decompose_compatible,
    };
    let mut points = Vec::new();
    for c in input.chars() {
        meter.tick()?;
        let mut failure = None;
        let mut push = |d| {
            if failure.is_none()
                && let Err(e) = meter
                    .tick()
                    .and_then(|()| meter.push(&mut points, (ccc(d), d)))
            {
                failure = Some(e);
            }
        };
        if form >= 2 {
            decompose_compatible(c, &mut push);
        } else {
            decompose_canonical(c, &mut push);
        }
        if let Some(e) = failure {
            return Err(e);
        }
    }
    // Stable bottom-up merge sort per canonical segment. All allocation and work
    // remain fallible, including a whole String consisting of combining marks.
    let mut scratch = meter.vector(points.len())?;
    scratch.resize(points.len(), (0, '\0'));
    let mut start = 0;
    for end in 0..=points.len() {
        if end == points.len() || points[end].0 == 0 {
            let mut width = 1;
            while width < end - start {
                for left in (start..end).step_by(width * 2) {
                    let mid = (left + width).min(end);
                    let right = (mid + width).min(end);
                    let (mut a, mut b) = (left, mid);
                    for dst in &mut scratch[left..right] {
                        meter.tick()?;
                        if b == right || (a < mid && points[a].0 <= points[b].0) {
                            *dst = points[a];
                            a += 1;
                        } else {
                            *dst = points[b];
                            b += 1;
                        }
                    }
                }
                points[start..end].copy_from_slice(&scratch[start..end]);
                width *= 2;
            }
            start = end + 1;
        }
    }
    let mut result = String::new();
    if form == 1 || form == 3 {
        for (_, c) in points {
            meter.scalar(&mut result, c)?;
        }
        return Ok(result);
    }
    let mut output = meter.vector(points.len())?;
    let mut starter = None;
    let mut previous_class = 0;
    for (class, c) in points {
        meter.tick()?;
        if let Some(i) = starter
            && (previous_class == 0 || previous_class < class)
            && let Some(combined) = compose(output[i], c)
        {
            output[i] = combined;
            continue;
        }
        if class == 0 {
            starter = Some(output.len());
        }
        previous_class = class;
        output.push(c);
    }
    for c in output {
        meter.scalar(&mut result, c)?;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A String kernel has no work maximum, so it polls task cancellation
    /// instead, once per started 65,536 ticks (Design 75 decision 5).
    #[test]
    fn long_string_kernels_stop_when_their_task_is_cancelled() {
        let cancellation = rava_host::transport::Cancellation::default();
        let mut steps = 0;
        let mut meter = Meter {
            steps: &mut steps,
            maximum_steps: None,
            available: 64 * 1024 * 1024,
            scratch: 0,
            string_bytes: MAX_STRING_BYTES,
            cancellation: Some(&cancellation),
        };
        assert!(meter.ticks(70_000).is_ok());
        cancellation.cancel();
        assert!(meter.ticks(1_000).is_ok());
        assert_eq!(meter.ticks(65_536), Err(RuntimeError::TaskCancelled));
        assert_eq!(steps, 71_000);
    }
    fn run<T>(f: impl FnOnce(&mut Meter<'_>) -> Result<T, RuntimeError>) -> T {
        let mut steps = 0;
        f(&mut Meter {
            steps: &mut steps,
            string_bytes: MAX_STRING_BYTES,
            cancellation: None,
            maximum_steps: None,
            available: 64 * 1024 * 1024,
            scratch: 0,
        })
        .unwrap()
    }
    fn sequence(raw: &str) -> String {
        raw.split_whitespace()
            .map(|s| char::from_u32(u32::from_str_radix(s, 16).unwrap()).unwrap())
            .collect()
    }
    fn break_case(line: &str) -> Option<(String, Vec<usize>)> {
        let raw = line.split('#').next().unwrap().trim();
        if raw.is_empty() {
            return None;
        }
        let mut source = String::new();
        let mut boundaries = vec![];
        for token in raw.split_whitespace() {
            match token {
                "÷" => boundaries.push(source.len()),
                "×" => {}
                _ => source.push(char::from_u32(u32::from_str_radix(token, 16).unwrap()).unwrap()),
            }
        }
        Some((source, boundaries))
    }
    #[test]
    fn unicode_16_grapheme_conformance() {
        let mut count = 0;
        for line in
            include_str!("../../../stdlib/unicode/16.0.0/auxiliary/GraphemeBreakTest.txt").lines()
        {
            if let Some((source, expected)) = break_case(line) {
                let result = run(|m| segments(&source, Unit::Grapheme, false, m));
                let mut boundaries = vec![0];
                boundaries.extend(result.iter().map(|r| r.end));
                assert_eq!(boundaries, expected, "{line}");
                count += 1;
            }
        }
        assert_eq!(count, 1093);
    }
    #[test]
    fn unicode_16_word_conformance() {
        let mut count = 0;
        for line in
            include_str!("../../../stdlib/unicode/16.0.0/auxiliary/WordBreakTest.txt").lines()
        {
            if let Some((source, expected)) = break_case(line) {
                let result = run(|m| segments(&source, Unit::Word, false, m));
                let mut boundaries = vec![0];
                boundaries.extend(result.iter().map(|r| r.end));
                assert_eq!(boundaries, expected, "{line}");
                count += 1;
            }
        }
        assert_eq!(count, 1826);
    }
    #[test]
    fn unicode_16_normalization_conformance() {
        let mut count = 0;
        for line in include_str!("../../../stdlib/unicode/16.0.0/NormalizationTest.txt").lines() {
            let raw = line.split('#').next().unwrap().trim();
            if raw.is_empty() || raw.starts_with('@') {
                continue;
            }
            let values: Vec<_> = raw.split(';').take(5).map(sequence).collect();
            for (i, value) in values.iter().enumerate() {
                for form in 0..4 {
                    let expected = match form {
                        0 => {
                            if i < 3 {
                                1
                            } else {
                                3
                            }
                        }
                        1 => {
                            if i < 3 {
                                2
                            } else {
                                4
                            }
                        }
                        2 => 3,
                        _ => 4,
                    };
                    assert_eq!(
                        run(|m| normalize(value, form, m)),
                        values[expected],
                        "form{form} column{i}: {line}"
                    );
                }
            }
            count += 1;
        }
        assert_eq!(count, 19965);
    }
    #[test]
    fn unicode_16_full_case_folding_conformance() {
        let mut count = 0;
        for line in include_str!("../../../stdlib/unicode/16.0.0/CaseFolding.txt").lines() {
            let raw = line.split('#').next().unwrap().trim();
            if raw.is_empty() {
                continue;
            }
            let parts: Vec<_> = raw.split(';').map(str::trim).collect();
            if !matches!(parts[1], "C" | "F") {
                continue;
            }
            assert_eq!(
                run(|m| casing(&sequence(parts[0]), 132, m)),
                sequence(parts[2]),
                "{line}"
            );
            count += 1;
        }
        assert_eq!(count, 1557);
    }
    #[test]
    fn unicode_16_upper_lower_and_context_conformance() {
        use std::collections::BTreeMap;
        let mut mappings = BTreeMap::new();
        for line in include_str!("../../../stdlib/unicode/16.0.0/UnicodeData.txt").lines() {
            let p: Vec<_> = line.split(';').collect();
            // UCD includes the surrogate ranges; UTF-8 String accepts scalar values.
            if p[2] == "Cs" {
                continue;
            }
            let original = sequence(p[0]);
            let upper = if p[12].is_empty() {
                original.clone()
            } else {
                sequence(p[12])
            };
            let lower = if p[13].is_empty() {
                original.clone()
            } else {
                sequence(p[13])
            };
            mappings.insert(original, (upper, lower));
        }
        for line in include_str!("../../../stdlib/unicode/16.0.0/SpecialCasing.txt").lines() {
            let raw = line.split('#').next().unwrap().trim();
            if raw.is_empty() {
                continue;
            }
            let p: Vec<_> = raw.split(';').map(str::trim).collect();
            if p[4].is_empty() {
                mappings.insert(sequence(p[0]), (sequence(p[3]), sequence(p[1])));
            }
        }
        assert_eq!(mappings.len(), 40110);
        for (original, (upper, lower)) in mappings {
            assert_eq!(run(|m| casing(&original, 130, m)), upper);
            assert_eq!(run(|m| casing(&original, 131, m)), lower);
        }
        for (input, expected) in [
            ("ΟΣ", "ος"),
            ("ΟΣΑ", "οσα"),
            ("Σ", "σ"),
            ("AΣ\u{301}", "aς\u{301}"),
            ("AΣ\u{301}A", "aσ\u{301}a"),
            ("AΣ'", "aς'"),
            ("\0İß\u{ffff}", "\0i\u{307}ß\u{ffff}"),
        ] {
            assert_eq!(run(|m| casing(input, 131, m)), expected);
        }
    }
    #[test]
    fn string_units_words_coordinates_and_search() {
        let input = "e\u{301}\r\n🇦🇴";
        assert_eq!(run(|m| count(input, Unit::Scalar, m)), 6);
        assert_eq!(run(|m| count(input, Unit::Grapheme, m)), 3);
        for unit in [Unit::Scalar, Unit::Grapheme, Unit::Word] {
            let pieces = run(|m| segments(input, unit, false, m));
            assert_eq!(
                pieces.iter().map(|r| &input[r.clone()]).collect::<String>(),
                input
            );
        }
        let input = "² Ⅳ 2 café";
        let words = run(|m| segments(input, Unit::Word, true, m));
        assert_eq!(
            words.iter().map(|r| &input[r.clone()]).collect::<Vec<_>>(),
            vec!["Ⅳ", "2", "café"]
        );
        assert_eq!(
            run(|m| coordinates("e\u{301}", Unit::Scalar, 1, 2, m)),
            (2, Some(1..3))
        );
        assert_eq!(run(|m| find("banana", "ana", 0, m)), Some(1..4));
        assert_eq!(run(|m| find("banana", "ana", 2, m)), Some(3..6));
        assert_eq!(run(|m| find("e\u{301}", "\u{301}", 0, m)), Some(1..2));
        assert_eq!(run(|m| find("abc", "", 3, m)), Some(3..3));
    }
    #[test]
    fn bounded_work_and_scratch_fail_inside_long_clusters() {
        let source = format!("a{}", "\u{301}".repeat(3000));
        let mut steps = 0;
        let result = count(
            &source,
            Unit::Grapheme,
            &mut Meter {
                steps: &mut steps,
                string_bytes: MAX_STRING_BYTES,
                cancellation: None,
                maximum_steps: Some(300),
                available: 1024,
                scratch: 0,
            },
        );
        assert!(matches!(result, Err(RuntimeError::Limit(_))));
        assert!(steps <= 300);
        let mut steps = 0;
        let result = normalize(
            &source,
            1,
            &mut Meter {
                steps: &mut steps,
                string_bytes: MAX_STRING_BYTES,
                cancellation: None,
                maximum_steps: None,
                available: 64,
                scratch: 0,
            },
        );
        assert!(matches!(result, Err(RuntimeError::Limit(_))));
        assert_eq!(source.chars().count(), 3001);
    }
    #[test]
    fn adversarial_search_and_reordering_work_bounds() {
        let mut observed = vec![];
        for n in [1024, 2048] {
            let source = format!("a{}", "\u{315}\u{300}".repeat(n));
            let mut steps = 0;
            let mut m = Meter {
                steps: &mut steps,
                string_bytes: MAX_STRING_BYTES,
                cancellation: None,
                maximum_steps: None,
                available: 1024 * 1024,
                scratch: 0,
            };
            let result = normalize(&source, 1, &mut m).unwrap();
            assert_eq!(result.chars().count(), 2 * n + 1);
            observed.push(steps);
        }
        assert!(observed[1] < observed[0] * 3);
        let source = "a".repeat(20000);
        let needle = format!("{}b", "a".repeat(1000));
        let mut steps = 0;
        let mut m = Meter {
            steps: &mut steps,
            string_bytes: MAX_STRING_BYTES,
            cancellation: None,
            maximum_steps: None,
            available: 1024 * 1024,
            scratch: 0,
        };
        assert_eq!(find(&source, &needle, 0, &mut m).unwrap(), None);
        assert!(steps < 6 * (source.len() + needle.len()) as u64);
    }
    #[test]
    fn normalization_identity_for_assigned_scalars_outside_part_one() {
        use std::collections::BTreeSet;
        let mut part_one = false;
        let mut explicit = BTreeSet::new();
        for line in include_str!("../../../stdlib/unicode/16.0.0/NormalizationTest.txt").lines() {
            let raw = line.split('#').next().unwrap().trim();
            if raw.starts_with('@') {
                part_one = raw == "@Part1";
            } else if part_one && !raw.is_empty() {
                let source = sequence(raw.split(';').next().unwrap());
                assert_eq!(source.chars().count(), 1);
                explicit.insert(source.chars().next().unwrap());
            }
        }
        assert_eq!(explicit.len(), 17085);
        let mut range_start = None;
        let mut count = 0;
        for line in include_str!("../../../stdlib/unicode/16.0.0/UnicodeData.txt").lines() {
            let row: Vec<_> = line.split(';').collect();
            if row[2] == "Cs" {
                continue;
            }
            let point = u32::from_str_radix(row[0], 16).unwrap();
            if row[1].ends_with(", First>") {
                range_start = Some(point);
                continue;
            }
            let start = if row[1].ends_with(", Last>") {
                range_start.take().unwrap()
            } else {
                point
            };
            for point in start..=point {
                let c = char::from_u32(point).unwrap();
                if explicit.contains(&c) {
                    continue;
                }
                let source = c.to_string();
                for form in 0..4 {
                    assert_eq!(
                        run(|m| normalize(&source, form, m)),
                        source,
                        "U+{point:04X}"
                    );
                }
                count += 1;
            }
        }
        assert_eq!(count, 275446);
    }

    #[test]
    fn long_emoji_indic_and_regional_sequences_keep_exact_boundaries() {
        for n in [127, 128, 129, 255, 256, 257, 1024, 4096] {
            for source in [
                format!("👩{}\u{200d}👩", "\u{301}".repeat(n)),
                format!("क{}्क", "\u{301}".repeat(n)),
                format!("क्{}क", "\u{301}".repeat(n)),
            ] {
                assert_eq!(run(|m| count(&source, Unit::Grapheme, m)), 1, "length {n}");
            }
            let regional = "🇦".repeat(n);
            assert_eq!(run(|m| count(&regional, Unit::Grapheme, m)), n.div_ceil(2));
            assert_eq!(run(|m| count(&regional, Unit::Word, m)), n.div_ceil(2));
        }
    }

    #[test]
    fn segmentation_work_and_scratch_bounds_cover_long_context() {
        for n in [1024, 2048, 4096] {
            for source in [
                "a".repeat(n),
                "é".repeat(n),
                "🇦".repeat(n),
                format!("👩{}\u{200d}👩", "\u{301}".repeat(n)),
                format!("a:{}b", "\u{301}".repeat(n)),
                format!("a:{}!", "\u{301}".repeat(n)),
                format!("ק\"{}ק", "\u{301}".repeat(n)),
            ] {
                for unit in [Unit::Scalar, Unit::Grapheme, Unit::Word] {
                    let mut steps = 0;
                    let mut m = Meter {
                        steps: &mut steps,
                        string_bytes: MAX_STRING_BYTES,
                        cancellation: None,
                        maximum_steps: None,
                        available: 0,
                        scratch: 0,
                    };
                    count(&source, unit, &mut m).unwrap();
                    assert_eq!(m.scratch, 0);
                    assert!(steps <= 2 * source.chars().count() as u64);
                }
            }
        }
    }

    #[test]
    fn word_lookahead_checks_work_before_any_completed_segment() {
        let source = format!("a:{}b", "\u{301}".repeat(4096));
        let mut steps = 0;
        let mut visited = 0;
        let result = walk(
            &source,
            Unit::Word,
            &mut Meter {
                steps: &mut steps,
                string_bytes: MAX_STRING_BYTES,
                cancellation: None,
                maximum_steps: Some(32),
                available: 0,
                scratch: 0,
            },
            |_, _| {
                visited += 1;
                Ok(())
            },
        );
        assert!(matches!(result, Err(RuntimeError::Limit(_))));
        assert_eq!(steps, 32);
        assert_eq!(visited, 0);
    }

    #[test]
    fn casing_context_ignores_case_ignorable_cased_scalars() {
        // U+0345 is both Cased and Case_Ignorable; it must not satisfy either
        // context side of Final_Sigma when encountered as ignored context.
        for (source, expected) in [
            ("\u{345}Σ", "\u{345}σ"),
            ("AΣ\u{345}", "aς\u{345}"),
            ("AΣ\u{345}A", "aσ\u{345}a"),
            ("A\u{345}Σ", "a\u{345}ς"),
            ("A!Σ", "a!σ"),
        ] {
            assert_eq!(run(|m| casing(source, 131, m)), expected);
        }
        for n in [1024, 2048] {
            let source = format!("AΣ{}A", "\u{301}".repeat(n));
            assert_eq!(
                run(|m| casing(&source, 131, m)),
                format!("aσ{}a", "\u{301}".repeat(n))
            );
        }
    }

    #[test]
    fn expansion_and_temporary_storage_fail_without_changing_input() {
        let source = "ΐ".repeat(175_000);
        for mode in [130, 132] {
            let mut steps = 0;
            let failure = casing(
                &source,
                mode,
                &mut Meter {
                    steps: &mut steps,
                    string_bytes: MAX_STRING_BYTES,
                    cancellation: None,
                    maximum_steps: None,
                    available: 16 * 1024 * 1024,
                    scratch: 0,
                },
            );
            assert_eq!(
                failure,
                Err(RuntimeError::budget(
                    "String bytes",
                    MAX_STRING_BYTES as u64,
                    Some(1_048_578)
                ))
            );
            assert_eq!(source.len(), 350_000);
        }
        for operation in [0, 1, 2] {
            let mut steps = 0;
            let mut m = Meter {
                steps: &mut steps,
                string_bytes: MAX_STRING_BYTES,
                cancellation: None,
                maximum_steps: None,
                available: 8,
                scratch: 0,
            };
            let result = match operation {
                0 => find("aaaaaaaaa", "aaaaab", 0, &mut m).map(|_| ()),
                1 => casing("ΟΣΟΣΟΣ", 131, &mut m).map(|_| ()),
                _ => normalize("ééé", 1, &mut m).map(|_| ()),
            };
            assert!(matches!(result, Err(RuntimeError::Limit(_))));
        }
    }
}
