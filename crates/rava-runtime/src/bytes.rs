//! `Rava.Bytes`'s inspection, slicing, construction and search (Design 72
//! decision 7), codes 226–232. A Bytes value is a
//! record whose octets live in the runtime's buffer table. These kernels read
//! that buffer in place, so counting, indexing and searching copy nothing and
//! a value larger than the String ceiling needs no String-sized bound; every
//! result that owns octets is charged to `Bytes storage` before they are
//! copied.
use super::*;
use num_traits::ToPrimitive;
use std::sync::Arc;

/// The managed values and bytes `byte list` builds per octet: an Int, its
/// Nat record, a list link record and a list node.
const BYTE_LIST_VALUES: usize = 4;
const BYTE_LIST_CHARGE: usize = 130 + 144 + 160 + 160;

/// The first occurrence of `needle` in `haystack` by Knuth–Morris–Pratt over
/// octets, in `O(b + p)`; `failure` is the needle's scratch table.
fn find_octets(haystack: &[u8], needle: &[u8], failure: &mut [usize]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    let mut k = 0;
    for i in 1..needle.len() {
        while k > 0 && needle[i] != needle[k] {
            k = failure[k - 1];
        }
        if needle[i] == needle[k] {
            k += 1;
        }
        failure[i] = k;
    }
    let mut q = 0;
    for (i, &byte) in haystack.iter().enumerate() {
        while q > 0 && byte != needle[q] {
            q = failure[q - 1];
        }
        if byte == needle[q] {
            q += 1;
        }
        if q == needle.len() {
            return Some(i + 1 - q);
        }
    }
    None
}

impl Runtime {
    /// The octets of the Bytes value `v`, shared rather than copied.
    pub(super) fn octets(&self, v: u64) -> Result<Arc<[u8]>, RuntimeError> {
        self.byte_buffers
            .get(&v)
            .cloned()
            .ok_or(RuntimeError::InvalidKind)
    }

