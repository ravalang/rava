# Design 32 — Multi-provider services and live qualification

**Status:** Implemented in Rava 0.0.2. It extends Design 31's execution to further speech and text providers; Designs 29–31 continue to govern values, capability ownership, source interfaces and resource accounting.

## Provider coverage

Speech supports OpenAI, AssemblyAI and Deepgram. Text summarization supports OpenAI, xAI, Anthropic, Google Gemini, Groq and DeepSeek. Each adapter has its own registered identity, validated configuration, request encoding, response envelope and authentication policy. All return the existing Transcript/Summary families. Model selection is explicit. The shared summary schema contains language, paragraphs, submitted source-unit references and completion. Local validation applies to every response, including providers using JSON-object mode.

The new identities are `assemblyai-speech`, `deepgram-speech`, `xai-text`, `anthropic-text`, `gemini-text`, `groq-text` and `deepseek-text`, version 1.0.0/schema 1. Existing OpenAI configurations retain their interpretation. New text adapters require model, language, maximum_output_tokens and summary_policy. xAI/Groq additionally require output_mode (`json-schema` or `json-object`); DeepSeek uses explicit `json-object`. Anthropic and Gemini use native schema-constrained output. Optional reported_models is a nonempty list of exact accepted model identities for explicit alias resolution. Configuration changes participate in package identities.

Deepgram requires model, language (`auto` or an explicit language tag), timestamps and diarization. AssemblyAI uses the same fields plus positive poll_interval_milliseconds. Its request supplies exactly the configured speech model; provider-side model fallback is excluded from this profile. Unknown models remain explicit identifiers and produce the provider's typed unsupported-feature response when unavailable. A live profile establishes the actual model and capability combinations an operator selects.

## Host protocol boundary

The host selects a compiled request target from the configured adapter and an internal protocol step. Rava source supplies neither arbitrary request routes nor authentication headers. Existing public dispatch keeps its ordinary Execute step. Only the AssemblyAI adapter admits Upload, Submit and Poll steps; Poll carries a validated job ID. Request/response budgets, checked origins, pinned DNS, verified TLS and secret redaction apply to every step.

| Adapter | Method and route | Authentication |
| --- | --- | --- |
| OpenAI speech/text | Existing /v1/audio/transcriptions and /v1/responses | Authorization Bearer |
| Deepgram | POST /v1/listen with encoded model/language/feature query | Authorization Token |
| AssemblyAI | POST /v2/upload, POST /v2/transcript, GET /v2/transcript/{id} | Raw Authorization value |
| xAI | POST /v1/chat/completions | Authorization Bearer |
| Groq | POST /openai/v1/chat/completions | Authorization Bearer |
| DeepSeek | POST /chat/completions | Authorization Bearer |
| Anthropic | POST /v1/messages | x-api-key plus anthropic-version 2023-06-01 |
| Gemini | POST /v1beta/models/{model}:generateContent | x-goog-api-key |

The model path segment and AssemblyAI job ID are validated before URL construction. Deepgram query values are percent encoded. Provider secrets remain in header values. Additional provider response IDs are retained only by name and size policy.

AssemblyAI executes one upload and one submission followed by read-only status queries, spaced by the configured interval. One monotonic deadline spans all stages, including parsing and polling. This explicitly extends the earlier single-POST protocol for this adapter. Failed uploads or submissions are returned without automatic resubmission. The returned upload URL must identify AssemblyAI's upload service; Rava passes it back to the provider without fetching it. Each status reply must carry the submitted job ID. Cancellation/deadlines retain an acknowledged job receipt once submission is established. A polling failure after acknowledgement returns Pending with its receipt and typed cause; a completed error status returns the provider failure. This preserves an active remote job's identity without creating replacement work.

`SpeechIssue.Pending` carries `PendingTranscription { receipt: ServiceReceipt, issue: PendingSpeechIssue }`. PendingSpeechIssue has RateLimited(RetryAdvice), Unavailable, InvalidResponse and Other(SafeDiagnostic). Existing Cancelled and DeadlineExceeded continue to carry CommitState. The new case extends exhaustive source matching as an ordinary typed language change.

## Response normalization

