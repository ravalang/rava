//! Bounded canonical JSON used for snapshots, source keys and complete exports.
use serde_json::Value;
use std::mem::size_of;

/// Borrowed canonical records for pre-admitted transport and identity metadata.
pub mod records {
    pub use super::Error;
    pub use crate::package_identity::InputError;
    pub use crate::package_identity::encoding::{
        Record, Writer, encode_with_reservation, measured_len, record_hash as hash,
    };
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Limit,
    Number,
    Key,
    Allocation,
}

/// One measured workspace shared by all active object slices during encoding.
/// The input stays borrowed; `metadata_bytes` reports actual workspace capacity.
#[derive(Debug)]
pub struct Prepared<'a> {
    value: &'a Value,
    entries: Vec<(&'a String, &'a Value)>,
    length: usize,
    maximum: usize,
}
impl<'a> Prepared<'a> {
    pub fn new(value: &'a Value, maximum: usize, workspace_bytes: usize) -> Result<Self, Error> {
        let length = encoded_len(value, maximum)?;
        let count = entry_capacity(value, 0)?;
        let required = count
            .checked_mul(size_of::<(&String, &Value)>())
            .and_then(|bytes| bytes.checked_add(size_of::<Self>()))
            .ok_or(Error::Limit)?;
        if required > workspace_bytes {
            return Err(Error::Limit);
        }
        let mut entries = Vec::new();
        entries
            .try_reserve_exact(count)
            .map_err(|_| Error::Allocation)?;
        let prepared = Self {
            value,
            entries,
            length,
            maximum,
        };
        if prepared.metadata_bytes() > workspace_bytes {
            return Err(Error::Limit);
        }
        Ok(prepared)
    }
    pub fn metadata_bytes(&self) -> usize {
        size_of::<Self>() + self.entries.capacity() * size_of::<(&String, &Value)>()
    }
    pub fn encoded_len(&self) -> usize {
        self.length
    }
    /// Encode with this workspace. Its entries are released on success or error,
    /// while capacity remains available for the next encoding of the same input.
    pub fn encode(&mut self) -> Result<Vec<u8>, Error> {
        let mut writer = Writer {
            output: Vec::new(),
            maximum: self.maximum,
            length: 0,
            count_only: false,
        };
        let result = writer
            .value(self.value, 0, &mut self.entries)
            .and_then(|()| writer.bytes(b"\n"));
        self.entries.clear();
        result?;
        debug_assert_eq!(writer.length, self.length);
        Ok(writer.output)
    }
}
fn entry_capacity(value: &Value, depth: usize) -> Result<usize, Error> {
    if depth > 512 {
        return Err(Error::Limit);
    }
    match value {
        Value::Object(values) => {
            let mut child = 0;
            for value in values.values() {
                child = child.max(entry_capacity(value, depth + 1)?);
            }
            values.len().checked_add(child).ok_or(Error::Limit)
        }
        Value::Array(values) => {
            let mut child = 0;
            for value in values {
                child = child.max(entry_capacity(value, depth + 1)?);
            }
            Ok(child)
        }
        _ => Ok(0),
    }
}