    pub(super) fn bytes_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        rava_core::bytes::validate_operation(
            self,
            code,
            &args.iter().map(|a| a.1).collect::<Vec<_>>(),
            out,
        )
        .map_err(|e| RuntimeError::Verification(Box::new(e)))?;
        let a = args[0].0;
        match code {
            // byte count
            226 => {
                let length = self.octets(a)?.len();
                self.natural(out, length)
            }
            // byte at
            227 => {
                let octets = self.octets(a)?;
                let index = self.string_index(args[1].0, args[1].1)?.to_usize();
                let Some(byte) = index.and_then(|index| octets.get(index).copied()) else {
                    return self.tagged(out, 1, 0);
                };
                let value = self.natural(self.payload_kind(out, 0)?, usize::from(byte))?;
                self.tagged(out, 0, value)
            }
            // slice bytes: reversed bounds first, then bounds beyond the end.
            228 => {
                let (range, kind) = args[1];
                let start = self.rf(range, kind, 0)?;
                let until = self.rf(range, kind, 1)?;
                let first = self.string_index(start, self.field_kind(kind, 0)?)?.clone();
                let last = self.string_index(until, self.field_kind(kind, 1)?)?.clone();
                if first > last {
                    return self.string_range_issue(out, 0, start, until, 0);
                }
                let octets = self.octets(a)?;
                let bounds = first.to_usize().zip(last.to_usize());
                let Some((first, last)) = bounds.filter(|(_, last)| *last <= octets.len()) else {
                    return self.string_range_issue(out, 1, start, until, octets.len());
                };
                self.codec_work(last - first)?;
                let value = self.wrapped_bytes(self.payload_kind(out, 0)?, &octets[first..last])?;
                self.tagged(out, 0, value)
            }
            // bytes: validate and count, then reserve and copy.
            229 => {
                let (list, list_kind) = args[0];
                let (_, element) = self.list_shape(list_kind)?;
                let items = self.list_values(list, list_kind)?;
                let mut octets = self.vector::<u8>(items.len())?;
                for (position, item) in items.iter().enumerate() {
                    let value = self.ri(*item, element)?;
                    let Some(byte) = value.to_u8() else {
                        let issue = self.payload_kind(out, 1)?;
                        let invalid = self.payload_kind(issue, 0)?;
                        let at = self.string_new_index(self.field_kind(invalid, 0)?, position)?;
                        let value = self.wrapped_int(self.field_kind(invalid, 1)?, value)?;
                        let invalid = self.build_record(invalid, &[at, value])?;
                        let reason = self.tagged(issue, 0, invalid)?;
                        return self.tagged(out, 1, reason);
                    };
                    octets.push(byte);
                }
                self.codec_work(octets.len())?;
                let value = self.wrapped_bytes(self.payload_kind(out, 0)?, &octets)?;
                self.tagged(out, 0, value)
            }
            // byte list: its managed values are checked before construction.
            230 => {
                let octets = self.octets(a)?;
                let values = octets.len().saturating_mul(BYTE_LIST_VALUES);
                if self.live.saturating_add(values) > self.limits.values {
                    return Err(RuntimeError::budget(
                        "live managed values",
                        self.limits.values as u64,
                        self.live.checked_add(values).map(|n| n as u64),
                    ));
                }
                self.revised_charge(0, octets.len().saturating_mul(BYTE_LIST_CHARGE))?;
                let (_, element) = self.list_shape(out)?;
                let mut values = self.vector(octets.len())?;
                for &byte in octets.iter() {
                    values.push(self.natural(element, usize::from(byte))?);
                }
                self.build_list(out, &values)
            }
            // concatenate bytes
            231 => {
                let (left, right) = (self.octets(a)?, self.octets(args[1].0)?);
                let mut joined = self.vector::<u8>(left.len().saturating_add(right.len()))?;
                joined.extend_from_slice(&left);
                joined.extend_from_slice(&right);
                self.codec_work(joined.len())?;
                self.wrapped_bytes(out, &joined)
            }
            // find bytes
            232 => {
                let (haystack, needle) = (self.octets(a)?, self.octets(args[1].0)?);
                let start = self.string_index(args[2].0, args[2].1)?.to_usize();
                let Some(start) = start.filter(|start| *start <= haystack.len()) else {
                    let issue = self.payload_kind(out, 1)?;
                    let outside = self.payload_kind(issue, 0)?;
                    let length = self.natural(self.field_kind(outside, 1)?, haystack.len())?;
                    let outside = self.build_record(outside, &[args[2].0, length])?;
                    let reason = self.tagged(issue, 0, outside)?;
                    return self.tagged(out, 1, reason);
                };
                self.codec_work((haystack.len() - start).saturating_add(needle.len()))?;
                let mut failure = self.vector::<usize>(needle.len())?;
                failure.resize(needle.len(), 0);
                let found = find_octets(&haystack[start..], &needle, &mut failure);
                let option = self.payload_kind(out, 0)?;
                let value = match found {
                    Some(at) => {
                        let range = self.payload_kind(option, 0)?;
                        let first =
                            self.string_new_index(self.field_kind(range, 0)?, start + at)?;
                        let last = self.string_new_index(
                            self.field_kind(range, 1)?,
                            start + at + needle.len(),
                        )?;
                        let range = self.build_record(range, &[first, last])?;
                        self.tagged(option, 0, range)?
                    }
                    None => self.tagged(option, 1, 0)?,
                };
                self.tagged(out, 0, value)
            }
            233 | 234 => self.decoding_operation(code, args, out),
            _ => Err(RuntimeError::InvalidKind),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        let mut failure = vec![0; needle.len()];
        find_octets(haystack, needle, &mut failure)
    }

    #[test]
    fn octet_search_is_leftmost_and_finds_an_empty_needle_at_the_start() {
        assert_eq!(find(b"abc", b""), Some(0));
        assert_eq!(find(b"", b""), Some(0));
        assert_eq!(find(b"", b"a"), None);
        assert_eq!(find(b"aaa", b"aa"), Some(0));
        assert_eq!(find(b"xyxyx", b"xyx"), Some(0));
        assert_eq!(find(b"abcabd", b"abd"), Some(3));
        assert_eq!(find(b"a\0b\0", b"\0"), Some(1));
        assert_eq!(find(&[0xff, 0xfe, 0xff, 0xff], &[0xff, 0xff]), Some(2));
        // `aaaa…ab` searched for `aab` stays linear.
        let mut haystack = vec![b'a'; 1 << 20];
        haystack.push(b'b');
        assert_eq!(find(&haystack, b"aab"), Some((1 << 20) - 2));
        // Every needle agrees with a direct scan.
        let text = b"abracadabra";
        for start in 0..text.len() {
            for end in start..=text.len() {
                let needle = &text[start..end];
                let expected = (0..=text.len() - needle.len())
                    .find(|at| &text[*at..*at + needle.len()] == needle);
                assert_eq!(find(text, needle), expected, "{needle:?}");
            }
        }
    }
}
