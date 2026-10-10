//! Exact example-to-comment byte mapping; stripped prefixes are never spanned.
use rava_diagnostics::test_sources::example::CheckedSegments;
pub use rava_diagnostics::test_sources::example::Segment;
use rava_source::{SourceSnapshot, Span};
use std::ops::Range;

/// Crossing ranges retain one span per content segment; boundary anchors retain
/// the next content line and the final end retains the last segment.
pub fn original_spans(
    source: &SourceSnapshot,
    generated: &str,
    segments: &[Segment],
    range: Range<usize>,
) -> Option<Vec<Span>> {
    Some(
        CheckedSegments::new(source, generated, segments)?
            .spans(range)?
            .collect(),
    )
}
