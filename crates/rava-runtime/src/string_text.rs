//! `Rava.String`'s text operations (Design 72 decisions 2–5, 10, 11 and 13):
//! splitting, trimming, prefixes and suffixes,
//! replacement, joining, repetition, padding, reversal, and case-insensitive
//! comparison and search, codes 200–218, and the readable list form, code 399.
//!
//! Every substring operation uses one matching rule: exact scalar sequences,
//! leftmost first, matches never overlap, and an empty needle matches at every
//! scalar boundary, both ends included. Byte search over valid UTF-8 is that
//! rule, because a valid needle starts with a lead byte. Work is counted in
//! byte ticks, at most `b + p + o` (input, needle and output bytes), toward
//! the execution-step budget; there is no per-call work maximum (Design 75
//! decision 5). Output sizes are checked against the String ceiling before
//! any byte is copied.
use super::string_unicode::{self as unicode, Meter, Unit};
use super::*;
use caseless::Caseless;
use num_traits::{Signed, ToPrimitive};
use std::ops::Range;

/// Byte ranges of every match of `needle` in `text` under the matching
/// rule, at most `limit` of them.
fn matches(
    text: &str,
    needle: &str,
    limit: usize,
    m: &mut Meter<'_>,
) -> Result<Vec<Range<usize>>, RuntimeError> {
    m.ticks(text.len().saturating_add(needle.len()))?;
    let mut found = m.vector(0)?;
    if needle.is_empty() {
        let boundaries = text
            .char_indices()
            .map(|(index, _)| index)
            .chain(std::iter::once(text.len()));
        for index in boundaries.take(limit) {
            m.push(&mut found, index..index)?;
        }
    } else {
        for (index, _) in text.match_indices(needle).take(limit) {
            m.push(&mut found, index..index + needle.len())?;
        }
    }
    Ok(found)
}

/// The pieces of `text` between `found` matches, in order.
fn pieces(
    text: &str,
    found: &[Range<usize>],
    m: &mut Meter<'_>,
) -> Result<Vec<Range<usize>>, RuntimeError> {
    let mut result = m.vector(found.len().saturating_add(1))?;
    let mut start = 0;
    for range in found {
        result.push(start..range.start);
        start = range.end;
    }
    result.push(start..text.len());
    Ok(result)
}

/// Line pieces: LF, CR LF and CR end a line; an empty piece after the final
/// terminator is omitted (Design 72 decision 4).
fn lines(text: &str, m: &mut Meter<'_>) -> Result<Vec<Range<usize>>, RuntimeError> {
    m.ticks(text.len())?;
    let bytes = text.as_bytes();
    let mut result = m.vector(0)?;
    let (mut start, mut index) = (0, 0);
    while index < bytes.len() {
        match bytes[index] {
            b'\n' => {
                m.push(&mut result, start..index)?;
                index += 1;
                start = index;
            }
            b'\r' => {
                m.push(&mut result, start..index)?;
                index += if bytes.get(index + 1) == Some(&b'\n') {
                    2
                } else {
                    1
                };
                start = index;
            }
            _ => index += 1,
        }
    }
    if start < bytes.len() {
        m.push(&mut result, start..bytes.len())?;
    }
    Ok(result)
}

/// The part of `text` left after removing `White_Space` from the chosen ends
/// (Design 72 decision 3).
fn trimmed(
    text: &str,
    leading: bool,
    trailing: bool,
    m: &mut Meter<'_>,
) -> Result<Range<usize>, RuntimeError> {
    m.ticks(text.len())?;
    let mut start = 0;
    let mut end = text.len();
    if leading {
        start = text
            .char_indices()
            .find(|(_, c)| !super::string_data::white_space(*c))
            .map_or(text.len(), |(index, _)| index);
    }
    if trailing {
        end = text[start..]
            .char_indices()
            .rev()
            .find(|(_, c)| !super::string_data::white_space(*c))
            .map_or(start, |(index, c)| start + index + c.len_utf8());
    }
    Ok(start..end.max(start))
}

