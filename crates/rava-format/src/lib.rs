//! Bounded exact JSON grammar shared by source compilation and execution.
#![forbid(unsafe_code)]
pub mod evidence;
pub use evidence::{Evidence, JsonSyntax};
pub mod markup;
pub mod text;
use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{One, Signed, Zero};
use std::{collections::HashMap, ops::Range};
pub const MAX_INPUT: usize = 1_048_576;
pub const MAX_OUTPUT: usize = 1_048_576;
pub const MAX_DEPTH: usize = 128;
pub const MAX_NODES: usize = 16_384;
pub const MAX_NUMBER: usize = 4096;
pub const MAX_SCRATCH: usize = 64 * 1024 * 1024;
pub const MAX_EXPONENT: usize = 4096;
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Null,
    Bool(bool),
    Number(BigRational),
    String(String),
    Array(Vec<Value>),
    Object(Vec<(String, Value)>),
    Hole(String, Range<usize>),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    Syntax,
    DuplicateKey,
    Limit,
    NonTerminatingNumber,
    UnsupportedValue,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub kind: ErrorKind,
    pub range: Range<usize>,
    pub message: &'static str,
    pub evidence: Evidence,
}
fn failure(
    kind: ErrorKind,
    range: Range<usize>,
    message: &'static str,
    evidence: Evidence,
) -> Error {
    Error {
        kind,
        range,
        message,
        evidence,
    }
}
fn limit() -> Error {
    failure(
        ErrorKind::Limit,
        0..0,
        "JSON allocation failed",
        Evidence::Budget {
            resource: "allocation",
            maximum: None,
            observed: None,
        },
    )
}
fn budget(
    resource: &'static str,
    maximum: usize,
    observed: Option<usize>,
    range: Range<usize>,
) -> Error {
    failure(
        ErrorKind::Limit,
        range,
        "JSON resource limit exceeded",
        Evidence::Budget {
            resource,
            maximum: Some(maximum),
            observed,
        },
    )
}
fn push<T>(v: &mut Vec<T>, item: T) -> Result<(), Error> {
    v.try_reserve(1).map_err(|_| limit())?;
    v.push(item);
    Ok(())
}
fn append(out: &mut String, text: &str) -> Result<(), Error> {
    if out.len().saturating_add(text.len()) > MAX_OUTPUT {
        return Err(budget(
            "output bytes",
            MAX_OUTPUT,
            Some(out.len().saturating_add(text.len())),
            0..0,
        ));
    }
    out.try_reserve(text.len()).map_err(|_| limit())?;
    out.push_str(text);
    Ok(())
}
fn owned(text: &str) -> Result<String, Error> {
    let mut value = String::new();
    value.try_reserve_exact(text.len()).map_err(|_| limit())?;
    value.push_str(text);
    Ok(value)
}
pub fn parse_bytes(input: &[u8], template: bool) -> Result<Value, Error> {
    if input.len() > MAX_INPUT {
        return Err(budget("input bytes", MAX_INPUT, Some(input.len()), 0..0));
    }
    let text = std::str::from_utf8(input).map_err(|e| {
        failure(
            ErrorKind::Syntax,
            e.valid_up_to()..e.valid_up_to() + e.error_len().unwrap_or(0),
            JsonSyntax::Encoding.message(),
            Evidence::JsonSyntax {
                problem: JsonSyntax::Encoding,
                found: None,
            },
        )
    })?;
    parse(text, template)
}
pub fn parse(input: &str, template: bool) -> Result<Value, Error> {
    parse_bounded(input, template, MAX_SCRATCH).map(|(v, _)| v)
}
/// Charges conservative live parser storage before each fallible growth or exact expansion.
/// The returned reservation covers the parsed tree while the caller imports it.
pub fn parse_bounded(input: &str, template: bool, scratch: usize) -> Result<(Value, usize), Error> {
    if input.len() > MAX_INPUT {
        return Err(budget("input bytes", MAX_INPUT, Some(input.len()), 0..0));
    }
    let mut p = Parser {
        input,
        pos: 0,
        nodes: 0,
        template,
        scratch: scratch.min(MAX_SCRATCH),
        charged: 0,
    };
    let v = p.value(0)?;
    p.space();
    if p.pos != input.len() {
        return Err(p.error(JsonSyntax::TrailingInput));
    }
    Ok((v, p.charged))
}
struct Parser<'a> {
    input: &'a str,
    pos: usize,
    nodes: usize,
    template: bool,
    scratch: usize,
    charged: usize,
}
impl Parser<'_> {
    fn charge(&mut self, bytes: usize) -> Result<(), Error> {
        self.charged = self.charged.checked_add(bytes).ok_or_else(limit)?;
        if self.charged > self.scratch {
            return Err(budget(
                "parser storage bytes",
                self.scratch,
                Some(self.charged),
                self.pos..self.pos,
            ));
        }
        Ok(())
    }
    fn error(&self, problem: JsonSyntax) -> Error {
        let end = self.pos
            + self.input[self.pos..]
                .chars()
                .next()
                .map_or(0, char::len_utf8);
        failure(
            ErrorKind::Syntax,
            self.pos..end,
            problem.message(),
            Evidence::JsonSyntax {
                problem,
                found: self.input[self.pos..].chars().next(),
            },
        )
    }
    fn at(&self) -> Option<u8> {
        self.input.as_bytes().get(self.pos).copied()
    }
    fn space(&mut self) {
        while matches!(self.at(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.pos += 1;
        }
    }
    fn take(&mut self, c: u8) -> bool {
        if self.at() == Some(c) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn value(&mut self, depth: usize) -> Result<Value, Error> {
        self.space();
        self.nodes += 1;
        self.charge(256)?;
        if self.nodes > MAX_NODES {
            return Err(budget(
                "nodes",
                MAX_NODES,
                Some(self.nodes),
                self.pos..self.pos,
            ));
        }
        let start = self.pos;
        Ok(match self.at() {
            Some(b'n') if self.input[self.pos..].starts_with("null") => {
                self.pos += 4;
                Value::Null
            }
            Some(b't') if self.input[self.pos..].starts_with("true") => {
                self.pos += 4;
                Value::Bool(true)
            }
            Some(b'f') if self.input[self.pos..].starts_with("false") => {
                self.pos += 5;
                Value::Bool(false)
            }
            Some(b'"') => Value::String(self.string()?),
            Some(b'-' | b'0'..=b'9') => Value::Number(self.number()?),
            Some(b'$') if self.template => {
                if !self.input[self.pos..].starts_with("${") {
                    return Err(self.error(JsonSyntax::HoleStart));
                }
                self.pos += 2;
                let name = self.pos;
                if !matches!(self.at(), Some(b'a'..=b'z' | b'A'..=b'Z' | b'_')) {
                    return Err(self.error(JsonSyntax::HoleName));
                }
                self.pos += 1;
                while matches!(
                    self.at(),
                    Some(b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_')
                ) {
                    self.pos += 1;
                }
                let end = self.pos;
                if !self.take(b'}') {
                    return Err(self.error(JsonSyntax::HoleName));
                }
                {
                    self.charge(end - name)?;
                    Value::Hole(owned(&self.input[name..end])?, start..self.pos)
                }
            }
            Some(b'[' | b'{') => {
                if depth >= MAX_DEPTH {
                    return Err(budget(
                        "nesting levels",
                        MAX_DEPTH,
                        Some(depth + 1),
                        start..start + 1,
                    ));
                }
                let object = self.take(b'{');
                if !object {
                    self.pos += 1;
                }
                self.space();
                let close = if object { b'}' } else { b']' };
                let mut array = Vec::new();
                let mut entries = Vec::new();
                let mut keys = HashMap::new();
                if !self.take(close) {
                    loop {
                        self.space();
                        if object {
                            let key_start = self.pos;
                            let key = self.string()?;
                            self.charge(key.len().saturating_mul(2) + 128)?;
                            keys.try_reserve(1).map_err(|_| limit())?;
                            if let Some(previous) = keys.insert(owned(&key)?, key_start..self.pos) {
                                return Err(failure(
                                    ErrorKind::DuplicateKey,
                                    key_start..self.pos,
                                    "duplicate decoded JSON object key",
                                    Evidence::DuplicateKey {
                                        key,
                                        previous: Some(previous),
                                    },
                                ));
                            }
                            self.space();
                            if !self.take(b':') {
                                return Err(self.error(JsonSyntax::ObjectColon));
                            }
                            let value = self.value(depth + 1)?;
                            push(&mut entries, (key, value))?;
                        } else {
                            let value = self.value(depth + 1)?;
                            push(&mut array, value)?;
                        }
                        self.space();
                        if self.take(close) {
                            break;
                        }
                        if !self.take(b',') {
                            return Err(self.error(JsonSyntax::Separator(close as char)));
                        }
                    }
                }
                if object {
                    Value::Object(entries)
                } else {
                    Value::Array(array)
                }
            }
            _ => return Err(self.error(JsonSyntax::Value)),
        })
    }
    fn string(&mut self) -> Result<String, Error> {
        if !self.take(b'"') {
            return Err(self.error(JsonSyntax::ObjectKey));
        }
        let mut out = String::new();
        loop {
            self.charge(8)?;
            match self.at() {
                Some(b'"') => {
                    self.pos += 1;
                    return Ok(out);
                }
                None => return Err(self.error(JsonSyntax::StringEnd)),
                Some(0..=31) => return Err(self.error(JsonSyntax::StringControl)),
                Some(b'$') if self.template => {
                    if self.input[self.pos..].starts_with("$$") {
                        self.pos += 2;
                        append(&mut out, "$")?;
                    } else if self.input[self.pos..].starts_with("${") {
                        return Err(self.error(JsonSyntax::QuotedHole));
                    } else {
                        self.pos += 1;
                        append(&mut out, "$")?;
                    }
                }
                Some(b'\\') => {
                    self.pos += 1;
                    let ch = match self.at() {
                        Some(b'"') => '"',
                        Some(b'\\') => '\\',
                        Some(b'/') => '/',
                        Some(b'b') => '\u{8}',
                        Some(b'f') => '\u{c}',
                        Some(b'n') => '\n',
                        Some(b'r') => '\r',
                        Some(b't') => '\t',
                        Some(b'u') => {
                            self.pos += 1;
                            let a = self.hex()?;
                            let scalar = if (0xd800..=0xdbff).contains(&a) {
                                if !self.input[self.pos..].starts_with("\\u") {
                                    return Err(self.error(JsonSyntax::LowSurrogate));
                                }
                                self.pos += 2;
                                let b = self.hex()?;
                                if !(0xdc00..=0xdfff).contains(&b) {
                                    return Err(self.error(JsonSyntax::InvalidLowSurrogate));
                                }
                                0x10000 + ((a - 0xd800) << 10) + (b - 0xdc00)
                            } else {
                                a
                            };
                            let ch = char::from_u32(scalar)
                                .ok_or_else(|| self.error(JsonSyntax::UnpairedSurrogate))?;
                            append(&mut out, ch.encode_utf8(&mut [0; 4]))?;
                            continue;
                        }
                        _ => return Err(self.error(JsonSyntax::Escape)),
                    };
                    self.pos += 1;
                    append(&mut out, ch.encode_utf8(&mut [0; 4]))?;
                }
                _ => {
                    let ch = self.input[self.pos..].chars().next().unwrap();
                    self.pos += ch.len_utf8();
                    append(&mut out, ch.encode_utf8(&mut [0; 4]))?;
                }
            }
        }
    }
    fn hex(&mut self) -> Result<u32, Error> {
        let mut n = 0;
        for _ in 0..4 {
            let d = self
                .at()
                .and_then(|b| (b as char).to_digit(16))
                .ok_or_else(|| self.error(JsonSyntax::HexDigits))?;
            n = n * 16 + d;
            self.pos += 1;
        }
        Ok(n)
    }
    fn digits(&mut self) {
        while matches!(self.at(), Some(b'0'..=b'9')) {
            self.pos += 1;
        }
    }
    fn number(&mut self) -> Result<BigRational, Error> {
        let start = self.pos;
        let negative = self.take(b'-');
        let integer = self.pos;
        if !self.take(b'0') {
            if !matches!(self.at(), Some(b'1'..=b'9')) {
                return Err(self.error(JsonSyntax::IntegerDigits));
            }
            self.digits();
        }
        let integer_end = self.pos;
        let mut fraction = 0;
        if self.take(b'.') {
            let mark = self.pos;
            self.digits();
            fraction = self.pos - mark;
            if fraction == 0 {
                return Err(self.error(JsonSyntax::FractionDigits));
            }
        }
        let mantissa_end = self.pos;
        let mut exponent = 0i32;
        if matches!(self.at(), Some(b'e' | b'E')) {
            self.pos += 1;
            let neg = self.take(b'-');
            if !neg {
                self.take(b'+');
            }
            let mark = self.pos;
            while let Some(b'0'..=b'9') = self.at() {
                exponent = exponent
                    .saturating_mul(10)
                    .saturating_add((self.at().unwrap() - b'0') as i32);
                self.pos += 1;
            }
            if self.pos == mark {
                return Err(self.error(JsonSyntax::ExponentDigits));
            }
            if exponent > MAX_EXPONENT as i32 {
                return Err(budget(
                    "exponent magnitude",
                    MAX_EXPONENT,
                    self.input[mark..self.pos].parse().ok(),
                    start..self.pos,
                ));
            }
            if neg {
                exponent = -exponent;
            }
        }
        if self.pos - start > MAX_NUMBER {
            return Err(budget(
                "numeric spelling bytes",
                MAX_NUMBER,
                Some(self.pos - start),
                start..self.pos,
            ));
        }
        self.charge(
            (self.pos - start + exponent.unsigned_abs() as usize + fraction).saturating_mul(16)
                + 512,
        )?;
        let mut digits = String::new();
        append(&mut digits, &self.input[integer..integer_end])?;
        if fraction > 0 {
            append(&mut digits, &self.input[integer_end + 1..mantissa_end])?;
        }
        let mut n = BigInt::parse_bytes(digits.as_bytes(), 10).unwrap();
        if negative {
            n = -n;
        }
        let scale = fraction as i32 - exponent;
        Ok(if scale >= 0 {
            BigRational::new(n, BigInt::from(10).pow(scale as u32))
        } else {
            BigRational::from_integer(n * BigInt::from(10).pow((-scale) as u32))
        })
    }
}
/// Returns an exact compact decimal; denominator factorization is bounded before expansion.
pub fn number(value: &BigRational) -> Result<String, Error> {
    if value.numer().bits() > 65536 || value.denom().bits() > 65536 {
        return Err(budget(
            "number bits",
            65536,
            usize::try_from(value.numer().bits().max(value.denom().bits())).ok(),
            0..0,
        ));
    }
    if value.denom() <= &BigInt::zero() {
        return Err(failure(
            ErrorKind::UnsupportedValue,
            0..0,
            "JSON number denominator must be positive",
            Evidence::Number {
                requirement: "a positive denominator",
            },
        ));
    }
    let value = value.reduced();
    if value.is_zero() {
        return Ok("0".into());
    }
    let mut d = value.denom().clone();
    let mut twos = 0u32;
    let mut fives = 0u32;
    while (&d % 2u8).is_zero() {
        twos += 1;
        d /= 2u8;
    }
    while (&d % 5u8).is_zero() {
        fives += 1;
        d /= 5u8;
    }
    if !d.is_one() {
        return Err(failure(
            ErrorKind::NonTerminatingNumber,
            0..0,
            "number has no finite decimal expansion",
            Evidence::Number {
                requirement: "a finite decimal expansion",
            },
        ));
    }
    let scale = twos.max(fives);
    if scale as usize > MAX_NUMBER + MAX_EXPONENT {
        return Err(budget(
            "decimal expansion places",
            MAX_NUMBER + MAX_EXPONENT,
            Some(scale as usize),
            0..0,
        ));
    }
    let n = value.numer().abs()
        * BigInt::from(2).pow(scale - twos)
        * BigInt::from(5).pow(scale - fives);
    let digits = n.to_str_radix(10);
    let scale = scale as usize;
    let mut out = String::new();
    if value.is_negative() {
        append(&mut out, "-")?;
    }
    if scale == 0 {
        append(&mut out, &digits)?;
    } else if digits.len() > scale {
        append(&mut out, &digits[..digits.len() - scale])?;
        append(&mut out, ".")?;
        append(&mut out, &digits[digits.len() - scale..])?;
    } else {
        append(&mut out, "0.")?;
        for _ in 0..scale - digits.len() {
            append(&mut out, "0")?;
        }
        append(&mut out, &digits)?;
    }
    if scale > 0 {
        while out.ends_with('0') {
            out.pop();
        }
        if out.ends_with('.') {
            out.pop();
        }
    }
    if out.len() > MAX_NUMBER {
        let raw = out.trim_start_matches('-');
        let point = raw.find('.').unwrap_or(raw.len());
        let digits = raw.replace('.', "");
        let first = digits.find(|c| c != '0').ok_or_else(limit)?;
        let significant = digits[first..].trim_end_matches('0');
        let position = point as i32 - first as i32;
        let exponent = (position - 1).clamp(-(MAX_EXPONENT as i32), MAX_EXPONENT as i32);
        let decimal = position - exponent;
        let mut compact = String::new();
        if value.is_negative() {
            append(&mut compact, "-")?;
        }
        if decimal <= 0 {
            append(&mut compact, "0.")?;
            for _ in 0..-decimal {
                append(&mut compact, "0")?;
            }
            append(&mut compact, significant)?;
        } else if decimal as usize >= significant.len() {
            append(&mut compact, significant)?;
            for _ in significant.len()..decimal as usize {
                append(&mut compact, "0")?;
            }
        } else {
            append(&mut compact, &significant[..decimal as usize])?;
            append(&mut compact, ".")?;
            append(&mut compact, &significant[decimal as usize..])?;
        }
        append(&mut compact, "e")?;
        append(&mut compact, &exponent.to_string())?;
        if compact.len() > MAX_NUMBER {
            return Err(budget(
                "numeric spelling bytes",
                MAX_NUMBER,
                Some(compact.len()),
                0..0,
            ));
        }
        return Ok(compact);
    }
    Ok(out)
}
/// Exact output byte count, checked before allocation; ordering does not change length.
pub fn rendered_len(value: &Value) -> Result<usize, Error> {
    fn string_len(s: &str) -> usize {
        2 + s
            .chars()
            .map(|c| match c {
                '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
                c if (c as u32) < 32 => 6,
                c => c.len_utf8(),
            })
            .sum::<usize>()
    }
    fn go(v: &Value, depth: usize, nodes: &mut usize) -> Result<usize, Error> {
        *nodes += 1;
        if *nodes > MAX_NODES {
            return Err(budget("nodes", MAX_NODES, Some(*nodes), 0..0));
        }
        let len = match v {
            Value::Null => 4,
            Value::Bool(b) => {
                if *b {
                    4
                } else {
                    5
                }
            }
            Value::String(s) => string_len(s),
            Value::Number(n) => number(n)?.len(),
            Value::Array(values) => {
                if depth >= MAX_DEPTH {
                    return Err(budget("nesting levels", MAX_DEPTH, Some(depth + 1), 0..0));
                }
                if values.len() > MAX_NODES {
                    return Err(budget("nodes", MAX_NODES, Some(values.len()), 0..0));
                }
                let mut size = 2 + values.len().saturating_sub(1);
                for v in values {
                    size += go(v, depth + 1, nodes)?;
                    if size > MAX_OUTPUT {
                        return Err(budget("output bytes", MAX_OUTPUT, Some(size), 0..0));
                    }
                }
                size
            }
            Value::Object(values) => {
                if depth >= MAX_DEPTH {
                    return Err(budget("nesting levels", MAX_DEPTH, Some(depth + 1), 0..0));
                }
                if values.len() > MAX_NODES {
                    return Err(budget("nodes", MAX_NODES, Some(values.len()), 0..0));
                }
                let mut size = 2 + values.len().saturating_sub(1);
                for (k, v) in values {
                    size += string_len(k) + 1 + go(v, depth + 1, nodes)?;
                    if size > MAX_OUTPUT {
                        return Err(budget("output bytes", MAX_OUTPUT, Some(size), 0..0));
                    }
                }
                size
            }
            Value::Hole(..) => {
                return Err(failure(
                    ErrorKind::UnsupportedValue,
                    0..0,
                    "unresolved JSON template hole",
                    Evidence::Value {
                        requirement: "every insertion must be supplied before serialization",
                    },
                ));
            }
        };
        if len > MAX_OUTPUT {
            return Err(budget("output bytes", MAX_OUTPUT, Some(len), 0..0));
        }
        Ok(len)
    }
    go(value, 0, &mut 0)
}
pub fn quote(text: &str, out: &mut String) -> Result<(), Error> {
    append(out, "\"")?;
    for ch in text.chars() {
        match ch {
            '"' => append(out, "\\\"")?,
            '\\' => append(out, "\\\\")?,
            '\n' => append(out, "\\n")?,
            '\r' => append(out, "\\r")?,
            '\t' => append(out, "\\t")?,
            '\u{8}' => append(out, "\\b")?,
            '\u{c}' => append(out, "\\f")?,
            ch if (ch as u32) < 32 => {
                let n = ch as usize;
                let hex = b"0123456789abcdef";
                let b = [b'\\', b'u', b'0', b'0', hex[n / 16], hex[n % 16]];
                append(out, std::str::from_utf8(&b).unwrap())?;
            }
            ch => append(out, ch.encode_utf8(&mut [0; 4]))?,
        }
    }
    append(out, "\"")
}
pub fn render(value: &Value, canonical: bool) -> Result<String, Error> {
    fn go(
        v: &Value,
        c: bool,
        out: &mut String,
        depth: usize,
        nodes: &mut usize,
    ) -> Result<(), Error> {
        *nodes += 1;
        if *nodes > MAX_NODES {
            return Err(budget("nodes", MAX_NODES, Some(*nodes), 0..0));
        }
        match v {
            Value::Null => append(out, "null")?,
            Value::Bool(b) => append(out, if *b { "true" } else { "false" })?,
            Value::Number(n) => append(out, &number(n)?)?,
            Value::String(s) => quote(s, out)?,
            Value::Array(values) => {
                if depth >= MAX_DEPTH {
                    return Err(budget("nesting levels", MAX_DEPTH, Some(depth + 1), 0..0));
                }
                append(out, "[")?;
                for (i, v) in values.iter().enumerate() {
                    if i > 0 {
                        append(out, ",")?;
                    }
                    go(v, c, out, depth + 1, nodes)?;
                }
                append(out, "]")?;
            }
            Value::Object(entries) => {
                if depth >= MAX_DEPTH {
                    return Err(budget("nesting levels", MAX_DEPTH, Some(depth + 1), 0..0));
                }
                if entries.len() > MAX_NODES {
                    return Err(budget("nodes", MAX_NODES, Some(entries.len()), 0..0));
                }
                let mut sorted = Vec::new();
                sorted
                    .try_reserve_exact(entries.len())
                    .map_err(|_| limit())?;
                sorted.extend(entries.iter());
                if c {
                    sorted.sort_unstable_by(|a, b| a.0.cmp(&b.0));
                }
                append(out, "{")?;
                for (i, (k, v)) in sorted.into_iter().enumerate() {
                    if i > 0 {
                        append(out, ",")?;
                    }
                    quote(k, out)?;
                    append(out, ":")?;
                    go(v, c, out, depth + 1, nodes)?;
                }
                append(out, "}")?;
            }
            Value::Hole(..) => {
                return Err(failure(
                    ErrorKind::UnsupportedValue,
                    0..0,
                    "unresolved JSON template hole",
                    Evidence::Value {
                        requirement: "every insertion must be supplied before serialization",
                    },
                ));
            }
        }
        Ok(())
    }
    let length = rendered_len(value)?;
    let mut out = String::new();
    out.try_reserve_exact(length).map_err(|_| limit())?;
    go(value, canonical, &mut out, 0, &mut 0)?;
    Ok(out)
}
pub fn holes(value: &Value) -> Vec<(&str, Range<usize>)> {
    fn go<'a>(v: &'a Value, out: &mut Vec<(&'a str, Range<usize>)>) {
        match v {
            Value::Hole(n, r) => out.push((n, r.clone())),
            Value::Array(v) => {
                for v in v {
                    go(v, out)
                }
            }
            Value::Object(v) => {
                for (_, v) in v {
                    go(v, out)
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    go(value, &mut out);
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_and_canonical() {
        let v = parse(
            r#"{"z":-0.0,"a": [123456789012345678901234567890, 1.2300e-3],"😺":"\ud83d\ude3a"}"#,
            false,
        )
        .unwrap();
        assert_eq!(
            render(&v, true).unwrap(),
            r#"{"a":[123456789012345678901234567890,0.00123],"z":0,"😺":"😺"}"#
        );
        assert_eq!(parse(&render(&v, false).unwrap(), false).unwrap(), v);
    }
    #[test]
    fn strict_invalid() {
        for s in [
            "",
            "01",
            "+1",
            "1.",
            "1e",
            "NaN",
            "[1,]",
            "{\"x\":1,}",
            "null true",
            "/*x*/null",
            "\"\n\"",
            r#""\ud800""#,
            r#""\udc00""#,
            r#""\x00""#,
            "[}",
        ] {
            assert!(parse(s, false).is_err(), "{s}");
        }
        assert_eq!(
            parse(r#"{"x":0,"\u0078":1}"#, false).unwrap_err().kind,
            ErrorKind::DuplicateKey
        );
        assert!(parse_bytes(&[0xff], false).is_err());
    }
    #[test]
    fn templates_and_external_dollars() {
        let v = parse(r#"[${x},"$${x}","$$"]"#, true).unwrap();
        assert_eq!(holes(&v), vec![("x", 1..5)]);
        for s in [r#""${x}""#, r#"{"${x}":0}"#, "${x + 1}", "${a.b}", "${}"] {
            assert!(parse(s, true).is_err(), "{s}");
        }
        assert_eq!(
            render(&parse(r#""${x} $$""#, false).unwrap(), false).unwrap(),
            r#""${x} $$""#
        );
    }
    #[test]
    fn bounds() {
        for s in [
            format!("{}0{}", "[".repeat(129), "]".repeat(129)),
            "1e4097".into(),
            "1".repeat(4097),
            format!("[{}0]", "0,".repeat(MAX_NODES)),
        ] {
            assert_eq!(parse(&s, false).unwrap_err().kind, ErrorKind::Limit);
        }
        assert!(parse(&format!("{}0{}", "[".repeat(128), "]".repeat(128)), false).is_ok());
        assert_eq!(
            number(&BigRational::new(1.into(), 3.into()))
                .unwrap_err()
                .kind,
            ErrorKind::NonTerminatingNumber
        );
        assert_eq!(
            render(&Value::String("x".repeat(MAX_OUTPUT)), false)
                .unwrap_err()
                .kind,
            ErrorKind::Limit
        );
    }
}
