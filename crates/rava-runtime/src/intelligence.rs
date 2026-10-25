//! Publish validated service results through the transactional collection boundary.
use super::*;
use rava_services::{contracts::*, intelligence::*};
impl Runtime {
    pub fn set_service_limits(&mut self, limits: ServiceLimits) -> Result<(), RuntimeError> {
        if self.live != 0 {
            return Err(RuntimeError::Host(rava_host::HostError::state(
                "set service limits",
                "execution has allocated live values",
                "Set service limits before starting execution.",
            )));
        }
        limits.validate()?;
        self.service_limits = limits;
        Ok(())
    }
    pub(super) fn intelligence_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        if code == 471 {
            rava_core::summaries::validate_operation(
                self,
                code,
                &args.iter().map(|a| a.1).collect::<Vec<_>>(),
                out,
            )
            .map_err(|e| RuntimeError::Verification(Box::new(e)))?;
            let op = &rava_core::summaries::OPERATIONS[0];
            let allowed = self.effect_frames.last().copied().unwrap_or(0);
            if op.effects & !allowed != 0 {
                return Err(RuntimeError::Host(rava_host::HostError::effects(
                    op.name,
                    effect_names(op.effects),
                    effect_names(allowed),
                )));
            }
        }
        let (provider, provider_kind) = args[1];
        let (grant, token) = *self
            .provider_handles
            .get(&provider)
            .ok_or(RuntimeError::InvalidHandle)?;
        if self.rf(provider, provider_kind, 0)? != grant {
            return Err(RuntimeError::InvalidHandle);
        }
        let mut limits = self.service_limits;
        limits.scratch_bytes = limits.scratch_bytes.min(
            self.heap_budget
                .saturating_sub(self.charged_bytes)
                .saturating_sub(self.collection_temporary),
        );
        if limits.scratch_bytes == 0 {
            return Err(RuntimeError::budget(
                "available service temporary bytes",
                0,
                None,
            ));
        }
        self.task_external_started();
        let cancellation = self.task_cancellation();
        match code {
            104 => {
                let audio = self
                    .audio_values
                    .get(&args[0].0)
                    .ok_or(RuntimeError::InvalidHandle)?;
                let bytes = self.rf(args[0].0, args[0].1, 0)?;
                if !std::sync::Arc::ptr_eq(
                    audio.encoded(),
                    self.byte_buffers
                        .get(&bytes)
                        .ok_or(RuntimeError::InvalidHandle)?,
                ) {
                    return Err(RuntimeError::InvalidHandle);
                }
                let result = self
                    .host
                    .transcribe_audio(token, audio, limits, cancellation);
                match result {
                    Ok(value) => {
                        let value = self.import_transcript(self.payload_kind(out, 0)?, &value)?;
                        self.tagged(out, 0, value)
                    }
                    Err(issue) => {
                        let issue = self.import_speech_issue(self.payload_kind(out, 1)?, issue)?;
                        self.tagged(out, 1, issue)
                    }
                }
            }
            105 | 471 => {
                let projected = self.text_projection(args[0].0, args[0].1)?;
                self.temporary(projected.len(), 1)?;
                limits.scratch_bytes = limits.scratch_bytes.saturating_sub(projected.len());
                let language = self.get_string(self.rf(args[0].0, args[0].1, 1)?)?;
                let options = if code == 471 {
                    let style = match self.variant(args[2].0, args[2].1)?.case {
                        0 => SummaryStyle::Focused,
                        1 => SummaryStyle::Detailed,
                        _ => return Err(RuntimeError::InvalidKind),
                    };
                    let length_value = self.variant(args[3].0, args[3].1)?;
                    let length = match (length_value.case, length_value.payload) {
                        (0, None) => SummaryLength::Brief,
                        (1, Some(value)) => {
                            let kind = self.payload_kind(args[3].1, 1)?;
                            SummaryLength::Words(self.get(self.rf(value, kind, 0)?)?)
                        }
                        (2, None) => SummaryLength::Automatic,
                        _ => return Err(RuntimeError::InvalidKind),
                    };
                    SummaryOptions {
                        style,
                        length,
                        focus: self.get_string(args[4].0)?,
                    }
                } else {
                    SummaryOptions::default()
                };
                let result = self.host.summarize_text_with_options(
                    token,
                    &projected,
                    language,
                    options,
                    limits,
                    cancellation,
                );
                drop(projected);
                match result {
                    Ok(value) => {
                        let value = self.import_summary(self.payload_kind(out, 0)?, &value)?;
                        self.tagged(out, 0, value)
                    }
                    Err(issue) => {
                        let issue = self.import_summary_issue(self.payload_kind(out, 1)?, issue)?;
                        self.tagged(out, 1, issue)
                    }
                }
            }
            _ => Err(RuntimeError::InvalidKind),
        }
    }
    fn service_tag_index(&self, kind: u32, name: &str) -> Result<usize, RuntimeError> {
        self.variant_schema(kind)?
            .cases
            .iter()
            .position(|c| c.name == name)
            .ok_or(RuntimeError::InvalidKind)
    }
    pub(super) fn service_case(
        &mut self,
        kind: u32,
        name: &str,
        payload: u64,
    ) -> Result<u64, RuntimeError> {
        let case = self.service_tag_index(kind, name)?;
        self.tagged(kind, case, payload)
    }
    pub(super) fn service_case_kind(&self, kind: u32, name: &str) -> Result<u32, RuntimeError> {
        self.payload_kind(kind, self.service_tag_index(kind, name)?)
    }
    pub(super) fn service_optional(
        &mut self,
        kind: u32,
        value: Option<u64>,
    ) -> Result<u64, RuntimeError> {
        match value {
            Some(v) => self.tagged(kind, 0, v),
            None => self.tagged(kind, 1, 0),
        }
    }
    pub(super) fn service_optional_string(
        &mut self,
        kind: u32,
        value: Option<&str>,
    ) -> Result<u64, RuntimeError> {
        let value = value
            .map(|v| self.allocate_string(v.to_owned()))
            .transpose()?;
        self.service_optional(kind, value)
    }
    pub(super) fn service_strings(
        &mut self,
        kind: u32,
        strings: &[String],
    ) -> Result<u64, RuntimeError> {
        let mut handles = self.vector(strings.len())?;
        for s in strings {
            handles.push(self.allocate_string(s.clone())?);
        }
        self.build_list(kind, &handles)
    }
    fn import_document(
        &mut self,
        kind: u32,
        value: &Document,
        p: &ServiceProvenance,
    ) -> Result<u64, RuntimeError> {
        self.temporary(value.paragraphs.iter().map(String::len).sum::<usize>(), 1)?;
        let block_list = self.field_kind(kind, 0)?;
        let block = self.list_shape(block_list)?.1;
        let inline_list = self.payload_kind(block, 0)?;
        let inline = self.list_shape(inline_list)?.1;
        let mut paragraphs = self.vector(value.paragraphs.len())?;
        for text in &value.paragraphs {
            let text = self.allocate_string(text.clone())?;
            let leaf = self.tagged(inline, 0, text)?;
            let children = self.build_list(inline_list, &[leaf])?;
            paragraphs.push(self.tagged(block, 0, children)?);
        }
        let content = self.build_list(block_list, &paragraphs)?;
        let language = self.allocate_string(value.language.clone())?;
        let annotations = self.build_list(self.field_kind(kind, 2)?, &[])?;
        let provenance_list = self.field_kind(kind, 3)?;
        let provenance_kind = self.list_shape(provenance_list)?.1;
        let source = self.allocate_string(p.provider.clone())?;
        let operation = self.allocate_string(p.adapter.clone())?;
        let reference = self.service_optional_string(
            self.field_kind(provenance_kind, 2)?,
            p.request_identity.as_deref(),
        )?;
        let origin = self.build_record(provenance_kind, &[source, operation, reference])?;
        let provenance = self.build_list(provenance_list, &[origin])?;
        let text = self.build_record(kind, &[content, language, annotations, provenance])?;
        self.text_projection(text, kind)?;
        Ok(text)
    }
    pub(super) fn import_provenance(
        &mut self,
        kind: u32,
        p: &ServiceProvenance,
    ) -> Result<u64, RuntimeError> {
        if !p.valid() {
            return Err(RuntimeError::InvalidKind);
        }
        let mut fields = self.vector(10)?;
        for s in [
            &p.adapter,
            &p.adapter_version,
            &p.provider,
            &p.requested_model,
        ] {
            fields.push(self.allocate_string(s.clone())?);
        }
        fields.push(
            self.service_optional_string(self.field_kind(kind, 4)?, p.reported_model.as_deref())?,
        );
        fields.push(
            self.service_optional_string(self.field_kind(kind, 5)?, p.request_identity.as_deref())?,
        );
        fields.push(self.allocate_string(p.configuration_fingerprint.clone())?);
        fields.push(self.allocate_string(p.input_identity.clone())?);
        fields.push(self.service_strings(self.field_kind(kind, 8)?, &p.requested_features)?);
        fields.push(self.service_strings(self.field_kind(kind, 9)?, &p.transformations)?);
        self.build_record(kind, &fields)
    }
    fn import_coverage(&mut self, kind: u32, value: &InputCoverage) -> Result<u64, RuntimeError> {
        let identity = self.allocate_string(value.input_identity.clone())?;
        let references = self.service_strings(self.field_kind(kind, 1)?, &value.references)?;
        self.build_record(kind, &[identity, references, u64::from(value.complete)])
    }
    fn import_confidence(
        &mut self,
        kind: u32,
        value: &Option<rava_services::Confidence>,
    ) -> Result<u64, RuntimeError> {
        let value = match value {
            Some(v) => {
                let n = self.allocate_number(v.value().clone())?;
                Some(self.build_record(self.payload_kind(kind, 0)?, &[n])?)
            }
            None => None,
        };
        self.service_optional(kind, value)
    }
    fn import_transcript(
        &mut self,
        kind: u32,
        value: &TranscriptValue,
    ) -> Result<u64, RuntimeError> {
        let content =
            self.import_document(self.field_kind(kind, 0)?, &value.content, &value.provenance)?;
        let segment_list = self.field_kind(kind, 1)?;
        let segment_kind = self.list_shape(segment_list)?.1;
        let mut segments = self.vector(value.segments.len())?;
        for segment in &value.segments {
            let start = self.wrapped_int(
                self.field_kind(segment_kind, 0)?,
                BigInt::from(segment.start),
            )?;
            let end =
                self.wrapped_int(self.field_kind(segment_kind, 1)?, BigInt::from(segment.end))?;
            let text = self.import_document(
                self.field_kind(segment_kind, 2)?,
                &segment.text,
                &value.provenance,
            )?;
            let speaker = self.service_optional_string(
                self.field_kind(segment_kind, 3)?,
                segment.speaker.as_deref(),
            )?;
            segments.push(self.build_record(segment_kind, &[start, end, text, speaker])?);
        }
        let segments = self.build_list(segment_list, &segments)?;
        let language = self.allocate_string(value.language.clone())?;
        let confidence = self.import_confidence(self.field_kind(kind, 3)?, &value.confidence)?;
        let provenance = self.import_provenance(self.field_kind(kind, 4)?, &value.provenance)?;
        self.build_record(kind, &[content, segments, language, confidence, provenance])
    }
    fn import_summary(&mut self, kind: u32, value: &SummaryValue) -> Result<u64, RuntimeError> {
        let content =
            self.import_document(self.field_kind(kind, 0)?, &value.content, &value.provenance)?;
        let coverage = self.import_coverage(self.field_kind(kind, 1)?, &value.coverage)?;
        let confidence = self.import_confidence(self.field_kind(kind, 2)?, &value.confidence)?;
        let provenance = self.import_provenance(self.field_kind(kind, 3)?, &value.provenance)?;
        self.build_record(kind, &[content, coverage, confidence, provenance])
    }
    pub(super) fn import_commitment(
        &mut self,
        kind: u32,
        c: &CommitState,
    ) -> Result<u64, RuntimeError> {
        match c {
            CommitState::NotSubmitted => self.service_case(kind, "NotSubmitted", 0),
            CommitState::Rejected => self.service_case(kind, "Rejected", 0),
            CommitState::Unknown => self.service_case(kind, "Unknown", 0),
            CommitState::Acknowledged(receipt) => {
                let record = self.service_case_kind(kind, "Acknowledged")?;
                let identity = self.allocate_string(receipt.identity.clone())?;
                let value = self.build_record(record, &[identity])?;
                self.service_case(kind, "Acknowledged", value)
            }
        }
    }
    pub(super) fn import_termination(
        &mut self,
        kind: u32,
        reason: &TerminationReason,
    ) -> Result<u64, RuntimeError> {
        self.service_case(
            kind,
            match reason {
                TerminationReason::Cancelled => "Cancelled",
                TerminationReason::DeadlineExceeded => "DeadlineExceeded",
                TerminationReason::Truncated => "Truncated",
                TerminationReason::ProviderStopped => "ProviderStopped",
            },
            0,
        )
    }
    pub(super) fn import_retry(
        &mut self,
        kind: u32,
        value: &RetryAdvice<u128, i128>,
    ) -> Result<u64, RuntimeError> {
        let after_kind = self.field_kind(kind, 0)?;
        let at_kind = self.field_kind(kind, 1)?;
        let after = value
            .after
            .map(|v| {
                let k = self.payload_kind(after_kind, 0)?;
                self.wrapped_int(k, BigInt::from(v))
            })
            .transpose()?;
        let at = value
            .at
            .map(|v| {
                let k = self.payload_kind(at_kind, 0)?;
                self.wrapped_int(k, BigInt::from(v))
            })
            .transpose()?;
        let after = self.service_optional(after_kind, after)?;
        let at = self.service_optional(at_kind, at)?;
        self.build_record(kind, &[after, at])
    }
    pub(super) fn service_other(
        &mut self,
        kind: u32,
        d: &SafeDiagnostic,
    ) -> Result<u64, RuntimeError> {
        let payload_kind = self.service_case_kind(kind, "Other")?;
        let code = self.allocate_string(d.code.clone())?;
        let value = self.build_record(payload_kind, &[code])?;
        self.service_case(kind, "Other", value)
    }
    fn import_speech_issue(&mut self, kind: u32, error: SpeechError) -> Result<u64, RuntimeError> {
        use SpeechIssue::*;
        match error {
            UnsupportedFeature => self.service_case(kind, "UnsupportedFeature", 0),
            UnsupportedLanguage => self.service_case(kind, "UnsupportedLanguage", 0),
            InvalidCredential => self.service_case(kind, "InvalidCredential", 0),
            Denied => self.service_case(kind, "Denied", 0),
            Unavailable => self.service_case(kind, "Unavailable", 0),
            InvalidResponse => self.service_case(kind, "InvalidResponse", 0),
            RateLimited(advice) => {
                let k = self.service_case_kind(kind, "RateLimited")?;
                let p = self.import_retry(k, &advice)?;
                self.service_case(kind, "RateLimited", p)
            }
            DeadlineExceeded(c) => {
                let k = self.service_case_kind(kind, "DeadlineExceeded")?;
                let p = self.import_commitment(k, &c)?;
                self.service_case(kind, "DeadlineExceeded", p)
            }
            Cancelled(c) => {
                let k = self.service_case_kind(kind, "Cancelled")?;
                let p = self.import_commitment(k, &c)?;
                self.service_case(kind, "Cancelled", p)
            }
            Incomplete(partial) => {
                let k = self.service_case_kind(kind, "Incomplete")?;
                let content = self.import_transcript(self.field_kind(k, 0)?, &partial.content)?;
                let coverage = self.import_coverage(self.field_kind(k, 1)?, &partial.coverage)?;
                let reason = self.import_termination(self.field_kind(k, 2)?, &partial.reason)?;
                let commitment =
                    self.import_commitment(self.field_kind(k, 3)?, &partial.commitment)?;
                let p = self.build_record(k, &[content, coverage, reason, commitment])?;
                self.service_case(kind, "Incomplete", p)
            }
            Pending(pending) => {
                let payload_kind = self.service_case_kind(kind, "Pending")?;
                let receipt_kind = self.field_kind(payload_kind, 0)?;
                let identity = self.allocate_string(pending.receipt.identity)?;
                let receipt = self.build_record(receipt_kind, &[identity])?;
                let issue_kind = self.field_kind(payload_kind, 1)?;
                let issue = match pending.issue {
                    PendingSpeechIssue::RateLimited(advice) => {
                        let k = self.service_case_kind(issue_kind, "RateLimited")?;
                        let v = self.import_retry(k, &advice)?;
                        self.service_case(issue_kind, "RateLimited", v)?
                    }
                    PendingSpeechIssue::Unavailable => {
                        self.service_case(issue_kind, "Unavailable", 0)?
                    }
                    PendingSpeechIssue::InvalidResponse => {
                        self.service_case(issue_kind, "InvalidResponse", 0)?
                    }
                    PendingSpeechIssue::Other(d) => self.service_other(issue_kind, &d)?,
                    PendingSpeechIssue::QuotaExhausted => {
                        self.service_case(issue_kind, "QuotaExhausted", 0)?
                    }
                };
                let payload = self.build_record(payload_kind, &[receipt, issue])?;
                self.service_case(kind, "Pending", payload)
            }
            QuotaExhausted => self.service_case(kind, "QuotaExhausted", 0),
            Other(d) => self.service_other(kind, &d),
        }
    }
    fn import_summary_issue(
        &mut self,
        kind: u32,
        error: SummaryError,
    ) -> Result<u64, RuntimeError> {
        use TextServiceIssue::*;
        match error {
            UnsupportedFeature => self.service_case(kind, "UnsupportedFeature", 0),
            UnsupportedLanguage => self.service_case(kind, "UnsupportedLanguage", 0),
            InvalidCredential => self.service_case(kind, "InvalidCredential", 0),
            Denied => self.service_case(kind, "Denied", 0),
            Unavailable => self.service_case(kind, "Unavailable", 0),
            InvalidResponse => self.service_case(kind, "InvalidResponse", 0),
            Refused => self.service_case(kind, "Refused", 0),
            QuotaExhausted => self.service_case(kind, "QuotaExhausted", 0),
            RateLimited(advice) => {
                let k = self.service_case_kind(kind, "RateLimited")?;
                let p = self.import_retry(k, &advice)?;
                self.service_case(kind, "RateLimited", p)
            }
            DeadlineExceeded(c) => {
                let k = self.service_case_kind(kind, "DeadlineExceeded")?;
                let p = self.import_commitment(k, &c)?;
                self.service_case(kind, "DeadlineExceeded", p)
            }
            Cancelled(c) => {
                let k = self.service_case_kind(kind, "Cancelled")?;
                let p = self.import_commitment(k, &c)?;
                self.service_case(kind, "Cancelled", p)
            }
            Incomplete(partial) => {
                let k = self.service_case_kind(kind, "Incomplete")?;
                let content = self.import_summary(self.field_kind(k, 0)?, &partial.content)?;
                let coverage = self.import_coverage(self.field_kind(k, 1)?, &partial.coverage)?;
                let reason = self.import_termination(self.field_kind(k, 2)?, &partial.reason)?;
                let commitment =
                    self.import_commitment(self.field_kind(k, 3)?, &partial.commitment)?;
                let p = self.build_record(k, &[content, coverage, reason, commitment])?;
                self.service_case(kind, "Incomplete", p)
            }
            Other(d) => self.service_other(kind, &d),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const B: u32 = RECORD_KIND_BASE;
    const V: u32 = VARIANT_KIND_BASE;
    fn record(r: &mut Runtime, k: u32, name: &str, fields: &[(&str, u32)], role: u32) {
        r.schema_begin(k, fields.len()).unwrap();
        for c in name.chars() {
            r.schema_name(k, None, c as u32).unwrap();
        }
        r.type_role(k, role).unwrap();
        for c in name.chars() {
            r.type_label(k, c as u32).unwrap();
        }
        for (i, (n, t)) in fields.iter().enumerate() {
            r.schema_field(k, i, *t).unwrap();
            for c in n.chars() {
                r.schema_name(k, Some(i), c as u32).unwrap();
            }
        }
    }
    fn variant(r: &mut Runtime, k: u32, label: &str, cases: &[(&str, u32)], role: u32) {
        r.variant_schema_begin(k, cases.len()).unwrap();
        for c in label.split_whitespace().next().unwrap().chars() {
            r.variant_schema_name(k, None, c as u32).unwrap();
        }
        r.type_role(k, role).unwrap();
        for c in label.chars() {
            r.type_label(k, c as u32).unwrap();
        }
        for (i, (n, t)) in cases.iter().enumerate() {
            r.variant_schema_case(k, i, *t).unwrap();
            for c in n.chars() {
                r.variant_schema_name(k, Some(i), c as u32).unwrap();
            }
        }
    }
    fn runtime() -> Runtime {
        let mut r = Runtime::default();
        variant(
            &mut r,
            V,
            "Option of (String)",
            &[("Present", 4), ("Absent", NO_PAYLOAD)],
            1,
        );
        variant(
            &mut r,
            V + 1,
            "List of (String)",
            &[("Empty", NO_PAYLOAD), ("Cons", B)],
            4,
        );
        record(&mut r, B, "Link", &[("left", 4), ("right", V + 1)], 3);
        record(
            &mut r,
            B + 1,
            "ServiceProvenance",
            &[
                ("adapter", 4),
                ("adapter_version", 4),
                ("provider", 4),
                ("requested_model", 4),
                ("reported_model", V),
                ("request_identity", V),
                ("configuration_fingerprint", 4),
                ("input_identity", 4),
                ("requested_features", V + 1),
                ("transformations", V + 1),
            ],
            34,
        );
        r.seal_schemas().unwrap();
        r.enter().unwrap();
        r
    }
    fn provenance() -> ServiceProvenance {
        ServiceProvenance {
            adapter: "openai-text".into(),
            adapter_version: "1.0.0".into(),
            provider: "openai".into(),
            requested_model: "model".into(),
            reported_model: Some("model".into()),
            request_identity: Some("request-1".into()),
            configuration_fingerprint: "a".repeat(64),
            input_identity: "b".repeat(64),
            requested_features: vec!["language:pt".into(), "coverage:complete".into()],
            transformations: vec!["plain-text/v1".into()],
        }
    }
    #[test]
    fn service_publication_rolls_back_intermediate_allocation_failures() {
        let mut r = runtime();
        let retained = r.allocate_string("existing result".into()).unwrap();
        let baseline = r.charged_bytes();
        let live = r.live_values();
        let allowance = r.heap_budget;
        let mut failures = 0;
        let mut successes = 0;
        for extra in [0, 32, 64, 128, 256, 512, 1024, 2048, 4096, 8192] {
            r.heap_budget = baseline + extra;
            if r.collection_transaction(|r| r.import_provenance(B + 1, &provenance()))
                .is_err()
            {
                failures += 1;
            } else {
                successes += 1;
                r.renew(retained, 4).unwrap();
            }
            assert_eq!(r.charged_bytes(), baseline);
            assert_eq!(r.live_values(), live);
            assert_eq!(r.get_string(retained).unwrap(), "existing result");
        }
        assert!(failures > 3);
        assert!(successes > 0);
        r.heap_budget = allowance;
        let value = r
            .collection_transaction(|r| r.import_provenance(B + 1, &provenance()))
            .unwrap();
        r.validate_value(value, B + 1).unwrap();
        assert_eq!(
            r.get_string(r.rf(value, B + 1, 0).unwrap()).unwrap(),
            "openai-text"
        );
    }
    #[test]
    fn service_publication_preserves_nested_scopes_and_rejects_invalid_metadata() {
        let mut r = runtime();
        let baseline = r.charged_bytes();
        for _ in 0..128 {
            r.enter().unwrap();
            let value = r
                .collection_transaction(|r| r.import_provenance(B + 1, &provenance()))
                .unwrap();
            let value = r.leave(value, B + 1).unwrap();
            r.validate_value(value, B + 1).unwrap();
            r.renew(0, 2).unwrap();
            assert_eq!(r.charged_bytes(), baseline);
        }
        let mut malformed = provenance();
        malformed.configuration_fingerprint = "bad".into();
        assert!(
            r.collection_transaction(|r| r.import_provenance(B + 1, &malformed))
                .is_err()
        );
        assert_eq!(r.charged_bytes(), baseline);
        for code in [104, 105] {
            assert!(r.collection(code, &[], 0).is_err());
            assert!(r.collection(code, &[(0, 2), (0, 2)], 0).is_err());
        }
    }
}