struct Writer {
    output: Vec<u8>,
    maximum: usize,
    length: usize,
    count_only: bool,
}
impl Writer {
    fn bytes(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.length = self
            .length
            .checked_add(bytes.len())
            .filter(|n| *n <= self.maximum)
            .ok_or(Error::Limit)?;
        if !self.count_only {
            self.output
                .try_reserve(bytes.len())
                .map_err(|_| Error::Allocation)?;
            self.output.extend_from_slice(bytes);
        }
        Ok(())
    }
    fn string(&mut self, text: &str) -> Result<(), Error> {
        self.bytes(b"\"")?;
        for character in text.chars() {
            match character {
                '"' => self.bytes(b"\\\"")?,
                '\\' => self.bytes(b"\\\\")?,
                '\u{8}' => self.bytes(b"\\b")?,
                '\u{c}' => self.bytes(b"\\f")?,
                '\n' => self.bytes(b"\\n")?,
                '\r' => self.bytes(b"\\r")?,
                '\t' => self.bytes(b"\\t")?,
                ' '..='\u{7f}' => self.bytes(&[character as u8])?,
                _ => {
                    for unit in character.encode_utf16(&mut [0; 2]) {
                        const HEX: &[u8; 16] = b"0123456789abcdef";
                        self.bytes(&[
                            b'\\',
                            b'u',
                            HEX[(*unit >> 12) as usize],
                            HEX[(*unit >> 8 & 15) as usize],
                            HEX[(*unit >> 4 & 15) as usize],
                            HEX[(*unit & 15) as usize],
                        ])?;
                    }
                }
            }
        }
        self.bytes(b"\"")
    }
    fn integer(&mut self, value: &serde_json::Number) -> Result<(), Error> {
        let (negative, mut magnitude) = if let Some(value) = value.as_u64() {
            (false, value)
        } else if let Some(value) = value.as_i64() {
            (value < 0, value.unsigned_abs())
        } else {
            return Err(Error::Number);
        };
        let mut digits = [0u8; 21];
        let mut start = digits.len();
        loop {
            start -= 1;
            digits[start] = b'0' + (magnitude % 10) as u8;
            magnitude /= 10;
            if magnitude == 0 {
                break;
            }
        }
        if negative {
            start -= 1;
            digits[start] = b'-';
        }
        self.bytes(&digits[start..])
    }
    fn value<'a>(
        &mut self,
        value: &'a Value,
        depth: usize,
        entries: &mut Vec<(&'a String, &'a Value)>,
    ) -> Result<(), Error> {
        if depth > 512 {
            return Err(Error::Limit);
        }
        match value {
            Value::Null => self.bytes(b"null"),
            Value::Bool(value) => self.bytes(if *value { b"true" } else { b"false" }),
            Value::Number(value) => self.integer(value),
            Value::String(value) => self.string(value),
            Value::Array(values) => {
                if values.len() > self.maximum.saturating_sub(self.length) / 2 {
                    return Err(Error::Limit);
                }
                self.bytes(b"[")?;
                for (i, value) in values.iter().enumerate() {
                    if i > 0 {
                        self.bytes(b",")?;
                    }
                    self.value(value, depth + 1, entries)?;
                }
                self.bytes(b"]")
            }
            Value::Object(values) => {
                if values.len() > self.maximum.saturating_sub(self.length) / 5 {
                    return Err(Error::Limit);
                }
                self.bytes(b"{")?;
                if self.count_only {
                    // Ordering does not change encoded length. This walk borrows
                    // the object directly and creates no workspace entries.
                    for (i, (key, value)) in values.iter().enumerate() {
                        if !key.is_ascii() {
                            return Err(Error::Key);
                        }
                        if i > 0 {
                            self.bytes(b",")?;
                        }
                        self.string(key)?;
                        self.bytes(b":")?;
                        self.value(value, depth + 1, entries)?;
                    }
                    return self.bytes(b"}");
                }
                let start = entries.len();
                if values.len() > entries.capacity() - start {
                    return Err(Error::Limit);
                }
                entries.extend(values.iter());
                let end = entries.len();
                // Explicit sorting also preserves bytes with preserve_order.
                entries[start..end].sort_unstable_by_key(|(key, _)| *key);
                let result = (|| {
                    for i in start..end {
                        let (key, value) = entries[i];
                        if !key.is_ascii() {
                            return Err(Error::Key);
                        }
                        if i > start {
                            self.bytes(b",")?;
                        }
                        self.string(key)?;
                        self.bytes(b":")?;
                        self.value(value, depth + 1, entries)?;
                    }
                    self.bytes(b"}")
                })();
                entries.truncate(start);
                result
            }
        }
    }
}

/// The returned document includes the final LF. An error returns no prefix.
pub fn encode(value: &Value, maximum: usize) -> Result<Vec<u8>, Error> {
    Prepared::new(value, maximum, usize::MAX)?.encode()
}

