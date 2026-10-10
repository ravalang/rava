//! Exact prerecorded speech validation and the AssemblyAI job protocol.
use super::*;
use crate::Confidence;
use serde_json::json;

#[derive(Clone, Debug)]
pub struct RecordedContext {
    config: Configuration,
    provenance: ServiceProvenance,
    language: String,
    duration: BigRational,
    lossless: bool,
    timestamps: bool,
    diarization: bool,
    limits: ServiceLimits,
}
impl RecordedContext {
    pub fn poll_interval_milliseconds(&self) -> Option<u64> {
        self.config
            .canonical
            .get("poll_interval_milliseconds")
            .and_then(serde_json::Value::as_u64)
    }
}
fn content_type(container: &str) -> Result<&'static str, SpeechError> {
    match container {
        "wav" => Ok("audio/wav"),
        "flac" => Ok("audio/flac"),
        "mp3" => Ok("audio/mpeg"),
        "mp4" => Ok("audio/mp4"),
        _ => Err(SpeechIssue::UnsupportedFeature),
    }
}
pub fn prepare_recorded(
    c: &Configuration,
    a: AudioSource<'_>,
    limits: ServiceLimits,
) -> Result<(PreparedRequest, RecordedContext), SpeechError> {
    limits
        .validate()
        .map_err(|_| speech_other("service_limits"))?;
    let adapter = c
        .descriptor
        .ok_or(SpeechIssue::UnsupportedFeature)?
        .implementation;
    if !matches!(adapter, "deepgram-speech" | "assemblyai-speech") {
        return Err(SpeechIssue::UnsupportedFeature);
    }
    if a.bytes.is_empty() || a.frames == 0 {
        return Err(speech_other("empty_audio"));
    }
    if a.rate == 0 {
        return Err(SpeechIssue::InvalidResponse);
    }
    let mime = content_type(a.container)?;
    if a.bytes.len() > limits.request_bytes
        || a.bytes.len().saturating_add(16384) > limits.scratch_bytes
    {
        return Err(speech_other("service_request_limit"));
    }
    let language = config_string(c, "language")?;
    let timestamps = config_bool(c, "timestamps")?;
    let diarization = config_bool(c, "diarization")?;
    let p = provenance(
        c,
        identity(a.bytes),
        vec![
            format!("language:{language}"),
            format!("timestamps:{timestamps}"),
            format!("diarization:{diarization}"),
        ],
        vec![],
    )?;
    let context = RecordedContext {
        config: c.clone(),
        provenance: p,
        language: language.into(),
        duration: BigRational::new(a.frames.into(), a.rate.into()),
        lossless: matches!(a.container, "wav" | "flac"),
        timestamps,
        diarization,
        limits,
    };
    let mut body = Vec::new();
    body.try_reserve_exact(a.bytes.len())
        .map_err(|_| speech_other("service_request_limit"))?;
    body.extend_from_slice(a.bytes);
    Ok((
        PreparedRequest {
            body,
            content_type: if adapter == "assemblyai-speech" {
                "application/octet-stream"
            } else {
                mime
            }
            .into(),
        },
        context,
    ))
}
fn response_value(
    context: &RecordedContext,
    r: &Response<'_>,
) -> Result<(Value, usize), SpeechError> {
    if let Some(e) = http_failure(r, context.limits) {
        return Err(e.speech());
    }
    json_content(r)?;
    let parsed = parse_reserved(r.body, context.limits)?;
    object(&parsed.0)?;
    Ok(parsed)
}
fn optional_confidence(value: Option<&Value>) -> Result<Option<Confidence>, SpeechError> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let n = number(v)?;
            if !Confidence::contains(n) {
                return Err(SpeechIssue::InvalidResponse);
            }
            Ok(Confidence::new(n.clone()))
        }
    }
}
fn language(context: &RecordedContext, value: Option<&str>) -> Result<String, SpeechError> {
    let language = value
        .map(|s| s.replace('_', "-").to_lowercase())
        .unwrap_or_else(|| "und".into());
    if !rava_format::text::valid_language(&language) {
        return Err(SpeechIssue::InvalidResponse);
    }
    if context.language != "auto" && language != "und" && language != context.language {
        return Err(SpeechIssue::UnsupportedLanguage);
    }
    Ok(language)
}
fn provenance_for(
    context: &RecordedContext,
    r: &Response<'_>,
    body_id: &str,
    model: Option<&str>,
) -> Result<ServiceProvenance, SpeechError> {
    if !crate::routes::valid_segment(body_id) {
        return Err(SpeechIssue::InvalidResponse);
    }
    let mut p = context.provenance.clone();
    let mut header_id = None;
    for key in ["x-request-id", "request-id", "dg-request-id"] {
        if let Some(value) = single_header(r, key)? {
            if !crate::valid_identifier(value) || header_id.is_some_and(|prior| prior != value) {
                return Err(SpeechIssue::InvalidResponse);
            }
            header_id = Some(value);
        }
    }
    // The AssemblyAI transcript ID names the accepted job throughout its lifecycle.
    p.request_identity = Some(
        if p.provider == "assemblyai" {
            body_id
        } else {
            header_id.unwrap_or(body_id)
        }
        .into(),
    );
    if let Some(model) = model {
        let aliases = context
            .config
            .canonical
            .get("reported_models")
            .and_then(serde_json::Value::as_array);
        if !crate::valid_identifier(model)
            || !(model_matches(&p.requested_model, model)
                || aliases.is_some_and(|a| a.iter().any(|v| v.as_str() == Some(model))))
        {
            return Err(SpeechIssue::InvalidResponse);
        }
        p.reported_model = Some(model.into());
    }
    if !p.valid() {
        return Err(SpeechIssue::InvalidResponse);
    }
    Ok(p)
}
fn duration(
    context: &RecordedContext,
    reported: Option<&Value>,
    whole_seconds: bool,
) -> Result<Option<BigRational>, SpeechError> {
    let Some(value) = reported.filter(|v| !matches!(v, Value::Null)) else {
        return Ok(None);
    };
    let n = number(value)?;
    if n.is_negative() || whole_seconds && !n.is_integer() {
        return Err(SpeechIssue::InvalidResponse);
    }
    let tolerance = if whole_seconds {
        BigRational::from_integer(1.into())
    } else {
        BigRational::new(1.into(), 1000.into())
    };
    if n > &(&context.duration + &tolerance)
        || context.lossless && (n - &context.duration).abs() > tolerance
    {
        return Err(SpeechIssue::InvalidResponse);
    }
    if !whole_seconds && n.is_zero() {
        return Err(SpeechIssue::InvalidResponse);
    }
    Ok(Some(n + &tolerance))
}
fn speaker(value: Option<&Value>, numeric: bool) -> Result<Option<String>, SpeechError> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if !numeric && crate::valid_identifier(s) => Ok(Some(s.clone())),
        Some(v) if numeric => {
            let n = number(v)?;
            if !n.is_integer() || n.is_negative() {
                return Err(SpeechIssue::InvalidResponse);
            }
            Ok(Some(n.to_u64().ok_or(Validation::Invalid)?.to_string()))
        }
        _ => Err(SpeechIssue::InvalidResponse),
    }
}
struct SegmentProfile<'a> {
    language: &'a str,
    text_key: &'a str,
    milliseconds: bool,
    numeric_speaker: bool,
    reported_end: Option<&'a BigRational>,
}
fn segments(
    context: &RecordedContext,
    rows: &[Value],
    profile: SegmentProfile<'_>,
    used: &mut usize,
    reserved: usize,
) -> Result<Vec<SpeechSegment<Document, u128>>, SpeechError> {
    let text_bytes = rows.iter().try_fold(*used, |n, row| {
        n.checked_add(required_string(row, profile.text_key)?.len())
            .ok_or(Validation::Limit)
    })?;
    if rows.len() > context.limits.segments
        || reserved
            .saturating_add(text_bytes.saturating_mul(2))
            .saturating_add(rows.len().saturating_mul(1024))
            .saturating_add(16384)
            > context.limits.scratch_bytes
    {
        return Err(Validation::Limit.into());
    }
    let mut out = Vec::new();
    out.try_reserve_exact(rows.len())
        .map_err(|_| Validation::Limit)?;
    let mut previous = BigRational::zero();
    for row in rows {
        object(row)?;
        let raw_start = number(field(row, "start").ok_or(Validation::Invalid)?)?;
        let raw_end = number(field(row, "end").ok_or(Validation::Invalid)?)?;
        if profile.milliseconds && (!raw_start.is_integer() || !raw_end.is_integer()) {
            return Err(SpeechIssue::InvalidResponse);
        }
        let divisor = BigInt::from(if profile.milliseconds { 1000 } else { 1 });
        let start = raw_start / &divisor;
        let end = raw_end / &divisor;
        if start.is_negative()
            || start < previous
            || end < start
            || end > context.duration
            || profile.reported_end.is_some_and(|n| &end > n)
        {
            return Err(SpeechIssue::InvalidResponse);
        }
        previous = start.clone();
        if let Some(channel) = field(row, "channel")
            && !number(channel)?.is_zero()
        {
            return Err(SpeechIssue::InvalidResponse);
        }
        let voice = speaker(field(row, "speaker"), profile.numeric_speaker)?;
        if context.diarization && voice.is_none() {
            return Err(SpeechIssue::InvalidResponse);
        }
        optional_confidence(field(row, "confidence"))?;
        optional_confidence(field(row, "speaker_confidence"))?;
        let text = owned_text(
            required_string(row, profile.text_key)?,
            used,
            context.limits,
        )?;
        out.push(SpeechSegment {
            start: nanos(&start)?,
            end: nanos(&end)?,
            text: Document {
                paragraphs: vec![text],
                language: profile.language.into(),
            },
            speaker: voice,
        });
    }
    Ok(out)
}
fn finish(
    value: TranscriptValue,
    interruption: Option<Interruption>,
) -> Result<TranscriptValue, SpeechError> {
    if let Some(i) = interruption {
        let commitment = match acknowledgement(&value.provenance, None) {
            CommitState::Unknown => i.commitment,
            known => known,
        };
        Err(SpeechIssue::Incomplete(Box::new(PartialTranscript {
            coverage: InputCoverage {
                input_identity: value.provenance.input_identity.clone(),
                references: vec![],
                complete: false,
            },
            content: value,
            reason: i.reason,
            commitment,
        })))
    } else {
        Ok(value)
    }
}

