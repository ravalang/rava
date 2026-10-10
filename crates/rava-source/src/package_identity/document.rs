//! Borrowed canonical JSON with one measured, fallibly allocated node index.
use super::{
    InputError,
    graph::{require, vector_bytes},
};

/// Each caller owns its ledger and limit; canonical parsing shares the same
/// measured index and fallible allocation policy across those input boundaries.
pub trait DocumentBudget {
    fn reserve_document(&mut self, bytes: usize) -> Result<(), InputError>;
    fn document_vector<T>(&mut self, count: usize) -> Result<Vec<T>, InputError> {
        self.reserve_document(vector_bytes::<T>(count))?;
        let mut result = Vec::new();
        result
            .try_reserve_exact(count)
            .map_err(|_| InputError("cannot allocate package identity records"))?;
        self.reserve_document(
            result
                .capacity()
                .saturating_sub(count)
                .saturating_mul(std::mem::size_of::<T>()),
        )?;
        Ok(result)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Object,
    Array,
    String,
    Number(u64),
    Null,
    Bool(bool),
}
#[derive(Clone, Copy, Debug)]
struct Node {
    kind: Kind,
    start: usize,
    end: usize,
    next: usize,
    children: usize,
}
pub struct Document<'a> {
    bytes: &'a [u8],
    nodes: Vec<Node>,
    charge: usize,
}
#[derive(Clone, Copy)]
pub struct Value<'a> {
    document: &'a Document<'a>,
    index: usize,
}

impl<'a> Document<'a> {
    pub fn parse(bytes: &'a [u8], budget: &mut impl DocumentBudget) -> Result<Self, InputError> {
        Self::parse_with_depth_limit(bytes, budget, 128)
    }
    pub(crate) fn parse_with_depth_limit(
        bytes: &'a [u8],
        budget: &mut impl DocumentBudget,
        maximum_depth: usize,
    ) -> Result<Self, InputError> {
        let mut counter = Parser {
            bytes,
            at: 0,
            count: 0,
            nodes: None,
            maximum_depth,
        };
        counter.document()?;
        let count = counter.count;
        let mut nodes = budget.document_vector(count)?;
        Parser {
            bytes,
            at: 0,
            count: 0,
            nodes: Some(&mut nodes),
            maximum_depth,
        }
        .document()?;
        let charge = vector_bytes::<Node>(nodes.capacity());
        Ok(Self {
            bytes,
            nodes,
            charge,
        })
    }
    pub fn root(&self) -> Value<'_> {
        Value {
            document: self,
            index: 0,
        }
    }
    pub fn charge(&self) -> usize {
        self.charge
    }
}
impl<'a> Value<'a> {
    fn node(self) -> &'a Node {
        &self.document.nodes[self.index]
    }
    pub fn null(self) -> bool {
        self.node().kind == Kind::Null
    }
    pub fn number(self) -> Result<u64, InputError> {
        if let Kind::Number(value) = self.node().kind {
            Ok(value)
        } else {
            Err(InputError("expected unsigned canonical integer"))
        }
    }
    pub fn boolean(self) -> Result<bool, InputError> {
        if let Kind::Bool(value) = self.node().kind {
            Ok(value)
        } else {
            Err(InputError("expected canonical Boolean"))
        }
    }
    pub fn ascii(self) -> Result<&'a str, InputError> {
        require(
            self.node().kind == Kind::String,
            "expected canonical string",
        )?;
        let bytes = &self.document.bytes[self.node().start + 1..self.node().end - 1];
        require(!bytes.contains(&b'\\'), "expected unescaped ASCII string")?;
        std::str::from_utf8(bytes).map_err(|_| InputError("invalid ASCII string"))
    }
    pub fn text(self, budget: &mut impl DocumentBudget) -> Result<String, InputError> {
        require(
            self.node().kind == Kind::String,
            "expected canonical string",
        )?;
        let raw = &self.document.bytes[self.node().start + 1..self.node().end - 1];
        let length = walk_string(raw, |_| {})?;
        budget.reserve_document(length)?;
        let mut result = String::new();
        result
            .try_reserve_exact(length)
            .map_err(|_| InputError("cannot allocate decoded package text"))?;
        budget.reserve_document(result.capacity().saturating_sub(length))?;
        walk_string(raw, |character| result.push(character))?;
        Ok(result)
    }
    pub fn text_len(self) -> Result<usize, InputError> {
        require(
            self.node().kind == Kind::String,
            "expected canonical string",
        )?;
        walk_string(
            &self.document.bytes[self.node().start + 1..self.node().end - 1],
            |_| {},
        )
    }
    pub fn array(self) -> Result<Values<'a>, InputError> {
        require(self.node().kind == Kind::Array, "expected canonical array")?;
        Ok(Values {
            document: self.document,
            next: self.index + 1,
            end: self.node().next,
        })
    }
    pub fn count(self) -> usize {
        self.node().children
    }
    pub fn encoded_len(self) -> usize {
        self.node().end - self.node().start
    }
    /// Exact admitted encoding of this subtree, without a document line feed.
    pub fn canonical_bytes(self) -> &'a [u8] {
        &self.document.bytes[self.node().start..self.node().end]
    }
    pub fn fields(self, expected: &[&str]) -> Result<(), InputError> {
        require(
            self.node().kind == Kind::Object && self.node().children == expected.len(),
            "canonical object has unexpected fields",
        )?;
        let mut at = self.index + 1;
        for expected in expected {
            let key = Self {
                document: self.document,
                index: at,
            };
            require(
                key.ascii()? == *expected,
                "canonical object has unexpected fields",
            )?;
            at = self.document.nodes[at + 1].next;
        }
        Ok(())
    }
    pub fn field(self, name: &str) -> Result<Self, InputError> {
        require(
            self.node().kind == Kind::Object,
            "expected canonical object",
        )?;
        let mut at = self.index + 1;
        while at < self.node().next {
            let key = Self {
                document: self.document,
                index: at,
            };
            if key.ascii()? == name {
                return Ok(Self {
                    document: self.document,
                    index: at + 1,
                });
            }
            at = self.document.nodes[at + 1].next;
        }
        Err(InputError("canonical object is missing a field"))
    }
}
pub struct Values<'a> {
    document: &'a Document<'a>,
    next: usize,
    end: usize,
}
impl<'a> Iterator for Values<'a> {
    type Item = Value<'a>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.next == self.end {
            return None;
        }
        let result = Value {
            document: self.document,
            index: self.next,
        };
        self.next = result.node().next;
        Some(result)
    }
}

