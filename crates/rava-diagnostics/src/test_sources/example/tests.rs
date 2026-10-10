use super::*;
use crate::wire::{AdmittedValue, AdmittedWireError};
use rava_source::{SourceLimit, SourceStore, configuration::MAX_CONFIGURATION_BYTES};
use std::mem::size_of;

// Independent pre-change algorithm retained for byte-boundary parity.
fn legacy_spans(
    source: &SourceSnapshot,
    generated: &str,
    segments: &[Segment],
    range: Range<usize>,
) -> Option<Vec<Span>> {
    if range.start > range.end
        || range.end > generated.len()
        || !generated.is_char_boundary(range.start)
        || !generated.is_char_boundary(range.end)
    {
        return None;
    }
    let mut end = 0;
    for segment in segments {
        if segment.generated.start != end || segment.generated.end < end {
            return None;
        }
        let text = generated.get(segment.generated.clone())?;
        if source.slice(segment.original).ok()? != text {
            return None;
        }
        end = segment.generated.end;
    }
    if end != generated.len() {
        return None;
    }
    if range.is_empty() {
        let segment = segments
            .iter()
            .find(|s| s.generated.start <= range.start && range.start < s.generated.end)
            .or_else(|| segments.last().filter(|s| s.generated.end == range.start))?;
        let at =
            segment.original.range().start + range.start.saturating_sub(segment.generated.start);
        return Some(vec![source.span(at..at).ok()?]);
    }
    let mut spans = Vec::new();
    for segment in segments {
        let start = range.start.max(segment.generated.start);
        let end = range.end.min(segment.generated.end);
        if start < end {
            let original = segment.original.range().start;
            spans.push(
                source
                    .span(
                        original + start - segment.generated.start
                            ..original + end - segment.generated.start,
                    )
                    .ok()?,
            );
        }
    }
    Some(spans)
}