/// The leftmost scalar range of `text`, from scalar `start`, whose full case
/// folding equals that of `needle`, with both ends on scalar boundaries of
/// `text` (Design 72 decision 13). The caller has charged the bytes of
/// `text` and checked that `start` is at most its scalar count.
///
/// Knuth–Morris–Pratt runs over the folded scalars as they are produced, so
/// the folded text is never stored: a ring of the last `n` folded scalars
/// (`n` the folded needle's length) keeps each one's original scalar index
/// and whether it is the first that original scalar folds to. Every
/// candidate is examined, overlapping ones included, and the first aligned
/// one is the answer.
fn find_ignoring_case(
    text: &str,
    needle: &str,
    start: usize,
    m: &mut Meter<'_>,
) -> Result<Option<Range<usize>>, RuntimeError> {
    m.ticks(needle.len())?;
    let mut pattern: Vec<char> = m.vector(0)?;
    for c in needle.chars().default_case_fold() {
        m.push(&mut pattern, c)?;
    }
    let n = pattern.len();
    if n == 0 {
        return Ok(Some(start..start));
    }
    let mut failure: Vec<usize> = m.vector(n)?;
    failure.resize(n, 0);
    let mut k = 0;
    for i in 1..n {
        while k > 0 && pattern[i] != pattern[k] {
            k = failure[k - 1];
        }
        if pattern[i] == pattern[k] {
            k += 1;
        }
        failure[i] = k;
    }
    let mut ring: Vec<(usize, bool)> = m.vector(n)?;
    ring.resize(n, (0, false));
    let (mut q, mut position) = (0, 0usize);
    for (index, c) in text.chars().enumerate().skip(start) {
        let mut folds = std::iter::once(c).default_case_fold().peekable();
        let mut first = true;
        while let Some(f) = folds.next() {
            let last = folds.peek().is_none();
            ring[position % n] = (index, first);
            position += 1;
            first = false;
            while q > 0 && f != pattern[q] {
                q = failure[q - 1];
            }
            if f == pattern[q] {
                q += 1;
            }
            if q == n {
                let (begin, aligned) = ring[(position - n) % n];
                if aligned && last {
                    return Ok(Some(begin..index + 1));
                }
                q = failure[q - 1];
            }
        }
    }
    Ok(None)
}

impl Runtime {
    /// Refuse an output of `size` bytes beyond the String ceiling before any
    /// byte is copied; an absent size is beyond every ceiling.
    fn string_size(&self, size: Option<u128>) -> Result<usize, RuntimeError> {
        let ceiling = self.budgets.string_bytes;
        match size {
            Some(size) if size <= ceiling as u128 => Ok(size as usize),
            size => Err(RuntimeError::budget(
                "String bytes",
                ceiling as u64,
                size.and_then(|size| u64::try_from(size).ok()),
            )),
        }
    }

    /// A new String of exactly `size` bytes, checked against the ceiling
    /// before, which `write` fills from the runtime's values. Its output
    /// bytes are charged as byte ticks.
    fn string_built(
        &mut self,
        size: usize,
        write: impl FnOnce(&Self, &mut String) -> Result<(), RuntimeError>,
    ) -> Result<u64, RuntimeError> {
        self.codec_work(size)?;
        self.revised_charge(0, 128 + size * 2)?;
        let mut output = String::new();
        output
            .try_reserve_exact(size)
            .map_err(|_| RuntimeError::allocation("String bytes", Some(size as u64)))?;
        write(self, &mut output)?;
        debug_assert_eq!(output.len(), size);
        self.allocate_string(output)
    }

    /// A copy of `range` of `source`; its bytes are charged as output.
    fn string_part(&mut self, source: u64, range: Range<usize>) -> Result<u64, RuntimeError> {
        self.codec_work(range.len())?;
        self.string_copy(source, range)
    }

    /// New Strings for `ranges` of `source`, as a List.
    fn string_pieces(
        &mut self,
        out: u32,
        source: u64,
        ranges: Vec<Range<usize>>,
    ) -> Result<u64, RuntimeError> {
        // Each piece becomes a String, a list link and a list node, so a split
        // that cannot fit the value budget faults before building any piece.
        let values = ranges.len().saturating_mul(3);
        if self.live.saturating_add(values) > self.limits.values {
            return Err(RuntimeError::budget(
                "live managed values",
                self.limits.values as u64,
                self.live.checked_add(values).map(|n| n as u64),
            ));
        }
        self.temporary(ranges.capacity(), std::mem::size_of::<Range<usize>>())?;
        let mut values = self.vector(ranges.len())?;
        for range in ranges {
            values.push(self.string_part(source, range)?);
        }
        self.build_list(out, &values)
    }