pub fn deepgram_response(
    context: &RecordedContext,
    r: Response<'_>,
    interruption: Option<Interruption>,
) -> Result<TranscriptValue, SpeechError> {
    let (v, reserved) = response_value(context, &r)?;
    if context.provenance.provider != "deepgram" {
        return Err(SpeechIssue::UnsupportedFeature);
    }
    if field(&v, "err_code").is_some() || field(&v, "error").is_some() {
        return Err(SpeechIssue::InvalidResponse);
    }
    let metadata = field(&v, "metadata").ok_or(Validation::Invalid)?;
    let id = required_string(metadata, "request_id")?;
    if let Some(channels) = field(metadata, "channels")
        && number(channels)? != &BigRational::from_integer(1.into())
    {
        return Err(SpeechIssue::InvalidResponse);
    }
    let reported_end = duration(context, field(metadata, "duration"), false)?;
    // Model UUIDs and descriptive names are provider observations, not requested model aliases.
    let mut p = provenance_for(context, &r, id, None)?;
    if let Some(models) = field(metadata, "models") {
        let models = array(models)?;
        if models.len() != 1 {
            return Err(SpeechIssue::InvalidResponse);
        }
        let key = string(&models[0])?;
        if !crate::routes::valid_segment(key) {
            return Err(SpeechIssue::InvalidResponse);
        }
        let info = field(metadata, "model_info")
            .and_then(|v| field(v, key))
            .ok_or(Validation::Invalid)?;
        let name = required_string(info, "name")?;
        if !crate::valid_identifier(name) {
            return Err(SpeechIssue::InvalidResponse);
        }
        if let Some(aliases) = context
            .config
            .canonical
            .get("reported_models")
            .and_then(serde_json::Value::as_array)
            && !aliases.iter().any(|v| v.as_str() == Some(name))
        {
            return Err(SpeechIssue::InvalidResponse);
        }
        p.reported_model = Some(name.into());
    }

    let results = field(&v, "results").ok_or(Validation::Invalid)?;
    let channels = array(field(results, "channels").ok_or(Validation::Invalid)?)?;
    if channels.len() != 1 {
        return Err(SpeechIssue::InvalidResponse);
    }
    let alternatives = array(field(&channels[0], "alternatives").ok_or(Validation::Invalid)?)?;
    if alternatives.len() != 1 {
        return Err(SpeechIssue::InvalidResponse);
    }
    let best = &alternatives[0];
    let language = language(
        context,
        optional_string(&channels[0], "detected_language")?
            .or(optional_string(metadata, "language")?),
    )?;
    let mut used = 0;
    let text = owned_text(
        required_string(best, "transcript")?,
        &mut used,
        context.limits,
    )?;
    let confidence = optional_confidence(field(best, "confidence"))?;
    let (rows, text_key) =
        if let Some(v) = field(results, "utterances").filter(|v| !matches!(v, Value::Null)) {
            (array(v)?, "transcript")
        } else {
            (
                field(best, "words").map(array).transpose()?.unwrap_or(&[]),
                "word",
            )
        };
    if (context.timestamps || context.diarization) && !text.trim().is_empty() && rows.is_empty() {
        return Err(SpeechIssue::InvalidResponse);
    }
    let segments = segments(
        context,
        rows,
        SegmentProfile {
            language: &language,
            text_key,
            milliseconds: false,
            numeric_speaker: true,
            reported_end: reported_end.as_ref(),
        },
        &mut used,
        reserved,
    )?;
    finish(
        Transcript {
            content: Document {
                paragraphs: vec![text],
                language: language.clone(),
            },
            language,
            segments,
            confidence,
            provenance: p,
        },
        interruption,
    )
}