/// Count the exact canonical encoding, including its final LF, without retaining
/// the encoded document. The same writer defines admission and publication.
pub fn encoded_len(value: &Value, maximum: usize) -> Result<usize, Error> {
    let mut writer = Writer {
        output: Vec::new(),
        maximum,
        length: 0,
        count_only: true,
    };
    writer.value(value, 0, &mut Vec::new())?;
    writer.bytes(b"\n")?;
    Ok(writer.length)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prepared_workspace_counts_active_ancestors_and_reuses_sibling_capacity() {
        let value = serde_json::json!({
            "a": {"a": {"a": 1, "b": 2, "c": 3, "d": 4}, "b": 2, "c": 3},
            "b": {"a": 1, "b": 2, "c": 3},
        });
        assert_eq!(entry_capacity(&value, 0), Ok(2 + 3 + 4));
        let mut prepared = Prepared::new(&value, 4096, usize::MAX).unwrap();
        let receipt = prepared.metadata_bytes();
        assert_eq!(
            receipt,
            size_of::<Prepared<'_>>()
                + prepared.entries.capacity() * size_of::<(&String, &Value)>()
        );
        let expected = b"{\"a\":{\"a\":{\"a\":1,\"b\":2,\"c\":3,\"d\":4},\"b\":2,\"c\":3},\"b\":{\"a\":1,\"b\":2,\"c\":3}}\n";
        for _ in 0..4 {
            assert_eq!(prepared.encode().unwrap(), expected);
            assert!(prepared.entries.is_empty());
            assert_eq!(prepared.metadata_bytes(), receipt);
        }
        assert_eq!(prepared.encoded_len(), expected.len());
        assert!(Prepared::new(&value, expected.len(), receipt).is_ok());
        assert_eq!(
            Prepared::new(&value, expected.len(), receipt - 1).unwrap_err(),
            Error::Limit
        );
        prepared.maximum = expected.len() - 1;
        assert_eq!(prepared.encode(), Err(Error::Limit));
        assert!(prepared.entries.is_empty());
        prepared.maximum = expected.len();
        assert_eq!(prepared.encode().unwrap(), expected);
    }
    #[test]
    fn prepared_and_counted_encoding_preserve_integer_and_escape_vectors() {
        let value = serde_json::json!({"z":[i64::MIN, u64::MAX, "é😀\0\n\"\\"], "a":true});
        let expected = b"{\"a\":true,\"z\":[-9223372036854775808,18446744073709551615,\"\\u00e9\\ud83d\\ude00\\u0000\\n\\\"\\\\\"]}\n";
        assert_eq!(encode(&value, expected.len()).unwrap(), expected);
        assert_eq!(encoded_len(&value, expected.len()), Ok(expected.len()));
        assert_eq!(encode(&value, expected.len() - 1), Err(Error::Limit));
        for value in [serde_json::json!(1.25), serde_json::json!({"é": 1})] {
            let expected = if value.is_number() {
                Error::Number
            } else {
                Error::Key
            };
            assert_eq!(encode(&value, 4096), Err(expected));
            assert_eq!(encoded_len(&value, 4096), Err(expected));
            assert_eq!(Prepared::new(&value, 4096, 4096).unwrap_err(), expected);
        }
    }
    #[test]
    fn prepared_depth_boundary_and_empty_workspace_are_exact() {
        let mut value = Value::Null;
        for _ in 0..512 {
            value = Value::Array(vec![value]);
        }
        let bytes = encode(&value, 4096).unwrap();
        assert_eq!(encoded_len(&value, bytes.len()), Ok(bytes.len()));
        assert_eq!(entry_capacity(&value, 0), Ok(0));
        let header = size_of::<Prepared<'_>>();
        assert_eq!(
            Prepared::new(&value, 4096, header)
                .unwrap()
                .metadata_bytes(),
            header
        );
        assert_eq!(
            Prepared::new(&value, 4096, header - 1).unwrap_err(),
            Error::Limit
        );
        value = Value::Array(vec![value]);
        assert_eq!(encode(&value, 4096), Err(Error::Limit));
        assert_eq!(encoded_len(&value, 4096), Err(Error::Limit));
        assert_eq!(
            Prepared::new(&value, 4096, usize::MAX).unwrap_err(),
            Error::Limit
        );
    }
    #[test]
    fn borrowed_records_match_canonical_json_and_caller_capacity_admission() {
        use records::{Record, Writer};
        struct Row<'a>(&'a str);
        impl Record for Row<'_> {
            fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
                writer.object(&[("count", &42u64), ("text", &self.0)])
            }
        }
        let text = "Café 🌱\u{7f}\u{0}\u{8}\u{c}\n\r\t\\\"";
        let row = Row(text);
        let expected = encode(&serde_json::json!({"count":42,"text":text}), 4096).unwrap();
        let length = records::measured_len(&row, 4096).unwrap();
        assert_eq!(length, expected.len());
        let mut charge = 0usize;
        let actual = records::encode_with_reservation(&row, length, |bytes| {
            charge += bytes;
            Ok(())
        })
        .unwrap();
        assert_eq!(actual, expected);
        assert_eq!(charge, actual.capacity());
        use sha2::{Digest, Sha256};
        assert_eq!(
            records::hash(&row, length).unwrap().as_slice(),
            format!("{:x}", Sha256::digest(&actual)).as_bytes()
        );
        assert!(records::measured_len(&row, length - 1).is_err());
        assert!(records::hash(&row, length - 1).is_err());
        let mut remaining = length - 1;
        assert!(
            records::encode_with_reservation(&row, length, |bytes| {
                remaining = remaining
                    .checked_sub(bytes)
                    .ok_or(records::InputError("test allowance"))?;
                Ok(())
            })
            .is_err()
        );
        struct Reversed;
        impl Record for Reversed {
            fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
                writer.object(&[("z", &0u64), ("a", &1u64)])
            }
        }
        assert!(records::measured_len(&Reversed, 4096).is_err());
    }
    #[test]
    fn counted_admission_matches_canonical_bytes_and_exact_boundary() {
        for value in [
            serde_json::json!({"z":["😀", "é", "\n\u{0000}",true,null],"a":-7}),
            serde_json::json!([]),
            serde_json::json!({}),
            serde_json::json!(u64::MAX),
        ] {
            let bytes = encode(&value, 65536).unwrap();
            assert_eq!(encoded_len(&value, bytes.len()), Ok(bytes.len()));
            assert_eq!(encoded_len(&value, bytes.len() - 1), Err(Error::Limit));
            assert_eq!(encode(&value, bytes.len() - 1), Err(Error::Limit));
        }
    }
}