    pub(super) fn string_text_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        let a = args[0].0;
        match code {
            // split string
            200 => {
                let parts = self.string_read(a, Some(args[1].0), |s, p, m| {
                    let found = matches(s, p.ok_or(RuntimeError::InvalidKind)?, usize::MAX, m)?;
                    pieces(s, &found, m)
                })?;
                self.string_pieces(out, a, parts)
            }
            // split string once
            201 => {
                let found = self.string_read(a, Some(args[1].0), |s, p, m| {
                    let found = matches(s, p.ok_or(RuntimeError::InvalidKind)?, 1, m)?;
                    Ok(found.first().map(|range| (range.clone(), s.len())))
                })?;
                let Some((separator, length)) = found else {
                    return self.tagged(out, 1, 0);
                };
                let pair = self.payload_kind(out, 0)?;
                let before = self.string_part(a, 0..separator.start)?;
                let after = self.string_part(a, separator.end..length)?;
                let value = self.build_record(pair, &[before, after])?;
                self.tagged(out, 0, value)
            }
            // split lines
            202 => {
                let parts = self.string_read(a, None, |s, _, m| lines(s, m))?;
                self.string_pieces(out, a, parts)
            }
            // trim whitespace, trim leading whitespace, trim trailing whitespace
            203..=205 => {
                let range =
                    self.string_read(a, None, |s, _, m| trimmed(s, code != 205, code != 204, m))?;
                self.string_part(a, range)
            }
            // remove prefix, remove suffix, has prefix, has suffix
            206..=209 => {
                let prefix = code == 206 || code == 208;
                let rest = self.string_read(a, Some(args[1].0), |s, p, m| {
                    let p = p.ok_or(RuntimeError::InvalidKind)?;
                    m.ticks(p.len())?;
                    Ok(if prefix {
                        s.starts_with(p).then_some(p.len()..s.len())
                    } else {
                        s.ends_with(p).then(|| 0..s.len() - p.len())
                    })
                })?;
                match (code, rest) {
                    (208 | 209, rest) => Ok(u64::from(rest.is_some())),
                    (_, None) => self.tagged(out, 1, 0),
                    (_, Some(range)) => {
                        let value = self.string_part(a, range)?;
                        self.tagged(out, 0, value)
                    }
                }
            }
            // replace all, replace first
            210 | 211 => {
                let (needle, replacement) = (args[1].0, args[2].0);
                let limit = if code == 210 { usize::MAX } else { 1 };
                let found = self.string_read(a, Some(needle), |s, p, m| {
                    matches(s, p.ok_or(RuntimeError::InvalidKind)?, limit, m)
                })?;
                self.temporary(found.capacity(), std::mem::size_of::<Range<usize>>())?;
                let removed: usize = found.iter().map(|range| range.len()).sum();
                let with = self.get_string(replacement)?.len() as u128;
                let kept = (self.get_string(a)?.len() - removed) as u128;
                let size = (found.len() as u128)
                    .checked_mul(with)
                    .and_then(|added| added.checked_add(kept));
                let size = self.string_size(size)?;
                self.string_built(size, |runtime, output| {
                    let (text, with) = (runtime.get_string(a)?, runtime.get_string(replacement)?);
                    let mut start = 0;
                    for range in &found {
                        output.push_str(&text[start..range.start]);
                        output.push_str(with);
                        start = range.end;
                    }
                    output.push_str(&text[start..]);
                    Ok(())
                })
            }
            // join strings
            212 => {
                let (list, list_kind) = args[0];
                let separator = args[1].0;
                let separator_bytes = self.get_string(separator)?.len();
                self.codec_work(separator_bytes)?;
                let items = self.list_values(list, list_kind)?;
                let mut size = 0u128;
                for (index, item) in items.iter().enumerate() {
                    size += self.get_string(*item)?.len() as u128;
                    if index > 0 {
                        size += separator_bytes as u128;
                    }
                }
                let size = self.string_size(Some(size))?;
                self.string_built(size, |runtime, output| {
                    let separator = runtime.get_string(separator)?;
                    for (index, item) in items.iter().enumerate() {
                        if index > 0 {
                            output.push_str(separator);
                        }
                        output.push_str(runtime.get_string(*item)?);
                    }
                    Ok(())
                })
            }
            // repeat string
            213 => {
                let length = self.get_string(a)?.len();
                let times = self.ri(args[1].0, args[1].1)?;
                let size = self.string_size((BigInt::from(length) * times).to_u128())?;
                let times = size.checked_div(length).unwrap_or(0);
                self.string_built(size, |runtime, output| {
                    let value = runtime.get_string(a)?;
                    for _ in 0..times {
                        output.push_str(value);
                    }
                    Ok(())
                })
            }
            // pad start, pad end
            214 | 215 => {
                let to = self.ri(args[1].0, args[1].1)?;
                let filler = args[2].0;
                let length = self.get_string(a)?.len();
                if self.get_string(filler)?.is_empty() {
                    return self.string_part(a, 0..length);
                }
                let count =
                    self.string_read(a, None, |s, _, m| unicode::count(s, Unit::Grapheme, m))?;
                let missing = to - BigInt::from(count);
                if !missing.is_positive() {
                    return self.string_part(a, 0..length);
                }
                // The filler's clusters repeat from its start and the last
                // repetition stops at a cluster boundary.
                let clusters = self.string_read(filler, None, |s, _, m| {
                    unicode::segments(s, Unit::Grapheme, false, m)
                })?;
                let filler_bytes = self.get_string(filler)?.len();
                let whole = &missing / BigInt::from(clusters.len());
                let rest = (&missing % BigInt::from(clusters.len()))
                    .to_usize()
                    .ok_or(RuntimeError::InvalidKind)?;
                let partial = clusters[rest].start;
                drop(clusters);
                let size = (whole.clone() * BigInt::from(filler_bytes))
                    + BigInt::from(partial)
                    + BigInt::from(length);
                let size = self.string_size(size.to_u128())?;
                let whole = whole.to_usize().ok_or(RuntimeError::InvalidKind)?;
                let start = code == 214;
                self.string_built(size, |runtime, output| {
                    let (value, fill) = (runtime.get_string(a)?, runtime.get_string(filler)?);
                    if !start {
                        output.push_str(value);
                    }
                    for _ in 0..whole {
                        output.push_str(fill);
                    }
                    output.push_str(&fill[..partial]);
                    if start {
                        output.push_str(value);
                    }
                    Ok(())
                })
            }
            // reverse graphemes
            216 => {
                let clusters = self.string_read(a, None, |s, _, m| {
                    unicode::segments(s, Unit::Grapheme, false, m)
                })?;
                self.temporary(clusters.capacity(), std::mem::size_of::<Range<usize>>())?;
                let length = self.get_string(a)?.len();
                self.string_built(length, |runtime, output| {
                    let value = runtime.get_string(a)?;
                    for range in clusters.into_iter().rev() {
                        output.push_str(&value[range]);
                    }
                    Ok(())
                })
            }
            // equal ignoring case: both sides are folded scalar by scalar,
            // so neither folding is materialized.
            217 => {
                let equal = self.string_read(a, Some(args[1].0), |s, other, m| {
                    let other = other.ok_or(RuntimeError::InvalidKind)?;
                    m.ticks(s.len().saturating_add(other.len()))?;
                    Ok(s.chars()
                        .default_case_fold()
                        .eq(other.chars().default_case_fold()))
                })?;
                Ok(u64::from(equal))
            }
            // find ignoring case
            218 => {
                let start = self.string_index(args[2].0, args[2].1)?.to_usize();
                let searched = self.string_read(a, Some(args[1].0), |s, p, m| {
                    let p = p.ok_or(RuntimeError::InvalidKind)?;
                    m.ticks(s.len())?;
                    let length = s.chars().count();
                    match start.filter(|start| *start <= length) {
                        Some(start) => find_ignoring_case(s, p, start, m).map(Ok),
                        None => Ok(Err(length)),
                    }
                })?;
                let found = match searched {
                    Ok(found) => found,
                    Err(length) => {
                        let issue = self.payload_kind(out, 1)?;
                        let payload = self.payload_kind(issue, 0)?;
                        let length = self.natural(self.field_kind(payload, 1)?, length)?;
                        let payload = self.build_record(payload, &[args[2].0, length])?;
                        let issue = self.tagged(issue, 0, payload)?;
                        return self.tagged(out, 1, issue);
                    }
                };
                let option = self.payload_kind(out, 0)?;
                let value = if let Some(range) = found {
                    let range_kind = self.payload_kind(option, 0)?;
                    let first =
                        self.string_new_index(self.field_kind(range_kind, 0)?, range.start)?;
                    let last = self.string_new_index(self.field_kind(range_kind, 1)?, range.end)?;
                    let range = self.build_record(range_kind, &[first, last])?;
                    self.tagged(option, 0, range)?
                } else {
                    self.tagged(option, 1, 0)?
                };
                self.tagged(out, 0, value)
            }
            // render strings: size the whole result from the escapes, then build it once.
            399 => {
                let (list, list_kind) = args[0];
                let items = self.list_values(list, list_kind)?;
                // Brackets, a pair of quotes per element and ", " between elements.
                let mut size =
                    2 + 2 * items.len() as u128 + 2 * items.len().saturating_sub(1) as u128;
                for &item in &items {
                    size += self.string_read(item, None, |s, _, m| {
                        m.ticks(s.len())?;
                        Ok(s.chars().map(quoted_size).sum::<usize>())
                    })? as u128;
                }
                let size = self.string_size(Some(size))?;
                self.string_built(size, |runtime, output| {
                    output.push('[');
                    for (index, &item) in items.iter().enumerate() {
                        if index > 0 {
                            output.push_str(", ");
                        }
                        output.push('"');
                        for c in runtime.get_string(item)?.chars() {
                            push_quoted(c, output);
                        }
                        output.push('"');
                    }
                    output.push(']');
                    Ok(())
                })
            }
            _ => Err(RuntimeError::InvalidKind),
        }
    }
}