fn source(name: &str, text: &str) -> Arc<SourceSnapshot> {
    SourceStore::default()
        .add(name, text.as_bytes(), SourceLimit::default())
        .unwrap()
}
struct Fixture {
    map: SourceMap,
    recorded_original: Arc<SourceSnapshot>,
    recorded_generated: Arc<SourceSnapshot>,
    original: Arc<SourceSnapshot>,
    generated: Arc<SourceSnapshot>,
    imported: Arc<SourceSnapshot>,
    segments: Vec<Segment>,
}
impl Fixture {
    fn new(name: &str) -> Self {
        let first = "first café\r\n";
        let second = "🌱 second\n";
        let body = format!("{first}{second}");
        let text = format!("## {first}## {second}");
        let recorded_original = source(name, &text);
        let recorded_generated = source("documentation/example.rava", &body);
        let original = source(name, &text);
        let generated = source("documentation/example.rava", &body);
        let imported = source("imported.rava", "value\n");
        let segments = vec![
            Segment {
                generated: 0..first.len(),
                original: recorded_original.span(3..3 + first.len()).unwrap(),
            },
            Segment {
                generated: first.len()..body.len(),
                original: recorded_original.span(6 + first.len()..text.len()).unwrap(),
            },
        ];
        let mut map = SourceMap::new("a".repeat(64)).unwrap();
        for (key, snapshot) in [("b", &original), ("c", &generated), ("d", &imported)] {
            map.insert(
                key.repeat(64),
                hash(snapshot.text().as_bytes()),
                snapshot.clone(),
            )
            .unwrap();
        }
        Self {
            map,
            recorded_original,
            recorded_generated,
            original,
            generated,
            imported,
            segments,
        }
    }
    fn projection(&self) -> ExampleProjection<'_> {
        ExampleProjection::new(
            &self.recorded_original,
            &self.recorded_generated,
            &self.segments,
            self.recorded_original
                .span(0..self.recorded_original.text().len())
                .unwrap(),
            &self.original,
            &self.generated,
        )
        .unwrap()
    }
    fn diagnostic(&self, proposals: bool) -> AdmittedDiagnostic {
        let crossing = self.generated.span(0..self.generated.text().len()).unwrap();
        let single = self.generated.span(0..5).unwrap();
        let imported = self.imported.span(0..5).unwrap();
        let mut diagnostic = Diagnostic::at("E_TEST", "R001", "extracted failure", crossing);
        diagnostic.labels.push(Label {
            span: imported,
            message: "imported value".into(),
            primary: false,
        });
        let mut explanation = Explanation::new(Reason::MetadataReference);
        explanation.fact(FactValue::Operation("example test".into()), Some(single));
        for span in [crossing, single] {
            explanation.fact(
                FactValue::Source {
                    name: self.generated.name().into(),
                    byte_offset: Some(span.range().start),
                    byte_length: Some(span.range().len()),
                },
                Some(span),
            );
        }
        explanation.fact(
            FactValue::Requirement {
                rule: "R001".into(),
                detail: "Example diagnostics retain their authored source locations.".into(),
            },
            Some(single),
        );
        explanation.validation_sources = vec![
            crossing,
            imported,
            self.generated
                .span(self.generated.text().len()..self.generated.text().len())
                .unwrap(),
        ];
        if proposals {
            explanation.proposals.push(Proposal {
                kind: ProposalKind::Hint,
                preferred: true,
                needs_ownership_check: true,
                message: "consider value".into(),
                preview: "true".into(),
                preview_changes: std::iter::once(0..4).collect(),
                assumption: Some("selected value".into()),
                edits: vec![SourceEdit {
                    span: single,
                    replacement: "true".into(),
                }],
                evidence: vec![0],
                validation: Some((ValidationScope::EnclosingBody, ValidationResult::Checked)),
            });
        }
        diagnostic.explanation = Some(Box::new(explanation));
        let mut value = crate::diagnostic_json(&self.map.sources(), &diagnostic);
        self.map.into_portable(&mut value).unwrap();
        let bytes = serde_json::to_vec(&value).unwrap();
        let wire = AdmittedValue::decode(&bytes, wire::MAX_ENCODED_BYTES, MAX_CONFIGURATION_BYTES)
            .unwrap();
        self.map
            .restore_admitted_at(
                wire.root(),
                "E_TEST",
                Some("R001"),
                &[],
                MAX_CONFIGURATION_BYTES,
            )
            .unwrap()
    }
    fn legacy(&self, mut diagnostic: Diagnostic) -> Diagnostic {
        let segments = self
            .segments
            .iter()
            .map(|segment| Segment {
                generated: segment.generated.clone(),
                original: self.original.span(segment.original.range()).unwrap(),
            })
            .collect::<Vec<_>>();
        let map = |at: Span| {
            if at.file() == self.generated.file() && at.revision() == self.generated.revision() {
                legacy_spans(&self.original, self.generated.text(), &segments, at.range())
            } else {
                self.map
                    .physical_get((at.file(), at.revision()))?
                    .snapshot
                    .slice(at)
                    .ok()?;
                Some(vec![at])
            }
        };
        let mut labels = Vec::new();
        let mut context = false;
        for label in diagnostic.labels {
            match map(label.span) {
                Some(spans) if !spans.is_empty() => {
                    for span in spans {
                        labels.push(Label {
                            span,
                            message: label.message.clone(),
                            primary: label.primary,
                        });
                    }
                }
                _ => context = true,
            }
        }
        if context || labels.is_empty() {
            labels.push(Label {
                span: self.original.span(0..self.original.text().len()).unwrap(),
                message: "This diagnostic belongs to the extracted documentation example.".into(),
                primary: labels.is_empty(),
            });
        }
        diagnostic.labels = labels;
        if let Some(explanation) = &mut diagnostic.explanation {
            for fact in &mut explanation.facts {
                if let Some(at) = fact.origin {
                    fact.origin = map(at).and_then(|spans| (spans.len() == 1).then(|| spans[0]));
                    if at.file() == self.generated.file()
                        && at.revision() == self.generated.revision()
                        && let FactValue::Source {
                            name,
                            byte_offset,
                            byte_length,
                        } = &mut fact.value
                    {
                        *name = self.original.name().into();
                        *byte_offset = fact.origin.map(|span| span.range().start);
                        *byte_length = fact.origin.map(|span| span.range().len());
                    }
                }
            }
            explanation.validation_sources = explanation
                .validation_sources
                .iter()
                .filter_map(|at| map(*at))
                .flatten()
                .collect();
            if !explanation.proposals.is_empty() {
                explanation.proposals.clear();
                explanation.assistance_truncated = true;
            }
        }
        diagnostic
    }
}
#[test]
fn shared_iterator_matches_every_legacy_unicode_boundary_and_malformed_segment() {
    let f = Fixture::new("author.rava");
    let mut cases = vec![f.segments.clone(), vec![]];
    for mutation in 0..5 {
        let mut segments = f.segments.clone();
        match mutation {
            0 => segments[1].generated.start += 1,
            1 => segments[0].generated.end = usize::MAX,
            2 => segments[0].generated = std::ops::Range { start: 1, end: 0 },
            3 => segments[1].original = f.recorded_original.span(0..0).unwrap(),
            4 => segments[0].original = f.original.span(segments[0].original.range()).unwrap(),
            _ => unreachable!(),
        }
        cases.push(segments);
    }
    for segments in cases {
        for start in 0..=f.recorded_generated.text().len() + 1 {
            for end in 0..=f.recorded_generated.text().len() + 1 {
                let old = legacy_spans(
                    &f.recorded_original,
                    f.recorded_generated.text(),
                    &segments,
                    start..end,
                );
                let new = CheckedSegments::new(
                    &f.recorded_original,
                    f.recorded_generated.text(),
                    &segments,
                )
                .and_then(|checked| checked.spans(start..end))
                .map(Iterator::collect::<Vec<_>>);
                assert_eq!(new, old, "{start}..{end}");
            }
        }
    }
    let empty = source("empty.rava", "## ");
    for segments in [
        vec![],
        vec![Segment {
            generated: 0..0,
            original: empty.span(3..3).unwrap(),
        }],
    ] {
        assert_eq!(
            CheckedSegments::new(&empty, "", &segments)
                .and_then(|c| c.spans(0..0))
                .map(Iterator::collect::<Vec<_>>),
            legacy_spans(&empty, "", &segments, 0..0)
        );
    }
}
#[test]
fn projected_diagnostic_matches_legacy_on_selected_physical_sources() {
    let f = Fixture::new("author \"🌱.rava");
    assert_ne!(f.original.file(), f.recorded_original.file());
    assert_ne!(f.generated.file(), f.recorded_generated.file());
    for proposals in [false, true] {
        let mut admitted = f.diagnostic(proposals);
        let expected = f.legacy(admitted.diagnostic().clone());
        admitted
            .project_example(&f.projection(), &f.map, MAX_CONFIGURATION_BYTES)
            .unwrap();
        assert_eq!(admitted.diagnostic(), &expected);
        admitted
            .diagnostic()
            .explanation
            .as_ref()
            .unwrap()
            .validate()
            .unwrap();
        assert_eq!(
            admitted.diagnostic().labels[0].span.file(),
            f.original.file()
        );
        assert_eq!(
            admitted.diagnostic().labels.last().unwrap().span.file(),
            f.imported.file()
        );
        assert_eq!(
            admitted
                .diagnostic()
                .explanation
                .as_ref()
                .unwrap()
                .assistance_truncated,
            proposals
        );
    }
}
#[test]
fn projection_peak_is_exact_and_failure_preserves_the_entire_diagnostic() {
    let f = Fixture::new(&format!("{}author.rava", "\"🌱".repeat(200)));
    let mut admitted = f.diagnostic(true);
    let original = admitted.diagnostic().clone();
    let original_bytes = admitted.metadata_bytes();
    admitted
        .project_example(&f.projection(), &f.map, MAX_CONFIGURATION_BYTES - 4096)
        .unwrap();
    let peak = admitted.peak_metadata_bytes();
    let retained = admitted.metadata_bytes();
    assert!(peak > original_bytes && peak > retained);
    for _ in 0..3 {
        let mut exact = f.diagnostic(true);
        exact
            .project_example(&f.projection(), &f.map, peak)
            .unwrap();
        assert_eq!(exact.metadata_bytes(), retained);
        assert_eq!(exact.peak_metadata_bytes(), peak);
        let mut short = f.diagnostic(true);
        let error = short
            .project_example(&f.projection(), &f.map, peak - 1)
            .unwrap_err();
        assert!(matches!(error, AdmittedWireError::Limit(_)));
        assert_eq!(short.diagnostic(), &original);
        assert_eq!(short.metadata_bytes(), original_bytes);
    }
}
#[test]
fn projection_rejects_changed_names_bytes_origins_and_unretained_physical_owners() {
    let f = Fixture::new("author.rava");
    let origin = f
        .recorded_original
        .span(0..f.recorded_original.text().len())
        .unwrap();
    for substitute in [
        source("other.rava", f.original.text()),
        source(f.original.name(), "different bytes"),
    ] {
        assert!(
            ExampleProjection::new(
                &f.recorded_original,
                &f.recorded_generated,
                &f.segments,
                origin,
                &substitute,
                &f.generated
            )
            .is_none()
        );
    }
    let foreign = source(f.original.name(), f.original.text());
    let projection = ExampleProjection::new(
        &f.recorded_original,
        &f.recorded_generated,
        &f.segments,
        origin,
        &foreign,
        &f.generated,
    )
    .unwrap();
    let mut diagnostic = f.diagnostic(true);
    let original = diagnostic.diagnostic().clone();
    assert!(
        diagnostic
            .project_example(&projection, &f.map, MAX_CONFIGURATION_BYTES)
            .is_err()
    );
    assert_eq!(diagnostic.diagnostic(), &original);
    assert!(
        ExampleProjection::new(
            &f.recorded_original,
            &f.recorded_generated,
            &f.segments,
            f.generated.span(0..0).unwrap(),
            &f.original,
            &f.generated
        )
        .is_none()
    );
}

