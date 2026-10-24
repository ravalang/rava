//! Checked email values, bounded MIME/JSON encoding and submission observations.
use crate::{
    Configuration,
    contracts::*,
    intelligence::{Response, ServiceLimits, retry_advice},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, io::Write, sync::Arc};
pub type MailError = MailIssue<u128, i128>;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attachment {
    pub name: String,
    pub bytes: Arc<[u8]>,
    pub media_type: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Email {
    pub subject: String,
    pub body: String,
    pub html: Option<String>,
    pub attachments: Vec<Attachment>,
}
pub fn other(code: &str) -> MailError {
    MailIssue::Other(SafeDiagnostic { code: code.into() })
}
pub fn domain(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 253
        && value.is_ascii()
        && value.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label.as_bytes()[0].is_ascii_alphanumeric()
                && label.as_bytes()[label.len() - 1].is_ascii_alphanumeric()
                && label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
}
pub fn recipient(value: &str) -> Result<String, MailError> {
    if value.len() > 1024
        || value.chars().any(|c| c.is_whitespace() || c.is_control())
        || value.contains(['<', '>', '[', ']', '\\'])
    {
        return Err(MailIssue::InvalidRecipient);
    }
    let (local, host) = value.split_once('@').ok_or(MailIssue::InvalidRecipient)?;
    if local.is_empty()
        || local.len() > 64
        || local.starts_with('.')
        || local.ends_with('.')
        || local.contains("..")
        || !local
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".!#$%&'*+-/=?^_`{|}~".contains(&c))
    {
        return Err(MailIssue::InvalidRecipient);
    }
    if host.contains(['/', '%', '@']) {
        return Err(MailIssue::InvalidRecipient);
    }
    let host = url::Host::parse(host).map_err(|_| MailIssue::InvalidRecipient)?;
    let url::Host::Domain(host) = host else {
        return Err(MailIssue::InvalidRecipient);
    };
    let host = host.to_ascii_lowercase();
    if !domain(&host) || local.len() + host.len() + 1 > 254 {
        return Err(MailIssue::InvalidRecipient);
    }
    Ok(format!("{local}@{host}"))
}
pub fn valid_key(value: &str) -> bool {
    !value.is_empty() && value.len() <= 256 && value.bytes().all(|b| (0x21..=0x7e).contains(&b))
}
fn token(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"!#$&^_.+-".contains(&c))
}
pub fn attachment(name: &str, media_type: &str) -> Result<(), MailError> {
    if name.is_empty()
        || matches!(name, "." | "..")
        || name.contains(['/', '\\'])
        || name.chars().any(char::is_control)
    {
        return Err(MailIssue::InvalidDocument);
    }
    let (a, b) = media_type
        .split_once('/')
        .ok_or(MailIssue::InvalidDocument)?;
    if !token(a) || !token(b) {
        return Err(MailIssue::InvalidDocument);
    }
    Ok(())
}
pub fn validate(email: &Email, limits: ServiceLimits) -> Result<(), MailError> {
    limits.validate().map_err(|_| other("mail_limits"))?;
    if email.subject.chars().any(char::is_control)
        || email.body.contains('\0')
        || email.html.as_ref().is_some_and(|h| h.contains('\0'))
    {
        return Err(MailIssue::InvalidDocument);
    }
    if email.body.is_empty()
        && email.html.as_ref().is_none_or(String::is_empty)
        && email.attachments.is_empty()
    {
        return Err(MailIssue::InvalidDocument);
    }
    if email.attachments.len() > limits.units || email.subject.len() > limits.output_bytes {
        return Err(other("mail_document_limit"));
    }
    let mut size = email
        .subject
        .len()
        .saturating_add(email.body.len())
        .saturating_add(email.html.as_ref().map_or(0, String::len));
    let mut names = BTreeSet::new();
    for a in &email.attachments {
        attachment(&a.name, &a.media_type)?;
        if !names.insert(&a.name) {
            return Err(MailIssue::InvalidDocument);
        }
        if a.name.len().saturating_add(a.media_type.len()) > limits.output_bytes {
            return Err(other("mail_document_limit"));
        }
        size = size
            .saturating_add(a.name.len())
            .saturating_add(a.media_type.len())
            .saturating_add(a.bytes.len());
    }
    if size > limits.request_bytes
        || size
            .saturating_mul(6)
            .saturating_add(email.attachments.len().saturating_mul(2048))
            .saturating_add(8192)
            > limits.scratch_bytes
    {
        return Err(other("mail_document_limit"));
    }
    Ok(())
}
pub fn recipients(values: &[String], limits: ServiceLimits) -> Result<(), MailError> {
    if values.is_empty() {
        return Err(MailIssue::InvalidRecipient);
    }
    if values.len() > limits.units || values.len().saturating_mul(1024) > limits.scratch_bytes {
        return Err(other("mail_recipient_limit"));
    }
    let mut seen = BTreeSet::new();
    for value in values {
        if recipient(value)? != *value || !seen.insert(value) {
            return Err(MailIssue::InvalidRecipient);
        }
    }
    Ok(())
}
pub fn authorized(c: &Configuration, values: &[String]) -> Result<String, MailError> {
    let sender = c
        .canonical
        .get("sender")
        .and_then(serde_json::Value::as_str)
        .ok_or(MailIssue::Denied)?;
    let sender = recipient(sender).map_err(|_| MailIssue::Denied)?;
    if let Some(allowed) = c.canonical.get("allowed_recipients") {
        let allowed = allowed.as_array().ok_or(MailIssue::Denied)?;
        let allowed = allowed
            .iter()
            .map(|a| recipient(a.as_str().ok_or(MailIssue::Denied)?).map_err(|_| MailIssue::Denied))
            .collect::<Result<BTreeSet<_>, _>>()?;
        if values.iter().any(|v| !allowed.contains(v)) {
            return Err(MailIssue::Denied);
        }
    }
    Ok(sender)
}
pub fn input_identity(email: &Email, recipients: &[String], sender: &str) -> String {
    let mut h = Sha256::new();
    fn part(h: &mut Sha256, s: &[u8]) {
        h.update((s.len() as u128).to_be_bytes());
        h.update(s);
    }
    part(&mut h, b"rava-email-v1");
    part(&mut h, sender.as_bytes());
    h.update((recipients.len() as u128).to_be_bytes());
    for r in recipients {
        part(&mut h, r.as_bytes());
    }
    part(&mut h, email.subject.as_bytes());
    part(&mut h, email.body.as_bytes());
    h.update([u8::from(email.html.is_some())]);
    if let Some(html) = &email.html {
        part(&mut h, html.as_bytes());
    }
    h.update((email.attachments.len() as u128).to_be_bytes());
    for a in &email.attachments {
        part(&mut h, a.name.as_bytes());
        part(&mut h, a.media_type.as_bytes());
        part(&mut h, &a.bytes);
    }
    format!("{:x}", h.finalize())
}
pub fn report(
    c: &Configuration,
    email: &Email,
    values: &[String],
    sender: &str,
) -> Result<DeliveryReport, MailError> {
    let adapter = c
        .descriptor
        .ok_or(MailIssue::UnsupportedFeature)?
        .implementation;
    let provider = match adapter {
        "smtp-mail" => "smtp",
        "resend-mail" => "resend",
        _ => return Err(MailIssue::UnsupportedFeature),
    };
    Ok(DeliveryReport {
        identity: None,
        recipients: values
            .iter()
            .map(|r| RecipientReport {
                recipient: r.clone(),
                state: MailObservation::Unknown,
                scope: MailScope::Submission,
                receipt: None,
            })
            .collect(),
        commitment: CommitState::NotSubmitted,
        provenance: ServiceProvenance {
            adapter: adapter.into(),
            adapter_version: "1.0.0".into(),
            provider: provider.into(),
            requested_model: "mail-submission/v1".into(),
            reported_model: None,
            request_identity: None,
            configuration_fingerprint: c.fingerprint.clone(),
            input_identity: input_identity(email, values, sender),
            requested_features: vec!["submission".into()],
            transformations: vec!["plain-text-projection/v1".into()],
        },
    })
}
pub fn acknowledge(report: &mut DeliveryReport, id: &str) {
    report.identity = Some(id.into());
    report.provenance.request_identity = Some(id.into());
    report.commitment = CommitState::Acknowledged(ServiceReceipt {
        identity: id.into(),
    });
    for r in &mut report.recipients {
        if r.state != MailObservation::Rejected {
            r.state = MailObservation::Accepted;
            r.receipt = Some(id.into());
        }
    }
}
pub fn partial(report: DeliveryReport, reason: TerminationReason) -> MailError {
    let commitment = report.commitment.clone();
    MailIssue::Incomplete(Box::new(PartialDelivery {
        report,
        reason,
        commitment,
    }))
}
struct Buffer {
    bytes: Vec<u8>,
    max: usize,
}
impl Buffer {
    fn new(max: usize) -> Self {
        Self { bytes: vec![], max }
    }
    fn push(&mut self, s: &str) -> Result<(), MailError> {
        self.write_all(s.as_bytes())
            .map_err(|_| other("mail_wire_limit"))
    }
    fn base64(&mut self, bytes: &[u8]) -> Result<(), MailError> {
        for chunk in bytes.chunks(57) {
            let mut encoded = [0u8; 76];
            let n = STANDARD
                .encode_slice(chunk, &mut encoded)
                .map_err(|_| MailIssue::InvalidDocument)?;
            self.write_all(&encoded[..n])
                .map_err(|_| other("mail_wire_limit"))?;
            self.push("\r\n")?;
        }
        Ok(())
    }
}
impl Write for Buffer {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        let n = self
            .bytes
            .len()
            .checked_add(b.len())
            .filter(|n| *n <= self.max)
            .ok_or_else(|| std::io::Error::other("mail wire limit"))?;
        if n > self.bytes.capacity() {
            let cap = self
                .bytes
                .capacity()
                .max(1024)
                .saturating_mul(2)
                .max(n)
                .min(self.max);
            self.bytes
                .try_reserve_exact(cap - self.bytes.len())
                .map_err(|_| std::io::Error::other("mail allocation"))?;
        }
        self.bytes.extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
fn encoded_subject(subject: &str, out: &mut Buffer) -> Result<(), MailError> {
    out.push("Subject:")?;
    let mut rest = subject;
    while !rest.is_empty() {
        let mut n = rest.len().min(42);
        while !rest.is_char_boundary(n) {
            n -= 1;
        }
        out.push(if rest.len() == subject.len() {
            " "
        } else {
            "\r\n "
        })?;
        out.push("=?UTF-8?B?")?;
        out.push(&STANDARD.encode(&rest.as_bytes()[..n]))?;
        out.push("?=")?;
        rest = &rest[n..];
    }
    out.push("\r\n")
}
fn text_part(out: &mut Buffer, kind: &str, text: &str) -> Result<(), MailError> {
    out.push(&format!(
        "Content-Type: {kind}; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\n"
    ))?;
    // MIME text has canonical CRLF; attachment payloads remain byte-exact.
    let normalized = text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', "\r\n");
    out.base64(normalized.as_bytes())
}
fn filename(out: &mut Buffer, name: &str) -> Result<(), MailError> {
    let mut units = name
        .as_bytes()
        .iter()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.".contains(b) {
                (*b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .peekable();
    out.push("Content-Disposition: attachment")?;
    let mut index = 0;
    while units.peek().is_some() {
        let mut chunk = String::new();
        while let Some(unit) = units.peek() {
            if chunk.len() + unit.len() > 42 {
                break;
            }
            chunk.push_str(&units.next().expect("peeked unit"));
        }
        out.push(&format!(
            ";\r\n filename*{index}*={}{}",
            if index == 0 { "utf-8''" } else { "" },
            chunk
        ))?;
        index += 1;
    }
    out.push("\r\n")
}

pub fn mime(
    email: &Email,
    to: &[String],
    sender: &str,
    message_id: &str,
    date: &str,
    limits: ServiceLimits,
) -> Result<Vec<u8>, MailError> {
    validate(email, limits)?;
    recipients(to, limits)?;
    if recipient(sender)? != sender
        || message_id.len() > 240
        || message_id.contains(['<', '>'])
        || recipient(message_id).is_err()
        || !date.is_ascii()
        || date.chars().any(char::is_control)
        || date.len() > 100
    {
        return Err(MailIssue::InvalidDocument);
    }
    let identity = input_identity(email, to, sender);
    let mixed = format!("rava-m-{}", &identity[..40]);
    let alt = format!("rava-a-{}", &identity[..40]);
    let mut out = Buffer::new(limits.request_bytes.min(limits.scratch_bytes));
    out.push(&format!(
        "Date: {date}\r\nMessage-ID: <{message_id}>\r\nFrom: <{sender}>\r\nTo: "
    ))?;
    for (i, r) in to.iter().enumerate() {
        if i > 0 {
            out.push(",\r\n ")?;
        }
        out.push(&format!("<{r}>"))?;
    }
    out.push("\r\n")?;
    encoded_subject(&email.subject, &mut out)?;
    out.push("MIME-Version: 1.0\r\n")?;
    if !email.attachments.is_empty() {
        out.push(&format!(
            "Content-Type: multipart/mixed; boundary=\"{mixed}\"\r\n\r\n--{mixed}\r\n"
        ))?;
    }
    if let Some(html) = &email.html {
        out.push(&format!(
            "Content-Type: multipart/alternative; boundary=\"{alt}\"\r\n\r\n--{alt}\r\n"
        ))?;
        text_part(&mut out, "text/plain", &email.body)?;
        out.push(&format!("\r\n--{alt}\r\n"))?;
        text_part(&mut out, "text/html", html)?;
        out.push(&format!("\r\n--{alt}--\r\n"))?;
    } else {
        text_part(&mut out, "text/plain", &email.body)?;
    }
    for a in &email.attachments {
        out.push(&format!(
            "\r\n--{mixed}\r\nContent-Type: {}\r\n",
            a.media_type
        ))?;
        filename(&mut out, &a.name)?;
        out.push("Content-Transfer-Encoding: base64\r\n\r\n")?;
        out.base64(&a.bytes)?;
    }
    if !email.attachments.is_empty() {
        out.push(&format!("\r\n--{mixed}--\r\n"))?;
    }
    if !out.bytes.ends_with(b"\r\n") {
        out.push("\r\n")?;
    }
    Ok(out.bytes)
}
pub fn resend_request(
    c: &Configuration,
    email: &Email,
    to: &[String],
    limits: ServiceLimits,
) -> Result<(Vec<u8>, DeliveryReport), MailError> {
    validate(email, limits)?;
    recipients(to, limits)?;
    let sender = authorized(c, to)?;
    if to.len() > 50 {
        return Err(other("resend_recipient_limit"));
    }
    let mut payload = json!({"from":sender,"to":to,"subject":email.subject,"text":email.body});
    if let Some(html) = &email.html {
        payload["html"] = json!(html);
    }
    if !email.attachments.is_empty() {
        payload["attachments"]=json!(email.attachments.iter().map(|a|json!({"filename":a.name,"content":STANDARD.encode(&a.bytes),"content_type":a.media_type})).collect::<Vec<_>>());
    }
    let mut out = Buffer::new(limits.request_bytes.min(limits.scratch_bytes));
    serde_json::to_writer(&mut out, &payload).map_err(|_| other("mail_wire_limit"))?;
    // Resend's advertised 40 MB entity profile is checked separately from host allowances.
    if out.bytes.len() > 40_000_000 {
        return Err(other("resend_message_limit"));
    }
    Ok((out.bytes, report(c, email, to, &sender)?))
}
fn error_name(r: &Response<'_>, limits: ServiceLimits) -> Option<String> {
    let mut content_type = None;
    for (key, values) in r.headers {
        if key.eq_ignore_ascii_case("content-type") {
            if content_type.is_some() || values.len() != 1 {
                return None;
            }
            content_type = Some(values[0].as_str());
        }
    }
    if !content_type?
        .split(';')
        .next()?
        .trim()
        .eq_ignore_ascii_case("application/json")
        || r.body.len() > limits.response_bytes
        || r.body.len() > limits.scratch_bytes
    {
        return None;
    }
    let raw = std::str::from_utf8(r.body).ok()?;
    let (value, _) = rava_format::parse_bounded(
        raw,
        false,
        limits.scratch_bytes.saturating_sub(r.body.len()),
    )
    .ok()?;
    let rava_format::Value::Object(fields) = value else {
        return None;
    };
    let (_, rava_format::Value::String(name)) = fields.iter().find(|(name, _)| name == "name")?
    else {
        return None;
    };
    if !crate::routes::valid_segment(name) {
        return None;
    }
    Some(name.clone())
}
pub fn resend_response(
    mut report: DeliveryReport,
    r: Response<'_>,
    limits: ServiceLimits,
) -> Result<DeliveryReport, MailError> {
    if r.status != 200 {
        return Err(match r.status {
            401 => MailIssue::InvalidCredential,
            402 => MailIssue::QuotaExhausted,
            403 => MailIssue::Denied,
            // Resend's documented daily and monthly sending quotas, not its rate limit.
            429 if matches!(
                error_name(&r, limits).as_deref(),
                Some("daily_quota_exceeded" | "monthly_quota_exceeded")
            ) =>
            {
                MailIssue::QuotaExhausted
            }
            429 => MailIssue::RateLimited(retry_advice(&r)),
            409 => match error_name(&r, limits).as_deref() {
                Some("invalid_idempotent_request") => MailIssue::IdempotencyConflict,
                Some("concurrent_idempotent_requests" | "resource_locked") => {
                    MailIssue::Unavailable
                }
                _ => {
                    report.commitment = CommitState::Unknown;
                    partial(report, TerminationReason::ProviderStopped)
                }
            },
            400 | 422 => MailIssue::InvalidDocument,
            413 => other("resend_message_limit"),
            404 => MailIssue::UnsupportedFeature,
            _ => {
                report.commitment = CommitState::Unknown;
                partial(report, TerminationReason::ProviderStopped)
            }
        });
    }
    report.commitment = CommitState::Unknown;
    let validate = || -> Option<String> {
        let mut ct = None;
        for (key, values) in r.headers {
            if key.eq_ignore_ascii_case("content-type") {
                if ct.is_some() || values.len() != 1 {
                    return None;
                }
                ct = Some(values[0].as_str());
            }
        }
        if !ct?
            .split(';')
            .next()?
            .trim()
            .eq_ignore_ascii_case("application/json")
            || r.body.len() > limits.response_bytes
            || r.body.len() > limits.scratch_bytes
        {
            return None;
        }
        let raw = std::str::from_utf8(r.body).ok()?;
        let (value, _) = rava_format::parse_bounded(
            raw,
            false,
            limits.scratch_bytes.saturating_sub(r.body.len()),
        )
        .ok()?;
        let rava_format::Value::Object(fields) = value else {
            return None;
        };
        if fields.iter().any(|(k, _)| k == "error") {
            return None;
        }
        let (_, rava_format::Value::String(id)) = fields.iter().find(|(k, _)| k == "id")? else {
            return None;
        };
        if !crate::routes::valid_segment(id) {
            return None;
        }
        Some(id.clone())
    };
    match validate() {
        Some(id) => {
            acknowledge(&mut report, &id);
            Ok(report)
        }
        None => Err(partial(report, TerminationReason::Truncated)),
    }
}
