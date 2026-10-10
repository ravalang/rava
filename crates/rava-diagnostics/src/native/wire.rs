//! Compact private native payload. Public diagnostic JSON remains version 1.
use super::{Point, Site, Source, Table};
use crate::{Excerpt, LocatedLabel};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Wire {
    version: u32,
    sources: Vec<Source>,
    operations: Vec<String>,
    sites: Vec<PackedSite>,
}

#[derive(Serialize, Deserialize)]
struct PackedExcerpt(usize, String, usize, usize, usize, u8);
impl From<&Excerpt> for PackedExcerpt {
    fn from(e: &Excerpt) -> Self {
        Self(
            e.line,
            e.source.clone(),
            e.mark.start,
            e.mark.end,
            e.column_offset,
            u8::from(e.omitted_before) | (u8::from(e.omitted_after) << 1),
        )
    }
}
impl PackedExcerpt {
    fn unpack(self) -> Result<Excerpt, &'static str> {
        if self.5 > 3 {
            return Err("Native diagnostic excerpt flags are invalid.");
        }
        Ok(Excerpt {
            line: self.0,
            source: self.1,
            mark: self.2..self.3,
            column_offset: self.4,
            omitted_before: self.5 & 1 != 0,
            omitted_after: self.5 & 2 != 0,
        })
    }
}

#[derive(Serialize, Deserialize)]
struct PackedSite([usize; 12], PackedExcerpt, Option<PackedExcerpt>);
impl PackedSite {
    fn new(s: &Site, operation: usize) -> Self {
        Self(
            [
                s.source,
                s.bytes.start,
                s.bytes.end,
                s.start.line,
                s.start.byte_column,
                s.start.scalar_column,
                s.start.utf16_column,
                s.end.line,
                s.end.byte_column,
                s.end.scalar_column,
                s.end.utf16_column,
                operation,
            ],
            (&s.excerpt.first).into(),
            s.excerpt.last.as_ref().map(Into::into),
        )
    }
}

/// Exact per-site wire charge used while code generation constructs the table.
pub fn encoded_site_size(site: &Site, operation: usize) -> usize {
    serde_json::to_vec(&PackedSite::new(site, operation))
        .expect("serializable site")
        .len()
}

impl Wire {
    pub(super) fn pack(table: &Table) -> Self {
        let mut indexes = BTreeMap::new();
        let mut operations = Vec::new();
        let sites = table
            .sites
            .iter()
            .map(|site| {
                let operation = *indexes.entry(&site.operation).or_insert_with(|| {
                    operations.push(site.operation.clone());
                    operations.len() - 1
                });
                PackedSite::new(site, operation)
            })
            .collect();
        Self {
            version: 2,
            sources: table.sources.clone(),
            operations,
            sites,
        }
    }

    pub(super) fn unpack(self) -> Result<Table, &'static str> {
        if self.version != 2
            || self.sites.len() > super::MAX_SITES
            || self.sources.len() > super::MAX_SITES
            || self.operations.len() > super::MAX_SITES
        {
            return Err("Native diagnostic table version or count is invalid.");
        }
        if self
            .operations
            .iter()
            .any(|op| op.is_empty() || op.chars().count() > crate::MAX_FIELD)
        {
            return Err("Native diagnostic operation is invalid.");
        }
        let mut sites = Vec::with_capacity(self.sites.len());
        let mut expanded_strings = 0usize;
        for PackedSite(c, first, last) in self.sites {
            let source = self
                .sources
                .get(c[0])
                .ok_or("Native diagnostic source is absent.")?;
            let operation = self
                .operations
                .get(c[11])
                .ok_or("Native diagnostic operation is absent.")?;
            expanded_strings = expanded_strings.saturating_add(source.name.len() + operation.len());
            if expanded_strings > super::MAX_BYTES {
                return Err("Expanded native diagnostic identities exceed 16 MiB.");
            }
            let first = first.unpack()?;
            let last = last.map(PackedExcerpt::unpack).transpose()?;
            let line_end = last.as_ref().map_or(first.line, |e| e.line);
            sites.push(Site {
                source: c[0],
                bytes: c[1]..c[2],
                start: Point {
                    line: c[3],
                    byte_column: c[4],
                    scalar_column: c[5],
                    utf16_column: c[6],
                },
                end: Point {
                    line: c[7],
                    byte_column: c[8],
                    scalar_column: c[9],
                    utf16_column: c[10],
                },
                operation: operation.clone(),
                excerpt: LocatedLabel {
                    source: source.name.clone(),
                    first,
                    last,
                    line_end,
                },
            });
        }
        Ok(Table {
            version: 1,
            sources: self.sources,
            sites,
        })
    }
}