fn affected_storage(diagnostic: &Diagnostic) -> usize {
    let labels = diagnostic.labels.capacity() * size_of::<Label>()
        + diagnostic
            .labels
            .iter()
            .map(|label| label.message.capacity())
            .sum::<usize>();
    labels
        + diagnostic.explanation.as_ref().map_or(0, |explanation| {
            explanation.validation_sources.capacity() * size_of::<Span>()
                + explanation
                    .facts
                    .iter()
                    .map(|fact| match &fact.value {
                        FactValue::Source { name, .. } => name.capacity(),
                        _ => 0,
                    })
                    .sum::<usize>()
                + explanation
                    .proposals
                    .iter()
                    .map(|proposal| {
                        proposal.message.capacity()
                            + proposal.preview.capacity()
                            + proposal.preview_changes.capacity() * size_of::<Range<usize>>()
                            + proposal.assumption.as_ref().map_or(0, String::capacity)
                            + proposal.edits.capacity() * size_of::<SourceEdit>()
                            + proposal
                                .edits
                                .iter()
                                .map(|edit| edit.replacement.capacity())
                                .sum::<usize>()
                            + proposal.evidence.capacity() * size_of::<usize>()
                    })
                    .sum::<usize>()
        })
}
#[test]
fn retained_projection_delta_matches_actual_changed_allocations() {
    let f = Fixture::new("longer author's physical original 🌱.rava");
    let mut admitted = f.diagnostic(true);
    let before = admitted.metadata_bytes();
    let old = affected_storage(admitted.diagnostic());
    admitted
        .project_example(&f.projection(), &f.map, MAX_CONFIGURATION_BYTES)
        .unwrap();
    assert_eq!(
        admitted.metadata_bytes() as i128 - before as i128,
        affected_storage(admitted.diagnostic()) as i128 - old as i128
    );
}
#[test]
fn empty_labels_receive_authored_context_and_empty_proposals_preserve_the_flag() {
    let f = Fixture::new("author.rava");
    for existing_flag in [false, true] {
        let mut diagnostic = f.diagnostic(false).diagnostic().clone();
        diagnostic.labels.clear();
        diagnostic
            .explanation
            .as_mut()
            .unwrap()
            .assistance_truncated = existing_flag;
        let expected = f.legacy(diagnostic.clone());
        let mut value = crate::diagnostic_json(&f.map.sources(), &diagnostic);
        f.map.into_portable(&mut value).unwrap();
        let wire = AdmittedValue::decode(
            &serde_json::to_vec(&value).unwrap(),
            wire::MAX_ENCODED_BYTES,
            MAX_CONFIGURATION_BYTES,
        )
        .unwrap();
        let mut admitted = f
            .map
            .restore_admitted_at(
                wire.root(),
                "E_TEST",
                Some("R001"),
                &[],
                MAX_CONFIGURATION_BYTES,
            )
            .unwrap();
        admitted
            .project_example(&f.projection(), &f.map, MAX_CONFIGURATION_BYTES)
            .unwrap();
        assert_eq!(admitted.diagnostic(), &expected);
        assert_eq!(admitted.diagnostic().labels.len(), 1);
        assert!(admitted.diagnostic().labels[0].primary);
        assert_eq!(
            admitted
                .diagnostic()
                .explanation
                .as_ref()
                .unwrap()
                .assistance_truncated,
            existing_flag
        );
    }
}
