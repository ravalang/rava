//! Typed observation of retained results, before execution settlement.
use crate::{Runtime, RuntimeError};
use rava_core::{TypeRole, entry::Assertion};
use rava_source::{
    Diagnostic, Label, Span,
    diagnostic::{Fact, FactValue, Knowledge, Reason, SourcePresentation},
    evidence::{EvidenceBuilder, EvidenceError, MAX_FACTS, MAX_FIELD_BYTES, OmissionCause},
    identity::{ModuleIdentity, PublicOperationIdentity, SymbolKey},
};

mod batch;
mod codec;
#[cfg(test)]
mod coverage_tests;
mod details;
mod families;
mod identity;
mod managed;
#[cfg(test)]
mod managed_tests;
#[cfg(test)]
mod tests;
mod text;
mod values;

pub struct ProjectionContext<'a> {
    pub snapshot: Option<&'a str>,
    pub declaration: Option<Span>,
    pub operation: Option<&'a PublicOperationIdentity>,
}

#[derive(Debug)]
pub enum TestAssertion {
    Passed,
    Failed(Box<Diagnostic>),
}

fn evidence_error(error: EvidenceError) -> RuntimeError {
    match error {
        EvidenceError::Allocation => RuntimeError::allocation("diagnostic evidence", None),
        EvidenceError::Limit => {
            RuntimeError::budget("diagnostic evidence bytes", MAX_FIELD_BYTES as u64, None)
        }
        EvidenceError::Invalid(_) => RuntimeError::InvalidKind,
    }
}

fn rule_name_matches(key: &SymbolKey, observed: &str) -> bool {
    let domain = match &key.module {
        ModuleIdentity::Project { domain }
        | ModuleIdentity::Local { domain, .. }
        | ModuleIdentity::Published { domain, .. }
        | ModuleIdentity::Standard { domain, .. } => Some(domain.as_str()),
        ModuleIdentity::Standalone { domain } => domain.as_deref(),
        ModuleIdentity::Core { .. } => None,
    };
    let mut parts = domain
        .into_iter()
        .chain(key.name.iter().map(String::as_str));
    let mut rest = observed;
    let Some(first) = parts.next() else {
        return false;
    };
    let Some(suffix) = rest.strip_prefix(first) else {
        return false;
    };
    rest = suffix;
    for part in parts {
        let Some(suffix) = rest.strip_prefix('.').and_then(|s| s.strip_prefix(part)) else {
            return false;
        };
        rest = suffix;
    }
    rest.is_empty()
}

impl Runtime {
    /// Inspect the checked assertion result without rendering application data.
    /// The caller retains this answer before invoking `finish_test`.
    pub fn observe_test_result(
        &mut self,
        value: u64,
        kind: u32,
        assertion: Assertion,
        context: &ProjectionContext<'_>,
    ) -> Result<TestAssertion, RuntimeError> {
        self.task_checkpoint()?;
        self.tick()?;
        self.validate_value(value, kind)?;
        let reason = match assertion {
            Assertion::Bool if kind == 1 => {
                if value == 1 {
                    return Ok(TestAssertion::Passed);
                }
                Reason::TestAssertionFalse
            }
            Assertion::Rule
                if self.schemas_sealed && self.role(kind) == TypeRole::Outcome as u8 =>
            {
                let success = self.payload_kind(kind, 0)?;
                let failure = self.payload_kind(kind, 1)?;
                if self.variant_schema(kind)?.cases.len() != 2
                    || self.role(success) != TypeRole::Validated as u8
                    || self.role(failure) != TypeRole::RuleViolation as u8
                    || self.field_kind(success, 0)? != self.field_kind(failure, 0)?
                {
                    return Err(RuntimeError::InvalidKind);
                }
                if self.variant(value, kind)?.case == 0 {
                    return Ok(TestAssertion::Passed);
                }
                Reason::TestRuleViolation
            }
            Assertion::Assessment
                if self.schemas_sealed && self.role(kind) == TypeRole::Assessment as u8 =>
            {
                let list = self.field_kind(kind, 1)?;
                let (_, element) = self.list_shape(list)?;
                if self.role(element) != TypeRole::Concern as u8 {
                    return Err(RuntimeError::InvalidKind);
                }
                if self.variant(self.rf(value, kind, 1)?, list)?.case == 0 {
                    return Ok(TestAssertion::Passed);
                }
                Reason::TestConcerns
            }
            _ => return Err(RuntimeError::InvalidKind),
        };
        let temporary = self.collection_temporary;
        let result = (|| {
            // The builder reserves its fixed fact/edge tables. Field bytes and
            // identity scratch are admitted before the corresponding copies.
            self.temporary(MAX_FACTS, std::mem::size_of::<Fact>() + 64)?;
            self.temporary(3, MAX_FIELD_BYTES)?;
            let mut builder = EvidenceBuilder::new(reason).map_err(evidence_error)?;
            builder.source_presentation(SourcePresentation::LocationOnly);
            let mut identities = identity::Identities::new();
            match assertion {
                Assertion::Bool => {
                    builder
                        .push(
                            &FactValue::Requirement {
                                rule: "test assertion".into(),
                                detail: "The test returned false.".into(),
                            },
                            None,
                            Knowledge::Established,
                        )
                        .map_err(evidence_error)?;
                }
                Assertion::Rule => {
                    let failure = self.payload_kind(kind, 1)?;
                    let payload = self
                        .variant(value, kind)?
                        .payload
                        .ok_or(RuntimeError::InvalidKind)?;
                    self.project_rule_failure(
                        payload,
                        failure,
                        self.field_kind(failure, 0)?,
                        &mut builder,
                        &mut identities,
                        context,
                    )?;
                }
                Assertion::Assessment => {
                    let list = self.field_kind(kind, 1)?;
                    let (link, element) = self.list_shape(list)?;
                    let mut cursor = self.rf(value, kind, 1)?;
                    loop {
                        self.tick()?;
                        let node = self.variant(cursor, list)?;
                        if node.case == 0 || builder.stopped() {
                            break;
                        }
                        let pair = node.payload.ok_or(RuntimeError::InvalidKind)?;
                        let concern = self.rf(pair, link, 0)?;
                        self.project_rule_failure(
                            concern,
                            element,
                            self.field_kind(kind, 0)?,
                            &mut builder,
                            &mut identities,
                            context,
                        )?;
                        if builder.stopped() {
                            break;
                        }
                        cursor = self.rf(pair, link, 1)?;
                    }
                }
            }
            let message = match assertion {
                Assertion::Bool => "The test returned false.",
                Assertion::Rule => "The test returned a rule violation.",
                Assertion::Assessment => "The test returned concerns.",
            };
            let mut diagnostic = builder
                .finish_diagnostic("E_TEST", message, std::iter::empty())
                .map_err(evidence_error)?;
            diagnostic.rule = Some("R068");
            if let Some(span) = context.declaration {
                diagnostic.labels.push(Label {
                    span,
                    message: String::new(),
                    primary: true,
                });
            }
            Ok(TestAssertion::Failed(Box::new(diagnostic)))
        })();
        self.collection_temporary = temporary;
        result
    }

