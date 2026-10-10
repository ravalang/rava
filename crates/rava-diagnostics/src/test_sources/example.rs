//! Borrowed documentation segments joined to captured physical originals.
use super::*;
use std::ops::Range;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Segment {
    pub generated: Range<usize>,
    pub original: Span,
}
#[derive(Clone, Copy)]
pub struct CheckedSegments<'a> {
    original: &'a SourceSnapshot,
    generated: &'a str,
    segments: &'a [Segment],
}
impl<'a> CheckedSegments<'a> {
    pub fn new(
        original: &'a SourceSnapshot,
        generated: &'a str,
        segments: &'a [Segment],
    ) -> Option<Self> {
        let mut end = 0;
        for segment in segments {
            if segment.generated.start != end || segment.generated.end < end {
                return None;
            }
            let text = generated.get(segment.generated.clone())?;
            if original.slice(segment.original).ok()? != text {
                return None;
            }
            end = segment.generated.end;
        }
        (end == generated.len()).then_some(Self {
            original,
            generated,
            segments,
        })
    }
    pub fn spans(&self, range: Range<usize>) -> Option<OriginalSpans<'a>> {
        self.spans_at(range, self.original)
    }
    fn spans_at(
        &self,
        range: Range<usize>,
        original: &'a SourceSnapshot,
    ) -> Option<OriginalSpans<'a>> {
        if range.start > range.end
            || range.end > self.generated.len()
            || !self.generated.is_char_boundary(range.start)
            || !self.generated.is_char_boundary(range.end)
        {
            return None;
        }
        if range.is_empty() {
            let segment = self
                .segments
                .iter()
                .find(|s| s.generated.start <= range.start && range.start < s.generated.end)
                .or_else(|| {
                    self.segments
                        .last()
                        .filter(|s| s.generated.end == range.start)
                })?;
            let at = segment.original.range().start
                + range.start.saturating_sub(segment.generated.start);
            return Some(OriginalSpans::one(Some(original.span(at..at).ok()?)));
        }
        Some(OriginalSpans {
            state: SpanState::Many {
                original,
                segments: self.segments.iter(),
                range,
            },
        })
    }
}
pub struct OriginalSpans<'a> {
    state: SpanState<'a>,
}
enum SpanState<'a> {
    One(Option<Span>),
    Many {
        original: &'a SourceSnapshot,
        segments: std::slice::Iter<'a, Segment>,
        range: Range<usize>,
    },
}
impl OriginalSpans<'_> {
    fn one(value: Option<Span>) -> Self {
        Self {
            state: SpanState::One(value),
        }
    }
}
impl Iterator for OriginalSpans<'_> {
    type Item = Span;
    fn next(&mut self) -> Option<Span> {
        match &mut self.state {
            SpanState::One(span) => span.take(),
            SpanState::Many {
                original,
                segments,
                range,
            } => {
                for segment in segments {
                    let start = range.start.max(segment.generated.start);
                    let end = range.end.min(segment.generated.end);
                    if start < end {
                        let base = segment.original.range().start;
                        return Some(
                            original
                                .span(
                                    base + start - segment.generated.start
                                        ..base + end - segment.generated.start,
                                )
                                .expect("checked original segment and UTF-8 boundaries"),
                        );
                    }
                }
                None
            }
        }
    }
}

/// One checked recorded mapping rebased onto the selected captured originals.
pub struct ExampleProjection<'a> {
    segments: CheckedSegments<'a>,
    original: &'a SourceSnapshot,
    generated: &'a SourceSnapshot,
    origin: Span,
}
impl<'a> ExampleProjection<'a> {
    pub fn new(
        recorded_original: &'a SourceSnapshot,
        recorded_generated: &'a SourceSnapshot,
        segments: &'a [Segment],
        origin: Span,
        original: &'a SourceSnapshot,
        generated: &'a SourceSnapshot,
    ) -> Option<Self> {
        if original.name() != recorded_original.name()
            || original.text() != recorded_original.text()
            || generated.name() != recorded_generated.name()
            || generated.text() != recorded_generated.text()
        {
            return None;
        }
        recorded_original.slice(origin).ok()?;
        Some(Self {
            segments: CheckedSegments::new(recorded_original, recorded_generated.text(), segments)?,
            original,
            generated,
            origin: original.span(origin.range()).ok()?,
        })
    }
    pub(super) fn admit(&self, sources: &SourceMap) -> Result<(), WireError> {
        for source in [self.original, self.generated] {
            let physical = sources
                .physical_get((source.file(), source.revision()))
                .ok_or_else(|| invalid("example projection physical source"))?;
            if !std::ptr::eq(physical.snapshot.as_ref(), source) {
                return Err(invalid("example projection original owner"));
            }
        }
        Ok(())
    }
    pub(super) fn is_generated(&self, at: Span) -> bool {
        at.file() == self.generated.file() && at.revision() == self.generated.revision()
    }
    pub(super) fn spans(&self, sources: &SourceMap, at: Span) -> Option<OriginalSpans<'a>> {
        if self.is_generated(at) {
            self.segments.spans_at(at.range(), self.original)
        } else {
            sources
                .physical_get((at.file(), at.revision()))?
                .snapshot
                .slice(at)
                .ok()?;
            Some(OriginalSpans::one(Some(at)))
        }
    }
}

impl ExampleProjection<'_> {
    pub(super) fn original(&self) -> &SourceSnapshot {
        self.original
    }
    pub(super) fn origin(&self) -> Span {
        self.origin
    }
}
#[cfg(test)]
mod tests;
