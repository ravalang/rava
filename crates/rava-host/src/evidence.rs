//! Typed projection of retained file results. Payload bytes, paths and hashes
//! remain protected; a write's completion state comes only from its WriteState.
use crate::{Persistence, ReadIssue, WriteIssue, WriteState};
use rava_source::{
    Span,
    diagnostic::{FactValue, Knowledge},
    evidence::{
        EvidenceBuilder, EvidenceError, Natural, OmissionCause, PersistenceProgress,
        ReasonIdentity, WriteProgress,
    },
};

pub fn file_read(
    value: &ReadIssue,
    identity: ReasonIdentity<'_>,
    report: &mut EvidenceBuilder,
    origin: Option<Span>,
) -> Result<Option<usize>, EvidenceError> {
    if report.stopped() {
        return Ok(None);
    }
    let (case, name) = match value {
        ReadIssue::Missing => (0, "Missing"),
        ReadIssue::Denied => (1, "Denied"),
        ReadIssue::TooLarge => (2, "TooLarge"),
        ReadIssue::InvalidPath => (3, "InvalidPath"),
        ReadIssue::Interrupted(_) => (4, "Interrupted"),
        ReadIssue::Other(_) => (5, "Other"),
    };
    let root = identity.project_case(report, case, name, origin)?;
    if root.is_none() {
        return Ok(None);
    }
    match value {
        ReadIssue::Interrupted(_) => report.omit(OmissionCause::Protected, None)?,
        ReadIssue::Other(code) => {
            report.public_name(code, "safe file code", origin)?;
        }
        ReadIssue::Missing | ReadIssue::Denied | ReadIssue::TooLarge | ReadIssue::InvalidPath => {}
    }
    Ok(root.filter(|&index| index < report.fact_count()))
}

pub fn file_write(
    value: &WriteIssue,
    identity: ReasonIdentity<'_>,
    report: &mut EvidenceBuilder,
    origin: Option<Span>,
) -> Result<Option<usize>, EvidenceError> {
    if report.stopped() {
        return Ok(None);
    }
    let (case, name) = match value {
        WriteIssue::Denied => (0, "Denied"),
        WriteIssue::AlreadyExists => (1, "AlreadyExists"),
        WriteIssue::Conflict => (2, "Conflict"),
        WriteIssue::TooLarge => (3, "TooLarge"),
        WriteIssue::UnsupportedGuarantee => (4, "UnsupportedGuarantee"),
        WriteIssue::Interrupted(_) => (5, "Interrupted"),
        WriteIssue::Other(_) => (6, "Other"),
    };
    let root = identity.project_case(report, case, name, origin)?;
    if root.is_none() {
        return Ok(None);
    }
    match value {
        WriteIssue::Interrupted(state) => {
            write_progress(state, report, origin)?;
        }
        WriteIssue::Other(code) => {
            report.public_name(code, "safe file code", origin)?;
        }
        WriteIssue::Denied
        | WriteIssue::AlreadyExists
        | WriteIssue::Conflict
        | WriteIssue::TooLarge
        | WriteIssue::UnsupportedGuarantee => {}
    }
    Ok(root.filter(|&index| index < report.fact_count()))
}

pub fn write_progress(
    value: &WriteState,
    report: &mut EvidenceBuilder,
    origin: Option<Span>,
) -> Result<Option<usize>, EvidenceError> {
    if report.stopped() {
        return Ok(None);
    }
    let state = match value {
        WriteState::NoWrite => WriteProgress::NoWrite,
        WriteState::CommitUnknown => WriteProgress::CommitUnknown,
        WriteState::PartialWrite { byte_count, .. } => WriteProgress::PartialWrite {
            bytes: Natural::from_u64(*byte_count as u64),
        },
    };
    let retained = report.push(
        &FactValue::WriteProgress { state },
        origin,
        Knowledge::Established,
    )?;
    if retained.is_some() && matches!(value, WriteState::PartialWrite { .. }) {
        report.omit(OmissionCause::Protected, None)?;
    }
    Ok(retained.filter(|&index| index < report.fact_count()))
}

/// The caller supplies the persistence level actually returned in a receipt,
/// separately from any originally requested level.
pub fn persistence(
    completed: Persistence,
    report: &mut EvidenceBuilder,
    origin: Option<Span>,
) -> Result<Option<usize>, EvidenceError> {
    if report.stopped() {
        return Ok(None);
    }
    let completed = match completed {
        Persistence::Accepted => PersistenceProgress::Accepted,
        Persistence::Written => PersistenceProgress::Written,
        Persistence::Durable => PersistenceProgress::Durable,
    };
    report.push(
        &FactValue::PersistenceProgress { completed },
        origin,
        Knowledge::Established,
    )
}
