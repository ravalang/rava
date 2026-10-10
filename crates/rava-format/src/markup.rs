//! Bounded structural markup and URL validation shared by compiler and runtime.
use crate::{MAX_DEPTH, MAX_INPUT, MAX_NODES, MAX_OUTPUT, Value};
use std::ops::Range;
mod evidence;
pub use evidence::{Evidence, UrlProblem};
pub mod html;
pub mod markdown;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Issue {
    MalformedSyntax,
    UnsupportedContent,
    UnsafeUrl,
    Limit,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub issue: Issue,
    pub range: Range<usize>,
    pub message: &'static str,
    pub evidence: Evidence,
}
pub type Result<T> = std::result::Result<T, Error>;
pub fn syntax(expected: impl Into<String>, found: Option<String>) -> Error {
    Error {
        issue: Issue::MalformedSyntax,
        range: 0..0,
        message: "malformed markup structure",
        evidence: Evidence::Syntax {
            expected: vec![expected.into()],
            found,
            opener: None,
        },
    }
}
pub fn profile(
    construct: impl Into<String>,
    context: impl Into<String>,
    allowed: Vec<String>,
) -> Error {
    Error {
        issue: Issue::UnsupportedContent,
        range: 0..0,
        message: "content outside the safe markup profile",
        evidence: Evidence::Profile {
            construct: construct.into(),
            context: context.into(),
            allowed,
        },
    }
}
pub fn data_error(expected: &'static str) -> Error {
    Error {
        issue: Issue::MalformedSyntax,
        range: 0..0,
        message: "malformed markup structure",
        evidence: Evidence::Data { expected },
    }
}
pub fn limit() -> Error {
    budget("allocation", None, None)
}
pub fn budget(resource: &'static str, maximum: Option<usize>, observed: Option<usize>) -> Error {
    Error {
        issue: Issue::Limit,
        range: 0..0,
        message: "markup resource budget exceeded",
        evidence: Evidence::Budget {
            resource,
            maximum,
            observed,
        },
    }
}
pub fn unsafe_url(
    problem: UrlProblem,
    prefix: Option<&str>,
    maximum: Option<usize>,
    observed: Option<usize>,
) -> Error {
    Error {
        issue: Issue::UnsafeUrl,
        range: 0..0,
        message: "URL outside the approved namespace",
        evidence: Evidence::Url {
            problem,
            prefix: prefix.map(str::to_owned),
            maximum,
            observed,
        },
    }
}
impl Error {
    pub fn at(mut self, range: Range<usize>) -> Self {
        self.range = range;
        self
    }
    pub fn shifted(mut self, offset: usize) -> Self {
        self.range = self.range.start + offset..self.range.end + offset;
        if let Evidence::Syntax {
            opener: Some(opener),
            ..
        }
        | Evidence::ClosingTag {
            opener: Some(opener),
            ..
        } = &mut self.evidence
        {
            *opener = opener.start + offset..opener.end + offset;
        }
        self
    }
    pub fn opened(mut self, range: Range<usize>) -> Self {
        if let Evidence::Syntax { opener, .. } = &mut self.evidence {
            *opener = Some(range);
        }
        self
    }
}
pub fn s(v: impl Into<String>) -> Value {
    Value::String(v.into())
}
pub fn a(v: Vec<Value>) -> Value {
    Value::Array(v)
}
pub fn array(v: &Value) -> Result<&[Value]> {
    if let Value::Array(v) = v {
        Ok(v)
    } else {
        Err(data_error("an array of markup fields"))
    }
}
pub fn string(v: &Value) -> Result<&str> {
    if let Value::String(v) = v {
        Ok(v)
    } else {
        Err(data_error("a text field"))
    }
}
pub fn append(out: &mut String, value: &str) -> Result<()> {
    if out.len().saturating_add(value.len()) > MAX_OUTPUT {
        return Err(budget(
            "output bytes",
            Some(MAX_OUTPUT),
            Some(out.len().saturating_add(value.len())),
        ));
    }
    out.try_reserve(value.len()).map_err(|_| limit())?;
    out.push_str(value);
    Ok(())
}
#[derive(Default)]
pub struct Budget {
    nodes: usize,
    bytes: usize,
}
impl Budget {
    pub fn node(&mut self, depth: usize) -> Result<()> {
        self.nodes += 1;
        if depth > MAX_DEPTH {
            Err(budget("nesting depth", Some(MAX_DEPTH), Some(depth)))
        } else if self.nodes > MAX_NODES {
            Err(budget("nodes", Some(MAX_NODES), Some(self.nodes)))
        } else {
            Ok(())
        }
    }
    pub fn text(&mut self, value: &str) -> Result<()> {
        self.bytes = self.bytes.saturating_add(value.len());
        if self.bytes > MAX_INPUT {
            Err(budget("text bytes", Some(MAX_INPUT), Some(self.bytes)))
        } else {
            Ok(())
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Url {
    pub text: String,
    pub prefix: String,
}
fn decoded(value: &str) -> Result<Vec<u8>> {
    let bytes = value.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let error = || {
                unsafe_url(UrlProblem::PercentEscape, None, None, None)
                    .at(i..(i + 3).min(bytes.len()))
            };
            if i + 2 >= bytes.len() {
                return Err(error());
            }
            let h = |b: u8| (b as char).to_digit(16).map(|x| x as u8).ok_or_else(error);
            out.push(h(bytes[i + 1])? * 16 + h(bytes[i + 2])?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Ok(out)
}
pub fn namespace(prefix: &str) -> Result<()> {
    if prefix.is_empty()
        || prefix.len() > 4096
        || !prefix.starts_with('/')
        || !prefix.ends_with('/')
        || prefix.contains(['?', '#', '%', '\\'])
        || prefix.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(unsafe_url(
            UrlProblem::NamespaceShape,
            Some(prefix),
            Some(4096),
            Some(prefix.len()),
        ));
    }
    relative(prefix, "/")
}
fn relative(value: &str, prefix: &str) -> Result<()> {
    if !value.starts_with('/') || value.starts_with("//") || !value.starts_with(prefix) {
        return Err(unsafe_url(
            UrlProblem::OutsideNamespace,
            Some(prefix),
            None,
            None,
        ));
    }
    let path = value.split(['?', '#']).next().unwrap_or("");
    let bytes = decoded(path)?;
    std::str::from_utf8(&bytes)
        .map_err(|_| unsafe_url(UrlProblem::Encoding, Some(prefix), None, None))?;
    let mut i = 0;
    while i < path.len() {
        if path.as_bytes()[i] == b'%' {
            let b = decoded(&path[i..i + 3])?[0];
            if matches!(b, b'/' | b'\\' | b'%' | b'?' | b'#') || b.is_ascii_control() {
                return Err(
                    unsafe_url(UrlProblem::EncodedSeparator, Some(prefix), None, None).at(i..i + 3),
                );
            }
            i += 3;
        } else {
            i += 1;
        }
    }
    if bytes.split(|b| *b == b'/').any(|p| p == b"." || p == b"..") {
        return Err(unsafe_url(UrlProblem::DotSegment, Some(prefix), None, None));
    }
    Ok(())
}
pub fn url(value: &str, prefix: Option<&str>, maximum: usize) -> Result<Url> {
    let maximum = maximum.min(4096);
    if value.is_empty() {
        return Err(unsafe_url(UrlProblem::Empty, prefix, None, None));
    }
    if value.len() > maximum {
        return Err(unsafe_url(
            UrlProblem::Length,
            prefix,
            Some(maximum),
            Some(value.len()),
        ));
    }
    if value
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return Err(unsafe_url(UrlProblem::Characters, prefix, None, None));
    }
    let decoded = decoded(value)?;
    if decoded.iter().any(|b| b.is_ascii_control() || *b == b'\\') {
        return Err(unsafe_url(UrlProblem::Characters, prefix, None, None));
    }
    if value.starts_with('/') {
        let prefix =
            prefix.ok_or_else(|| unsafe_url(UrlProblem::NamespaceRequired, None, None, None))?;
        namespace(prefix)?;
        relative(value, prefix)?;
        return Ok(Url {
            text: value.into(),
            prefix: prefix.into(),
        });
    }
    if !value
        .get(..8)
        .is_some_and(|s| s.eq_ignore_ascii_case("https://"))
    {
        return Err(unsafe_url(UrlProblem::HttpsRequired, prefix, None, None));
    }
    let u = url::Url::parse(value)
        .map_err(|_| unsafe_url(UrlProblem::Authority, prefix, None, None))?;
    let authority = value[8..].split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || u.scheme() != "https" || u.host_str().is_none() {
        return Err(unsafe_url(UrlProblem::Authority, prefix, None, None));
    }
    if !u.username().is_empty() || u.password().is_some() || authority.contains('@') {
        return Err(unsafe_url(UrlProblem::Credentials, prefix, None, None));
    }
    let text = u.to_string();
    if text.len() > maximum {
        return Err(unsafe_url(
            UrlProblem::Length,
            prefix,
            Some(maximum),
            Some(text.len()),
        ));
    }
    Ok(Url {
        text,
        prefix: String::new(),
    })
}
impl Url {
    pub fn data(&self) -> Value {
        a(vec![s("url"), s(&self.text), s(&self.prefix)])
    }
    pub fn from_data(v: &Value) -> Result<Self> {
        let v = array(v)?;
        if v.len() != 3 || string(&v[0])? != "url" {
            return Err(data_error(
                "a canonical URL record containing tag, text and namespace",
            ));
        }
        let prefix = string(&v[2])?;
        let u = url(string(&v[1])?, (!prefix.is_empty()).then_some(prefix), 4096)?;
        if u.text != string(&v[1])? {
            return Err(data_error(
                "a canonical URL record containing tag, text and namespace",
            ));
        }
        Ok(u)
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hole {
    pub name: String,
    pub range: Range<usize>,
}
pub fn hole(source: &str, start: usize) -> Result<Hole> {
    let expected = "${identifier} with one binding name";
    if !source.get(start..).is_some_and(|s| s.starts_with("${")) {
        return Err(syntax(expected, None).at(start..start));
    }
    let end = source[start..]
        .find('}')
        .map(|n| n + start + 1)
        .ok_or_else(|| {
            syntax("`}` after the insertion name", None)
                .at(source.len()..source.len())
                .opened(start..start + 2)
        })?;
    let name = &source[start + 2..end - 1];
    if name.is_empty()
        || !name.bytes().enumerate().all(|(i, c)| {
            c == b'_'
                || c.is_ascii_lowercase()
                || i > 0 && (c.is_ascii_digit() || c.is_ascii_uppercase())
        })
    {
        return Err(syntax(expected, Some(name.into())).at(start..end));
    }
    Ok(Hole {
        name: name.into(),
        range: start..end,
    })
}
