//! Inferred types retain one string and a bounded index of equivalent originals.
use super::*;
use rava_compiler::{
    editor::ReceiverContext,
    package::local::{CheckedSourceGraph, PhysicalSourceId},
};
use serde::{Serialize, ser::SerializeMap};
use std::mem::size_of;

const MAX_BYTES: usize = rava_source::package_identity::PACKAGE_METADATA_BYTES;
const MAX_WORK: usize = 50_000;
const MAX_ROWS: usize = rava_core::MAX_SEMANTIC_FACTS;

#[derive(Clone, Debug, Default)]
pub(crate) struct Types {
    sources: Vec<String>,
    types: Vec<String>,
    rows: Vec<Row>,
}
#[derive(Clone, Debug)]
struct Row {
    source: usize,
    byte: usize,
    ty: usize,
}
impl Types {
    pub(super) fn get(&self, uri: &str, byte: usize) -> Option<&String> {
        let source = self
            .sources
            .binary_search_by(|source| source.as_str().cmp(uri))
            .ok()?;
        let row = self
            .rows
            .binary_search_by_key(&(source, byte), |row| (row.source, row.byte))
            .ok()?;
        self.types.get(self.rows[row].ty)
    }
    fn finish(&mut self) {
        self.rows
            .sort_unstable_by_key(|row| (row.source, row.byte, std::cmp::Reverse(row.ty)));
        self.rows.dedup_by_key(|row| (row.source, row.byte));
    }
    fn storage(&self) -> usize {
        size_of::<Self>()
            .saturating_add(self.sources.capacity().saturating_mul(size_of::<String>()))
            .saturating_add(self.types.capacity().saturating_mul(size_of::<String>()))
            .saturating_add(self.rows.capacity().saturating_mul(size_of::<Row>()))
            .saturating_add(self.sources.iter().map(String::capacity).sum::<usize>())
            .saturating_add(self.types.iter().map(String::capacity).sum::<usize>())
    }
}
impl Serialize for Types {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        struct Values<'a> {
            rows: &'a [Row],
            types: &'a [String],
        }
        impl Serialize for Values<'_> {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let mut map = serializer.serialize_map(Some(self.rows.len()))?;
                for row in self.rows {
                    map.serialize_entry(&row.byte, &self.types[row.ty])?;
                }
                map.end()
            }
        }
        let mut map = serializer.serialize_map(None)?;
        let mut rows = self.rows.as_slice();
        while let Some(first) = rows.first() {
            let end = rows.partition_point(|row| row.source == first.source);
            map.serialize_entry(
                &self.sources[first.source],
                &Values {
                    rows: &rows[..end],
                    types: &self.types,
                },
            )?;
            rows = &rows[end..];
        }
        map.end()
    }
}
pub(super) enum View<'a> {
    Legacy(&'a BTreeMap<String, BTreeMap<usize, String>>),
    Resolved(&'a Types),
}
impl Serialize for View<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Legacy(values) => values.serialize(serializer),
            Self::Resolved(values) => values.serialize(serializer),
        }
    }
}
fn invalid() -> WorkspaceError {
    WorkspaceError::requirement(
        Reason::WorkspaceLocation,
        "inferred binding",
        "locate an inferred type",
        "The binding and each equivalent original must belong to the checked source revision.",
    )
}
fn admit(
    used: &mut usize,
    additional: usize,
    maximum: usize,
    name: &str,
) -> Result<(), WorkspaceError> {
    let observed = used.saturating_add(additional);
    if observed > maximum {
        return Err(WorkspaceError::limit(name, maximum, observed));
    }
    *used = observed;
    Ok(())
}
fn vector<T>(count: usize) -> Result<Vec<T>, WorkspaceError> {
    let mut result = Vec::new();
    result.try_reserve_exact(count).map_err(|_| {
        WorkspaceError::limit(
            "inferred type allocation bytes",
            MAX_BYTES,
            count.saturating_mul(size_of::<T>()),
        )
    })?;
    Ok(result)
}
fn string(value: &str) -> Result<String, WorkspaceError> {
    let mut result = String::new();
    result.try_reserve_exact(value.len()).map_err(|_| {
        WorkspaceError::limit("inferred type allocation bytes", MAX_BYTES, value.len())
    })?;
    result.push_str(value);
    Ok(result)
}
fn original(span: Span) -> PhysicalSourceId {
    PhysicalSourceId {
        file: span.file(),
        revision: span.revision(),
    }
}
#[derive(Clone, Copy)]
struct Copy<'a> {
    original: PhysicalSourceId,
    representative: PhysicalSourceId,
    snapshot: &'a SourceSnapshot,
    source: usize,
}
fn range(copies: &[Copy<'_>], span: Span) -> std::ops::Range<usize> {
    copies.partition_point(|row| row.representative < original(span))
        ..copies.partition_point(|row| row.representative <= original(span))
}
fn mapped_byte(
    copy: &Copy<'_>,
    representative: &SourceSnapshot,
    span: Span,
) -> Result<usize, WorkspaceError> {
    representative.slice(span).map_err(|_| invalid())?;
    if copy.representative != PhysicalSourceId::of(representative)
        || copy.original != PhysicalSourceId::of(copy.snapshot)
    {
        return Err(invalid());
    }
    // Complete byte equality is an admitted graph invariant. Validate each
    // requested boundary against the exact original before using its offset.
    copy.snapshot.span(span.range()).map_err(|_| invalid())?;
    Ok(span.range().start)
}

pub(super) fn project(
    analysis: &Analysis,
    context: &ReceiverContext,
    graph: &CheckedSourceGraph,
) -> Result<(Types, usize), WorkspaceError> {
    let bindings = context.binding_count();
    if bindings > MAX_ROWS {
        return Err(WorkspaceError::limit(
            "inferred binding rows",
            MAX_ROWS,
            bindings,
        ));
    }
    let count = graph.sources().len();
    let lookup = count.max(1).ilog2() as usize + 1;
    let mut work = 0usize;
    admit(
        &mut work,
        bindings
            .saturating_add(analysis.sources.len().saturating_mul(2 * (lookup + 1)))
            .saturating_add(count.saturating_mul(lookup)),
        MAX_WORK,
        "inferred type work",
    )?;
    let scratch = count.saturating_mul(size_of::<Copy<'_>>());
    let mut used = analysis.ownership_bytes;
    admit(&mut used, scratch, MAX_BYTES, "inferred type bytes")?;
    let mut copies = vector(count)?;
    let mut uri_bytes = 0usize;
    for (uri, snapshot) in &analysis.sources {
        if let Some(source) = graph.source(PhysicalSourceId::of(snapshot)) {
            if copies.len() == count {
                return Err(invalid());
            }
            copies.push(Copy {
                original: PhysicalSourceId::of(snapshot),
                representative: source.representative(),
                snapshot,
                source: copies.len(),
            });
            uri_bytes = uri_bytes.saturating_add(uri.len());
        }
    }
    if copies.len() != count {
        return Err(invalid());
    }
    copies.sort_unstable_by_key(|copy| (copy.representative, copy.original));
    if copies
        .windows(2)
        .any(|pair| pair[0].original == pair[1].original)
    {
        return Err(invalid());
    }
    let mut rows = 0usize;
    for span in context.binding_spans() {
        admit(&mut work, 3 * lookup + 1, MAX_WORK, "inferred type work")?;
        let source = graph.source(original(span)).ok_or_else(invalid)?;
        source.snapshot().slice(span).map_err(|_| invalid())?;
        let selected = range(&copies, span);
        if selected.is_empty() {
            return Err(invalid());
        }
        admit(
            &mut rows,
            selected.len(),
            MAX_ROWS,
            "projected inferred binding rows",
        )?;
    }
    // The second lookup pass, source copies and final unstable sort are admitted
    // before rendering. The provider receives only the remaining work allowance.
    admit(
        &mut work,
        bindings
            .saturating_mul(3 * lookup + 1)
            .saturating_add(rows.saturating_mul(rows.max(1).ilog2() as usize + 2))
            .saturating_add(uri_bytes.div_ceil(8)),
        MAX_WORK,
        "inferred type work",
    )?;
    let storage = size_of::<Types>()
        .saturating_add(count.saturating_mul(size_of::<String>()))
        .saturating_add(bindings.saturating_mul(size_of::<String>()))
        .saturating_add(rows.saturating_mul(size_of::<Row>()))
        .saturating_add(uri_bytes);
    admit(&mut used, storage, MAX_BYTES, "inferred type bytes")?;
    let mut output = Types {
        sources: vector(count)?,
        types: vector(bindings)?,
        rows: vector(rows)?,
    };
    // Analysis sources already have canonical URI order; this establishes the
    // exact source indices recorded in each borrowed copy above.
    for (uri, snapshot) in &analysis.sources {
        if graph.source(PhysicalSourceId::of(snapshot)).is_some() {
            output.sources.push(string(uri)?);
        }
    }
    let extra = used
        .checked_sub(graph.metadata_bytes())
        .ok_or_else(invalid)?;
    context
        .visit_inferred_bindings(extra, MAX_WORK - work, |span, text| {
            let insert = || -> Result<(), WorkspaceError> {
                admit(&mut used, text.capacity(), MAX_BYTES, "inferred type bytes")?;
                let representative = graph.source(original(span)).ok_or_else(invalid)?;
                let selected = range(&copies, span);
                if selected.is_empty()
                    || output.types.len() == bindings
                    || output.rows.len().saturating_add(selected.len()) > rows
                {
                    return Err(invalid());
                }
                let ty = output.types.len();
                for copy in &copies[selected] {
                    output.rows.push(Row {
                        source: copy.source,
                        byte: mapped_byte(copy, representative.snapshot(), span)?,
                        ty,
                    });
                }
                output.types.push(text);
                Ok(())
            };
            insert().map_err(|mut error| error.diagnostics.remove(0))
        })
        .map_err(WorkspaceError::single)?;
    output.finish();
    let retained = analysis.ownership_bytes.saturating_add(output.storage());
    Ok((output, retained))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn indexed_originals_share_types_and_preserve_legacy_json_and_last_binding() {
        let mut values = Types {
            sources: vec!["file:///first.rava".into(), "file:///second.rava".into()],
            types: vec!["Int".into(), "List of String".into()],
            rows: vec![
                Row {
                    source: 0,
                    byte: 5,
                    ty: 0,
                },
                Row {
                    source: 1,
                    byte: 5,
                    ty: 1,
                },
                Row {
                    source: 0,
                    byte: 5,
                    ty: 1,
                },
            ],
        };
        values.finish();
        assert_eq!(
            values.get("file:///first.rava", 5).map(String::as_str),
            Some("List of String")
        );
        assert_eq!(
            values.get("file:///second.rava", 5),
            values.get("file:///first.rava", 5)
        );
        assert!(values.get("file:///first.rava", 6).is_none());
        assert!(values.get("file:///absent.rava", 5).is_none());
        let legacy = BTreeMap::from([
            (
                "file:///first.rava".into(),
                BTreeMap::from([(5, "List of String".into())]),
            ),
            (
                "file:///second.rava".into(),
                BTreeMap::from([(5, "List of String".into())]),
            ),
        ]);
        assert_eq!(
            serde_json::to_vec(&View::Resolved(&values)).unwrap(),
            serde_json::to_vec(&View::Legacy(&legacy)).unwrap()
        );
        assert_eq!(values.types.len(), 2);
    }
    #[test]
    fn original_projection_checks_unicode_crlf_and_exact_revision() {
        let mut store = SourceStore::default();
        let text = "# Café 😀\r\nlet value be 42\r\n";
        let first = store
            .add("/tmp/first.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        let second = store
            .add("/tmp/second.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        let offset = text.find("value").unwrap();
        let span = first.span(offset..offset + 5).unwrap();
        let copy = Copy {
            original: PhysicalSourceId::of(&second),
            representative: PhysicalSourceId::of(&first),
            snapshot: &second,
            source: 1,
        };
        assert_eq!(mapped_byte(&copy, &first, span).unwrap(), offset);
        let changed = store
            .revise(second.file(), text.as_bytes(), SourceLimit::default())
            .unwrap();
        assert!(
            mapped_byte(
                &Copy {
                    snapshot: &changed,
                    ..copy
                },
                &first,
                span
            )
            .is_err()
        );
        let changed_first = store
            .revise(first.file(), text.as_bytes(), SourceLimit::default())
            .unwrap();
        assert!(mapped_byte(&copy, &changed_first, span).is_err());
    }
}
