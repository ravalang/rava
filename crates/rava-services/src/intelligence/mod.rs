//! Bounded OpenAI wire contracts and provider-independent result validation.
mod recorded;
mod speech;
pub use recorded::{
    AssemblyState, RecordedContext, assembly_response, assembly_submit_request,
    assembly_upload_response, deepgram_response, prepare_recorded,
};
mod decisions;
mod decisions_wire;
mod summary;
mod text_providers;
use crate::{Configuration, contracts::*};
pub use decisions::{
    DecisionAnswer, DecisionContext, DecisionEvidence, DecisionImage, DecisionIssue,
    DecisionQuestion, DecisionsValue, MAXIMUM_QUESTIONS, decisions_response, prepare_decisions,
};
use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{Signed, ToPrimitive, Zero};
use rava_format::Value;
use sha2::{Digest, Sha256};
pub use speech::{AudioSource, SpeechContext, prepare_speech, speech_response};
use std::{collections::BTreeMap, io::Write};
pub use summary::{
    SummaryContext, SummaryLength, SummaryOptions, SummaryStyle, prepare_summary,
    prepare_summary_with_options, summary_response,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    pub paragraphs: Vec<String>,
    pub language: String,
}
pub type TranscriptValue = Transcript<Document, u128>;
pub type SummaryValue = Summary<Document>;
pub type SpeechError = SpeechIssue<Document, u128, i128>;
pub type SummaryError = TextServiceIssue<Document, u128, i128>;
#[derive(Clone, Copy, Debug)]
pub struct ServiceLimits {
    pub request_bytes: usize,
    pub response_bytes: usize,
    pub output_bytes: usize,
    pub segments: usize,
    pub units: usize,
    pub scratch_bytes: usize,
}
impl Default for ServiceLimits {
    fn default() -> Self {
        Self {
            request_bytes: 32_000_000,
            response_bytes: rava_format::MAX_INPUT,
            output_bytes: 262_144,
            segments: 2048,
            units: 2048,
            scratch_bytes: 33_554_432,
        }
    }
}
impl ServiceLimits {
    pub fn validate(
        &self,
    ) -> Result<(), rava_source::diagnostic::configuration::ConfigurationError> {
        use rava_source::diagnostic::configuration::{self as c, Origin};
        for (name, n) in [
            ("service.request_bytes", self.request_bytes),
            ("service.response_bytes", self.response_bytes),
            ("service.output_bytes", self.output_bytes),
            ("service.segments", self.segments),
            ("service.units", self.units),
            ("service.scratch_bytes", self.scratch_bytes),
        ] {
            c::bounded(name, n as u64, 1, usize::MAX as u64, Origin::RuntimeSetting)?;
        }
        Ok(())
    }
    pub fn from_lookup(
        mut get: impl FnMut(
            &str,
            u64,
        )
            -> Result<u64, rava_source::diagnostic::configuration::ConfigurationError>,
    ) -> Result<Self, rava_source::diagnostic::configuration::ConfigurationError> {
        use rava_source::diagnostic::configuration::{self as c, Origin};
        let mut result = Self::default();
        for (name, field) in [
            ("RAVA_MAX_SERVICE_REQUEST_BYTES", &mut result.request_bytes),
            (
                "RAVA_MAX_SERVICE_RESPONSE_BYTES",
                &mut result.response_bytes,
            ),
            ("RAVA_MAX_SERVICE_OUTPUT_BYTES", &mut result.output_bytes),
            ("RAVA_MAX_SERVICE_SEGMENTS", &mut result.segments),
            ("RAVA_MAX_SERVICE_UNITS", &mut result.units),
            ("RAVA_MAX_SERVICE_SCRATCH_BYTES", &mut result.scratch_bytes),
        ] {
            let default = *field as u64;
            *field = c::bounded(
                name,
                get(name, default)?,
                1,
                usize::MAX as u64,
                Origin::Environment,
            )
            .map_err(|e| e.with_default(default))? as usize;
        }
        Ok(result)
    }
}
pub struct PreparedRequest {
    pub body: Vec<u8>,
    pub content_type: String,
}
impl std::fmt::Debug for PreparedRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparedRequest")
            .field("bytes", &self.body.len())
            .field("content_type", &self.content_type)
            .finish()
    }
}
pub struct Response<'a> {
    pub status: u16,
    pub headers: &'a BTreeMap<String, Vec<String>>,
    pub body: &'a [u8],
}
#[derive(Clone, Debug)]
pub struct Interruption {
    pub reason: TerminationReason,
    pub commitment: CommitState,
}
#[derive(Clone, Copy, Debug)]
pub(super) enum Validation {
    Invalid,
    Limit,
}
impl From<Validation> for SpeechError {
    fn from(e: Validation) -> Self {
        match e {
            Validation::Invalid => Self::InvalidResponse,
            Validation::Limit => speech_other("service_response_limit"),
        }
    }
}
impl From<Validation> for SummaryError {
    fn from(e: Validation) -> Self {
        match e {
            Validation::Invalid => Self::InvalidResponse,
            Validation::Limit => summary_other("service_response_limit"),
        }
    }
}
pub fn speech_other(code: &str) -> SpeechError {
    SpeechIssue::Other(SafeDiagnostic { code: code.into() })
}
pub fn summary_other(code: &str) -> SummaryError {
    TextServiceIssue::Other(SafeDiagnostic { code: code.into() })
}
fn parser_error(e: rava_format::Error) -> Validation {
    match e.kind {
        rava_format::ErrorKind::Limit => Validation::Limit,
        _ => Validation::Invalid,
    }
}
pub(super) fn parse(body: &[u8], limits: ServiceLimits) -> Result<Value, Validation> {
    parse_reserved(body, limits).map(|(v, _)| v)
}
pub(super) fn parse_reserved(
    body: &[u8],
    limits: ServiceLimits,
) -> Result<(Value, usize), Validation> {
    if body.len() > limits.response_bytes || body.len() > limits.scratch_bytes {
        return Err(Validation::Limit);
    }
    let text = std::str::from_utf8(body).map_err(|_| Validation::Invalid)?;
    rava_format::parse_bounded(text, false, limits.scratch_bytes.saturating_sub(body.len()))
        .map(|(v, n)| (v, n.saturating_add(body.len())))
        .map_err(parser_error)
}
pub(super) fn object(v: &Value) -> Result<&[(String, Value)], Validation> {
    if let Value::Object(m) = v {
        Ok(m)
    } else {
        Err(Validation::Invalid)
    }
}
pub(super) fn field<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    if let Value::Object(m) = v {
        m.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    } else {
        None
    }
}
pub(super) fn string(v: &Value) -> Result<&str, Validation> {
    if let Value::String(s) = v {
        Ok(s)
    } else {
        Err(Validation::Invalid)
    }
}
pub(super) fn required_string<'a>(v: &'a Value, key: &str) -> Result<&'a str, Validation> {
    string(field(v, key).ok_or(Validation::Invalid)?)
}
pub(super) fn array(v: &Value) -> Result<&[Value], Validation> {
    if let Value::Array(v) = v {
        Ok(v)
    } else {
        Err(Validation::Invalid)
    }
}
pub(super) fn boolean(v: &Value) -> Result<bool, Validation> {
    if let Value::Bool(b) = v {
        Ok(*b)
    } else {
        Err(Validation::Invalid)
    }
}
pub(super) fn number(v: &Value) -> Result<&BigRational, Validation> {
    if let Value::Number(n) = v {
        Ok(n)
    } else {
        Err(Validation::Invalid)
    }
}
pub(super) fn optional_string<'a>(v: &'a Value, key: &str) -> Result<Option<&'a str>, Validation> {
    match field(v, key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => Ok(Some(string(v)?)),
    }
}
pub(super) fn owned_text(
    s: &str,
    used: &mut usize,
    limits: ServiceLimits,
) -> Result<String, Validation> {
    *used = used.checked_add(s.len()).ok_or(Validation::Limit)?;
    if *used > limits.output_bytes || s.contains('\0') {
        return Err(if s.contains('\0') {
            Validation::Invalid
        } else {
            Validation::Limit
        });
    }
    let mut out = String::new();
    out.try_reserve_exact(s.len())
        .map_err(|_| Validation::Limit)?;
    out.push_str(s);
    Ok(out)
}
pub(super) fn nanos(n: &BigRational) -> Result<u128, Validation> {
    if n.is_negative() {
        return Err(Validation::Invalid);
    }
    let scaled = n * BigInt::from(1_000_000_000u64);
    let q = scaled.numer() / scaled.denom();
    let rem = scaled.numer() % scaled.denom();
    (q + BigInt::from(u8::from(&rem * 2 >= *scaled.denom())))
        .to_u128()
        .ok_or(Validation::Invalid)
}
pub(super) fn config_string<'a>(c: &'a Configuration, key: &str) -> Result<&'a str, Validation> {
    c.canonical
        .get(key)
        .and_then(serde_json::Value::as_str)
        .ok_or(Validation::Invalid)
}
pub(super) fn config_bool(c: &Configuration, key: &str) -> Result<bool, Validation> {
    c.canonical
        .get(key)
        .and_then(serde_json::Value::as_bool)
        .ok_or(Validation::Invalid)
}
pub(super) fn identity(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub(super) fn provenance(
    c: &Configuration,
    input: String,
    features: Vec<String>,
    transformations: Vec<String>,
) -> Result<ServiceProvenance, Validation> {
    let d = c.descriptor.ok_or(Validation::Invalid)?;
    Ok(ServiceProvenance {
        adapter: d.implementation.into(),
        adapter_version: d.version.into(),
        provider: crate::routes::provider_name(d.implementation)
            .ok_or(Validation::Invalid)?
            .into(),
        requested_model: config_string(c, "model")?.into(),
        reported_model: None,
        request_identity: None,
        configuration_fingerprint: c.fingerprint.clone(),
        input_identity: input,
        requested_features: features,
        transformations,
    })
}
pub(super) fn single_header<'a>(
    r: &'a Response<'_>,
    key: &str,
) -> Result<Option<&'a str>, Validation> {
    let mut found = None;
    for (name, values) in r.headers {
        if name.eq_ignore_ascii_case(key) {
            if found.is_some() || values.len() != 1 {
                return Err(Validation::Invalid);
            }
            found = Some(values[0].as_str());
        }
    }
    Ok(found)
}
pub(super) fn response_provenance(
    mut p: ServiceProvenance,
    r: &Response<'_>,
    v: &Value,
) -> Result<ServiceProvenance, Validation> {
    let a = single_header(r, "x-request-id")?;
    let b = single_header(r, "request-id")?;
    if let (Some(a), Some(b)) = (a, b)
        && a != b
    {
        return Err(Validation::Invalid);
    }
    if let Some(id) = a.or(b) {
        if !crate::valid_identifier(id) {
            return Err(Validation::Invalid);
        }
        p.request_identity = Some(id.into());
    }
    if let Some(model) = optional_string(v, "model")? {
        if !model_matches(&p.requested_model, model) {
            return Err(Validation::Invalid);
        }
        p.reported_model = Some(model.into());
    }
    if !p.valid() {
        return Err(Validation::Invalid);
    }
    Ok(p)
}
pub fn model_matches(requested: &str, reported: &str) -> bool {
    if requested == reported {
        return true;
    }
    reported
        .strip_prefix(requested)
        .and_then(|s| s.strip_prefix('-'))
        .is_some_and(|s| {
            let bytes = s.as_bytes();
            bytes.len() == 10
                && bytes[4] == b'-'
                && bytes[7] == b'-'
                && bytes
                    .iter()
                    .enumerate()
                    .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
                && s[5..7].parse::<u8>().is_ok_and(|n| (1..=12).contains(&n))
                && s[8..10].parse::<u8>().is_ok_and(|n| (1..=31).contains(&n))
        })
}
pub(super) fn json_content(r: &Response<'_>) -> Result<(), Validation> {
    let content = single_header(r, "content-type")?.ok_or(Validation::Invalid)?;
    if !content
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .eq_ignore_ascii_case("application/json")
    {
        return Err(Validation::Invalid);
    }
    Ok(())
}
pub fn retry_advice(r: &Response<'_>) -> RetryAdvice<u128, i128> {
    let empty = || RetryAdvice {
        after: None,
        at: None,
    };
    let Ok(Some(text)) = single_header(r, "retry-after") else {
        return empty();
    };
    let text = text.trim();
    if !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) {
        return RetryAdvice {
            after: text
                .parse::<u128>()
                .ok()
                .and_then(|n| n.checked_mul(1_000_000_000)),
            at: None,
        };
    }
    let Ok(time) = httpdate::parse_http_date(text) else {
        return empty();
    };
    let at = match time.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => i128::try_from(d.as_nanos()).ok(),
        Err(e) => i128::try_from(e.duration().as_nanos())
            .ok()
            .and_then(i128::checked_neg),
    };
    RetryAdvice { after: None, at }
}
pub(super) enum HttpFailure {
    Credential,
    Denied,
    Quota,
    Rate(RetryAdvice<u128, i128>),
    Unavailable,
    Language,
    Feature,
    Other,
}
pub(super) fn http_failure(r: &Response<'_>, limits: ServiceLimits) -> Option<HttpFailure> {
    if r.status == 200 {
        return None;
    }
    // An account out of credit is named by the provider's own error, never by the status
    // alone: a plain 429 stays a rate limit with its retry advice.
    if r.status == 402 || matches!(r.status, 400 | 403 | 429) && quota_error(r, limits) {
        return Some(HttpFailure::Quota);
    }
    Some(match r.status {
        401 => HttpFailure::Credential,
        403 => HttpFailure::Denied,
        429 => HttpFailure::Rate(retry_advice(r)),
        408 | 425 | 500..=599 => HttpFailure::Unavailable,
        400 | 404 | 413 | 415 | 422 => {
            let parsed = parse(r.body, limits).ok();
            let code = parsed
                .as_ref()
                .and_then(|v| field(v, "error"))
                .and_then(|v| field(v, "code"))
                .and_then(|v| string(v).ok());
            match code {
                Some("unsupported_language" | "invalid_language") => HttpFailure::Language,
                Some(
                    "unsupported_feature"
                    | "unsupported_format"
                    | "model_not_found"
                    | "context_length_exceeded",
                ) => HttpFailure::Feature,
                _ => HttpFailure::Other,
            }
        }
        _ => HttpFailure::Other,
    })
}
/// Whether the body names an exhausted quota or credit balance: OpenAI's `insufficient_quota`
/// type or code and `credit_balance_exhausted` code, verified live on 24 October 2026.
fn quota_error(r: &Response<'_>, limits: ServiceLimits) -> bool {
    let Ok(parsed) = parse(r.body, limits) else {
        return false;
    };
    let Some(error) = field(&parsed, "error") else {
        return false;
    };
    let named = |key| field(error, key).and_then(|v| string(v).ok());
    matches!(named("type"), Some("insufficient_quota"))
        || matches!(
            named("code"),
            Some("insufficient_quota" | "credit_balance_exhausted" | "billing_hard_limit_reached")
        )
}
impl HttpFailure {
    fn speech(self) -> SpeechError {
        match self {
            Self::Credential => SpeechIssue::InvalidCredential,
            Self::Denied => SpeechIssue::Denied,
            Self::Quota => SpeechIssue::QuotaExhausted,
            Self::Rate(a) => SpeechIssue::RateLimited(a),
            Self::Unavailable => SpeechIssue::Unavailable,
            Self::Language => SpeechIssue::UnsupportedLanguage,
            Self::Feature => SpeechIssue::UnsupportedFeature,
            Self::Other => speech_other("provider_http_status"),
        }
    }
    fn summary(self) -> SummaryError {
        match self {
            Self::Credential => TextServiceIssue::InvalidCredential,
            Self::Denied => TextServiceIssue::Denied,
            Self::Quota => TextServiceIssue::QuotaExhausted,
            Self::Rate(a) => TextServiceIssue::RateLimited(a),
            Self::Unavailable => TextServiceIssue::Unavailable,
            Self::Language => TextServiceIssue::UnsupportedLanguage,
            Self::Feature => TextServiceIssue::UnsupportedFeature,
            Self::Other => summary_other("provider_http_status"),
        }
    }
}
pub(super) struct BoundedBody {
    bytes: Vec<u8>,
    maximum: usize,
}
impl BoundedBody {
    pub(super) fn new(maximum: usize) -> Self {
        Self {
            bytes: vec![],
            maximum,
        }
    }
    pub(super) fn finish(self) -> Vec<u8> {
        self.bytes
    }
}
impl Write for BoundedBody {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self
            .bytes
            .len()
            .checked_add(buf.len())
            .filter(|n| *n <= self.maximum)
            .ok_or_else(|| std::io::Error::other("request limit"))?;
        if n > self.bytes.capacity() {
            let cap = self
                .bytes
                .capacity()
                .max(1024)
                .saturating_mul(2)
                .max(n)
                .min(self.maximum);
            self.bytes
                .try_reserve_exact(cap - self.bytes.len())
                .map_err(|_| std::io::Error::other("request allocation"))?;
        }
        self.bytes.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
pub(super) fn acknowledgement(p: &ServiceProvenance, fallback: Option<&str>) -> CommitState {
    match p.request_identity.as_deref().or(fallback) {
        Some(id) => CommitState::Acknowledged(ServiceReceipt {
            identity: id.into(),
        }),
        None => CommitState::Unknown,
    }
}

#[cfg(test)]
mod quota_tests {
    use super::*;

    fn failure(status: u16, body: &str) -> Option<HttpFailure> {
        let headers = BTreeMap::new();
        http_failure(
            &Response {
                status,
                headers: &headers,
                body: body.as_bytes(),
            },
            ServiceLimits::default(),
        )
    }

    /// The reply OpenAI gave on 24 October 2026 for an account with no credit.
    #[test]
    fn an_account_out_of_credit_is_quota_exhausted_not_rate_limited() {
        let body = r#"{"error":{"message":"You have no credits remaining.","type":"insufficient_quota","param":null,"code":"credit_balance_exhausted"}}"#;
        assert!(matches!(failure(429, body), Some(HttpFailure::Quota)));
        assert!(matches!(failure(402, "{}"), Some(HttpFailure::Quota)));
        assert!(matches!(
            failure(
                429,
                r#"{"error":{"type":"requests","code":"rate_limit_exceeded"}}"#
            ),
            Some(HttpFailure::Rate(_))
        ));
        assert!(matches!(failure(429, ""), Some(HttpFailure::Rate(_))));
        assert!(matches!(
            failure(429, body).unwrap().summary(),
            TextServiceIssue::QuotaExhausted
        ));
    }
}
