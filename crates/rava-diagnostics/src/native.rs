//! Versioned source sites retained in a native executable. Site zero has no source.
use crate::{LocatedLabel, MAX_FIELD, Sources, diagnostic_json, human_located};
use rava_source::{Diagnostic, Position};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;
mod wire;
pub use wire::encoded_site_size;

pub const MAX_SITES: usize = 262_144;
pub const MAX_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub name: String,
    pub file_id: u64,
    pub revision: u64,
    pub hash: String,
    pub bytes: usize,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Point {
    pub line: usize,
    pub byte_column: usize,
    pub scalar_column: usize,
    pub utf16_column: usize,
}
impl From<Position> for Point {
    fn from(p: Position) -> Self {
        Self {
            line: p.line,
            byte_column: p.byte_column,
            scalar_column: p.scalar_column,
            utf16_column: p.utf16_column,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Site {
    pub source: usize,
    pub bytes: std::ops::Range<usize>,
    pub start: Point,
    pub end: Point,
    pub operation: String,
    pub excerpt: LocatedLabel,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Table {
    pub version: u32,
    pub sources: Vec<Source>,
    pub sites: Vec<Site>,
}
impl Default for Table {
    fn default() -> Self {
        Self {
            version: 1,
            sources: vec![],
            sites: vec![],
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncodeError {
    Invalid(&'static str),
    Limit { maximum: usize, observed: usize },
}
impl Table {
    pub fn decode(bytes: &[u8]) -> Result<Self, &'static str> {
        if bytes.len() > MAX_BYTES {
            return Err("Native diagnostic metadata exceeds 16 MiB.");
        }
        #[derive(Deserialize)]
        struct Version {
            version: u32,
        }
        let version: Version = serde_json::from_slice(bytes)
            .map_err(|_| "Native diagnostic metadata is not a valid table.")?;
        let table: Self = match version.version {
            1 => serde_json::from_slice(bytes)
                .map_err(|_| "Native diagnostic metadata is not a valid version 1 table.")?,
            2 => serde_json::from_slice::<wire::Wire>(bytes)
                .map_err(|_| "Native diagnostic metadata is not a valid version 2 table.")?
                .unpack()?,
            _ => return Err("Native diagnostic table version is unsupported."),
        };
        table.validate()?;
        Ok(table)
    }
    pub fn encode(&self) -> Result<Vec<u8>, &'static str> {
        self.encode_checked().map_err(|error| match error {
            EncodeError::Invalid(detail) => detail,
            EncodeError::Limit { .. } => "Native diagnostic metadata exceeds 16 MiB.",
        })
    }
    pub fn encode_checked(&self) -> Result<Vec<u8>, EncodeError> {
        let expanded = self.sites.iter().fold(0usize, |total, site| {
            total.saturating_add(
                site.operation.len() + self.sources.get(site.source).map_or(0, |s| s.name.len()),
            )
        });
        if expanded > MAX_BYTES {
            return Err(EncodeError::Limit {
                maximum: MAX_BYTES,
                observed: expanded,
            });
        }
        self.validate().map_err(EncodeError::Invalid)?;
        struct Buffer {
            bytes: Vec<u8>,
            observed: usize,
        }
        impl std::io::Write for Buffer {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.observed = self.bytes.len().saturating_add(bytes.len());
                if self.observed > MAX_BYTES {
                    return Err(std::io::Error::other("native diagnostic metadata budget"));
                }
                self.bytes.extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut buffer = Buffer {
            bytes: Vec::new(),
            observed: 0,
        };
        serde_json::to_writer(&mut buffer, &wire::Wire::pack(self)).map_err(|_| {
            EncodeError::Limit {
                maximum: MAX_BYTES,
                observed: buffer.observed,
            }
        })?;
        Ok(buffer.bytes)
    }
    fn validate(&self) -> Result<(), &'static str> {
        if self.version != 1 || self.sites.len() > MAX_SITES || self.sources.len() > MAX_SITES {
            return Err("Native diagnostic table version or count is invalid.");
        }
        let mut identities = BTreeSet::new();
        for source in &self.sources {
            if source.name.is_empty()
                || source.name.chars().count() > MAX_FIELD
                || source.hash.len() != 64
                || !source.hash.bytes().all(|b| b.is_ascii_hexdigit())
                || !identities.insert((source.file_id, source.revision))
            {
                return Err("Native diagnostic source identity is invalid.");
            }
        }
        for site in &self.sites {
            let source = self
                .sources
                .get(site.source)
                .ok_or("Native diagnostic source is absent.")?;
            let point = |p: Point| {
                p.line > 0
                    && p.line <= source.bytes.saturating_add(1)
                    && p.byte_column > 0
                    && p.byte_column <= source.bytes.saturating_add(1)
                    && p.scalar_column > 0
                    && p.scalar_column <= p.utf16_column
                    && p.utf16_column <= p.byte_column
            };
            let excerpt = |e: &crate::Excerpt| {
                e.line > 0
                    && e.line <= source.bytes.saturating_add(1)
                    && e.source.chars().count() <= MAX_FIELD
                    && e.column_offset < 4
                    && !e.source.contains(['\r', '\n'])
                    && e.mark.start <= e.mark.end
                    && e.mark.end <= e.source.len()
                    && e.source.is_char_boundary(e.mark.start)
                    && e.source.is_char_boundary(e.mark.end)
            };
            if site.bytes.start > site.bytes.end
                || site.bytes.end > source.bytes
                || !point(site.start)
                || !point(site.end)
                || (site.start.line, site.start.byte_column) > (site.end.line, site.end.byte_column)
                || site.operation.is_empty()
                || site.operation.chars().count() > MAX_FIELD
                || site.excerpt.source != source.name
                || site.excerpt.first.line != site.start.line
                || site.excerpt.line_end < site.start.line
                || site.excerpt.line_end > site.end.line
                || !excerpt(&site.excerpt.first)
                || site
                    .excerpt
                    .last
                    .as_ref()
                    .is_some_and(|e| !excerpt(e) || e.line != site.excerpt.line_end)
                || (site.excerpt.line_end > site.start.line) != site.excerpt.last.is_some()
            {
                return Err("Native diagnostic site range or excerpt is invalid.");
            }
        }
        Ok(())
    }
    pub fn site(&self, id: u32) -> Option<&Site> {
        self.sites.get(id.checked_sub(1)? as usize)
    }
    pub fn human(&self, diagnostic: &Diagnostic, id: u32, color: bool) -> String {
        let runtime_fault = native_runtime_fault(diagnostic);
        let mut text = human_located(
            diagnostic,
            &Sources::default(),
            color,
            self.site(id)
                .filter(|_| runtime_fault && diagnostic.labels.is_empty())
                .map(|s| &s.excerpt),
        );
        if (!runtime_fault || !diagnostic.labels.is_empty())
            && let Some(site) = self.site(id)
        {
            use std::fmt::Write as _;
            let _ = write!(text, "\nReported at {}.\n", crate::footer(&site.excerpt));
        }
        text
    }
    pub fn json(&self, diagnostic: &Diagnostic, id: u32) -> Value {
        let mut value = diagnostic_json(&Sources::default(), diagnostic);
        if let Some(site) = self.site(id) {
            let source = &self.sources[site.source];
            let runtime_fault = native_runtime_fault(diagnostic);
            let primary = runtime_fault && diagnostic.labels.is_empty();
            let location = json!({"source":source.name,"file_id":source.file_id,"revision":source.revision,
                "source_hash":source.hash,"start":site.bytes.start,"end":site.bytes.end,
                "line":site.start.line,"column":site.start.scalar_column,"utf16_column":site.start.utf16_column,
                "end_line":site.end.line,"end_column":site.end.scalar_column,"end_utf16_column":site.end.utf16_column,
                "primary":primary,"message":if primary {""} else {"reported here"}});
            if primary {
                value["source"] = json!(source.name);
            }
            if let Some(labels) = value["labels"].as_array_mut() {
                labels.push(location.clone());
            }
            value["native_site"] = json!({"version":1,"id":id,"operation":site.operation});
            if let Some(facts) = value["explanation"]["facts"].as_array_mut() {
                for fact in facts {
                    // An explicit producer/caller origin retains its original
                    // identity. Only an execution fault has the current runtime
                    // instruction as its established producing site.
                    if runtime_fault && fact["origin"].is_null() {
                        fact["origin"] = location.clone();
                    }
                }
            }
        }
        value
    }
}

fn native_runtime_fault(diagnostic: &Diagnostic) -> bool {
    use rava_source::diagnostic::Reason;
    matches!(diagnostic.code, "E_HOST_RUNTIME" | "E_RUNTIME")
        && diagnostic.explanation.as_ref().is_some_and(|e| {
            !matches!(
                e.reason,
                Reason::LibraryFailure
                    | Reason::TestAssertionFalse
                    | Reason::TestRuleViolation
                    | Reason::TestConcerns
            )
        })
}
