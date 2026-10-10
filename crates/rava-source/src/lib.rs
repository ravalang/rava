//! Immutable source snapshots and original-byte locations for Rava.
//!
//! A store retains each revision for the compilation session. Positions use
//! one-based lines and columns; spans use half-open UTF-8 byte ranges.
//!
//! ```
//! use rava_source::{SourceLimit, SourceStore};
//! let mut sources = SourceStore::default();
//! let file = sources.add("main.rava", b"return 42\n", SourceLimit::default())?;
//! let number = file.span(7..9)?;
//! assert_eq!(sources.slice(number)?, "42");
//! # Ok::<(), rava_source::SourceError>(())
//! ```

use std::collections::BTreeMap;
use std::fmt;
use std::io::{self, Read};
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
pub mod canonical;
pub mod configuration;
pub mod diagnostic;
pub mod environment;
pub mod evidence;
pub mod extensions;
pub mod identity;
pub mod json_input;
pub mod native;
pub mod package_identity;
pub mod security;

static NEXT_FILE: AtomicU64 = AtomicU64::new(1);

/// A process-unique logical file identity, allocated by a source store.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct FileId(u64);
impl FileId {
    pub fn number(self) -> u64 {
        self.0
    }
}

/// The revision of a particular file, starting at zero.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct RevisionId(u64);

impl RevisionId {
    pub fn number(self) -> u64 {
        self.0
    }
}

/// A validated byte range in a specific source revision.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Span {
    file: FileId,
    revision: RevisionId,
    start: usize,
    end: usize,
}

impl Span {
    pub fn file(self) -> FileId {
        self.file
    }

    pub fn revision(self) -> RevisionId {
        self.revision
    }

    pub fn range(self) -> Range<usize> {
        self.start..self.end
    }

    pub fn start_anchor(self) -> Self {
        Self {
            end: self.start,
            ..self
        }
    }

    pub fn end_anchor(self) -> Self {
        Self {
            start: self.end,
            ..self
        }
    }
}

/// A source-owned immutable fragment with validated original-byte subdivisions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceFragment {
    span: Span,
    text: Arc<str>,
}
impl SourceFragment {
    pub fn span(&self) -> Span {
        self.span
    }
    pub fn text(&self) -> &str {
        &self.text[self.span.range()]
    }
    pub fn subspan(&self, range: Range<usize>) -> Result<Span, SourceError> {
        let text = self.text();
        if range.start > range.end || range.end > text.len() {
            return Err(SourceError::InvalidRange {
                start: range.start,
                end: range.end,
                source_len: text.len(),
            });
        }
        for offset in [range.start, range.end] {
            if !text.is_char_boundary(offset) {
                return Err(SourceError::MidCodepoint { offset });
            }
        }
        Ok(Span {
            start: self.span.start + range.start,
            end: self.span.start + range.end,
            ..self.span
        })
    }
}
/// Maximum number of original source bytes accepted by a loader.
#[derive(Clone, Copy, Debug)]
pub struct SourceLimit {
    pub max_bytes: usize,
}

impl Default for SourceLimit {
    fn default() -> Self {
        Self {
            max_bytes: 16 * 1024 * 1024,
        }
    }
}

#[derive(Debug)]
pub enum SourceError {
    TooLarge {
        limit: usize,
        observed: usize,
    },
    InvalidUtf8 {
        offset: usize,
        length: Option<usize>,
    },
    InvalidRange {
        start: usize,
        end: usize,
        source_len: usize,
    },
    MidCodepoint {
        offset: usize,
    },
    InvalidUtf16Position {
        line: usize,
        column: usize,
    },
    UnknownFile,
    UnknownRevision,
    WrongSnapshot,
    IdentityExhausted,
    RevisionExhausted,
    InvalidLimit,
    Io(io::Error),
}

