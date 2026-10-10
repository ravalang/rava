//! Format failures retain grammar and resource facts before crossing tool boundaries.
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JsonSyntax {
    Encoding,
    TrailingInput,
    HoleStart,
    HoleName,
    ObjectColon,
    Separator(char),
    Value,
    ObjectKey,
    StringEnd,
    StringControl,
    QuotedHole,
    LowSurrogate,
    InvalidLowSurrogate,
    UnpairedSurrogate,
    Escape,
    HexDigits,
    IntegerDigits,
    FractionDigits,
    ExponentDigits,
}
impl JsonSyntax {
    pub fn expected(self) -> &'static [&'static str] {
        match self {
            Self::Encoding => &["UTF-8 text"],
            Self::TrailingInput => &["end of the JSON document"],
            Self::HoleStart => &["${identifier}"],
            Self::HoleName => &["one binding name followed by `}`"],
            Self::ObjectColon => &[":"],
            Self::Separator('}') => &[",", "}"],
            Self::Separator(_) => &[",", "]"],
            Self::Value => &[
                "null",
                "true or false",
                "a number",
                "a quoted string",
                "an array",
                "an object",
            ],
            Self::ObjectKey => &["a quoted object key"],
            Self::StringEnd => &["a closing double quote"],
            Self::StringControl => &["an escaped control character"],
            Self::QuotedHole => &["interpolation in a complete value position"],
            Self::LowSurrogate | Self::InvalidLowSurrogate => {
                &["a low surrogate from DC00 through DFFF"]
            }
            Self::UnpairedSurrogate => &["a Unicode scalar or a paired surrogate escape"],
            Self::Escape => &["an escaped quote, backslash, slash, b, f, n, r, t, or uXXXX"],
            Self::HexDigits => &["four hexadecimal digits"],
            Self::IntegerDigits | Self::FractionDigits | Self::ExponentDigits => {
                &["decimal digits"]
            }
        }
    }
    pub fn message(self) -> &'static str {
        match self {
            Self::Encoding => "JSON requires UTF-8",
            Self::TrailingInput => "unexpected trailing JSON input",
            Self::HoleStart => "expected ${identifier} in JSON value position",
            Self::HoleName => "JSON hole requires a single identifier",
            Self::ObjectColon => "JSON object key requires colon",
            Self::Separator(_) => "expected JSON comma or closing delimiter",
            Self::Value => "expected a JSON value",
            Self::ObjectKey => "JSON object key requires a quoted string",
            Self::StringEnd => "unterminated JSON string",
            Self::StringControl => "unescaped control in JSON string",
            Self::QuotedHole => "JSON holes cannot occur in quoted strings or keys",
            Self::LowSurrogate => "high surrogate requires low surrogate",
            Self::InvalidLowSurrogate => "invalid low surrogate",
            Self::UnpairedSurrogate => "unpaired JSON surrogate",
            Self::Escape => "invalid JSON string escape",
            Self::HexDigits => "JSON Unicode escape requires four hex digits",
            Self::IntegerDigits => "JSON number requires integer digits",
            Self::FractionDigits => "JSON fraction requires digits",
            Self::ExponentDigits => "JSON exponent requires digits",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Evidence {
    JsonSyntax {
        problem: JsonSyntax,
        found: Option<char>,
    },
    DuplicateKey {
        key: String,
        previous: Option<Range<usize>>,
    },
    Budget {
        resource: &'static str,
        maximum: Option<usize>,
        observed: Option<usize>,
    },
    Number {
        requirement: &'static str,
    },
    Value {
        requirement: &'static str,
    },
}
