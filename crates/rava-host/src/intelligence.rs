//! Typed service calls combine pure adapters with grant-authorized HTTPS execution.
use crate::{
    Host,
    providers::{ProviderHandle, ServiceKind},
    transport::{Cancellation, TransportError, TransportIssue, WireRequest, WireResponse},
};
use rava_services::{Configuration, contracts::*, intelligence::*};
use std::time::{Duration, Instant};

fn response(w: &WireResponse) -> Response<'_> {
    Response {
        status: w.status,
        headers: &w.headers,
        body: &w.body,
    }
}
fn interrupted(error: &TransportError) -> Interruption {
    let reason = match error.issue {
        TransportIssue::Cancelled | TransportIssue::Revoked => TerminationReason::Cancelled,
        TransportIssue::DeadlineExceeded => TerminationReason::DeadlineExceeded,
        _ => TerminationReason::Truncated,
    };
    Interruption {
        reason,
        commitment: error.commitment.clone(),
    }
}
fn error_code(issue: TransportIssue) -> &'static str {
    use TransportIssue::*;
    match issue {
        Denied => "provider_denied",
        Revoked => "provider_revoked",
        InvalidRequest => "invalid_service_request",
        RequestTooLarge => "service_request_limit",
        ResponseTooLarge => "service_response_limit",
        HeaderTooLarge => "service_header_limit",
        Busy => "service_busy",
        Unavailable => "service_unavailable",
        InvalidResponse => "invalid_service_response",
        Redirected => "service_redirect",
        UnsupportedEncoding => "service_encoding",
        Cancelled => "service_cancelled",
        DeadlineExceeded => "service_deadline",
    }
}
fn speech_failure(e: TransportError) -> SpeechError {
    use TransportIssue::*;
    match e.issue {
        Denied => SpeechIssue::Denied,
        Cancelled | Revoked => SpeechIssue::Cancelled(e.commitment),
        DeadlineExceeded => SpeechIssue::DeadlineExceeded(e.commitment),
        Unavailable | Busy => SpeechIssue::Unavailable,
        InvalidResponse => SpeechIssue::InvalidResponse,
        _ => speech_other(error_code(e.issue)),
    }
}
fn summary_failure(e: TransportError) -> SummaryError {
    use TransportIssue::*;
    match e.issue {
        Denied => TextServiceIssue::Denied,
        Cancelled | Revoked => TextServiceIssue::Cancelled(e.commitment),
        DeadlineExceeded => TextServiceIssue::DeadlineExceeded(e.commitment),
        Unavailable | Busy => TextServiceIssue::Unavailable,
        InvalidResponse => TextServiceIssue::InvalidResponse,
        _ => summary_other(error_code(e.issue)),
    }
}
fn decision_failure(e: TransportError) -> DecisionIssue {
    use TransportIssue::*;
    match e.issue {
        Denied => DecisionIssue::Denied,
        Cancelled | Revoked => DecisionIssue::Cancelled(e.commitment),
        DeadlineExceeded => DecisionIssue::DeadlineExceeded(e.commitment),
        Unavailable | Busy => DecisionIssue::Unavailable,
        InvalidResponse => DecisionIssue::InvalidResponse,
        _ => match summary_other(error_code(e.issue)) {
            TextServiceIssue::Other(diagnostic) => DecisionIssue::Other(diagnostic),
            _ => DecisionIssue::InvalidResponse,
        },
    }
}
impl Host {
    /// Ask a provider grant's decisions adapter the questions about the evidence: the
    /// questions are checked before anything is sent and the reply against the questions.
    pub fn decide(
        &self,
        provider: ProviderHandle,
        questions: &[DecisionQuestion],
        evidence: &[DecisionEvidence],
        limits: ServiceLimits,
        cancel: Cancellation,
    ) -> Result<DecisionsValue, DecisionIssue> {
        let start = Instant::now();
        if provider.kind() != ServiceKind::Decision {
            return Err(DecisionIssue::Denied);
        }
        let (config, limits, _deadline) = self
            .service_context(provider, limits, start)
            .map_err(|_| DecisionIssue::Denied)?;
        if cancel.is_cancelled() {
            return Err(DecisionIssue::Cancelled(CommitState::NotSubmitted));
        }
        let (prepared, context) = prepare_decisions(&config, questions, evidence, limits)?;
        let wire = WireRequest {
            body: prepared.body,
            content_type: prepared.content_type,
            idempotency_key: None,
        };
        match self.dispatch_provider_bounded(provider, wire, cancel, start, limits.response_bytes) {
            Ok(reply) => decisions_response(&context, response(&reply)),
            Err(error) => Err(decision_failure(error)),
        }
    }
    fn service_context(
        &self,
        handle: ProviderHandle,
        mut limits: ServiceLimits,
        started: Instant,
    ) -> Result<(Configuration, ServiceLimits, Instant), InitializationIssue> {
        self.validate_provider(handle)?;
        limits
            .validate()
            .map_err(|_| InitializationIssue::InvalidConfiguration)?;
        let request = &self
            .providers
            .states
            .get(&handle.grant.index)
            .ok_or(InitializationIssue::Denied)?
            .request;
        limits.request_bytes = limits.request_bytes.min(request.maximum_bytes);
        limits.response_bytes = limits
            .response_bytes
            .min(request.maximum_bytes)
            .min(limits.scratch_bytes);
        let deadline = started
            .checked_add(Duration::from_nanos(request.timeout_nanoseconds))
            .ok_or(InitializationIssue::InvalidConfiguration)?;
        Ok((self.provider_configuration(handle)?, limits, deadline))
    }
    pub fn transcribe_audio(
        &self,
        provider: ProviderHandle,
        audio: &rava_media::Audio,
        limits: ServiceLimits,
        cancel: Cancellation,
    ) -> Result<TranscriptValue, SpeechError> {
        let start = Instant::now();
        if provider.kind() != ServiceKind::Speech {
            return Err(SpeechIssue::UnsupportedFeature);
        }
        let (config, limits, deadline) = self
            .service_context(provider, limits, start)
            .map_err(|_| SpeechIssue::Denied)?;
        if cancel.is_cancelled() {
            return Err(SpeechIssue::Cancelled(CommitState::NotSubmitted));
        }
        if config
            .descriptor
            .is_some_and(|d| matches!(d.implementation, "deepgram-speech" | "assemblyai-speech"))
        {
            return self
                .transcribe_recorded(provider, audio, config, limits, cancel, start, deadline);
        }
        let info = audio.info();
        let container = match info.container {
            rava_media::Container::Wav => "wav",
            rava_media::Container::Flac => "flac",
            rava_media::Container::Mp3 => "mp3",
            rava_media::Container::Mp4 => "mp4",
        };
        let (prepared, context) = prepare_speech(
            &config,
            AudioSource {
                bytes: audio.encoded(),
                container,
                frames: info.frames,
                rate: info.rate,
            },
            limits,
        )?;
        let wire = WireRequest {
            body: prepared.body,
            content_type: prepared.content_type,
            idempotency_key: None,
        };
        match self.dispatch_provider_bounded(
            provider,
            wire,
            cancel.clone(),
            start,
            limits.response_bytes,
        ) {
            Ok(reply) => finalize_speech(
                speech_response(&context, response(&reply), None),
                self.finished_interruption(provider, &cancel, deadline),
            ),
            Err(error) => {
                if matches!(
                    error.issue,
                    TransportIssue::Cancelled
                        | TransportIssue::Revoked
                        | TransportIssue::DeadlineExceeded
                        | TransportIssue::InvalidResponse
                ) && let Some(partial) = &error.partial
                    && partial.status == 200
                    && let Err(SpeechIssue::Incomplete(value)) =
                        speech_response(&context, response(partial), Some(interrupted(&error)))
                {
                    return finalize_speech(
                        Err(SpeechIssue::Incomplete(value)),
                        Some(interrupted(&error)),
                    );
                }
                Err(speech_failure(error))
            }
        }
    }
    pub fn summarize_text(
        &self,
        provider: ProviderHandle,
        text: &str,
        language: &str,
        limits: ServiceLimits,
        cancel: Cancellation,
    ) -> Result<SummaryValue, SummaryError> {
        self.summarize_text_with_options(
            provider,
            text,
            language,
            SummaryOptions::default(),
            limits,
            cancel,
        )
    }
    pub fn summarize_text_with_options(
        &self,
        provider: ProviderHandle,
        text: &str,
        language: &str,
        options: SummaryOptions<'_>,
        limits: ServiceLimits,
        cancel: Cancellation,
    ) -> Result<SummaryValue, SummaryError> {
        let start = Instant::now();
        if provider.kind() != ServiceKind::Text {
            return Err(TextServiceIssue::UnsupportedFeature);
        }
        let (config, limits, deadline) = self
            .service_context(provider, limits, start)
            .map_err(|_| TextServiceIssue::Denied)?;
        if cancel.is_cancelled() {
            return Err(TextServiceIssue::Cancelled(CommitState::NotSubmitted));
        }
        let (prepared, context) =
            prepare_summary_with_options(&config, text, language, options, limits)?;
        let wire = WireRequest {
            body: prepared.body,
            content_type: prepared.content_type,
            idempotency_key: None,
        };
        match self.dispatch_provider_bounded(
            provider,
            wire,
            cancel.clone(),
            start,
            limits.response_bytes,
        ) {
            Ok(reply) => finalize_summary(
                summary_response(&context, response(&reply), None),
                self.finished_interruption(provider, &cancel, deadline),
            ),
            Err(error) => {
                if matches!(
                    error.issue,
                    TransportIssue::Cancelled
                        | TransportIssue::Revoked
                        | TransportIssue::DeadlineExceeded
                        | TransportIssue::InvalidResponse
                ) && let Some(partial) = &error.partial
                    && partial.status == 200
                    && let Err(TextServiceIssue::Incomplete(value)) =
                        summary_response(&context, response(partial), Some(interrupted(&error)))
                {
                    return finalize_summary(
                        Err(TextServiceIssue::Incomplete(value)),
                        Some(interrupted(&error)),
                    );
                }
                Err(summary_failure(error))
            }
        }
    }
    fn finished_interruption(
        &self,
        provider: ProviderHandle,
        cancel: &Cancellation,
        deadline: Instant,
    ) -> Option<Interruption> {
        let reason = if cancel.is_cancelled() || self.validate_provider(provider).is_err() {
            TerminationReason::Cancelled
        } else if Instant::now() >= deadline {
            TerminationReason::DeadlineExceeded
        } else {
            return None;
        };
        Some(Interruption {
            reason,
            commitment: CommitState::Unknown,
        })
    }
}