impl fmt::Display for SourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge { limit, observed } => {
                write!(f, "source exceeds {limit} bytes (read {observed} bytes)")
            }
            Self::InvalidUtf8 { offset, .. } => write!(f, "invalid UTF-8 at byte {offset}"),
            Self::InvalidRange {
                start,
                end,
                source_len,
            } => write!(
                f,
                "byte range {start}..{end} is outside a {source_len}-byte source"
            ),
            Self::MidCodepoint { offset } => {
                write!(f, "byte {offset} lies inside a UTF-8 character")
            }
            Self::InvalidUtf16Position { line, column } => {
                write!(f, "invalid UTF-16 position {line}:{column}")
            }
            Self::UnknownFile => f.write_str("file identity is absent from this source store"),
            Self::UnknownRevision => {
                f.write_str("source revision is absent from this source store")
            }
            Self::WrongSnapshot => f.write_str("span belongs to another source revision"),
            Self::IdentityExhausted => f.write_str("source file identities exhausted"),
            Self::RevisionExhausted => f.write_str("source revision identities exhausted"),
            Self::InvalidLimit => {
                f.write_str("source limit must leave room for one overflow-detection byte")
            }
            Self::Io(error) => write!(f, "source read failed: {error}"),
        }
    }
}

impl SourceError {
    /// Preserve a failed read's byte-domain information even when no valid UTF-8
    /// snapshot can be created. Adapters use this object without parsing prose.
    pub fn diagnostic(&self, name: &str) -> Diagnostic {
        use diagnostic::{Explanation, FactValue, Reason};
        let (reason, code, message) = match self {
            Self::TooLarge { limit, observed } => (
                Reason::SourceLimit,
                "E_LIMIT",
                format!(
                    "`{name}` exceeds the source-size limit of {limit} bytes; {observed} bytes were read."
                ),
            ),
            Self::InvalidUtf8 { offset, .. } => (
                Reason::SourceEncoding,
                "E_ENCODING",
                format!("`{name}` contains invalid UTF-8 at byte {offset}."),
            ),
            Self::Io(_) => (
                Reason::SourceRead,
                "E_IO",
                format!("Rava could not read `{name}`."),
            ),
            _ => (
                Reason::SourceLocation,
                "E_IO",
                format!("Rava could not resolve a source location in `{name}`."),
            ),
        };
        let mut e = Explanation::new(reason);
        let (offset, length) = match self {
            Self::InvalidUtf8 { offset, length } => (Some(*offset), *length),
            Self::InvalidRange { start, end, .. } => (Some(*start), end.checked_sub(*start)),
            Self::MidCodepoint { offset } => (Some(*offset), Some(0)),
            Self::TooLarge { observed, .. } => (None, Some(*observed)),
            _ => (None, None),
        };
        e.fact(
            FactValue::Source {
                name: name.into(),
                byte_offset: offset,
                byte_length: length,
            },
            None,
        );
        let mut d = Diagnostic::error(code, message);
        d.rule = Some("R007");
        match self {
            Self::TooLarge { limit, observed } => {
                e.fact(FactValue::Operation("reading source".into()), None);
                e.fact(
                    FactValue::Budget {
                        name: "source bytes".into(),
                        maximum: Some(*limit as u64),
                        observed: Some(*observed as u64),
                    },
                    None,
                );
                d.notes
                    .push("Split the source into modules that fit within this limit.".into());
            }
            Self::Io(error) => {
                let detail = error.to_string();
                e.fact(
                    FactValue::External {
                        operation: "read source".into(),
                        detail: detail.clone(),
                    },
                    None,
                );
                d.notes.push(detail);
            }
            Self::InvalidUtf8 { .. } => {
                e.fact(
                    FactValue::Requirement {
                        rule: "R007".into(),
                        detail: "Source files must use UTF-8 encoding.".into(),
                    },
                    None,
                );
                d.notes.push("Save the source as UTF-8. The byte offset identifies the first invalid sequence.".into());
            }
            _ => {
                let detail = self.to_string();
                e.fact(
                    FactValue::Requirement {
                        rule: "R007".into(),
                        detail: detail.clone(),
                    },
                    None,
                );
                d.notes.push(detail);
            }
        }
        d.explained(e)
    }
}

impl std::error::Error for SourceError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for SourceError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// One-based position in the original file. UTF-16 columns support editor APIs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Position {
    pub line: usize,
    pub byte_column: usize,
    pub scalar_column: usize,
    pub utf16_column: usize,
}

#[derive(Clone, Debug)]
pub struct SourceSnapshot {
    file: FileId,
    revision: RevisionId,
    name: Arc<str>,
    text: Arc<str>,
    line_starts: Arc<[usize]>,
}

