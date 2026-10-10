//! Closed AudioIssue projection without media payloads or native buffers.
use crate::AudioIssue;
use rava_source::{
    Span,
    evidence::{EvidenceBuilder, EvidenceError, ReasonIdentity},
};

pub fn audio_issue(
    issue: &AudioIssue,
    identity: ReasonIdentity<'_>,
    report: &mut EvidenceBuilder,
    origin: Option<Span>,
) -> Result<Option<usize>, EvidenceError> {
    if report.stopped() {
        return Ok(None);
    }
    let (case, name) = match issue {
        AudioIssue::UnsupportedContainer => (0, "UnsupportedContainer"),
        AudioIssue::UnsupportedCodec => (1, "UnsupportedCodec"),
        AudioIssue::MalformedMedia => (2, "MalformedMedia"),
        AudioIssue::LimitExceeded => (3, "LimitExceeded"),
        AudioIssue::AmbiguousTracks => (4, "AmbiguousTracks"),
    };
    identity.project_case(report, case, name, origin)
}