fn prepared_wire(request: PreparedRequest) -> WireRequest {
    WireRequest {
        body: request.body,
        content_type: request.content_type,
        idempotency_key: None,
    }
}
fn accepted_job(id: &str) -> CommitState {
    CommitState::Acknowledged(ServiceReceipt {
        identity: id.into(),
    })
}
fn pending_job(id: &str, error: SpeechError) -> SpeechError {
    let issue = match error {
        SpeechIssue::Cancelled(_) => return SpeechIssue::Cancelled(accepted_job(id)),
        SpeechIssue::DeadlineExceeded(_) => return SpeechIssue::DeadlineExceeded(accepted_job(id)),
        SpeechIssue::Incomplete(value) => return SpeechIssue::Incomplete(value),
        SpeechIssue::RateLimited(value) => PendingSpeechIssue::RateLimited(value),
        SpeechIssue::Unavailable => PendingSpeechIssue::Unavailable,
        SpeechIssue::InvalidResponse => PendingSpeechIssue::InvalidResponse,
        SpeechIssue::Other(value) => PendingSpeechIssue::Other(value),
        SpeechIssue::QuotaExhausted => PendingSpeechIssue::QuotaExhausted,
        SpeechIssue::Denied => PendingSpeechIssue::Other(SafeDiagnostic {
            code: "provider_denied".into(),
        }),
        SpeechIssue::InvalidCredential => PendingSpeechIssue::Other(SafeDiagnostic {
            code: "invalid_credential".into(),
        }),
        SpeechIssue::UnsupportedFeature => PendingSpeechIssue::Other(SafeDiagnostic {
            code: "unsupported_feature".into(),
        }),
        SpeechIssue::UnsupportedLanguage => PendingSpeechIssue::Other(SafeDiagnostic {
            code: "unsupported_language".into(),
        }),
        SpeechIssue::Pending(value) => return SpeechIssue::Pending(value),
    };
    SpeechIssue::Pending(Box::new(PendingTranscription {
        receipt: ServiceReceipt {
            identity: id.into(),
        },
        issue,
    }))
}
impl Host {
    #[allow(clippy::too_many_arguments)]
    fn transcribe_recorded(
        &self,
        provider: ProviderHandle,
        audio: &rava_media::Audio,
        config: Configuration,
        limits: ServiceLimits,
        cancel: Cancellation,
        start: Instant,
        deadline: Instant,
    ) -> Result<TranscriptValue, SpeechError> {
        use rava_services::routes::ProtocolStep;
        let info = audio.info();
        let container = match info.container {
            rava_media::Container::Wav => "wav",
            rava_media::Container::Flac => "flac",
            rava_media::Container::Mp3 => "mp3",
            rava_media::Container::Mp4 => "mp4",
        };
        let (request, context) = prepare_recorded(
            &config,
            AudioSource {
                bytes: audio.encoded(),
                container,
                frames: info.frames,
                rate: info.rate,
            },
            limits,
        )?;
        if config
            .descriptor
            .is_some_and(|d| d.implementation == "deepgram-speech")
        {
            return match self.dispatch_provider_bounded(
                provider,
                prepared_wire(request),
                cancel.clone(),
                start,
                limits.response_bytes,
            ) {
                Ok(reply) => finalize_speech(
                    deepgram_response(&context, response(&reply), None),
                    self.finished_interruption(provider, &cancel, deadline),
                ),
                Err(error) => {
                    if matches!(
                        error.issue,
                        TransportIssue::Cancelled
                            | TransportIssue::DeadlineExceeded
                            | TransportIssue::Revoked
                            | TransportIssue::InvalidResponse
                    ) && let Some(partial) = &error.partial
                        && partial.status == 200
                        && let Err(SpeechIssue::Incomplete(value)) = deepgram_response(
                            &context,
                            response(partial),
                            Some(interrupted(&error)),
                        )
                    {
                        return Err(SpeechIssue::Incomplete(value));
                    }
                    Err(speech_failure(error))
                }
            };
        }
        let uploaded = self
            .dispatch_provider_step(
                provider,
                prepared_wire(request),
                cancel.clone(),
                start,
                limits.response_bytes,
                ProtocolStep::Upload,
            )
            .map_err(speech_failure)?;
        let upload = assembly_upload_response(&context, response(&uploaded))?;
        drop(uploaded);
        let submit = assembly_submit_request(&context, &upload)?;
        let mut known_id: Option<String> = None;
        let mut step = ProtocolStep::Submit;
        let mut wire = prepared_wire(submit);
        loop {
            let reply = match self.dispatch_provider_step(
                provider,
                wire,
                cancel.clone(),
                start,
                limits.response_bytes,
                step,
            ) {
                Ok(reply) => reply,
                Err(error) => {
                    if let Some(partial) = &error.partial
                        && partial.status == 200
                    {
                        match assembly_response(
                            &context,
                            response(partial),
                            known_id.as_deref(),
                            Some(interrupted(&error)),
                        ) {
                            Err(SpeechIssue::Incomplete(value)) => {
                                return Err(SpeechIssue::Incomplete(value));
                            }
                            Ok(AssemblyState::Queued(id) | AssemblyState::Processing(id)) => {
                                known_id = Some(id)
                            }
                            Ok(AssemblyState::Failed(_)) => {
                                return Err(speech_other("assemblyai_job_failed"));
                            }
                            _ => {}
                        }
                    }
                    let issue = if error.issue == TransportIssue::Revoked {
                        SpeechIssue::Cancelled(error.commitment.clone())
                    } else {
                        speech_failure(error)
                    };
                    return Err(match known_id {
                        Some(id) => pending_job(&id, issue),
                        None => issue,
                    });
                }
            };
            let parsed = assembly_response(&context, response(&reply), known_id.as_deref(), None);
            drop(reply);
            let state = match parsed {
                Ok(state) => state,
                Err(error) => {
                    return Err(match known_id {
                        Some(id) => pending_job(&id, error),
                        None => error,
                    });
                }
            };
            match state {
                AssemblyState::Complete(value) => {
                    return finalize_speech(
                        Ok(*value),
                        self.finished_interruption(provider, &cancel, deadline),
                    );
                }
                AssemblyState::Failed(_) => return Err(speech_other("assemblyai_job_failed")),
                AssemblyState::Queued(id) | AssemblyState::Processing(id) => known_id = Some(id),
            }
            let id = known_id.as_deref().ok_or(SpeechIssue::InvalidResponse)?;
            let interval = Duration::from_millis(
                context
                    .poll_interval_milliseconds()
                    .ok_or(SpeechIssue::InvalidResponse)?,
            );
            let until = Instant::now()
                .checked_add(interval)
                .unwrap_or(deadline)
                .min(deadline);
            loop {
                if let Some(i) = self.finished_interruption(provider, &cancel, deadline) {
                    return Err(match i.reason {
                        TerminationReason::DeadlineExceeded => {
                            SpeechIssue::DeadlineExceeded(accepted_job(id))
                        }
                        _ => SpeechIssue::Cancelled(accepted_job(id)),
                    });
                }
                let Some(remaining) = until.checked_duration_since(Instant::now()) else {
                    break;
                };
                std::thread::sleep(remaining.min(Duration::from_millis(10)));
            }
            step = ProtocolStep::Poll(id.into());
            wire = WireRequest {
                body: vec![],
                content_type: "application/json".into(),
                idempotency_key: None,
            };
        }
    }
}