impl SourceSnapshot {
    /// Create the next immutable revision of this original file.
    /// Existing consumers retain their own snapshot and byte locations.
    pub fn revised(&self, bytes: &[u8], limit: SourceLimit) -> Result<Arc<Self>, SourceError> {
        let revision = RevisionId(
            self.revision
                .0
                .checked_add(1)
                .ok_or(SourceError::RevisionExhausted)?,
        );
        let text = validate(bytes, limit)?;
        Ok(Arc::new(Self::new(
            self.file,
            revision,
            self.name.clone(),
            text,
        )))
    }
    pub fn fragment(&self, span: Span) -> Result<SourceFragment, SourceError> {
        self.slice(span)?;
        Ok(SourceFragment {
            span,
            text: self.text.clone(),
        })
    }

    fn new(file: FileId, revision: RevisionId, name: Arc<str>, text: Arc<str>) -> Self {
        let mut line_starts = vec![0];
        for (index, byte) in text.bytes().enumerate() {
            if byte == b'\n' || (byte == b'\r' && text.as_bytes().get(index + 1) != Some(&b'\n')) {
                line_starts.push(index + 1);
            }
        }
        Self {
            file,
            revision,
            name,
            text,
            line_starts: line_starts.into(),
        }
    }

    pub fn file(&self) -> FileId {
        self.file
    }
    pub fn revision(&self) -> RevisionId {
        self.revision
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn line_count(&self) -> usize {
        self.line_starts.len()
    }

    pub fn span(&self, range: Range<usize>) -> Result<Span, SourceError> {
        if range.start > range.end || range.end > self.text.len() {
            return Err(SourceError::InvalidRange {
                start: range.start,
                end: range.end,
                source_len: self.text.len(),
            });
        }
        for offset in [range.start, range.end] {
            if !self.text.is_char_boundary(offset) {
                return Err(SourceError::MidCodepoint { offset });
            }
        }
        Ok(Span {
            file: self.file,
            revision: self.revision,
            start: range.start,
            end: range.end,
        })
    }

    pub fn slice(&self, span: Span) -> Result<&str, SourceError> {
        if span.file != self.file || span.revision != self.revision {
            return Err(SourceError::WrongSnapshot);
        }
        self.span(span.range())?;
        Ok(&self.text[span.range()])
    }

    pub fn position(&self, byte_offset: usize) -> Result<Position, SourceError> {
        self.span(byte_offset..byte_offset)?;
        let line_index = self
            .line_starts
            .partition_point(|&start| start <= byte_offset)
            - 1;
        let start = self.line_starts[line_index];
        let prefix = &self.text[start..byte_offset];
        Ok(Position {
            line: line_index + 1,
            byte_column: byte_offset - start + 1,
            scalar_column: prefix.chars().count() + 1,
            utf16_column: prefix.encode_utf16().count() + 1,
        })
    }

    /// Convert a one-based UTF-16 position to an original-byte offset.
    /// Positions inside surrogate pairs or beyond a line are rejected.
    pub fn byte_offset_utf16(&self, line: usize, column: usize) -> Result<usize, SourceError> {
        let invalid = || SourceError::InvalidUtf16Position { line, column };
        let content = self.line_text(line).ok_or_else(invalid)?;
        let wanted = column.checked_sub(1).ok_or_else(invalid)?;
        let start = self.line_starts[line - 1];
        let mut units = 0;
        for (offset, ch) in content.char_indices() {
            if units == wanted {
                return Ok(start + offset);
            }
            units += ch.len_utf16();
            if units > wanted {
                return Err(invalid());
            }
        }
        if units == wanted {
            Ok(start + content.len())
        } else {
            Err(invalid())
        }
    }

    /// Return a line's contents, excluding its LF, CRLF, or CR terminator.
    pub fn line_text(&self, one_based_line: usize) -> Option<&str> {
        let index = one_based_line.checked_sub(1)?;
        let start = *self.line_starts.get(index)?;
        let end = self
            .line_starts
            .get(index + 1)
            .copied()
            .unwrap_or(self.text.len());
        let line = &self.text[start..end];
        Some(match line.strip_suffix('\n') {
            Some(content) => content.strip_suffix('\r').unwrap_or(content),
            None => line.strip_suffix('\r').unwrap_or(line),
        })
    }
}

#[derive(Debug, Default)]
pub struct SourceStore {
    snapshots: BTreeMap<(FileId, RevisionId), Arc<SourceSnapshot>>,
    latest: BTreeMap<FileId, RevisionId>,
}

fn validate(bytes: &[u8], limit: SourceLimit) -> Result<Arc<str>, SourceError> {
    if bytes.len() > limit.max_bytes {
        return Err(SourceError::TooLarge {
            limit: limit.max_bytes,
            observed: bytes.len(),
        });
    }
    let text = std::str::from_utf8(bytes).map_err(|error| SourceError::InvalidUtf8 {
        offset: error.valid_up_to(),
        length: error.error_len(),
    })?;
    Ok(Arc::from(text))
}

impl SourceStore {
    pub fn add(
        &mut self,
        name: impl Into<Arc<str>>,
        bytes: &[u8],
        limit: SourceLimit,
    ) -> Result<Arc<SourceSnapshot>, SourceError> {
        let text = validate(bytes, limit)?;
        let file = NEXT_FILE
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
                value.checked_add(1)
            })
            .map(FileId)
            .map_err(|_| SourceError::IdentityExhausted)?;
        let snapshot = Arc::new(SourceSnapshot::new(file, RevisionId(0), name.into(), text));
        self.insert(snapshot.clone());
        Ok(snapshot)
    }

    /// Read at most limit + 1 bytes, including an extra byte to detect overflow.
    pub fn add_reader(
        &mut self,
        name: impl Into<Arc<str>>,
        reader: impl Read,
        limit: SourceLimit,
    ) -> Result<Arc<SourceSnapshot>, SourceError> {
        let read_limit = limit
            .max_bytes
            .checked_add(1)
            .and_then(|value| u64::try_from(value).ok())
            .ok_or(SourceError::InvalidLimit)?;
        let mut bytes = Vec::new();
        reader.take(read_limit).read_to_end(&mut bytes)?;
        self.add(name, &bytes, limit)
    }

    pub fn revise(
        &mut self,
        file: FileId,
        bytes: &[u8],
        limit: SourceLimit,
    ) -> Result<Arc<SourceSnapshot>, SourceError> {
        let previous = self
            .latest
            .get(&file)
            .copied()
            .ok_or(SourceError::UnknownFile)?;
        let revision = RevisionId(
            previous
                .0
                .checked_add(1)
                .ok_or(SourceError::RevisionExhausted)?,
        );
        let name = self
            .snapshots
            .get(&(file, previous))
            .ok_or(SourceError::UnknownRevision)?
            .name
            .clone();
        let text = validate(bytes, limit)?;
        let snapshot = Arc::new(SourceSnapshot::new(file, revision, name, text));
        self.insert(snapshot.clone());
        Ok(snapshot)
    }

    fn insert(&mut self, snapshot: Arc<SourceSnapshot>) {
        self.latest.insert(snapshot.file, snapshot.revision);
        self.snapshots
            .insert((snapshot.file, snapshot.revision), snapshot);
    }

    pub fn snapshot(&self, file: FileId, revision: RevisionId) -> Option<&Arc<SourceSnapshot>> {
        self.snapshots.get(&(file, revision))
    }

    pub fn slice(&self, span: Span) -> Result<&str, SourceError> {
        self.snapshot(span.file, span.revision)
            .ok_or(SourceError::UnknownRevision)?
            .slice(span)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Label {
    pub span: Span,
    pub message: String,
    pub primary: bool,
}

/// Renderer-independent diagnostic data shared by the compiler and tools.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Diagnostic {
    pub severity: Severity,
    pub code: &'static str,
    pub rule: Option<&'static str>,
    pub message: Box<str>,
    pub labels: Vec<Label>,
    pub notes: Vec<String>,
    pub explanation: Option<Box<diagnostic::Explanation>>,
    pub presentation_clipping: Box<PresentationClipping>,
}

