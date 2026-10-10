//! Borrowed transport JSON with one premeasured, fallibly reserved node index.
use std::mem::size_of;

/// A caller-owned transport or metadata rejection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InputError(pub &'static str);
impl std::fmt::Display for InputError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for InputError {}

/// Reserve live index and decoded metadata storage before allocating it.
pub trait DocumentBudget {
    fn remaining(&self) -> usize;
    fn reserve(&mut self, bytes: usize) -> Result<(), InputError>;
}
fn invalid(message: &'static str) -> InputError {
    InputError(message)
}
fn require(value: bool, message: &'static str) -> Result<(), InputError> {
    if value { Ok(()) } else { Err(invalid(message)) }
}
#[derive(Clone, Copy)]
enum Kind {
    Object,
    Array,
    String,
    Number(u64),
    Null,
    Bool,
}
#[derive(Clone, Copy)]
struct Node {
    kind: Kind,
    start: usize,
    end: usize,
    next: usize,
    count: usize,
    text_bytes: usize,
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
    pub fn parse(
        bytes: &'a [u8],
        maximum_encoded_bytes: usize,
        budget: &mut impl DocumentBudget,
    ) -> Result<Self, InputError> {
        require(
            bytes.len() <= maximum_encoded_bytes,
            "JSON exceeds its transport limit.",
        )?;
        std::str::from_utf8(bytes).map_err(|_| invalid("JSON must be UTF-8."))?;
        budget.reserve(size_of::<Self>())?;
        let maximum = budget.remaining() / size_of::<Node>();
        let mut counter = Parser {
            bytes,
            at: 0,
            count: 0,
            maximum,
            nodes: None,
            version: None,
        };
        counter.document()?;
        let count = counter.count;
        let requested = count
            .checked_mul(size_of::<Node>())
            .ok_or_else(|| invalid("JSON index size exceeds usize."))?;
        budget.reserve(requested)?;
        let mut nodes = Vec::new();
        nodes
            .try_reserve_exact(count)
            .map_err(|_| invalid("JSON index allocation could not be reserved."))?;
        let actual = nodes
            .capacity()
            .checked_mul(size_of::<Node>())
            .ok_or_else(|| invalid("JSON index size exceeds usize."))?;
        budget.reserve(actual.saturating_sub(requested))?;
        Parser {
            bytes,
            at: 0,
            count: 0,
            maximum: count,
            nodes: Some(&mut nodes),
            version: None,
        }
        .document()?;
        Ok(Self {
            bytes,
            nodes,
            charge: size_of::<Self>() + actual,
        })
    }
    /// The document and actual index capacity retained by this value.
    pub fn charge(&self) -> usize {
        self.charge
    }
    pub fn root(&self) -> Value<'_> {
        Value {
            document: self,
            index: 0,
        }
    }
}
impl<'a> Value<'a> {
    fn node(self) -> &'a Node {
        &self.document.nodes[self.index]
    }
    pub fn is_null(self) -> bool {
        matches!(self.node().kind, Kind::Null)
    }
    pub fn number(self) -> Result<u64, InputError> {
        if let Kind::Number(n) = self.node().kind {
            Ok(n)
        } else {
            Err(invalid("A JSON index must be an unsigned integer."))
        }
    }
    pub fn text_len(self) -> Result<usize, InputError> {
        require(
            matches!(self.node().kind, Kind::String),
            "A JSON text field must be a string.",
        )?;
        Ok(self.node().text_bytes)
    }
    fn raw(self) -> &'a [u8] {
        &self.document.bytes[self.node().start + 1..self.node().end - 1]
    }
    /// The value's original bytes in the document, including a string's quotes.
    pub fn range(self) -> std::ops::Range<usize> {
        self.node().start..self.node().end
    }
    /// A string's content range when its bytes are its text, that is when it
    /// has no escapes; otherwise None.
    pub fn plain_text_range(self) -> Option<std::ops::Range<usize>> {
        (matches!(self.node().kind, Kind::String) && !self.raw().contains(&b'\\'))
            .then(|| self.node().start + 1..self.node().end - 1)
    }
    pub fn matches(self, expected: &str) -> Result<bool, InputError> {
        if self.text_len()? != expected.len() {
            return Ok(false);
        }
        let mut chars = expected.chars();
        let mut equal = true;
        walk(self.raw(), |c| {
            equal &= chars.next() == Some(c);
        })?;
        Ok(equal && chars.next().is_none())
    }
    pub fn text(
        self,
        maximum: usize,
        budget: Option<&mut dyn DocumentBudget>,
    ) -> Result<String, InputError> {
        let length = self.text_len()?;
        require(length <= maximum, "A JSON text field exceeds its limit.")?;
        let mut budget = budget;
        if let Some(budget) = budget.as_mut() {
            budget.reserve(length)?;
        }
        let mut text = String::new();
        text.try_reserve_exact(length)
            .map_err(|_| invalid("The JSON text allocation could not be reserved."))?;
        if let Some(budget) = budget {
            budget.reserve(text.capacity().saturating_sub(length))?;
        }
        walk(self.raw(), |c| text.push(c))?;
        Ok(text)
    }
    pub fn fields(self, expected: &[&str]) -> Result<(), InputError> {
        require(
            matches!(self.node().kind, Kind::Object)
                && self.node().count == expected.len()
                && expected.len() <= 64,
            "A JSON record has missing or unknown fields.",
        )?;
        let mut seen = 0u64;
        let mut index = self.index + 1;
        while index < self.node().next {
            let key = Self {
                document: self.document,
                index,
            };
            let mut found = None;
            for (i, name) in expected.iter().enumerate() {
                if key.matches(name)? {
                    found = Some(i);
                    break;
                }
            }
            let i = found.ok_or_else(|| invalid("A JSON record has an unknown field."))?;
            require(seen & (1 << i) == 0, "A JSON record repeats a field.")?;
            seen |= 1 << i;
            index = self.document.nodes[index + 1].next;
        }
        Ok(())
    }
    pub fn field(self, name: &str) -> Result<Self, InputError> {
        require(
            matches!(self.node().kind, Kind::Object),
            "A JSON field requires an object.",
        )?;
        let mut index = self.index + 1;
        while index < self.node().next {
            if (Self {
                document: self.document,
                index,
            })
            .matches(name)?
            {
                return Ok(Self {
                    document: self.document,
                    index: index + 1,
                });
            }
            index = self.document.nodes[index + 1].next;
        }
        Err(invalid("A JSON record is missing a field."))
    }
    pub fn array(self, maximum: usize) -> Result<Values<'a>, InputError> {
        require(
            matches!(self.node().kind, Kind::Array) && self.node().count <= maximum,
            "A JSON array has an invalid shape or count.",
        )?;
        Ok(Values {
            document: self.document,
            next: self.index + 1,
            end: self.node().next,
            count: self.node().count,
        })
    }
}
pub struct Values<'a> {
    document: &'a Document<'a>,
    next: usize,
    end: usize,
    count: usize,
}
impl Values<'_> {
    pub fn len(&self) -> usize {
        self.count
    }
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
}
impl<'a> Iterator for Values<'a> {
    type Item = Value<'a>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.next == self.end {
            return None;
        }
        let value = Value {
            document: self.document,
            index: self.next,
        };
        self.next = value.node().next;
        self.count -= 1;
        Some(value)
    }
}
pub fn version(bytes: &[u8], maximum: usize) -> Result<u32, InputError> {
    require(
        bytes.len() <= maximum,
        "The JSON exceeds its transport limit.",
    )?;
    std::str::from_utf8(bytes).map_err(|_| invalid("JSON must be UTF-8."))?;
    let mut parser = Parser {
        bytes,
        at: 0,
        count: 0,
        maximum: usize::MAX,
        nodes: None,
        version: None,
    };
    parser.document()?;
    parser
        .version
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| invalid("The transport record needs an unsigned version."))
}
struct Parser<'a, 'b> {
    bytes: &'a [u8],
    at: usize,
    count: usize,
    maximum: usize,
    nodes: Option<&'b mut Vec<Node>>,
    version: Option<u64>,
}
impl Parser<'_, '_> {
    fn whitespace(&mut self) {
        while self
            .bytes
            .get(self.at)
            .is_some_and(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
        {
            self.at += 1;
        }
    }
    fn byte(&mut self, expected: u8) -> Result<(), InputError> {
        self.whitespace();
        require(
            self.bytes.get(self.at) == Some(&expected),
            "JSON has an unexpected token.",
        )?;
        self.at += 1;
        Ok(())
    }
    fn document(&mut self) -> Result<(), InputError> {
        require(
            matches!(self.value(0)?.kind, Kind::Object),
            "A transport record must be an object.",
        )?;
        self.whitespace();
        require(self.at == self.bytes.len(), "JSON has trailing content.")
    }
    fn value(&mut self, depth: usize) -> Result<Node, InputError> {
        require(
            depth <= 64 && self.count < self.maximum,
            "The JSON depth or node index exceeds its allowance.",
        )?;
        self.whitespace();
        let index = self.count;
        self.count += 1;
        let mut node = Node {
            kind: Kind::Null,
            start: self.at,
            end: 0,
            next: 0,
            count: 0,
            text_bytes: 0,
        };
        if let Some(nodes) = self.nodes.as_mut() {
            nodes.push(node);
        }
        node.kind = match self.bytes.get(self.at).copied() {
            Some(b'{') => {
                self.at += 1;
                self.whitespace();
                if self.bytes.get(self.at) != Some(&b'}') {
                    loop {
                        let key = self.value(depth + 1)?;
                        require(
                            matches!(key.kind, Kind::String),
                            "A JSON object key must be text.",
                        )?;
                        self.byte(b':')?;
                        let value = self.value(depth + 1)?;
                        if depth == 0 && key.text_bytes == 7 {
                            let mut name = [0u8; 7];
                            let mut at = 0;
                            walk(&self.bytes[key.start + 1..key.end - 1], |c| {
                                if at < name.len() {
                                    name[at] = u8::try_from(c as u32).unwrap_or(0);
                                }
                                at += 1;
                            })?;
                            if &name == b"version" {
                                require(
                                    self.version.is_none(),
                                    "A transport record repeats its version.",
                                )?;
                                self.version = match value.kind {
                                    Kind::Number(n) => Some(n),
                                    _ => {
                                        return Err(invalid(
                                            "The transport record version must be unsigned.",
                                        ));
                                    }
                                };
                            }
                        }
                        node.count += 1;
                        self.whitespace();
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
                self.whitespace();
                if self.bytes.get(self.at) != Some(&b']') {
                    loop {
                        self.value(depth + 1)?;
                        node.count += 1;
                        self.whitespace();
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
                let start = self.at;
                loop {
                    match self.bytes.get(self.at) {
                        Some(b'"') => break,
                        Some(b'\\') => self.at += 2,
                        Some(_) => self.at += 1,
                        None => return Err(invalid("JSON has an unterminated string.")),
                    }
                }
                node.text_bytes = walk(&self.bytes[start..self.at], |_| {})?;
                self.at += 1;
                Kind::String
            }
            Some(b'0'..=b'9') => {
                while self.bytes.get(self.at).is_some_and(u8::is_ascii_digit) {
                    self.at += 1;
                }
                let digits = &self.bytes[node.start..self.at];
                require(
                    digits.len() == 1 || digits[0] != b'0',
                    "A JSON integer has a leading zero.",
                )?;
                Kind::Number(
                    std::str::from_utf8(digits)
                        .unwrap()
                        .parse()
                        .map_err(|_| invalid("A JSON integer exceeds u64."))?,
                )
            }
            Some(b'n') if self.bytes.get(self.at..self.at + 4) == Some(b"null") => {
                self.at += 4;
                Kind::Null
            }
            Some(b't') if self.bytes.get(self.at..self.at + 4) == Some(b"true") => {
                self.at += 4;
                Kind::Bool
            }
            Some(b'f') if self.bytes.get(self.at..self.at + 5) == Some(b"false") => {
                self.at += 5;
                Kind::Bool
            }
            _ => return Err(invalid("JSON has an invalid value.")),
        };
        node.end = self.at;
        node.next = self.count;
        if let Some(nodes) = self.nodes.as_mut() {
            nodes[index] = node;
        }
        Ok(node)
    }
}
fn walk(raw: &[u8], mut output: impl FnMut(char)) -> Result<usize, InputError> {
    fn unit(raw: &[u8]) -> Result<u16, InputError> {
        require(
            raw.len() == 4 && raw.iter().all(u8::is_ascii_hexdigit),
            "A JSON Unicode escape needs four hex digits.",
        )?;
        u16::from_str_radix(std::str::from_utf8(raw).unwrap(), 16)
            .map_err(|_| invalid("A JSON Unicode escape is invalid."))
    }
    let text = std::str::from_utf8(raw).map_err(|_| invalid("JSON must be UTF-8."))?;
    let mut at = 0;
    let mut length = 0usize;
    while at < raw.len() {
        let c = if raw[at] == b'\\' {
            at += 1;
            let escape = *raw
                .get(at)
                .ok_or_else(|| invalid("A JSON escape is unfinished."))?;
            at += 1;
            match escape {
                b'"' => '"',
                b'\\' => '\\',
                b'/' => '/',
                b'b' => '\u{8}',
                b'f' => '\u{c}',
                b'n' => '\n',
                b'r' => '\r',
                b't' => '\t',
                b'u' => {
                    let first = unit(
                        raw.get(at..at + 4)
                            .ok_or_else(|| invalid("A JSON Unicode escape is unfinished."))?,
                    )?;
                    at += 4;
                    let scalar = if (0xd800..=0xdbff).contains(&first) {
                        require(
                            raw.get(at..at + 2) == Some(b"\\u"),
                            "A JSON surrogate pair is unfinished.",
                        )?;
                        at += 2;
                        let second = unit(
                            raw.get(at..at + 4)
                                .ok_or_else(|| invalid("A JSON surrogate pair is unfinished."))?,
                        )?;
                        at += 4;
                        require(
                            (0xdc00..=0xdfff).contains(&second),
                            "A JSON surrogate pair is invalid.",
                        )?;
                        0x10000 + ((u32::from(first) - 0xd800) << 10) + u32::from(second) - 0xdc00
                    } else {
                        u32::from(first)
                    };
                    char::from_u32(scalar)
                        .ok_or_else(|| invalid("A JSON Unicode scalar is invalid."))?
                }
                _ => return Err(invalid("JSON has an invalid escape.")),
            }
        } else {
            let c = text[at..].chars().next().unwrap();
            require(
                c >= ' ' && c != '"',
                "JSON has an unescaped control character.",
            )?;
            at += c.len_utf8();
            c
        };
        length = length.saturating_add(c.len_utf8());
        output(c);
    }
    Ok(length)
}

#[cfg(test)]
mod tests;