fn observed_commitment(p: &ServiceProvenance, existing: CommitState) -> CommitState {
    if let Some(identity) = &p.request_identity {
        CommitState::Acknowledged(ServiceReceipt {
            identity: identity.clone(),
        })
    } else {
        existing
    }
}
fn finalize_speech(
    result: Result<TranscriptValue, SpeechError>,
    interruption: Option<Interruption>,
) -> Result<TranscriptValue, SpeechError> {
    let Some(i) = interruption else { return result };
    match result {
        Ok(content) => Err(SpeechIssue::Incomplete(Box::new(PartialTranscript {
            coverage: InputCoverage {
                input_identity: content.provenance.input_identity.clone(),
                references: vec![],
                complete: false,
            },
            commitment: observed_commitment(&content.provenance, i.commitment),
            content,
            reason: i.reason,
        }))),
        Err(SpeechIssue::Pending(p)) => Err(match i.reason {
            TerminationReason::DeadlineExceeded => {
                SpeechIssue::DeadlineExceeded(CommitState::Acknowledged(p.receipt))
            }
            _ => SpeechIssue::Cancelled(CommitState::Acknowledged(p.receipt)),
        }),
        Err(SpeechIssue::Incomplete(mut p)) => {
            p.reason = i.reason;
            p.coverage.complete = false;
            p.commitment = observed_commitment(&p.content.provenance, p.commitment);
            Err(SpeechIssue::Incomplete(p))
        }
        Err(_) => Err(match i.reason {
            TerminationReason::DeadlineExceeded => SpeechIssue::DeadlineExceeded(i.commitment),
            _ => SpeechIssue::Cancelled(i.commitment),
        }),
    }
}
fn finalize_summary(
    result: Result<SummaryValue, SummaryError>,
    interruption: Option<Interruption>,
) -> Result<SummaryValue, SummaryError> {
    let Some(i) = interruption else { return result };
    match result {
        Ok(mut content) => {
            content.coverage.complete = false;
            Err(TextServiceIssue::Incomplete(Box::new(PartialSummary {
                coverage: content.coverage.clone(),
                commitment: observed_commitment(&content.provenance, i.commitment),
                content,
                reason: i.reason,
            })))
        }
        Err(TextServiceIssue::Incomplete(mut p)) => {
            p.reason = i.reason;
            p.coverage.complete = false;
            p.content.coverage.complete = false;
            p.commitment = observed_commitment(&p.content.provenance, p.commitment);
            Err(TextServiceIssue::Incomplete(p))
        }
        Err(_) => Err(match i.reason {
            TerminationReason::DeadlineExceeded => TextServiceIssue::DeadlineExceeded(i.commitment),
            _ => TextServiceIssue::Cancelled(i.commitment),
        }),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn provenance() -> ServiceProvenance {
        ServiceProvenance {
            adapter: "fixture".into(),
            adapter_version: "1".into(),
            provider: "fixture".into(),
            requested_model: "fixture".into(),
            reported_model: None,
            request_identity: Some("acknowledgement-1".into()),
            configuration_fingerprint: "a".repeat(64),
            input_identity: "b".repeat(64),
            requested_features: vec![],
            transformations: vec![],
        }
    }
    fn transcript() -> TranscriptValue {
        Transcript {
            content: Document {
                paragraphs: vec!["transcript".into()],
                language: "pt".into(),
            },
            segments: vec![],
            language: "pt".into(),
            confidence: None,
            provenance: provenance(),
        }
    }
    fn summary() -> SummaryValue {
        Summary {
            content: Document {
                paragraphs: vec!["summary".into()],
                language: "pt".into(),
            },
            coverage: InputCoverage {
                input_identity: "b".repeat(64),
                references: vec!["unit:0".into()],
                complete: true,
            },
            confidence: None,
            provenance: provenance(),
        }
    }
    #[test]
    fn late_interruption_retains_validated_acknowledgements() {
        for reason in [
            TerminationReason::Cancelled,
            TerminationReason::DeadlineExceeded,
        ] {
            let i = Interruption {
                reason,
                commitment: CommitState::Unknown,
            };
            let Err(SpeechIssue::Incomplete(p)) =
                finalize_speech(Ok(transcript()), Some(i.clone()))
            else {
                panic!("partial transcript expected")
            };
            assert_eq!(
                p.commitment,
                CommitState::Acknowledged(ServiceReceipt {
                    identity: "acknowledgement-1".into()
                })
            );
            assert!(!p.coverage.complete);
            let Err(TextServiceIssue::Incomplete(p)) = finalize_summary(Ok(summary()), Some(i))
            else {
                panic!("partial summary expected")
            };
            assert_eq!(
                p.commitment,
                CommitState::Acknowledged(ServiceReceipt {
                    identity: "acknowledgement-1".into()
                })
            );
            assert!(!p.coverage.complete);
            assert!(!p.content.coverage.complete);
        }
    }
    #[test]
    fn late_interruption_updates_existing_partials_and_invalid_responses() {
        let i = Interruption {
            reason: TerminationReason::Cancelled,
            commitment: CommitState::Unknown,
        };
        let partial = finalize_summary(Ok(summary()), Some(i));
        let i = Interruption {
            reason: TerminationReason::DeadlineExceeded,
            commitment: CommitState::Unknown,
        };
        let Err(TextServiceIssue::Incomplete(p)) = finalize_summary(partial, Some(i.clone()))
        else {
            panic!("partial expected")
        };
        assert_eq!(p.reason, TerminationReason::DeadlineExceeded);
        assert!(matches!(p.commitment, CommitState::Acknowledged(_)));
        assert!(matches!(
            finalize_summary(Err(TextServiceIssue::InvalidResponse), Some(i.clone())),
            Err(TextServiceIssue::DeadlineExceeded(CommitState::Unknown))
        ));
        assert!(matches!(
            finalize_speech(Err(SpeechIssue::InvalidResponse), Some(i)),
            Err(SpeechIssue::DeadlineExceeded(CommitState::Unknown))
        ));
        let mut value = transcript();
        value.provenance.request_identity = None;
        let Err(SpeechIssue::Incomplete(p)) = finalize_speech(
            Ok(value),
            Some(Interruption {
                reason: TerminationReason::Cancelled,
                commitment: CommitState::Unknown,
            }),
        ) else {
            panic!("partial expected")
        };
        assert_eq!(p.commitment, CommitState::Unknown);
    }
}
