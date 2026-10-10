//! Provider wire envelopes feed the same exact summary and coverage validator.
use super::*;
use serde_json::json;
use std::borrow::Cow;

pub(super) fn request(
    c: &Configuration,
    input: &str,
    instructions: &str,
    schema: serde_json::Value,
) -> Result<serde_json::Value, SummaryError> {
    let name = c.descriptor.ok_or(Validation::Invalid)?.implementation;
    let model = config_string(c, "model")?;
    let maximum = &c.canonical["maximum_output_tokens"];
    Ok(match name {
        "xai-text" | "groq-text" | "deepseek-text" => {
            let schema_mode = config_string(c, "output_mode")? == "json-schema";
            let instruction = if schema_mode {
                instructions.to_owned()
            } else {
                format!("{instructions}\nReturn a JSON object conforming to this schema: {schema}")
            };
            let format = if schema_mode {
                json!({"type":"json_schema","json_schema":{"name":"rava_summary_v1","strict":true,"schema":schema}})
            } else {
                json!({"type":"json_object"})
            };
            let mut value = json!({"model":model,"messages":[{"role":"system","content":instruction},{"role":"user","content":input}],"stream":false,"n":1,"response_format":format});
            value[if name == "groq-text" {
                "max_completion_tokens"
            } else {
                "max_tokens"
            }] = maximum.clone();
            value
        }
        "anthropic-text" => {
            json!({"model":model,"max_tokens":maximum,"system":instructions,"messages":[{"role":"user","content":input}],"stream":false,"output_config":{"format":{"type":"json_schema","schema":schema}}})
        }
        "gemini-text" => {
            json!({"systemInstruction":{"parts":[{"text":instructions}]},"contents":[{"role":"user","parts":[{"text":input}]}],"generationConfig":{"maxOutputTokens":maximum,"candidateCount":1,"responseMimeType":"application/json","responseJsonSchema":schema}})
        }
        _ => return Err(TextServiceIssue::UnsupportedFeature),
    })
}

fn provenance_for(
    context: &SummaryContext,
    r: &Response<'_>,
    model: Option<&str>,
    id: Option<&str>,
) -> Result<ServiceProvenance, SummaryError> {
    let mut p = context.provenance.clone();
    let mut header_id = None;
    for key in ["x-request-id", "request-id", "x-goog-request-id"] {
        if let Some(value) = single_header(r, key)? {
            if !crate::valid_identifier(value) || header_id.is_some_and(|known| known != value) {
                return Err(TextServiceIssue::InvalidResponse);
            }
            header_id = Some(value);
        }
    }
    if id.is_some_and(|v| !crate::valid_identifier(v)) {
        return Err(TextServiceIssue::InvalidResponse);
    }
    p.request_identity = header_id.or(id).map(str::to_owned);
    if let Some(model) = model {
        if !crate::valid_identifier(model)
            || !(model_matches(&p.requested_model, model)
                || context.reported_models.iter().any(|v| v == model))
        {
            return Err(TextServiceIssue::InvalidResponse);
        }
        p.reported_model = Some(model.into());
    }
    if !p.valid() {
        return Err(TextServiceIssue::InvalidResponse);
    }
    Ok(p)
}