/// Clipping recorded by a producer before a diagnostic reaches any renderer.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PresentationClipping {
    pub message: bool,
    pub notes: Vec<bool>,
}

impl Diagnostic {
    pub fn error(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Error,
            code,
            rule: None,
            message: message.into().into_boxed_str(),
            labels: Vec::new(),
            notes: Vec::new(),
            explanation: None,
            presentation_clipping: Box::new(PresentationClipping::default()),
        }
    }
}

impl Span {
    /// Cover two ranges from the same immutable source revision.
    pub fn join(self, other: Self) -> Result<Self, SourceError> {
        if self.file != other.file || self.revision != other.revision {
            return Err(SourceError::WrongSnapshot);
        }
        Ok(Self {
            start: self.start.min(other.start),
            end: self.end.max(other.end),
            ..self
        })
    }
}

impl Diagnostic {
    pub fn explained(mut self, explanation: diagnostic::Explanation) -> Self {
        self.explanation = Some(Box::new(explanation));
        self
    }

    pub fn at(
        code: &'static str,
        rule: &'static str,
        message: impl Into<String>,
        span: Span,
    ) -> Self {
        let mut diagnostic = Self::error(code, message);
        diagnostic.rule = Some(rule);
        diagnostic.labels.push(Label {
            span,
            message: String::new(),
            primary: true,
        });
        diagnostic
    }
}

