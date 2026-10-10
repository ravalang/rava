//! Mail operations preserve submission observations across transport interruptions.
use crate::{
    Host,
    providers::{ProviderHandle, ServiceKind},
    transport::{Cancellation, TransportIssue, WireRequest},
};
use rava_services::{
    contracts::*,
    intelligence::{Response, ServiceLimits},
    mail::{self, Email, MailError},
};
use std::time::{Duration, Instant};
impl Host {
    pub fn send_message(
        &self,
        provider: ProviderHandle,
        to: &[String],
        email: &Email,
        key: Option<&str>,
        mut limits: ServiceLimits,
        cancel: Cancellation,
    ) -> Result<DeliveryReport, MailError> {
        let start = Instant::now();
        if provider.kind() != ServiceKind::Mail {
            return Err(MailIssue::UnsupportedFeature);
        }
        let config = self
            .provider_configuration(provider)
            .map_err(|_| MailIssue::Denied)?;
        let state = self
            .providers
            .states
            .get(&provider.grant.index)
            .ok_or(MailIssue::Denied)?;
        limits.request_bytes = limits.request_bytes.min(state.request.maximum_bytes);
        limits.response_bytes = limits.response_bytes.min(state.request.maximum_bytes);
        let deadline = start
            .checked_add(Duration::from_nanos(state.request.timeout_nanoseconds))
            .ok_or_else(|| mail::other("mail_deadline"))?;
        mail::validate(email, limits)?;
        mail::recipients(to, limits)?;
        let sender = mail::authorized(&config, to)?;
        if key.is_some_and(|k| !mail::valid_key(k)) {
            return Err(MailIssue::InvalidDocument);
        }
        if cancel.is_cancelled() {
            return Err(MailIssue::Cancelled(CommitState::NotSubmitted));
        }
        if config
            .descriptor
            .is_some_and(|d| d.implementation == "smtp-mail")
        {
            if key.is_some() {
                return Err(MailIssue::UnsupportedFeature);
            }
            return crate::smtp::submit(
                self, provider, &config, to, email, &sender, limits, cancel, deadline,
            );
        }
        if config
            .descriptor
            .is_none_or(|d| d.implementation != "resend-mail")
        {
            return Err(MailIssue::UnsupportedFeature);
        }
        let (body, mut report) = mail::resend_request(&config, email, to, limits)?;
        let response = self.dispatch_provider_bounded(
            provider,
            WireRequest {
                body,
                content_type: "application/json".into(),
                idempotency_key: key.map(str::to_owned),
            },
            cancel.clone(),
            start,
            limits.response_bytes,
        );
        match response {
            Ok(reply) => {
                let result = mail::resend_response(
                    report,
                    Response {
                        status: reply.status,
                        headers: &reply.headers,
                        body: &reply.body,
                    },
                    limits,
                );
                if cancel.is_cancelled()
                    || state.revoked.is_cancelled()
                    || Instant::now() >= deadline
                {
                    let reason = if cancel.is_cancelled() || state.revoked.is_cancelled() {
                        TerminationReason::Cancelled
                    } else {
                        TerminationReason::DeadlineExceeded
                    };
                    return match result {
                        Ok(r) => Err(mail::partial(r, reason)),
                        Err(MailIssue::Incomplete(mut p)) => {
                            p.reason = reason;
                            Err(MailIssue::Incomplete(p))
                        }
                        other => other,
                    };
                }
                result
            }
            Err(error) => {
                let reason = match error.issue {
                    TransportIssue::Cancelled | TransportIssue::Revoked => {
                        TerminationReason::Cancelled
                    }
                    TransportIssue::DeadlineExceeded => TerminationReason::DeadlineExceeded,
                    _ => TerminationReason::Truncated,
                };
                report.commitment = error.commitment.clone();
                if let Some(reply) = error.partial
                    && reply.status == 200
                {
                    return match mail::resend_response(
                        report,
                        Response {
                            status: reply.status,
                            headers: &reply.headers,
                            body: &reply.body,
                        },
                        limits,
                    ) {
                        Ok(r) => Err(mail::partial(r, reason)),
                        Err(MailIssue::Incomplete(mut p)) => {
                            p.reason = reason;
                            Err(MailIssue::Incomplete(p))
                        }
                        e => e,
                    };
                }
                if report.commitment != CommitState::NotSubmitted {
                    return Err(mail::partial(report, reason));
                }
                Err(match error.issue {
                    TransportIssue::Cancelled | TransportIssue::Revoked => {
                        MailIssue::Cancelled(CommitState::NotSubmitted)
                    }
                    TransportIssue::DeadlineExceeded => {
                        MailIssue::DeadlineExceeded(CommitState::NotSubmitted)
                    }
                    TransportIssue::Denied => MailIssue::Denied,
                    TransportIssue::Unavailable | TransportIssue::Busy => MailIssue::Unavailable,
                    TransportIssue::InvalidResponse => MailIssue::InvalidResponse,
                    _ => mail::other("mail_transport"),
                })
            }
        }
    }
}
