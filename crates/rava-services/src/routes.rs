//! Compiled provider targets. User configuration supplies identifiers, not arbitrary routes.
use crate::Configuration;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Authentication {
    Bearer,
    Token,
    Raw,
    Anthropic,
    Google,
}
impl Authentication {
    pub fn header(self) -> &'static str {
        match self {
            Self::Anthropic => "x-api-key",
            Self::Google => "x-goog-api-key",
            _ => "authorization",
        }
    }
    pub fn prefix(self) -> &'static str {
        match self {
            Self::Bearer => "Bearer ",
            Self::Token => "Token ",
            _ => "",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProtocolStep {
    Execute,
    Upload,
    Submit,
    Poll(String),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub method: &'static str,
    pub path: String,
    pub authentication: Authentication,
    pub headers: Vec<(&'static str, &'static str)>,
}
pub fn valid_segment(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value != "."
        && value != ".."
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}
pub fn provider_name(implementation: &str) -> Option<&'static str> {
    Some(match implementation {
        "openai-speech" | "openai-text" | "openai-decisions" => "openai",
        "assemblyai-speech" => "assemblyai",
        "deepgram-speech" => "deepgram",
        "xai-text" => "xai",
        "anthropic-text" => "anthropic",
        "gemini-text" => "google",
        "groq-text" => "groq",
        "deepseek-text" => "deepseek",
        "resend-mail" => "resend",
        _ => return None,
    })
}
pub fn target(c: &Configuration, step: &ProtocolStep) -> Result<Target, String> {
    let name = c.descriptor.ok_or("unavailable adapter")?.implementation;
    let string = |key: &str| {
        c.canonical
            .get(key)
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| format!("missing route configuration {key}"))
    };
    let mut method = "POST";
    let mut authentication = Authentication::Bearer;
    let mut headers = vec![];
    let path = if name == "assemblyai-speech" {
        authentication = Authentication::Raw;
        match step {
            ProtocolStep::Upload => "/v2/upload".into(),
            ProtocolStep::Submit => "/v2/transcript".into(),
            ProtocolStep::Poll(id) if valid_segment(id) => {
                method = "GET";
                format!("/v2/transcript/{id}")
            }
            _ => return Err("invalid AssemblyAI protocol step".into()),
        }
    } else {
        if *step != ProtocolStep::Execute {
            return Err("protocol step is unavailable for this adapter".into());
        }
        match name {
            "openai-speech" => "/v1/audio/transcriptions".into(),
            "openai-text" => "/v1/responses".into(),
            "openai-decisions" => "/v1/decisions".into(),
            "resend-mail" => "/emails".into(),
            "xai-text" => "/v1/chat/completions".into(),
            "groq-text" => "/openai/v1/chat/completions".into(),
            "deepseek-text" => "/chat/completions".into(),
            "anthropic-text" => {
                authentication = Authentication::Anthropic;
                headers.push(("anthropic-version", "2023-06-01"));
                "/v1/messages".into()
            }
            "gemini-text" => {
                authentication = Authentication::Google;
                let model = string("model")?;
                if !valid_segment(model) {
                    return Err("invalid model path segment".into());
                }
                format!("/v1beta/models/{model}:generateContent")
            }
            "deepgram-speech" => {
                authentication = Authentication::Token;
                let mut query = url::form_urlencoded::Serializer::new(String::new());
                query.append_pair("model", string("model")?);
                let language = string("language")?;
                if language == "auto" {
                    query.append_pair("detect_language", "true");
                } else {
                    query.append_pair("language", language);
                }
                let diarization = c
                    .canonical
                    .get("diarization")
                    .and_then(serde_json::Value::as_bool)
                    .ok_or("missing diarization")?;
                let timestamps = c
                    .canonical
                    .get("timestamps")
                    .and_then(serde_json::Value::as_bool)
                    .ok_or("missing timestamps")?;
                query.append_pair("diarize", if diarization { "true" } else { "false" });
                query.append_pair(
                    "utterances",
                    if diarization || timestamps {
                        "true"
                    } else {
                        "false"
                    },
                );
                query.append_pair("punctuate", "true");
                query.append_pair("multichannel", "false");
                format!("/v1/listen?{}", query.finish())
            }
            _ => return Err("unavailable adapter route".into()),
        }
    };
    Ok(Target {
        method,
        path,
        authentication,
        headers,
    })
}
