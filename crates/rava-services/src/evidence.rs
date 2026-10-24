//! Explicit projection of retained service results. Provider content, receipts,
//! retry schedules and recipient details remain protected.
use crate::contracts::*;
use rava_source::{
    Span,
    diagnostic::{FactValue, Knowledge},
    evidence::{EvidenceBuilder, EvidenceError, OmissionCause, ReasonIdentity, ServiceProgress},
};

/// Identities are supplied from the checked type table, including generic
/// arguments. Missing supporting descriptors produce Unavailable evidence.
#[derive(Clone, Copy)]
pub struct ServiceIdentities<'a> {
    pub reason: ReasonIdentity<'a>,
    pub termination: Option<ReasonIdentity<'a>>,
    pub pending: Option<ReasonIdentity<'a>>,
}

pub fn initialization(
    value: &InitializationIssue,
    identity: ReasonIdentity<'_>,
    report: &mut EvidenceBuilder,
    source: Option<Span>,
) -> Result<Option<usize>, EvidenceError> {
    if report.stopped() {
        return Ok(None);
    }
    let (case, name) = match value {
        InitializationIssue::AdapterUnavailable => (0, "AdapterUnavailable"),
        InitializationIssue::MissingCredential => (1, "MissingCredential"),
        InitializationIssue::IncompatibleVersion => (2, "IncompatibleVersion"),
        InitializationIssue::InvalidConfiguration => (3, "InvalidConfiguration"),
        InitializationIssue::Denied => (4, "Denied"),
        InitializationIssue::UnsupportedFeature => (5, "UnsupportedFeature"),
    };
    identity.project_case(report, case, name, source)
}

pub fn commitment(
    value: &CommitState,
    report: &mut EvidenceBuilder,
    source: Option<Span>,
) -> Result<Option<usize>, EvidenceError> {
    if report.stopped() {
        return Ok(None);
    }
    let state = match value {
        CommitState::NotSubmitted => ServiceProgress::NotSubmitted,
        CommitState::Rejected => ServiceProgress::Rejected,
        CommitState::Acknowledged(_) => ServiceProgress::Acknowledged,
        CommitState::Unknown => ServiceProgress::Unknown,
    };
    let receipt_present = matches!(value, CommitState::Acknowledged(_));
    let root = report.push(
        &FactValue::ServiceProgress {
            state,
            receipt_present,
        },
        source,
        Knowledge::Established,
    )?;
    if root.is_some() && receipt_present {
        report.omit(OmissionCause::Protected, None)?;
    }
    Ok(root.filter(|&index| index < report.fact_count()))
}

fn termination(
    value: &TerminationReason,
    identity: Option<ReasonIdentity<'_>>,
    parent: usize,
    report: &mut EvidenceBuilder,
    source: Option<Span>,
) -> Result<(), EvidenceError> {
    let Some(identity) = identity else {
        return report.omit(OmissionCause::Unavailable, None);
    };
    let (case, name) = match value {
        TerminationReason::Cancelled => (0, "Cancelled"),
        TerminationReason::DeadlineExceeded => (1, "DeadlineExceeded"),
        TerminationReason::Truncated => (2, "Truncated"),
        TerminationReason::ProviderStopped => (3, "ProviderStopped"),
    };
    if let Some(cause) = identity.project_case(report, case, name, source)?
        && parent < report.fact_count()
    {
        report.cause(parent, cause)?;
    }
    Ok(())
}

pub fn pending<Duration, Instant>(
    value: &PendingSpeechIssue<Duration, Instant>,
    identity: ReasonIdentity<'_>,
    report: &mut EvidenceBuilder,
    source: Option<Span>,
) -> Result<Option<usize>, EvidenceError> {
    if report.stopped() {
        return Ok(None);
    }
    let (case, name) = match value {
        PendingSpeechIssue::RateLimited(_) => (0, "RateLimited"),
        PendingSpeechIssue::Unavailable => (1, "Unavailable"),
        PendingSpeechIssue::InvalidResponse => (2, "InvalidResponse"),
        PendingSpeechIssue::Other(_) => (3, "Other"),
        PendingSpeechIssue::QuotaExhausted => (4, "QuotaExhausted"),
    };
    let root = identity.project_case(report, case, name, source)?;
    if root.is_none() {
        return Ok(None);
    }
    match value {
        PendingSpeechIssue::RateLimited(_) => report.omit(OmissionCause::Protected, None)?,
        PendingSpeechIssue::Other(code) => {
            report.public_name(&code.code, "safe service code", source)?;
        }
        PendingSpeechIssue::Unavailable
        | PendingSpeechIssue::InvalidResponse
        | PendingSpeechIssue::QuotaExhausted => {}
    }
    Ok(root.filter(|&index| index < report.fact_count()))
}