/// The bytes `c` takes inside a quoted element of render strings: quote,
/// backslash, tab, LF and CR take two, the other controls and bidirectional
/// scalars a shortest lowercase `\u{h}`, and everything else its UTF-8 bytes.
fn quoted_size(c: char) -> usize {
    match c {
        '"' | '\\' | '\t' | '\n' | '\r' => 2,
        c if super::console::escaped(c) => 4 + super::console::hex_digits(c as u32),
        c => c.len_utf8(),
    }
}

fn push_quoted(c: char, output: &mut String) {
    match c {
        '"' => output.push_str("\\\""),
        '\\' => output.push_str("\\\\"),
        '\t' => output.push_str("\\t"),
        '\n' => output.push_str("\\n"),
        '\r' => output.push_str("\\r"),
        c if super::console::escaped(c) => {
            use std::fmt::Write as _;
            let _ = write!(output, "\\u{{{:x}}}", c as u32);
        }
        c => output.push(c),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run<T>(f: impl FnOnce(&mut Meter<'_>) -> Result<T, RuntimeError>) -> T {
        let mut steps = 0;
        f(&mut Meter {
            steps: &mut steps,
            maximum_steps: None,
            available: 64 * 1024 * 1024,
            scratch: 0,
            string_bytes: MAX_STRING_BYTES,
            cancellation: None,
        })
        .unwrap()
    }

    fn texts<'a>(text: &'a str, ranges: &[Range<usize>]) -> Vec<&'a str> {
        ranges.iter().map(|range| &text[range.clone()]).collect()
    }

    #[test]
    fn the_matching_rule_is_leftmost_without_overlap_and_empty_needles_match_every_boundary() {
        let split = |text: &str, needle: &str| {
            let found = run(|m| matches(text, needle, usize::MAX, m));
            texts(text, &run(|m| pieces(text, &found, m)))
                .into_iter()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        assert_eq!(split("a,b,,c", ","), ["a", "b", "", "c"]);
        assert_eq!(split("aaa", "aa"), ["", "a"]);
        assert_eq!(split("abc", ""), ["", "a", "b", "c", ""]);
        assert_eq!(split("", ""), ["", ""]);
        assert_eq!(split("", ","), [""]);
        assert_eq!(split("abc", "abc"), ["", ""]);
        // A needle inside a grapheme matches; composed against decomposed
        // does not.
        assert_eq!(split("e\u{301}x", "\u{301}"), ["e", "x"]);
        assert_eq!(split("\u{e9}", "e\u{301}"), ["\u{e9}"]);
        assert_eq!(split("a\0b", "\0"), ["a", "b"]);
        // Rust's split agrees with the rule, the empty needle included.
        for (text, needle) in [("a,b,,c", ","), ("aaa", "aa"), ("abc", ""), ("", "")] {
            assert_eq!(
                split(text, needle),
                text.split(needle).collect::<Vec<_>>(),
                "{text:?} {needle:?}"
            );
        }
    }

    #[test]
    fn lines_end_at_lf_cr_lf_or_cr_and_a_final_empty_piece_is_omitted() {
        let cases: [(&str, &[&str]); 8] = [
            ("a\r\n\nb", &["a", "", "b"]),
            ("a\r", &["a"]),
            ("\n", &[""]),
            ("", &[]),
            ("a\n\n", &["a", ""]),
            ("a\r\nb", &["a", "b"]),
            ("a\r\rb", &["a", "", "b"]),
            (
                "a\u{85}\u{2028}\u{2029}\u{b}\u{c}b",
                &["a\u{85}\u{2028}\u{2029}\u{b}\u{c}b"],
            ),
        ];
        for (text, expected) in cases {
            assert_eq!(texts(text, &run(|m| lines(text, m))), expected, "{text:?}");
        }
    }

    #[test]
    fn trimming_removes_exactly_the_25_white_space_scalars() {
        let white: Vec<char> = (0..=0x10ffffu32)
            .filter_map(char::from_u32)
            .filter(|c| super::super::string_data::white_space(*c))
            .collect();
        assert_eq!(white.len(), 25);
        for c in &white {
            let text = format!("{c}a{c}b{c}");
            assert_eq!(
                &text[run(|m| trimmed(&text, true, true, m))],
                format!("a{c}b")
            );
            assert_eq!(
                &text[run(|m| trimmed(&text, true, false, m))],
                format!("a{c}b{c}")
            );
            assert_eq!(
                &text[run(|m| trimmed(&text, false, true, m))],
                format!("{c}a{c}b")
            );
        }
        for kept in ['\u{200b}', '\u{feff}', '\u{180e}'] {
            let text = format!("{kept}a{kept}");
            assert_eq!(&text[run(|m| trimmed(&text, true, true, m))], text);
        }
        let all: String = white.iter().collect();
        assert_eq!(run(|m| trimmed(&all, true, true, m)), all.len()..all.len());
        assert_eq!(run(|m| trimmed(&all, false, true, m)), 0..0);
    }

    #[test]
    fn the_white_space_table_equals_the_pinned_prop_list() {
        let text = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../stdlib/unicode/16.0.0/PropList.txt"
        ))
        .unwrap();
        let mut listed = std::collections::BTreeSet::new();
        for line in text.lines() {
            let mut fields = line.split('#').next().unwrap().split(';').map(str::trim);
            let (Some(range), Some("White_Space")) = (fields.next(), fields.next()) else {
                continue;
            };
            let (first, last) = range.split_once("..").unwrap_or((range, range));
            let first = u32::from_str_radix(first, 16).unwrap();
            listed.extend(first..=u32::from_str_radix(last, 16).unwrap());
        }
        let generated = (0..=0x10ffffu32)
            .filter_map(char::from_u32)
            .filter(|c| super::super::string_data::white_space(*c))
            .map(u32::from)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(listed.len(), 25);
        assert_eq!(generated, listed);
    }

    #[test]
    fn splitting_refuses_aggregate_value_demand_before_constructing_any_piece() {
        let mut r = Runtime::default();
        r.enter().unwrap();
        let text = r.allocate_string("a".repeat(MAX_STRING_BYTES)).unwrap();
        let separator = r.allocate_string(String::new()).unwrap();
        let (live, charged, steps) = (r.live, r.charged_bytes, r.steps);
        // No list schema is needed: admission must stop before constructing it.
        let failure = r
            .string_text_operation(200, &[(text, 4), (separator, 4)], u32::MAX)
            .unwrap_err();
        let expected = RuntimeError::budget(
            "live managed values",
            r.limits.values as u64,
            Some((live + 3 * (MAX_STRING_BYTES + 2)) as u64),
        );
        assert_eq!(failure, expected);
        assert_eq!((r.live, r.charged_bytes), (live, charged));
        assert_eq!(r.steps - steps, MAX_STRING_BYTES as u64);
        assert_eq!(r.get_string(text).unwrap().len(), MAX_STRING_BYTES);
        assert!(r.get_string(text).unwrap().bytes().all(|byte| byte == b'a'));
        assert_eq!(r.get_string(separator).unwrap(), "");
    }

    #[test]
    fn replace_all_at_the_ceiling_charges_input_needle_and_output_bytes_once() {
        let mut r = Runtime::default();
        r.enter().unwrap();
        let text = r.allocate_string("a".repeat(MAX_STRING_BYTES)).unwrap();
        let with = r.allocate_string("b".repeat(MAX_STRING_BYTES)).unwrap();
        let before = r.steps;
        let result = r
            .string_text_operation(210, &[(text, 4), (text, 4), (with, 4)], 4)
            .unwrap();
        // `b + p + o` = 3,145,728 byte ticks, and one node tick for the
        // result (Design 72 test 11).
        assert_eq!(r.steps - before, 3 * MAX_STRING_BYTES as u64 + 1);
        let result = r.get_string(result).unwrap();
        assert_eq!(result.len(), MAX_STRING_BYTES);
        assert!(result.bytes().all(|byte| byte == b'b'));
    }

    #[test]
    fn case_insensitive_search_finds_the_first_candidate_aligned_on_scalars() {
        let find = |text: &str, needle: &str, start: usize| {
            run(|m| find_ignoring_case(text, needle, start, m))
        };
        assert_eq!(find("Straße", "STRASSE", 0), Some(0..6));
        assert_eq!(find("Straße", "strasse", 0), Some(0..6));
        // `ß` folds to `ss`; half of it is not a match.
        assert_eq!(find("Straße", "stras", 0), None);
        assert_eq!(find("aßa", "SA", 0), None);
        assert_eq!(find("xASSy", "ß", 0), Some(2..4));
        // Overlapping candidates: the first aligned one wins.
        assert_eq!(find("aaa", "AA", 0), Some(0..2));
        assert_eq!(find("aaa", "AA", 1), Some(1..3));
        // The search starts at `start` and empty needles match there.
        assert_eq!(find("abcABC", "abc", 1), Some(3..6));
        assert_eq!(find("abc", "", 2), Some(2..2));
        assert_eq!(find("", "", 0), Some(0..0));
        assert_eq!(find("abc", "x", 3), None);
        // U+0130 folds to two scalars; matching its fold in full aligns.
        assert_eq!(find("\u{130}x", "i\u{307}X", 0), Some(0..2));
        assert_eq!(find("\u{130}x", "\u{307}x", 0), None);
    }

    /// The median of three timings of `run`, in seconds.
    fn seconds(run: &dyn Fn()) -> f64 {
        let mut times = (0..3)
            .map(|_| {
                let start = std::time::Instant::now();
                run();
                start.elapsed().as_secs_f64()
            })
            .collect::<Vec<_>>();
        times.sort_by(f64::total_cmp);
        times[1]
    }

    /// Design 72 test 12: `run` at sizes four times apart takes at most ten
    /// times as long, where a quadratic kernel would take sixteen.
    fn linear(name: &str, small: usize, run: impl Fn(usize)) {
        let (a, b) = (seconds(&|| run(small)), seconds(&|| run(small * 4)));
        assert!(
            b <= a * 10.0 + 0.02,
            "{name}: {a:.4} s at {small}, {b:.4} s at {}",
            small * 4
        );
    }

    #[test]
    fn adversarial_inputs_keep_the_text_kernels_linear() {
        linear("ASCII search", 1 << 18, |n| {
            let text = "a".repeat(n);
            run(|m| matches(&text, "b", usize::MAX, m));
        });
        linear("a separator that is a prefix of itself", 1 << 18, |n| {
            let text = "a".repeat(n);
            assert_eq!(run(|m| matches(&text, "aa", usize::MAX, m)).len(), n / 2);
        });
        linear("aaaa… searched for aaab", 1 << 18, |n| {
            let text = format!("{}b", "a".repeat(n));
            assert_eq!(run(|m| matches(&text, "aaab", usize::MAX, m)).len(), 1);
        });
        linear("four-byte scalars", 1 << 16, |n| {
            let text = "😀".repeat(n);
            run(|m| lines(&text, m));
            run(|m| trimmed(&text, true, true, m));
            assert_eq!(run(|m| find_ignoring_case(&text, "😁", 0, m)), None);
        });
        linear(
            "case-insensitive search for a long near miss",
            1 << 16,
            |n| {
                let text = "a".repeat(n);
                let needle = format!("{}B", "A".repeat(1000));
                assert_eq!(run(|m| find_ignoring_case(&text, &needle, 0, m)), None);
            },
        );
        linear("one grapheme cluster of many scalars", 25_000, |n| {
            let text = format!("e{}", "\u{301}".repeat(n - 1));
            let clusters = run(|m| {
                super::super::string_unicode::segments(
                    &text,
                    super::super::string_unicode::Unit::Grapheme,
                    false,
                    m,
                )
            });
            assert_eq!(clusters.len(), 1);
        });
    }
}