Chat-compatible text adapters read one assistant choice and its finish_reason. Anthropic reads text blocks and stop_reason; Gemini reads one candidate and finishReason. Refusal, token-limited completion, unsupported tool output and malformed response remain separate outcomes. Native vendor envelopes are validated before their content enters the common summary validator. Provider/model/request identities retain their original meaning. Empty content is accepted only where the operation's existing contract permits it.

Deepgram validates one audio channel, its alternatives, word or utterance timestamps and metadata. AssemblyAI validates completed text, words/utterances in integer milliseconds, optional confidence, language and speech_model_used. Configured speaker labels must be supplied on returned spoken segments. All timestamps are checked against the original recording; silence and padding follow the media profile. Provider-duration fields use their documented precision: AssemblyAI audio_duration is whole-second metadata, while word/utterance times retain milliseconds. Confidence stays optional and exact in [0,1]. Each provider's own confidence measurement is preserved as such.

Parsing uses the bounded exact JSON implementation. Response trees, normalized values and serialization buffers share the configured temporary allowance. The same runtime import path publishes all providers' values transactionally. Repeated calls release temporary results, retain live source values and preserve grant identity.

## Email and real-provider qualification

Mail grows from one service to configurable email delivery (Design 33). Its baseline is SMTP with host, port, sender, TLS/STARTTLS and credential references, alongside service adapters such as Resend. Provider-specific authentication, including OAuth2 where required, is explicit in configuration. The objective is ordinary email-provider compatibility through supported protocols and separately implemented APIs. SMTP submission and delivery observations retain their distinct receipt semantics.

Live qualification needs API keys and mail configuration from the operator. It is opt-in, uses selected models and fixtures, records request counts, duration, provider receipts and actual outcomes, and applies an explicit spending/request allowance. Mail sends only to the chosen test recipients. Secret values belong to local environment/host storage; repository examples contain references. Missing credentials mean a live case has not run. Controlled local HTTPS and synthetic credentials remain the development test profile.

## Tests

Tests cover all configuration schemas, route/method/authentication choices and provider envelope mappings. Pure cases include successful and partial results, malformed/duplicate keys, exact timestamps, language/model mismatches, invalid references, refusal, tool requests, output limits and allocation boundaries. AssemblyAI tests include upload/submit/poll transitions, identity mismatch, rate limits, failure before/after job creation, cancellation and total deadline.

Local TLS workflows execute every provider through both reference and generated native code. They assert exact methods/routes, credential placement, request counts, source-byte preservation and matching typed outcomes. Existing OpenAI workflows and a fixed 128-case review suite remain regressions. Live evaluation is recorded separately, once credentials and configuration are supplied.

## Primary protocol references

AssemblyAI upload/submit/status: https://www.assemblyai.com/docs/pre-recorded-audio/api-reference/files/upload ; https://www.assemblyai.com/docs/pre-recorded-audio/api-reference/transcripts/submit ; https://www.assemblyai.com/docs/pre-recorded-audio/api-reference/transcripts/get
Deepgram prerecorded and authentication: https://developers.deepgram.com/reference/speech-to-text/listen-pre-recorded ; https://developers.deepgram.com/reference/authentication
xAI: https://docs.x.ai/developers/model-capabilities/text/structured-outputs ; https://docs.x.ai/developers/rest-api-reference/inference/chat
Anthropic: the Messages API structured-output documentation
Gemini: https://ai.google.dev/gemini-api/docs/structured-output ; https://ai.google.dev/api/generate-content
Groq: https://console.groq.com/docs/structured-outputs ; https://console.groq.com/docs/api-reference
DeepSeek: https://api-docs.deepseek.com/news/news0725/ ; https://api-docs.deepseek.com/guides/multi_round_chat

## Integration refinements

Deepgram metadata may describe the selected model using a provider-specific model name indexed by UUID. The reported name is preserved; an optional reported_models policy constrains it. AssemblyAI upload locations reject whitespace, controls, alternate authorities and non-upload paths before submission. Summary response IDs are retained when a dedicated request-ID header is absent, so completion finalization preserves an established acknowledgement. Native test embeddings select library artifacts from the test binary's exact Cargo dependency fingerprints.