pub fn assembly_upload_response(
    context: &RecordedContext,
    r: Response<'_>,
) -> Result<String, SpeechError> {
    if context.provenance.provider != "assemblyai" {
        return Err(SpeechIssue::UnsupportedFeature);
    }
    let (v, _) = response_value(context, &r)?;
    let text = required_string(&v, "upload_url")?;
    if text.len() > context.limits.output_bytes.min(4096) {
        return Err(Validation::Limit.into());
    }
    validate_upload(text)?;
    Ok(text.into())
}
fn validate_upload(text: &str) -> Result<(), SpeechError> {
    if text.len() > 4096
        || text.chars().any(|c| c.is_whitespace() || c.is_control())
        || text.contains('\\')
    {
        return Err(SpeechIssue::InvalidResponse);
    }
    let u = url::Url::parse(text).map_err(|_| Validation::Invalid)?;
    if u.scheme() != "https"
        || !matches!(
            u.host_str(),
            Some("cdn.assemblyai.com" | "cdn.eu.assemblyai.com")
        )
        || u.port_or_known_default() != Some(443)
        || !u.username().is_empty()
        || u.password().is_some()
        || u.query().is_some()
        || u.fragment().is_some()
        || !u
            .path()
            .strip_prefix("/upload/")
            .is_some_and(crate::routes::valid_segment)
    {
        return Err(SpeechIssue::InvalidResponse);
    }
    Ok(())
}
pub fn assembly_submit_request(
    context: &RecordedContext,
    upload: &str,
) -> Result<PreparedRequest, SpeechError> {
    if context.provenance.provider != "assemblyai" {
        return Err(SpeechIssue::UnsupportedFeature);
    }
    validate_upload(upload)?;
    let mut value = json!({"audio_url":upload,"speech_models":[context.provenance.requested_model],"speaker_labels":context.diarization,"multichannel":false,"punctuate":true,"format_text":true});
    if context.language == "auto" {
        value["language_detection"] = json!(true);
    } else {
        value["language_code"] = json!(context.language.replace('-', "_"));
        value["language_detection"] = json!(false);
    }
    let mut out = BoundedBody::new(
        context
            .limits
            .request_bytes
            .min(context.limits.scratch_bytes),
    );
    serde_json::to_writer(&mut out, &value).map_err(|_| speech_other("service_request_limit"))?;
    Ok(PreparedRequest {
        body: out.finish(),
        content_type: "application/json".into(),
    })
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssemblyState {
    Queued(String),
    Processing(String),
    Complete(Box<TranscriptValue>),
    Failed(String),
}
pub fn assembly_response(
    context: &RecordedContext,
    r: Response<'_>,
    expected_id: Option<&str>,
    interruption: Option<Interruption>,
) -> Result<AssemblyState, SpeechError> {
    let (v, reserved) = response_value(context, &r)?;
    if context.provenance.provider != "assemblyai" {
        return Err(SpeechIssue::UnsupportedFeature);
    }
    let id = required_string(&v, "id")?;
    if !crate::routes::valid_segment(id) || expected_id.is_some_and(|e| e != id) {
        return Err(SpeechIssue::InvalidResponse);
    }
    let status = required_string(&v, "status")?;
    match status {
        "queued" | "processing" => {
            if field(&v, "error").is_some_and(|v| !matches!(v, Value::Null)) {
                return Err(SpeechIssue::InvalidResponse);
            }
            return Ok(if status == "queued" {
                AssemblyState::Queued(id.into())
            } else {
                AssemblyState::Processing(id.into())
            });
        }
        "error" => {
            required_string(&v, "error")?;
            return Ok(AssemblyState::Failed(id.into()));
        }
        "completed" => {}
        _ => return Err(SpeechIssue::InvalidResponse),
    }
    if field(&v, "error").is_some_and(|v| !matches!(v, Value::Null)) {
        return Err(SpeechIssue::InvalidResponse);
    }
    let p = provenance_for(context, &r, id, optional_string(&v, "speech_model_used")?)?;
    let reported_end = duration(context, field(&v, "audio_duration"), true)?;
    let language = language(context, optional_string(&v, "language_code")?)?;
    let mut used = 0;
    let text = owned_text(required_string(&v, "text")?, &mut used, context.limits)?;
    let confidence = optional_confidence(field(&v, "confidence"))?;
    let rows = if context.diarization {
        field(&v, "utterances")
    } else {
        field(&v, "words")
    };
    let rows = rows
        .filter(|v| !matches!(v, Value::Null))
        .map(array)
        .transpose()?
        .unwrap_or(&[]);
    if (context.timestamps || context.diarization) && !text.trim().is_empty() && rows.is_empty() {
        return Err(SpeechIssue::InvalidResponse);
    }
    let segments = segments(
        context,
        rows,
        SegmentProfile {
            language: &language,
            text_key: "text",
            milliseconds: true,
            numeric_speaker: false,
            reported_end: reported_end.as_ref(),
        },
        &mut used,
        reserved,
    )?;
    let transcript = finish(
        Transcript {
            content: Document {
                paragraphs: vec![text],
                language: language.clone(),
            },
            language,
            segments,
            confidence,
            provenance: p,
        },
        interruption,
    )?;
    Ok(AssemblyState::Complete(Box::new(transcript)))
}
