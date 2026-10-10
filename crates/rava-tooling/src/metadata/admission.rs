//! Count canonical output before allocating encoded strings or appending rows.
use serde::Serialize;
use std::io::{self, Write};
struct Count {
    bytes: usize,
    maximum: usize,
}
impl Write for Count {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        // serde_json emits valid UTF-8 JSON without whitespace. The shared
        // canonical format has the same ASCII escapes and expands each raw
        // Unicode scalar to one or two six-byte UTF-16 escapes. Counting lead
        // bytes works even if a writer splits a UTF-8 sequence across calls.
        for byte in bytes {
            let width = match byte {
                0..=0x7f => 1,
                0x80..=0xbf => 0,
                0xc0..=0xef => 6,
                _ => 12,
            };
            self.bytes = self
                .bytes
                .checked_add(width)
                .filter(|n| *n <= self.maximum)
                .ok_or_else(|| io::Error::other("metadata output limit"))?;
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
pub(super) fn encoded_len(value: &impl Serialize, maximum: usize) -> Result<usize, ()> {
    let mut count = Count { bytes: 0, maximum };
    serde_json::to_writer(&mut count, value).map_err(|_| ())?;
    count
        .bytes
        .checked_add(1)
        .filter(|n| *n <= maximum)
        .ok_or(())
}
pub(super) struct Budget {
    used: usize,
    maximum: usize,
}
impl Budget {
    pub(super) fn new(base: &serde_json::Value, maximum: usize) -> Result<Self, ()> {
        Ok(Self {
            used: encoded_len(base, maximum)?,
            maximum,
        })
    }
    pub(super) fn row(&mut self, value: &serde_json::Value, has_previous: bool) -> Result<(), ()> {
        let remaining = (self.maximum - self.used)
            .checked_add(1)
            .and_then(|n| n.checked_sub(usize::from(has_previous)))
            .ok_or(())?;
        let length = encoded_len(value, remaining)?.checked_sub(1).ok_or(())?;
        self.used = self
            .used
            .checked_add(length)
            .and_then(|n| n.checked_add(usize::from(has_previous)))
            .filter(|n| *n <= self.maximum)
            .ok_or(())?;
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::canonical_json;
    #[test]
    fn canonical_admission_counts_escape_expansion_and_exact_aggregate_boundary() {
        let value = serde_json::json!({"text":"é😀\n\u{0000}","count":123});
        let bytes = canonical_json(&value, 4096).unwrap();
        assert_eq!(encoded_len(&value, bytes.len()), Ok(bytes.len()));
        assert_eq!(encoded_len(&value, bytes.len() - 1), Err(()));
        let base = serde_json::json!({"values":[]});
        let single = serde_json::json!({"values":[value]});
        let exact = canonical_json(&single, 4096).unwrap().len();
        let mut one = Budget::new(&base, exact).unwrap();
        one.row(&value, false).unwrap();
        assert_eq!(one.used, exact);
        let full = serde_json::json!({"values":[value,value]});
        let length = canonical_json(&full, 4096).unwrap().len();
        let mut budget = Budget::new(&base, length).unwrap();
        budget.row(&value, false).unwrap();
        budget.row(&value, true).unwrap();
        assert_eq!(budget.used, length);
        let mut budget = Budget::new(&base, length - 1).unwrap();
        budget.row(&value, false).unwrap();
        assert_eq!(budget.row(&value, true), Err(()));
    }
}
