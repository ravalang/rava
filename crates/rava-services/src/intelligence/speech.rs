use super::*;
#[derive(Clone, Copy, Debug)]
pub struct AudioSource<'a> {
    pub bytes: &'a [u8],
    pub container: &'a str,
    pub frames: u64,
    pub rate: u32,
}
#[derive(Clone, Debug)]
pub struct SpeechContext {
    pub(super) provenance: ServiceProvenance,
    language: String,
    timestamps: bool,
    diarization: bool,
    duration: BigRational,
    lossless: bool,
    limits: ServiceLimits,
}
/// Provider spelling normalization; tags remain lower-case and reported absence remains und.
pub fn normalized_language(value: &str) -> Option<String> {
    let s = value.to_ascii_lowercase();
    const NAMES: &str = "en:english zh:chinese de:german es:spanish ru:russian ko:korean fr:french ja:japanese pt:portuguese tr:turkish pl:polish ca:catalan nl:dutch ar:arabic sv:swedish it:italian id:indonesian hi:hindi fi:finnish vi:vietnamese he:hebrew uk:ukrainian el:greek ms:malay cs:czech ro:romanian da:danish hu:hungarian ta:tamil no:norwegian th:thai ur:urdu hr:croatian bg:bulgarian lt:lithuanian la:latin mi:maori ml:malayalam cy:welsh sk:slovak te:telugu fa:persian lv:latvian bn:bengali sr:serbian az:azerbaijani sl:slovenian kn:kannada et:estonian mk:macedonian br:breton eu:basque is:icelandic hy:armenian ne:nepali mn:mongolian bs:bosnian kk:kazakh sq:albanian sw:swahili gl:galician mr:marathi pa:punjabi si:sinhala km:khmer sn:shona yo:yoruba so:somali af:afrikaans oc:occitan ka:georgian be:belarusian tg:tajik sd:sindhi gu:gujarati am:amharic yi:yiddish lo:lao uz:uzbek fo:faroese ht:haitian_creole ps:pashto tk:turkmen nn:nynorsk mt:maltese sa:sanskrit lb:luxembourgish my:myanmar bo:tibetan tl:tagalog mg:malagasy as:assamese tt:tatar haw:hawaiian ln:lingala ha:hausa ba:bashkir jw:javanese su:sundanese yue:cantonese";
    for pair in NAMES.split_whitespace() {
        let (code, name) = pair.split_once(':')?;
        if s == name || s == code || s.replace(' ', "_") == name {
            return Some(code.into());
        }
    }
    if s == "und" { Some(s) } else { None }
}
pub fn prepare_speech(
    c: &Configuration,
    a: AudioSource<'_>,
    limits: ServiceLimits,
) -> Result<(PreparedRequest, SpeechContext), SpeechError> {
    limits
        .validate()
        .map_err(|_| speech_other("service_limits"))?;
    if c.descriptor
        .is_none_or(|d| d.implementation != "openai-speech")
    {
        return Err(SpeechIssue::UnsupportedFeature);
    }
    if a.frames == 0 || a.bytes.is_empty() {
        return Err(speech_other("empty_audio"));
    }
    if a.rate == 0 {
        return Err(SpeechIssue::InvalidResponse);
    }
    let model = config_string(c, "model")?;
    let language = config_string(c, "language")?;
    if language != "auto" && normalized_language(language).as_deref() != Some(language) {
        return Err(SpeechIssue::UnsupportedLanguage);
    }
    let timestamps = config_bool(c, "timestamps")?;
    let diarization = config_bool(c, "diarization")?;
    let format = match model {
        "whisper-1" => "verbose_json",
        "gpt-4o-transcribe" | "gpt-4o-mini-transcribe" => "json",
        "gpt-4o-transcribe-diarize" => "diarized_json",
        _ => return Err(SpeechIssue::UnsupportedFeature),
    };
    let (extension, mime) = match a.container {
        "wav" => ("wav", "audio/wav"),
        "flac" => ("flac", "audio/flac"),
        "mp3" => ("mp3", "audio/mpeg"),
        "mp4" => ("m4a", "audio/mp4"),
        _ => return Err(SpeechIssue::UnsupportedFeature),
    };
    let input = identity(a.bytes);
    let mut fields = vec![("model", model), ("response_format", format)];
    if language != "auto" {
        fields.push(("language", language));
    }
    if model == "whisper-1" && timestamps {
        fields.push(("timestamp_granularities[]", "segment"));
    }
    if diarization {
        fields.push(("chunking_strategy", "auto"));
    }
    // A collision would alter multipart framing. Every candidate is checked before use.
    let mut boundary = format!("rava-{}", &input[..32]);
    for sequence in 0..=64 {
        if !a
            .bytes
            .windows(boundary.len())
            .any(|w| w == boundary.as_bytes())
            && fields.iter().all(|(_, v)| !v.contains(&boundary))
        {
            break;
        }
        if sequence == 64 {
            return Err(speech_other("multipart_boundary"));
        }
        boundary = format!("rava-{}-{sequence}", &input[..32]);
    }
    let mut pieces = Vec::new();
    for (key, value) in &fields {
        pieces.push(format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{key}\"\r\n\r\n{value}\r\n"
        ));
    }
    pieces.push(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"audio.{extension}\"\r\nContent-Type: {mime}\r\n\r\n"));
    let tail = format!("\r\n--{boundary}--\r\n");
    let total = pieces
        .iter()
        .fold(a.bytes.len().checked_add(tail.len()), |n, s| {
            n.and_then(|n| n.checked_add(s.len()))
        })
        .filter(|n| *n <= limits.request_bytes && *n <= limits.scratch_bytes)
        .ok_or_else(|| speech_other("service_request_limit"))?;
    let mut body = Vec::new();
    body.try_reserve_exact(total)
        .map_err(|_| speech_other("service_request_limit"))?;
    for p in pieces {
        body.extend_from_slice(p.as_bytes());
    }
    body.extend_from_slice(a.bytes);
    body.extend_from_slice(tail.as_bytes());
    let p = provenance(
        c,
        input,
        vec![
            format!("language:{language}"),
            format!("timestamps:{timestamps}"),
            format!("diarization:{diarization}"),
        ],
        vec![],
    )?;
    let context = SpeechContext {
        provenance: p,
        language: language.into(),
        timestamps,
        diarization,
        duration: BigRational::new(BigInt::from(a.frames), BigInt::from(a.rate)),
        lossless: matches!(a.container, "wav" | "flac"),
        limits,
    };
    Ok((
        PreparedRequest {
            body,
            content_type: format!("multipart/form-data; boundary={boundary}"),
        },
        context,
    ))
}
pub fn speech_response(
    context: &SpeechContext,
    r: Response<'_>,
    interruption: Option<Interruption>,
) -> Result<TranscriptValue, SpeechError> {
    if let Some(e) = http_failure(&r, context.limits) {
        return Err(e.speech());
    }
    json_content(&r)?;
    let (v, reserved) = parse_reserved(r.body, context.limits)?;
    object(&v)?;
    let p = response_provenance(context.provenance.clone(), &r, &v)?;
    if let Some(task) = optional_string(&v, "task")?
        && task != "transcribe"
    {
        return Err(SpeechIssue::InvalidResponse);
    }
    let language = match optional_string(&v, "language")? {
        Some(s) => normalized_language(s).ok_or(SpeechIssue::InvalidResponse)?,
        None => "und".into(),
    };
    if language != "und" && context.language != "auto" && language != context.language {
        return Err(SpeechIssue::UnsupportedLanguage);
    }
    let mut used = 0;
    let text = owned_text(required_string(&v, "text")?, &mut used, context.limits)?;
    let input_duration = match field(&v, "duration") {
        Some(v) => {
            let n = number(v)?;
            if n.is_negative() {
                return Err(SpeechIssue::InvalidResponse);
            }
            Some(n)
        }
        None => None,
    };
    let tolerance = BigRational::new(BigInt::from(1), BigInt::from(1000));
    if input_duration.is_some_and(|n| n > &(&context.duration + &tolerance)) {
        return Err(SpeechIssue::InvalidResponse);
    }
    if input_duration.is_some_and(|n| {
        n.is_zero() || context.lossless && (n - &context.duration).abs() > tolerance
    }) {
        return Err(SpeechIssue::InvalidResponse);
    }
    let mut segments = vec![];
    let rows = field(&v, "segments").map(array).transpose()?.unwrap_or(&[]);
    let normalized = r
        .body
        .len()
        .saturating_mul(2)
        .saturating_add(rows.len().saturating_mul(512))
        .saturating_add(8192);
    if reserved.saturating_add(normalized) > context.limits.scratch_bytes {
        return Err(speech_other("service_response_limit"));
    }
    if rows.len() > context.limits.segments {
        return Err(speech_other("service_response_limit"));
    }
    if (context.timestamps || context.diarization) && field(&v, "segments").is_none() {
        return Err(SpeechIssue::InvalidResponse);
    }
    if (context.timestamps || context.diarization) && !text.trim().is_empty() && rows.is_empty() {
        return Err(SpeechIssue::InvalidResponse);
    }
    let mut previous = BigRational::zero();
    for row in rows {
        object(row)?;
        let start = number(field(row, "start").ok_or(Validation::Invalid)?)?;
        let end = number(field(row, "end").ok_or(Validation::Invalid)?)?;
        if start.is_negative()
            || start < &previous
            || end < start
            || end > &context.duration
            || input_duration.is_some_and(|n| end > &(n + &tolerance))
        {
            return Err(SpeechIssue::InvalidResponse);
        }
        previous = start.clone();
        let content = owned_text(required_string(row, "text")?, &mut used, context.limits)?;
        let speaker = optional_string(row, "speaker")?;
        if speaker.is_some_and(|s| !crate::valid_identifier(s))
            || context.diarization && speaker.is_none()
        {
            return Err(SpeechIssue::InvalidResponse);
        }
        segments.push(SpeechSegment {
            start: nanos(start)?,
            end: nanos(end)?,
            text: Document {
                paragraphs: vec![content],
                language: language.clone(),
            },
            speaker: speaker.map(str::to_owned),
        });
    }
    let transcript = Transcript {
        content: Document {
            paragraphs: vec![text],
            language: language.clone(),
        },
        segments,
        language,
        confidence: None,
        provenance: p,
    };
    if let Some(interruption) = interruption {
        let coverage = InputCoverage {
            input_identity: transcript.provenance.input_identity.clone(),
            references: vec![],
            complete: false,
        };
        return Err(SpeechIssue::Incomplete(Box::new(PartialTranscript {
            content: transcript,
            coverage,
            reason: interruption.reason,
            commitment: interruption.commitment,
        })));
    }
    Ok(transcript)
}