struct Envelope<'a> {
    text: Cow<'a, str>,
    incomplete: bool,
    model: Option<&'a str>,
    id: Option<&'a str>,
}
fn chat(v: &Value) -> Result<Envelope<'_>, SummaryError> {
    if required_string(v, "object")? != "chat.completion" {
        return Err(TextServiceIssue::InvalidResponse);
    }
    let id = required_string(v, "id")?;
    let model = required_string(v, "model")?;
    let choices = array(field(v, "choices").ok_or(Validation::Invalid)?)?;
    if choices.len() != 1 {
        return Err(TextServiceIssue::InvalidResponse);
    }
    let choice = &choices[0];
    if let Some(index) = field(choice, "index")
        && !number(index)?.is_zero()
    {
        return Err(TextServiceIssue::InvalidResponse);
    }
    let message = field(choice, "message").ok_or(Validation::Invalid)?;
    if required_string(message, "role")? != "assistant" {
        return Err(TextServiceIssue::InvalidResponse);
    }
    if field(message, "tool_calls")
        .is_some_and(|v| !matches!(v, Value::Null) && !matches!(v,Value::Array(a) if a.is_empty()))
        || field(message, "function_call").is_some_and(|v| !matches!(v, Value::Null))
    {
        return Err(TextServiceIssue::UnsupportedFeature);
    }
    if let Some(refusal) = optional_string(message, "refusal")?
        && !refusal.is_empty()
    {
        return Err(TextServiceIssue::Refused);
    }
    let incomplete = match required_string(choice, "finish_reason")? {
        "stop" => false,
        "length" => true,
        "content_filter" => return Err(TextServiceIssue::Refused),
        "tool_calls" | "function_call" => return Err(TextServiceIssue::UnsupportedFeature),
        _ => return Err(TextServiceIssue::InvalidResponse),
    };
    let text = match optional_string(message, "content")? {
        Some(s) => s,
        None if incomplete => return Err(summary_other("incomplete_response")),
        None => return Err(TextServiceIssue::InvalidResponse),
    };
    Ok(Envelope {
        text: Cow::Borrowed(text),
        incomplete,
        model: Some(model),
        id: Some(id),
    })
}
fn join_text<'a>(
    parts: Vec<&'a str>,
    limits: ServiceLimits,
    reserved: usize,
) -> Result<Cow<'a, str>, SummaryError> {
    if parts.is_empty() {
        return Err(TextServiceIssue::InvalidResponse);
    }
    if parts.len() == 1 {
        return Ok(Cow::Borrowed(parts[0]));
    }
    let size = parts
        .iter()
        .try_fold(0usize, |n, s| n.checked_add(s.len()))
        .ok_or(Validation::Limit)?;
    if reserved.saturating_add(size) > limits.scratch_bytes || size > limits.response_bytes {
        return Err(Validation::Limit.into());
    }
    let mut out = String::new();
    out.try_reserve_exact(size).map_err(|_| Validation::Limit)?;
    for text in parts {
        out.push_str(text);
    }
    Ok(Cow::Owned(out))
}
fn anthropic(
    v: &Value,
    limits: ServiceLimits,
    reserved: usize,
) -> Result<Envelope<'_>, SummaryError> {
    if required_string(v, "type")? != "message" || required_string(v, "role")? != "assistant" {
        return Err(TextServiceIssue::InvalidResponse);
    }
    let id = required_string(v, "id")?;
    let model = required_string(v, "model")?;
    let incomplete = match required_string(v, "stop_reason")? {
        "end_turn" => false,
        "max_tokens" | "model_context_window_exceeded" => true,
        "refusal" => return Err(TextServiceIssue::Refused),
        "tool_use" => return Err(TextServiceIssue::UnsupportedFeature),
        _ => return Err(TextServiceIssue::InvalidResponse),
    };
    let content = array(field(v, "content").ok_or(Validation::Invalid)?)?;
    let mut parts = Vec::new();
    for item in content {
        match required_string(item, "type")? {
            "text" => parts.push(required_string(item, "text")?),
            "thinking" | "redacted_thinking" => {}
            "refusal" => return Err(TextServiceIssue::Refused),
            _ => return Err(TextServiceIssue::UnsupportedFeature),
        }
    }
    if parts.is_empty() && incomplete {
        return Err(summary_other("incomplete_response"));
    }
    Ok(Envelope {
        text: join_text(parts, limits, reserved)?,
        incomplete,
        model: Some(model),
        id: Some(id),
    })
}
fn gemini(v: &Value, limits: ServiceLimits, reserved: usize) -> Result<Envelope<'_>, SummaryError> {
    if let Some(feedback) = field(v, "promptFeedback")
        && let Some(reason) = optional_string(feedback, "blockReason")?
        && reason != "BLOCK_REASON_UNSPECIFIED"
        && !reason.is_empty()
    {
        return Err(TextServiceIssue::Refused);
    }
    let candidates = array(field(v, "candidates").ok_or(Validation::Invalid)?)?;
    if candidates.len() != 1 {
        return Err(TextServiceIssue::InvalidResponse);
    }
    let candidate = &candidates[0];
    if let Some(index) = field(candidate, "index")
        && !number(index)?.is_zero()
    {
        return Err(TextServiceIssue::InvalidResponse);
    }
    let incomplete = match required_string(candidate, "finishReason")? {
        "STOP" => false,
        "MAX_TOKENS" => true,
        "SAFETY" | "RECITATION" | "BLOCKLIST" | "PROHIBITED_CONTENT" | "SPII" | "IMAGE_SAFETY" => {
            return Err(TextServiceIssue::Refused);
        }
        "UNEXPECTED_TOOL_CALL" | "MALFORMED_FUNCTION_CALL" => {
            return Err(TextServiceIssue::UnsupportedFeature);
        }
        _ => return Err(TextServiceIssue::InvalidResponse),
    };
    let content = match field(candidate, "content") {
        Some(v) => v,
        None if incomplete => return Err(summary_other("incomplete_response")),
        None => return Err(TextServiceIssue::InvalidResponse),
    };
    if required_string(content, "role")? != "model" {
        return Err(TextServiceIssue::InvalidResponse);
    }
    let rows = array(field(content, "parts").ok_or(Validation::Invalid)?)?;
    let mut parts = vec![];
    for part in rows {
        let fields = object(part)?;
        if fields
            .iter()
            .any(|(k, _)| !["text", "thought", "thoughtSignature"].contains(&k.as_str()))
        {
            return Err(TextServiceIssue::UnsupportedFeature);
        }
        let thought = field(part, "thought")
            .map(boolean)
            .transpose()?
            .unwrap_or(false);
        let text = required_string(part, "text")?;
        if !thought {
            parts.push(text);
        }
    }
    if parts.is_empty() && incomplete {
        return Err(summary_other("incomplete_response"));
    }
    Ok(Envelope {
        text: join_text(parts, limits, reserved)?,
        incomplete,
        model: optional_string(v, "modelVersion")?,
        id: optional_string(v, "responseId")?,
    })
}
pub(super) fn response(
    context: &SummaryContext,
    r: Response<'_>,
    interruption: Option<Interruption>,
) -> Result<SummaryValue, SummaryError> {
    if let Some(e) = http_failure(&r, context.limits) {
        return Err(e.summary());
    }
    json_content(&r)?;
    let (value, reserved) = parse_reserved(r.body, context.limits)?;
    object(&value)?;
    if field(&value, "error").is_some_and(|v| !matches!(v, Value::Null)) {
        return Err(TextServiceIssue::InvalidResponse);
    }
    let envelope = match context.adapter {
        "xai-text" | "groq-text" | "deepseek-text" => chat(&value)?,
        "anthropic-text" => anthropic(&value, context.limits, reserved)?,
        "gemini-text" => gemini(&value, context.limits, reserved)?,
        _ => return Err(TextServiceIssue::UnsupportedFeature),
    };
    let p = provenance_for(context, &r, envelope.model, envelope.id)?;
    let additional = if matches!(envelope.text, Cow::Owned(_)) {
        envelope.text.len()
    } else {
        0
    };
    super::summary::finish_summary(
        context,
        &envelope.text,
        reserved.saturating_add(additional),
        if envelope.incomplete {
            "incomplete"
        } else {
            "completed"
        },
        p,
        envelope.id,
        interruption,
    )
}
