//! Evidence captured where markup validation rejects a construct.
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Evidence {
    ClosingTag {
        expected: Option<String>,
        found: Option<String>,
        opener: Option<Range<usize>>,
    },
    Syntax {
        expected: Vec<String>,
        found: Option<String>,
        opener: Option<Range<usize>>,
    },
    Profile {
        construct: String,
        context: String,
        allowed: Vec<String>,
    },
    DuplicateAttribute {
        name: String,
        previous: Range<usize>,
    },
    Url {
        problem: UrlProblem,
        prefix: Option<String>,
        maximum: Option<usize>,
        observed: Option<usize>,
    },
    Budget {
        resource: &'static str,
        maximum: Option<usize>,
        observed: Option<usize>,
    },
    Data {
        expected: &'static str,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UrlProblem {
    Empty,
    Length,
    Characters,
    PercentEscape,
    Encoding,
    EncodedSeparator,
    DotSegment,
    NamespaceShape,
    NamespaceRequired,
    OutsideNamespace,
    HttpsRequired,
    Authority,
    Credentials,
}
impl UrlProblem {
    pub fn requirement(self) -> &'static str {
        match self {
            Self::Empty => "a non-empty URL",
            Self::Length => "a URL within the configured byte limit",
            Self::Characters => "a URL without whitespace, control characters or backslashes",
            Self::PercentEscape => "two hexadecimal digits after every percent sign",
            Self::Encoding => "UTF-8 after percent decoding",
            Self::EncodedSeparator => {
                "path separators written directly, without encoded separators or percent signs"
            }
            Self::DotSegment => "a path without `.` or `..` segments",
            Self::NamespaceShape => {
                "a namespace starting and ending with `/`, without query, fragment or escape characters"
            }
            Self::NamespaceRequired => "an approved namespace for a relative URL",
            Self::OutsideNamespace => "a relative path inside the approved namespace",
            Self::HttpsRequired => "an absolute HTTPS URL or an approved relative URL",
            Self::Authority => "an HTTPS URL with a valid host",
            Self::Credentials => "an HTTPS URL without embedded credentials",
        }
    }
}