struct Parser<'a, 'b> {
    bytes: &'a [u8],
    at: usize,
    count: usize,
    nodes: Option<&'b mut Vec<Node>>,
    maximum_depth: usize,
}
impl Parser<'_, '_> {
    fn document(&mut self) -> Result<(), InputError> {
        self.value(0)?;
        require(
            self.bytes.get(self.at..) == Some(b"\n"),
            "canonical JSON needs exactly one final line feed",
        )
    }
    fn byte(&mut self, byte: u8) -> Result<(), InputError> {
        require(
            self.bytes.get(self.at) == Some(&byte),
            "malformed canonical JSON",
        )?;
        self.at += 1;
        Ok(())
    }
    fn value(&mut self, depth: usize) -> Result<usize, InputError> {
        require(
            depth <= self.maximum_depth,
            "canonical JSON nesting exceeds its admitted bound",
        )?;
        let start = self.at;
        let index = self.count;
        self.count = self
            .count
            .checked_add(1)
            .ok_or(InputError("canonical JSON node overflow"))?;
        if let Some(nodes) = &mut self.nodes {
            nodes.push(Node {
                kind: Kind::Null,
                start,
                end: start,
                next: 0,
                children: 0,
            });
        }
        let mut children = 0;
        let kind = match self.bytes.get(self.at).copied() {
            Some(b'{') => {
                self.at += 1;
                let mut previous: Option<(usize, usize)> = None;
                if self.bytes.get(self.at) != Some(&b'}') {
                    loop {
                        let key_start = self.at;
                        self.value(depth + 1)?;
                        let key_end = self.at;
                        require(
                            self.bytes.get(key_start) == Some(&b'"'),
                            "canonical object key must be a string",
                        )?;
                        let key = &self.bytes[key_start + 1..key_end - 1];
                        require(
                            !key.contains(&b'\\'),
                            "canonical package keys must be plain ASCII",
                        )?;
                        if let Some((start, end)) = previous {
                            require(
                                &self.bytes[start..end] < key,
                                "canonical keys must be sorted and unique",
                            )?;
                        }
                        previous = Some((key_start + 1, key_end - 1));
                        self.byte(b':')?;
                        self.value(depth + 1)?;
                        children += 1;
                        if self.bytes.get(self.at) != Some(&b',') {
                            break;
                        }
                        self.at += 1;
                    }
                }
                self.byte(b'}')?;
                Kind::Object
            }
            Some(b'[') => {
                self.at += 1;
                if self.bytes.get(self.at) != Some(&b']') {
                    loop {
                        self.value(depth + 1)?;
                        children += 1;
                        if self.bytes.get(self.at) != Some(&b',') {
                            break;
                        }
                        self.at += 1;
                    }
                }
                self.byte(b']')?;
                Kind::Array
            }
            Some(b'"') => {
                self.at += 1;
                let content = self.at;
                loop {
                    match self.bytes.get(self.at) {
                        Some(b'"') => break,
                        Some(b'\\') => {
                            self.at += 2;
                        }
                        Some(_) => self.at += 1,
                        None => return Err(InputError("unterminated canonical string")),
                    }
                }
                walk_string(&self.bytes[content..self.at], |_| {})?;
                self.at += 1;
                Kind::String
            }
            Some(b'0'..=b'9') => {
                while self.bytes.get(self.at).is_some_and(u8::is_ascii_digit) {
                    self.at += 1;
                }
                let digits = &self.bytes[start..self.at];
                require(
                    digits.len() == 1 || digits[0] != b'0',
                    "canonical integer has a leading zero",
                )?;
                let text =
                    std::str::from_utf8(digits).map_err(|_| InputError("invalid integer"))?;
                Kind::Number(
                    text.parse()
                        .map_err(|_| InputError("canonical integer exceeds u64"))?,
                )
            }
            Some(b'n') if self.bytes.get(self.at..self.at + 4) == Some(b"null") => {
                self.at += 4;
                Kind::Null
            }
            Some(b't') if self.bytes.get(self.at..self.at + 4) == Some(b"true") => {
                self.at += 4;
                Kind::Bool(true)
            }
            Some(b'f') if self.bytes.get(self.at..self.at + 5) == Some(b"false") => {
                self.at += 5;
                Kind::Bool(false)
            }
            _ => return Err(InputError("invalid canonical JSON value")),
        };
        if let Some(nodes) = &mut self.nodes {
            nodes[index] = Node {
                kind,
                start,
                end: self.at,
                next: self.count,
                children,
            };
        }
        Ok(index)
    }
}

