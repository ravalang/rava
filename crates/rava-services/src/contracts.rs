//! Provider-independent values. Document and exact-time representations are supplied
//! by the embedding runtime; these types never contain credentials or host handles.
use crate::Confidence;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServiceProvenance {
    pub adapter: String,
    pub adapter_version: String,
    pub provider: String,
    pub requested_model: String,
    pub reported_model: Option<String>,
    pub request_identity: Option<String>,
    pub configuration_fingerprint: String,
    pub input_identity: String,
    pub requested_features: Vec<String>,
    pub transformations: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpeechSegment<Text, Duration> {
    pub start: Duration,
    pub end: Duration,
    pub text: Text,
    pub speaker: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transcript<Text, Duration> {
    pub content: Text,
    pub segments: Vec<SpeechSegment<Text, Duration>>,
    pub language: String,
    pub confidence: Option<Confidence>,
    pub provenance: ServiceProvenance,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputCoverage {
    pub input_identity: String,
    pub references: Vec<String>,
    pub complete: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary<Text> {
    pub content: Text,
    pub coverage: InputCoverage,
    pub confidence: Option<Confidence>,
    pub provenance: ServiceProvenance,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServiceReceipt {
    pub identity: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommitState {
    NotSubmitted,
    Rejected,
    Acknowledged(ServiceReceipt),
    Unknown,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RetryAdvice<Duration, Instant> {
    pub after: Option<Duration>,
    pub at: Option<Instant>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SafeDiagnostic {
    pub code: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminationReason {
    Cancelled,
    DeadlineExceeded,
    Truncated,
    ProviderStopped,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartialTranscript<Text, Duration> {
    pub content: Transcript<Text, Duration>,
    pub coverage: InputCoverage,
    pub reason: TerminationReason,
    pub commitment: CommitState,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartialSummary<Text> {
    pub content: Summary<Text>,
    pub coverage: InputCoverage,
    pub reason: TerminationReason,
    pub commitment: CommitState,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InitializationIssue {
    AdapterUnavailable,
    MissingCredential,
    IncompatibleVersion,
    InvalidConfiguration,
    Denied,
    UnsupportedFeature,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpeechIssue<Text, Duration, Instant> {
    UnsupportedFeature,
    UnsupportedLanguage,
    InvalidCredential,
    Denied,
    RateLimited(RetryAdvice<Duration, Instant>),
    Unavailable,
    DeadlineExceeded(CommitState),
    Cancelled(CommitState),
    Incomplete(Box<PartialTranscript<Text, Duration>>),
    InvalidResponse,
    Other(SafeDiagnostic),
    Pending(Box<PendingTranscription<Duration, Instant>>),
    /// The account has no credit or quota left; its owner must act, so retrying will not help.
    QuotaExhausted,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingTranscription<Duration, Instant> {
    pub receipt: ServiceReceipt,
    pub issue: PendingSpeechIssue<Duration, Instant>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingSpeechIssue<Duration, Instant> {
    RateLimited(RetryAdvice<Duration, Instant>),
    Unavailable,
    InvalidResponse,
    Other(SafeDiagnostic),
    QuotaExhausted,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextServiceIssue<Text, Duration, Instant> {
    UnsupportedFeature,
    UnsupportedLanguage,
    InvalidCredential,
    Denied,
    RateLimited(RetryAdvice<Duration, Instant>),
    Unavailable,
    DeadlineExceeded(CommitState),
    Cancelled(CommitState),
    Incomplete(Box<PartialSummary<Text>>),
    Refused,
    InvalidResponse,
    Other(SafeDiagnostic),
    QuotaExhausted,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MailObservation {
    Accepted,
    Delivered,
    Rejected,
    Unknown,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MailScope {
    Submission,
    RecipientServer,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecipientReport {
    pub recipient: String,
    pub state: MailObservation,
    pub scope: MailScope,
    pub receipt: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeliveryReport {
    pub identity: Option<String>,
    pub recipients: Vec<RecipientReport>,
    pub commitment: CommitState,
    pub provenance: ServiceProvenance,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartialDelivery {
    pub report: DeliveryReport,
    pub reason: TerminationReason,
    pub commitment: CommitState,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MailIssue<Duration, Instant> {
    InvalidRecipient,
    InvalidDocument,
    InvalidCredential,
    Denied,
    RateLimited(RetryAdvice<Duration, Instant>),
    Unavailable,
    DeadlineExceeded(CommitState),
    Cancelled(CommitState),
    Incomplete(Box<PartialDelivery>),
    InvalidResponse,
    Other(SafeDiagnostic),
    UnsupportedFeature,
    IdempotencyConflict,
    QuotaExhausted,
}
impl ServiceProvenance {
    pub fn valid(&self) -> bool {
        [
            &self.adapter,
            &self.adapter_version,
            &self.provider,
            &self.requested_model,
            &self.input_identity,
        ]
        .into_iter()
        .all(|s| crate::valid_identifier(s))
            && self.configuration_fingerprint.len() == 64
            && self
                .configuration_fingerprint
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            && [&self.reported_model, &self.request_identity]
                .into_iter()
                .all(|v| v.as_ref().is_none_or(|s| crate::valid_identifier(s)))
            && [&self.requested_features, &self.transformations]
                .into_iter()
                .all(|v| v.len() <= 64 && v.iter().all(|s| crate::valid_identifier(s)))
    }
}
