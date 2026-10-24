//! Decisions from text, images and JSON: the request a program's questions become, and the
//! checks every reply passes before its answers reach the program.
use super::*;
use serde_json::json;
use std::collections::BTreeSet;

/// A checked image, sent as a data URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecisionImage {
    pub media_type: String,
    pub bytes: Vec<u8>,
}
/// What a question asks, and the image it carries when it has one of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DecisionQuestion {
    Predicate {
        name: String,
        ask: String,
        image: Option<DecisionImage>,
    },
    Choice {
        name: String,
        ask: String,
        choices: Vec<(String, String)>,
        image: Option<DecisionImage>,
    },
    Score {
        name: String,
        ask: String,
        levels: Vec<(String, String)>,
        image: Option<DecisionImage>,
    },
}
impl DecisionQuestion {
    pub fn name(&self) -> &str {
        match self {
            Self::Predicate { name, .. } | Self::Choice { name, .. } | Self::Score { name, .. } => {
                name
            }
        }
    }
}
/// The shared evidence, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DecisionEvidence {
    Words(String),
    Picture(DecisionImage),
    /// Canonical JSON text.
    Data(String),
}
/// One answer, with exact probabilities.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DecisionAnswer {
    Probability {
        name: String,
        probability: BigRational,
    },
    Chosen {
        name: String,
        choice: String,
        probabilities: Vec<(String, BigRational)>,
        confidence: BigRational,
    },
    Scored {
        name: String,
        score: BigRational,
        probabilities: Vec<(String, BigRational)>,
        confidence: BigRational,
    },
    Declined {
        name: String,
    },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecisionsValue {
    pub answers: Vec<DecisionAnswer>,
    pub provenance: ServiceProvenance,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DecisionIssue {
    InvalidQuestion { name: String, problem: String },
    InvalidCredential,
    Denied,
    RateLimited(RetryAdvice<u128, i128>),
    QuotaExhausted,
    Unavailable,
    DeadlineExceeded(CommitState),
    Cancelled(CommitState),
    InvalidResponse,
    Other(SafeDiagnostic),
}
impl From<Validation> for DecisionIssue {
    fn from(_: Validation) -> Self {
        Self::InvalidResponse
    }
}
/// What a reply is checked against.
#[derive(Clone, Debug)]
pub struct DecisionContext {
    provenance: ServiceProvenance,
    questions: Vec<(String, Kind, Vec<String>)>,
    limits: ServiceLimits,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Predicate,
    Choice,
    Score,
}

/// The most questions one request carries, from the provider's documentation.
pub const MAXIMUM_QUESTIONS: usize = 400;

fn invalid(name: &str, problem: &str) -> DecisionIssue {
    DecisionIssue::InvalidQuestion {
        name: name.to_owned(),
        problem: problem.to_owned(),
    }
}
fn image_url(image: &DecisionImage) -> String {
    use base64::Engine;
    format!(
        "data:{};base64,{}",
        image.media_type,
        base64::engine::general_purpose::STANDARD.encode(&image.bytes)
    )
}
fn instructions(ask: &str, image: &Option<DecisionImage>) -> serde_json::Value {
    match image {
        None => json!(ask),
        Some(image) => json!([
            {"type": "input_text", "text": ask},
            {"type": "input_image", "image_url": image_url(image)}
        ]),
    }
}
fn entries(
    name: &str,
    entries: &[(String, String)],
    what: &str,
) -> Result<Vec<String>, DecisionIssue> {
    let mut seen = BTreeSet::new();
    for (value, meaning) in entries {
        if value.trim().is_empty() || meaning.trim().is_empty() {
            return Err(invalid(
                name,
                &format!("a {what} needs a value and its meaning"),
            ));
        }
        if !seen.insert(value.as_str()) {
            return Err(invalid(
                name,
                &format!("the {what} `{value}` appears twice"),
            ));
        }
    }
    Ok(entries.iter().map(|(value, _)| value.clone()).collect())
}

/// Check the questions and build the request. Nothing is sent for a broken question.
pub fn prepare_decisions(
    c: &Configuration,
    questions: &[DecisionQuestion],
    evidence: &[DecisionEvidence],
    limits: ServiceLimits,
) -> Result<(PreparedRequest, DecisionContext), DecisionIssue> {
    if c.descriptor.is_none_or(|d| d.operation != "decide") {
        return Err(DecisionIssue::Other(summary_other_diagnostic(
            "unsupported_feature",
        )));
    }
    if questions.is_empty() || questions.len() > MAXIMUM_QUESTIONS {
        return Err(invalid(
            "",
            &format!(
                "a call asks between 1 and {MAXIMUM_QUESTIONS} questions; this one asks {}",
                questions.len()
            ),
        ));
    }
    let mut names = BTreeSet::new();
    let mut checked = Vec::new();
    let mut wire_questions = Vec::new();
    for question in questions {
        let name = question.name();
        if name.trim().is_empty() {
            return Err(invalid(name, "a question needs a name"));
        }
        if !names.insert(name.to_owned()) {
            return Err(invalid(name, "two questions have this name"));
        }
        match question {
            DecisionQuestion::Predicate { ask, image, .. } => {
                if ask.trim().is_empty() {
                    return Err(invalid(name, "the question asks nothing"));
                }
                checked.push((name.to_owned(), Kind::Predicate, vec![]));
                wire_questions.push(json!({"type": "predicate", "name": name, "instructions": instructions(ask, image)}));
            }
            DecisionQuestion::Choice {
                ask,
                choices,
                image,
                ..
            } => {
                if ask.trim().is_empty() {
                    return Err(invalid(name, "the question asks nothing"));
                }
                if choices.len() < 2 {
                    return Err(invalid(
                        name,
                        "a choice question offers at least two choices",
                    ));
                }
                let values = entries(name, choices, "choice")?;
                checked.push((name.to_owned(), Kind::Choice, values));
                wire_questions.push(json!({"type": "choice", "name": name, "instructions": instructions(ask, image),
                    "choices": choices.iter().map(|(value, meaning)| json!({"value": value, "description": meaning})).collect::<Vec<_>>()}));
            }
            DecisionQuestion::Score {
                ask, levels, image, ..
            } => {
                if ask.trim().is_empty() {
                    return Err(invalid(name, "the question asks nothing"));
                }
                if !(2..=10).contains(&levels.len()) {
                    return Err(invalid(
                        name,
                        "a score question has between 2 and 10 levels",
                    ));
                }
                let labels = entries(name, levels, "level")?;
                checked.push((name.to_owned(), Kind::Score, labels));
                wire_questions.push(json!({"type": "score", "name": name, "instructions": instructions(ask, image),
                    "levels": levels.iter().map(|(label, meaning)| json!({"label": label, "description": meaning})).collect::<Vec<_>>()}));
            }
        }
    }
    let parts = evidence
        .iter()
        .map(|item| match item {
            DecisionEvidence::Words(text) => Ok(json!({"type": "input_text", "text": text})),
            DecisionEvidence::Picture(image) => {
                Ok(json!({"type": "input_image", "image_url": image_url(image)}))
            }
            DecisionEvidence::Data(text) => serde_json::from_str::<serde_json::Value>(text)
                .map(|data| json!({"type": "input_json", "data": data}))
                .map_err(|_| invalid("", "the JSON evidence is not valid JSON")),
        })
        .collect::<Result<Vec<_>, _>>()?;
    let model = config_string(c, "model")?;
    let request = json!({
        "model": model,
        "input": if parts.is_empty() { json!("") } else { json!([{"role": "user", "content": parts}]) },
        "questions": wire_questions,
    });
    let mut body = BoundedBody::new(limits.request_bytes.min(limits.scratch_bytes));
    serde_json::to_writer(&mut body, &request)
        .map_err(|_| DecisionIssue::Other(summary_other_diagnostic("service_request_limit")))?;
    let body = body.finish();
    let p = provenance(
        c,
        identity(&body),
        vec![format!("questions:{}", questions.len())],
        vec!["decisions/v1".into()],
    )?;
    Ok((
        PreparedRequest {
            body,
            content_type: "application/json".into(),
        },
        DecisionContext {
            provenance: p,
            questions: checked,
            limits,
        },
    ))
}
fn summary_other_diagnostic(code: &str) -> SafeDiagnostic {
    match summary_other(code) {
        TextServiceIssue::Other(diagnostic) => diagnostic,
        _ => unreachable!("summary_other builds Other"),
    }
}
fn probability(v: &Value) -> Result<BigRational, Validation> {
    let p = number(v)?;
    if p.is_negative() || *p > BigRational::from_integer(BigInt::from(1)) {
        return Err(Validation::Invalid);
    }
    Ok(p.clone())
}
fn distribution(
    v: &Value,
    key: &str,
    allowed: &[String],
) -> Result<Vec<(String, BigRational)>, Validation> {
    let mut out = Vec::new();
    for row in array(field(v, "probabilities").ok_or(Validation::Invalid)?)? {
        let name = match field(row, key) {
            Some(value) => match value {
                Value::String(text) => text.clone(),
                _ => number(value)?.to_string(),
            },
            None => return Err(Validation::Invalid),
        };
        let label = if key == "value" && allowed.contains(&name) {
            name
        } else if let Some(label) = optional_string(row, "label")? {
            label.to_owned()
        } else if let Ok(index) = name.parse::<usize>() {
            allowed.get(index).cloned().ok_or(Validation::Invalid)?
        } else {
            return Err(Validation::Invalid);
        };
        if !allowed.contains(&label) {
            return Err(Validation::Invalid);
        }
        out.push((
            label,
            probability(field(row, "probability").ok_or(Validation::Invalid)?)?,
        ));
    }
    Ok(out)
}

/// Check a reply: one answer per question asked, of the kind asked, with offered choices and
/// probabilities between 0 and 1.
pub fn decisions_response(
    context: &DecisionContext,
    r: Response<'_>,
) -> Result<DecisionsValue, DecisionIssue> {
    if let Some(failure) = http_failure(&r, context.limits) {
        return Err(match failure {
            HttpFailure::Credential => DecisionIssue::InvalidCredential,
            HttpFailure::Denied => DecisionIssue::Denied,
            HttpFailure::Quota => DecisionIssue::QuotaExhausted,
            HttpFailure::Rate(advice) => DecisionIssue::RateLimited(advice),
            HttpFailure::Unavailable => DecisionIssue::Unavailable,
            HttpFailure::Language | HttpFailure::Feature | HttpFailure::Other => {
                DecisionIssue::Other(summary_other_diagnostic("provider_http_status"))
            }
        });
    }
    json_content(&r)?;
    let value = parse(r.body, context.limits)?;
    object(&value)?;
    if field(&value, "error").is_some_and(|v| !matches!(v, Value::Null)) {
        return Err(DecisionIssue::InvalidResponse);
    }
    let mut p = context.provenance.clone();
    if let Some(model) = optional_string(&value, "model")? {
        p.reported_model = Some(model.to_owned());
    }
    let mut seen = BTreeSet::new();
    let mut answers = Vec::new();
    for item in array(field(&value, "answers").ok_or(Validation::Invalid)?)? {
        let name = required_string(item, "name")?;
        let Some((_, kind, allowed)) = context.questions.iter().find(|(asked, _, _)| asked == name)
        else {
            return Err(DecisionIssue::InvalidResponse);
        };
        if !seen.insert(name.to_owned()) {
            return Err(DecisionIssue::InvalidResponse);
        }
        let answer = match (required_string(item, "type")?, kind) {
            ("refusal", _) => DecisionAnswer::Declined {
                name: name.to_owned(),
            },
            ("predicate", Kind::Predicate) => DecisionAnswer::Probability {
                name: name.to_owned(),
                probability: probability(field(item, "probability").ok_or(Validation::Invalid)?)?,
            },
            ("choice", Kind::Choice) => {
                let choice = required_string(item, "choice")?;
                if !allowed.iter().any(|value| value == choice) {
                    return Err(DecisionIssue::InvalidResponse);
                }
                DecisionAnswer::Chosen {
                    name: name.to_owned(),
                    choice: choice.to_owned(),
                    probabilities: distribution(item, "value", allowed)?,
                    confidence: probability(field(item, "confidence").ok_or(Validation::Invalid)?)?,
                }
            }
            ("score", Kind::Score) => {
                let score = number(field(item, "score").ok_or(Validation::Invalid)?)?.clone();
                let top = BigRational::from_integer(BigInt::from(allowed.len().saturating_sub(1)));
                if score.is_negative() || score > top {
                    return Err(DecisionIssue::InvalidResponse);
                }
                DecisionAnswer::Scored {
                    name: name.to_owned(),
                    score,
                    probabilities: distribution(item, "value", allowed)?,
                    confidence: probability(field(item, "confidence").ok_or(Validation::Invalid)?)?,
                }
            }
            _ => return Err(DecisionIssue::InvalidResponse),
        };
        answers.push(answer);
    }
    if seen.len() != context.questions.len() {
        return Err(DecisionIssue::InvalidResponse);
    }
    Ok(DecisionsValue {
        answers,
        provenance: p,
    })
}