    fn project_rule_failure(
        &mut self,
        value: u64,
        kind: u32,
        subject: u32,
        builder: &mut EvidenceBuilder,
        identities: &mut identity::Identities,
        context: &ProjectionContext<'_>,
    ) -> Result<(), RuntimeError> {
        self.tick()?;
        if builder.stopped() {
            return Ok(());
        }
        if let Some(ty) = identities.project(self, kind, context.snapshot, builder)? {
            builder.reason(&ty, None, None).map_err(evidence_error)?;
        }
        if builder.stopped() {
            return Ok(());
        }
        self.project_rule_details(value, kind, Some(subject), builder)
    }

    fn project_rule_details(
        &mut self,
        value: u64,
        kind: u32,
        subject: Option<u32>,
        builder: &mut EvidenceBuilder,
    ) -> Result<(), RuntimeError> {
        if builder.stopped() {
            return Ok(());
        }
        let offset = usize::from(self.role(kind) == TypeRole::RuleViolation as u8);
        let name_handle = self.rf(value, kind, offset)?;
        let fingerprint_handle = self.rf(value, kind, offset + 1)?;
        // A rule report is an ordinary value. Match its atomic identity to the
        // compiler's retained public rule descriptor before disclosing it.
        let mut matched = None;
        for index in 0..self.rules.len() {
            let charge = self.rules[index].1;
            for _ in 0..charge {
                self.tick()?;
            }
            let (rule, _) = &self.rules[index];
            if subject.is_none_or(|subject| rule.subject == subject)
                && rule.fingerprint == self.get_string(fingerprint_handle)?
                && rule_name_matches(&rule.key, self.get_string(name_handle)?)
            {
                matched = Some(rule.public);
                break;
            }
        }
        if matched == Some(true) {
            builder
                .rule_result(
                    self.get_string(name_handle)?,
                    self.get_string(fingerprint_handle)?,
                    false,
                    None,
                )
                .map_err(evidence_error)?;
            if !builder.stopped() {
                let explanation_kind = self.field_kind(kind, offset + 2)?;
                let explanation = self.rf(value, kind, offset + 2)?;
                let prefix = text::explanation(
                    self,
                    explanation,
                    explanation_kind,
                    builder.remaining_bytes().saturating_sub(5),
                )?;
                builder
                    .presentation_note(&prefix.text, prefix.clipped)
                    .map_err(evidence_error)?;
            }
        } else {
            builder
                .omit(
                    if matched == Some(false) {
                        OmissionCause::Protected
                    } else {
                        OmissionCause::Unavailable
                    },
                    None,
                )
                .map_err(evidence_error)?;
        }
        if !builder.stopped() {
            // The subject and unselected Text metadata remain protected.
            builder
                .omit(OmissionCause::Protected, None)
                .map_err(evidence_error)?;
        }
        Ok(())
    }

    /// Settle a previously observed test result without sending it to stdout.
    pub fn finish_test(&mut self, result: u64, kind: u32) -> Result<(), RuntimeError> {
        if self.leaked_stream || !self.open_streams.is_empty() {
            return Err(RuntimeError::Host(rava_host::HostError::resource(
                "finish test",
                "Stream",
                "an unclosed stream remains",
                "Close every stream on each completion path, including recovery branches.",
            )));
        }
        if !self.frames.is_empty() || !self.pending.is_empty() {
            return Err(RuntimeError::Internal(
                crate::checks::Check::ExecutionHasUnsettledAllocationFrames,
            ));
        }
        self.validate_value(result, kind)?;
        for handle in std::mem::take(&mut self.roots) {
            self.release(handle)?;
        }
        if self.live != 0 {
            return Err(RuntimeError::Internal(
                crate::checks::Check::UnrootedValuesRemainAfterExecution,
            ));
        }
        Ok(())
    }
}