pub fn speech<Text, Duration, Instant>(
    value: &SpeechIssue<Text, Duration, Instant>,
    identities: ServiceIdentities<'_>,
    report: &mut EvidenceBuilder,
    source: Option<Span>,
) -> Result<Option<usize>, EvidenceError> {
    if report.stopped() {
        return Ok(None);
    }
    let (case, name) = match value {
        SpeechIssue::UnsupportedFeature => (0, "UnsupportedFeature"),
        SpeechIssue::UnsupportedLanguage => (1, "UnsupportedLanguage"),
        SpeechIssue::InvalidCredential => (2, "InvalidCredential"),
        SpeechIssue::Denied => (3, "Denied"),
        SpeechIssue::RateLimited(_) => (4, "RateLimited"),
        SpeechIssue::Unavailable => (5, "Unavailable"),
        SpeechIssue::DeadlineExceeded(_) => (6, "DeadlineExceeded"),
        SpeechIssue::Cancelled(_) => (7, "Cancelled"),
        SpeechIssue::Incomplete(_) => (8, "Incomplete"),
        SpeechIssue::InvalidResponse => (9, "InvalidResponse"),
        SpeechIssue::Other(_) => (10, "Other"),
        SpeechIssue::Pending(_) => (11, "Pending"),
        SpeechIssue::QuotaExhausted => (12, "QuotaExhausted"),
    };
    let Some(root) = identities.reason.project_case(report, case, name, source)? else {
        return Ok(None);
    };
    match value {
        SpeechIssue::DeadlineExceeded(state) | SpeechIssue::Cancelled(state) => {
            commitment(state, report, source)?;
        }
        SpeechIssue::Incomplete(partial) => {
            report.omit(OmissionCause::Protected, None)?;
            if report.stopped() {
                return Ok((root < report.fact_count()).then_some(root));
            }
            termination(
                &partial.reason,
                identities.termination,
                root,
                report,
                source,
            )?;
            if !report.stopped() {
                commitment(&partial.commitment, report, source)?;
            }
        }
        SpeechIssue::Pending(value) => {
            report.omit(OmissionCause::Protected, None)?;
            if report.stopped() {
                return Ok((root < report.fact_count()).then_some(root));
            }
            if let Some(identity) = identities.pending {
                if let Some(cause) = pending(&value.issue, identity, report, source)?
                    && root < report.fact_count()
                {
                    report.cause(root, cause)?;
                }
            } else {
                report.omit(OmissionCause::Unavailable, None)?;
            }
        }
        SpeechIssue::RateLimited(_) => report.omit(OmissionCause::Protected, None)?,
        SpeechIssue::Other(code) => {
            report.public_name(&code.code, "safe service code", source)?;
        }
        SpeechIssue::UnsupportedFeature
        | SpeechIssue::UnsupportedLanguage
        | SpeechIssue::InvalidCredential
        | SpeechIssue::Denied
        | SpeechIssue::Unavailable
        | SpeechIssue::InvalidResponse
        | SpeechIssue::QuotaExhausted => {}
    }
    Ok((root < report.fact_count()).then_some(root))
}