fn walk_string(raw: &[u8], mut output: impl FnMut(char)) -> Result<usize, InputError> {
    fn unit(bytes: &[u8]) -> Result<u16, InputError> {
        require(
            bytes.len() == 4
                && bytes
                    .iter()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte)),
            "canonical Unicode escape needs four lowercase hex digits",
        )?;
        u16::from_str_radix(
            std::str::from_utf8(bytes).map_err(|_| InputError("invalid Unicode escape"))?,
            16,
        )
        .map_err(|_| InputError("invalid Unicode escape"))
    }
    let mut at = 0;
    let mut length = 0;
    while at < raw.len() {
        let character = if raw[at] == b'\\' {
            at += 1;
            let escape = *raw.get(at).ok_or(InputError("incomplete string escape"))?;
            at += 1;
            match escape {
                b'"' => '"',
                b'\\' => '\\',
                b'b' => '\u{8}',
                b'f' => '\u{c}',
                b'n' => '\n',
                b'r' => '\r',
                b't' => '\t',
                b'u' => {
                    let first = unit(
                        raw.get(at..at + 4)
                            .ok_or(InputError("incomplete Unicode escape"))?,
                    )?;
                    at += 4;
                    require(
                        !(0x20..=0x7f).contains(&first),
                        "ASCII characters must use their canonical literal form",
                    )?;
                    require(
                        !matches!(first, 8 | 9 | 10 | 12 | 13),
                        "control character needs its short canonical escape",
                    )?;
                    let scalar = if (0xd800..=0xdbff).contains(&first) {
                        require(
                            raw.get(at..at + 2) == Some(b"\\u"),
                            "high surrogate needs its low surrogate",
                        )?;
                        at += 2;
                        let second = unit(
                            raw.get(at..at + 4)
                                .ok_or(InputError("incomplete low surrogate"))?,
                        )?;
                        at += 4;
                        require((0xdc00..=0xdfff).contains(&second), "invalid low surrogate")?;
                        0x10000 + ((u32::from(first) - 0xd800) << 10) + (u32::from(second) - 0xdc00)
                    } else {
                        u32::from(first)
                    };
                    char::from_u32(scalar).ok_or(InputError("invalid Unicode scalar"))?
                }
                _ => return Err(InputError("noncanonical string escape")),
            }
        } else {
            let byte = raw[at];
            at += 1;
            require(
                (0x20..=0x7f).contains(&byte) && byte != b'"',
                "canonical strings use escaped non-ASCII scalars",
            )?;
            char::from(byte)
        };
        length += character.len_utf8();
        output(character);
    }
    Ok(length)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::package_identity::graph::Budget;
    #[test]
    fn parser_reuse_keeps_the_graph_limit_and_supports_an_independent_ledger() {
        let bytes = b"{\"name\":\"value\"}\n";
        let mut measured = Budget::new(0).unwrap();
        let document = Document::parse(bytes, &mut measured).unwrap();
        let charge = document.charge();
        assert_eq!(measured.used(), charge);
        assert!(Document::parse(bytes, &mut Budget::with_limit(0, charge).unwrap()).is_ok());
        assert_eq!(
            Document::parse(bytes, &mut Budget::with_limit(0, charge - 1).unwrap())
                .err()
                .unwrap(),
            InputError("package identity metadata exceeds the admitted allowance"),
        );
        assert!(
            Budget::with_limit(
                crate::package_identity::PACKAGE_METADATA_BYTES + 1,
                2 * crate::package_identity::PACKAGE_METADATA_BYTES
            )
            .is_err()
        );

        struct Inventory {
            used: usize,
            maximum: usize,
        }
        impl DocumentBudget for Inventory {
            fn reserve_document(&mut self, bytes: usize) -> Result<(), InputError> {
                let next = self
                    .used
                    .checked_add(bytes)
                    .ok_or(InputError("inventory limit"))?;
                require(next <= self.maximum, "inventory limit")?;
                self.used = next;
                Ok(())
            }
        }
        let retained = crate::package_identity::PACKAGE_METADATA_BYTES + 1;
        let mut inventory = Inventory {
            used: retained,
            maximum: retained + charge,
        };
        assert!(Document::parse(bytes, &mut inventory).is_ok());
        assert_eq!(inventory.used, retained + charge);
    }
    #[test]
    fn strings_match_shared_canonical_scalar_escaping() {
        for text in [
            "",
            "ordinary",
            "café",
            "😀",
            "\u{7f}",
            "\0\u{1}\u{8}\u{c}\n\r\t\\\"",
        ] {
            let bytes =
                crate::canonical::encode(&serde_json::Value::String(text.into()), 4096).unwrap();
            let mut budget = Budget::new(0).unwrap();
            let document = Document::parse(&bytes, &mut budget).unwrap();
            assert_eq!(document.root().text(&mut budget).unwrap(), text);
        }
    }
    #[test]
    fn malformed_and_noncanonical_inputs_reject() {
        for bytes in [
            b"\"\\u007f\"\n".as_slice(),
            b"\"\\ud800\"\n",
            b"\"\\udc00\"\n",
            b"\"\\ud800\\u0041\"\n",
            b"\"\\u000a\"\n",
            b"\"\\/\"\n",
            b"{\"a\":0,\"a\":1}\n",
            b"{\"z\":0,\"a\":1}\n",
            b"[0,]\n",
            b"[ 0]\n",
            b"null",
            b"null\n\n",
            b"01\n",
        ] {
            assert!(
                Document::parse(bytes, &mut Budget::new(0).unwrap()).is_err(),
                "{bytes:?}"
            );
        }
    }
}
