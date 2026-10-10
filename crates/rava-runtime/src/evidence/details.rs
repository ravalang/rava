//! Exhaustive field selection for the registered reason families.
use super::{
    evidence_error,
    families::{self, Carrier, Family, FamilyDescriptor},
    managed::{Projector, RelatedWork},
};
use crate::RuntimeError;
use rava_source::{
    diagnostic::{FactValue, Knowledge},
    evidence::{OmissionCause, PersistenceProgress},
};

impl Projector<'_, '_> {
    pub(super) fn details(
        &mut self,
        value: u64,
        kind: u32,
        descriptor: &FamilyDescriptor,
        root: usize,
        depth: usize,
    ) -> Result<(), RuntimeError> {
        if self.builder.stopped() {
            return Ok(());
        }
        use Family::*;
        match descriptor.family {
            ArithmeticIssue | AssessmentIssue | AudioIssue | CalendarIssue | ClockIssue
            | CloseIssue | ConfidenceIssue | DecodeIssue | FloatIssue | FormatIssue
            | InitializationIssue | JsonIssue | OpenIssue | PathIssue | RangeIssue
            | SeriesIssue | StreamIssue | TimeIssue => Ok(()),
            DuplicateKey | String => self.omitted(OmissionCause::Protected),
            RuleViolation | Concern => {
                let subject = if descriptor.family == RuleViolation {
                    Some(self.runtime.field_kind(kind, 0)?)
                } else {
                    None
                };
                self.runtime
                    .project_rule_details(value, kind, subject, &mut self.builder)
            }
            BatchIssues => {
                let (list, list_kind) = self.field(value, kind, 0)?;
                self.defer_related(RelatedWork {
                    value: list,
                    kind: list_kind,
                    depth,
                    settled: false,
                })
            }
            FileReadIssue => {
                if let Some((_partial, partial_kind, case)) = self.payload(value, kind)? {
                    match case {
                        4 => {
                            self.carrier(partial_kind, Carrier::PartialRead)?;
                            self.omitted(OmissionCause::Protected)?;
                        }
                        5 => self.omitted(OmissionCause::Protected)?,
                        _ => return Err(RuntimeError::InvalidKind),
                    }
                }
                Ok(())
            }
            FileWriteIssue => {
                if let Some((value, kind, case)) = self.payload(value, kind)? {
                    match case {
                        5 => self.write_progress(value, kind)?,
                        6 => self.omitted(OmissionCause::Protected)?,
                        _ => return Err(RuntimeError::InvalidKind),
                    }
                }
                Ok(())
            }
            PendingSpeechIssue => {
                if self.payload(value, kind)?.is_some() {
                    self.omitted(OmissionCause::Protected)?;
                }
                Ok(())
            }
            SpeechIssue | TextServiceIssue | MailIssue => {
                self.service_failure(value, kind, descriptor.family, root, depth)
            }
            TextIssue => {
                if self.payload(value, kind)?.is_some() {
                    self.omitted(OmissionCause::Protected)?;
                }
                Ok(())
            }
            SchemaIssue => {
                if let Some((_, kind, _)) = self.payload(value, kind)? {
                    self.carrier(kind, Carrier::SchemaDiagnostic)?;
                    self.omitted(OmissionCause::Protected)?;
                }
                Ok(())
            }
            SelectionIssue => {
                if let Some((value, kind, _)) = self.payload(value, kind)? {
                    self.carrier(kind, Carrier::SelectionAmbiguity)?;
                    let (count, count_kind) = self.field(value, kind, 0)?;
                    if self.quantity("selection count", count, count_kind)? {
                        self.omitted(OmissionCause::Protected)?;
                    }
                }
                Ok(())
            }
            SelectorIssue => {
                let (value, kind, _) = self
                    .payload(value, kind)?
                    .ok_or(RuntimeError::InvalidKind)?;
                self.carrier(kind, Carrier::SelectorError)?;
                let (offset, offset_kind) = self.field(value, kind, 0)?;
                if self.quantity("selector byte offset", offset, offset_kind)? {
                    self.omitted(OmissionCause::Protected)?;
                }
                Ok(())
            }
            StringRangeIssue | StringSearchIssue => {
                let (value, kind, case) = self
                    .payload(value, kind)?
                    .ok_or(RuntimeError::InvalidKind)?;
                let (carrier, fields): (_, &[&'static str]) = match (descriptor.family, case) {
                    (StringRangeIssue, 0) => (
                        Carrier::ReversedStringRange,
                        &["string start", "string until"],
                    ),
                    (StringRangeIssue, 1) => (
                        Carrier::OutsideStringRange,
                        &["string start", "string until", "string length"],
                    ),
                    (StringSearchIssue, 0) => (
                        Carrier::OutsideStringSearch,
                        &["string start", "string length"],
                    ),
                    _ => return Err(RuntimeError::InvalidKind),
                };
                self.carrier(kind, carrier)?;
                for (index, domain) in fields.iter().enumerate() {
                    let (number, number_kind) = self.field(value, kind, index)?;
                    if !self.quantity(domain, number, number_kind)? {
                        break;
                    }
                }
                Ok(())
            }
            ArgumentIssue => {
                if let Some((value, kind, _)) = self.payload(value, kind)? {
                    self.quantity("argument index", value, kind)?;
                }
                Ok(())
            }
            FieldIssue => self.codec_issue(value, kind),
            TaskIssue => {
                if let Some((value, kind, case)) = self.payload(value, kind)? {
                    match case {
                        2 => self.batch_progress(value, kind, depth)?,
                        3 => {
                            self.carrier(kind, Carrier::InterruptedBatch)?;
                            self.omitted(OmissionCause::Protected)?;
                            if !self.builder.stopped() {
                                let (value, kind) = self.field(value, kind, 1)?;
                                self.batch_progress(value, kind, depth)?;
                            }
                        }
                        _ => return Err(RuntimeError::InvalidKind),
                    }
                }
                Ok(())
            }
        }
    }
    fn service_failure(
        &mut self,
        value: u64,
        kind: u32,
        family: Family,
        root: usize,
        depth: usize,
    ) -> Result<(), RuntimeError> {
        let Some((value, kind, case)) = self.payload(value, kind)? else {
            return Ok(());
        };
        match case {
            4 => self.omitted(OmissionCause::Protected),
            6 | 7 => self.service_progress(value, kind),
            8 => {
                let (carrier, termination_index, commitment_index) = match family {
                    Family::SpeechIssue => (Carrier::PartialTranscript, 2, 3),
                    Family::TextServiceIssue => (Carrier::PartialSummary, 2, 3),
                    Family::MailIssue => (Carrier::PartialDelivery, 1, 2),
                    _ => return Err(RuntimeError::InvalidKind),
                };
                self.carrier(kind, carrier)?;
                self.omitted(OmissionCause::Protected)?;
                if self.builder.stopped() {
                    return Ok(());
                }
                let (termination, termination_kind) = self.field(value, kind, termination_index)?;
                self.carrier(termination_kind, Carrier::TerminationReason)?;
                self.causal(root, termination, termination_kind, depth)?;
                if !self.builder.stopped() {
                    let (value, kind) = self.field(value, kind, commitment_index)?;
                    self.service_progress(value, kind)?;
                }
                Ok(())
            }
            11 if family == Family::SpeechIssue => {
                self.carrier(kind, Carrier::PendingTranscription)?;
                self.omitted(OmissionCause::Protected)?;
                if !self.builder.stopped() {
                    let (value, kind) = self.field(value, kind, 1)?;
                    self.causal(root, value, kind, depth)?;
                }
                Ok(())
            }
            10 | 11 => self.omitted(OmissionCause::Protected),
            _ => Err(RuntimeError::InvalidKind),
        }
    }
    pub(super) fn context_details(
        &mut self,
        value: u64,
        kind: u32,
        depth: usize,
    ) -> Result<(), RuntimeError> {
        if self.builder.stopped() {
            return Ok(());
        }
        if depth > rava_source::evidence::MAX_DEPTH {
            self.omitted(OmissionCause::Limit)?;
            return Ok(());
        }
        if kind == 2 {
            return Ok(());
        }
        if self.runtime.role(kind) == 1 {
            self.work(1)?;
            let node = self.runtime.variant(value, kind)?;
            match node.case {
                1 => {
                    self.builder
                        .public_name("Absent", "context option", self.context.declaration)
                        .map_err(evidence_error)?;
                }
                0 => {
                    let payload = node.payload.ok_or(RuntimeError::InvalidKind)?;
                    let payload_kind = self.runtime.payload_kind(kind, 0)?;
                    if self
                        .builder
                        .public_name("Present", "context option", self.context.declaration)
                        .map_err(evidence_error)?
                        .is_some()
                    {
                        self.context_details(payload, payload_kind, depth + 1)?;
                    }
                }
                _ => return Err(RuntimeError::InvalidKind),
            }
            return Ok(());
        }
        let descriptor = self
            .runtime
            .metadata
            .get(&kind)
            .and_then(|m| m.nominal.as_ref())
            .and_then(|n| families::lookup_carrier(&n.declaration));
        match descriptor.map(|d| d.carrier) {
            Some(Carrier::CodecContext) => self.codec_context(value, kind),
            Some(Carrier::WriteState) => self.write_progress(value, kind),
            Some(Carrier::CommitState) => self.service_progress(value, kind),
            Some(Carrier::WriteReceipt) => {
                self.carrier(kind, Carrier::WriteReceipt)?;
                self.omitted(OmissionCause::Protected)?;
                if self.builder.stopped() {
                    return Ok(());
                }
                let (persistence, persistence_kind) = self.field(value, kind, 3)?;
                self.carrier(persistence_kind, Carrier::Persistence)?;
                let completed = match self.runtime.variant(persistence, persistence_kind)?.case {
                    0 => PersistenceProgress::Accepted,
                    1 => PersistenceProgress::Written,
                    2 => PersistenceProgress::Durable,
                    _ => return Err(RuntimeError::InvalidKind),
                };
                self.builder
                    .push(
                        &FactValue::PersistenceProgress { completed },
                        None,
                        Knowledge::Established,
                    )
                    .map_err(evidence_error)?;
                Ok(())
            }
            _ => self.omitted(OmissionCause::Protected),
        }
    }
}