pub fn text<Text, Duration, Instant>(
    value: &TextServiceIssue<Text, Duration, Instant>,
    identities: ServiceIdentities<'_>,
    report: &mut EvidenceBuilder,
    source: Option<Span>,
) -> Result<Option<usize>, EvidenceError> {
    if report.stopped() {
        return Ok(None);
    }
    let (case, name) = match value {
        TextServiceIssue::UnsupportedFeature => (0, "UnsupportedFeature"),
        TextServiceIssue::UnsupportedLanguage => (1, "UnsupportedLanguage"),
        TextServiceIssue::InvalidCredential => (2, "InvalidCredential"),
        TextServiceIssue::Denied => (3, "Denied"),
        TextServiceIssue::RateLimited(_) => (4, "RateLimited"),
        TextServiceIssue::Unavailable => (5, "Unavailable"),
        TextServiceIssue::DeadlineExceeded(_) => (6, "DeadlineExceeded"),
        TextServiceIssue::Cancelled(_) => (7, "Cancelled"),
        TextServiceIssue::Incomplete(_) => (8, "Incomplete"),
        TextServiceIssue::Refused => (9, "Refused"),
        TextServiceIssue::InvalidResponse => (10, "InvalidResponse"),
        TextServiceIssue::Other(_) => (11, "Other"),
        TextServiceIssue::QuotaExhausted => (12, "QuotaExhausted"),
    };
    let Some(root) = identities.reason.project_case(report, case, name, source)? else {
        return Ok(None);
    };
    match value {
        TextServiceIssue::DeadlineExceeded(state) | TextServiceIssue::Cancelled(state) => {
            commitment(state, report, source)?;
        }
        TextServiceIssue::Incomplete(partial) => {
            report.omit(OmissionCause::Protected, None)?;
            if report.stopped() {
                return Ok((root < report.fact_count()).then_some(root));
            }
            termination(
                &partial.reason,
                identities.termination,
                root,
                report,
                source,
            )?;
            if !report.stopped() {
                commitment(&partial.commitment, report, source)?;
            }
        }
        TextServiceIssue::RateLimited(_) => report.omit(OmissionCause::Protected, None)?,
        TextServiceIssue::Other(code) => {
            report.public_name(&code.code, "safe service code", source)?;
        }
        TextServiceIssue::UnsupportedFeature
        | TextServiceIssue::UnsupportedLanguage
        | TextServiceIssue::InvalidCredential
        | TextServiceIssue::Denied
        | TextServiceIssue::Unavailable
        | TextServiceIssue::Refused
        | TextServiceIssue::InvalidResponse
        | TextServiceIssue::QuotaExhausted => {}
    }
    Ok((root < report.fact_count()).then_some(root))
}

pub fn mail<Duration, Instant>(
    value: &MailIssue<Duration, Instant>,
    identities: ServiceIdentities<'_>,
    report: &mut EvidenceBuilder,
    source: Option<Span>,
) -> Result<Option<usize>, EvidenceError> {
    if report.stopped() {
        return Ok(None);
    }
    let (case, name) = match value {
        MailIssue::InvalidRecipient => (0, "InvalidRecipient"),
        MailIssue::InvalidDocument => (1, "InvalidDocument"),
        MailIssue::InvalidCredential => (2, "InvalidCredential"),
        MailIssue::Denied => (3, "Denied"),
        MailIssue::RateLimited(_) => (4, "RateLimited"),
        MailIssue::Unavailable => (5, "Unavailable"),
        MailIssue::DeadlineExceeded(_) => (6, "DeadlineExceeded"),
        MailIssue::Cancelled(_) => (7, "Cancelled"),
        MailIssue::Incomplete(_) => (8, "Incomplete"),
        MailIssue::InvalidResponse => (9, "InvalidResponse"),
        MailIssue::Other(_) => (10, "Other"),
        MailIssue::UnsupportedFeature => (11, "UnsupportedFeature"),
        MailIssue::IdempotencyConflict => (12, "IdempotencyConflict"),
        MailIssue::QuotaExhausted => (13, "QuotaExhausted"),
    };
    let Some(root) = identities.reason.project_case(report, case, name, source)? else {
        return Ok(None);
    };
    match value {
        MailIssue::DeadlineExceeded(state) | MailIssue::Cancelled(state) => {
            commitment(state, report, source)?;
        }
        MailIssue::Incomplete(partial) => {
            report.omit(OmissionCause::Protected, None)?;
            if report.stopped() {
                return Ok((root < report.fact_count()).then_some(root));
            }
            termination(
                &partial.reason,
                identities.termination,
                root,
                report,
                source,
            )?;
            if !report.stopped() {
                commitment(&partial.commitment, report, source)?;
            }
        }
        MailIssue::RateLimited(_) => report.omit(OmissionCause::Protected, None)?,
        MailIssue::Other(code) => {
            report.public_name(&code.code, "safe service code", source)?;
        }
        MailIssue::InvalidRecipient
        | MailIssue::InvalidDocument
        | MailIssue::InvalidCredential
        | MailIssue::Denied
        | MailIssue::Unavailable
        | MailIssue::InvalidResponse
        | MailIssue::UnsupportedFeature
        | MailIssue::IdempotencyConflict
        | MailIssue::QuotaExhausted => {}
    }
    Ok((root < report.fact_count()).then_some(root))
}