#[cfg(test)]
mod fragment_tests {
    use super::*;
    #[test]
    fn immutable_revision_preserves_file_name_bytes_and_validates_before_publication() {
        let original = SourceStore::default()
            .add(
                "revision.rava",
                "é\r\n🌱".as_bytes(),
                SourceLimit::default(),
            )
            .unwrap();
        let revised = original
            .revised("x\r\n🌱é".as_bytes(), SourceLimit::default())
            .unwrap();
        assert_eq!(revised.file(), original.file());
        assert_eq!(revised.revision().0, original.revision().0 + 1);
        assert!(Arc::ptr_eq(&revised.name, &original.name));
        assert_eq!(original.text(), "é\r\n🌱");
        assert_eq!(revised.line_text(2), Some("🌱é"));
        assert_eq!(revised.position(7).unwrap().utf16_column, 3);
        assert_eq!(original.position(4).unwrap().utf16_column, 1);
        assert!(matches!(
            original.revised(&[0xff], SourceLimit::default()),
            Err(SourceError::InvalidUtf8 { .. })
        ));
        assert!(matches!(
            original.revised(b"xxxx", SourceLimit { max_bytes: 3 }),
            Err(SourceError::TooLarge { .. })
        ));
        // A borrowed byte slice already has its complete length. Unlike
        // add_reader, this route needs no extra overflow-detection byte.
        let largest_limit = original
            .revised(
                b"x",
                SourceLimit {
                    max_bytes: usize::MAX,
                },
            )
            .unwrap();
        assert_eq!(largest_limit.text(), "x");
        assert_eq!(largest_limit.file(), original.file());
        assert_eq!(largest_limit.revision().0, original.revision().0 + 1);
        assert_eq!(original.revision().0, 0);
    }
    #[test]
    fn immutable_revision_exhaustion_preserves_the_original_snapshot() {
        let original = SourceSnapshot::new(
            FileId(99),
            RevisionId(u64::MAX),
            Arc::from("last.rava"),
            Arc::from("last"),
        );
        assert!(matches!(
            original.revised(b"next", SourceLimit::default()),
            Err(SourceError::RevisionExhausted)
        ));
        assert_eq!(original.text(), "last");
        assert_eq!(original.revision().0, u64::MAX);
    }
    #[test]
    fn fragment_keeps_revision_bytes_and_validates_subdivision() {
        let mut store = SourceStore::default();
        let source = store
            .add("json.rava", "x\r\n🌱é".as_bytes(), SourceLimit::default())
            .unwrap();
        let fragment = source.fragment(source.span(3..9).unwrap()).unwrap();
        assert_eq!(fragment.text(), "🌱é");
        assert_eq!(source.slice(fragment.subspan(4..6).unwrap()).unwrap(), "é");
        assert!(fragment.subspan(1..4).is_err());
        assert!(fragment.subspan(0..7).is_err());
        let other = store
            .add("other.rava", b"abcdefghi", SourceLimit::default())
            .unwrap();
        assert!(other.fragment(fragment.span()).is_err());
    }
}

/// Borrowed canonical input records with caller-owned allocation admission.
pub mod canonical_input {
    pub use crate::package_identity::document::{Document, DocumentBudget, Value, Values};
}
