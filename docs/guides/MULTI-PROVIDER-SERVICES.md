# Multi-provider speech and text services

M06-03d supports OpenAI, AssemblyAI and Deepgram for prerecorded speech. Structured summarization supports OpenAI, xAI, Anthropic, Google Gemini, Groq and DeepSeek. Provider configuration selects the implementation and model; Rava programs use the same typed operations and result families.

```text
transcribe audio(from: Audio, using: SpeechProvider)
    → Outcome<Transcript, SpeechIssue>

summarize text(from: Text, using: TextProvider)
    → Outcome<Summary, TextServiceIssue>
```

Each operation requires Network effect and its configured provider handle. Input audio is validated locally. Summary input is structured Text, projected to named source units with language and provenance. Returned values use the existing document, exact-number and outcome facilities.

## Configuration

Seven provider-specific examples live under `examples/services`. The existing `examples/services/transcribe.toml` and `summarize.toml` remain the OpenAI examples. Every manifest states its endpoint, operation, credential reference, model and resource allowances. `rava check --manifest …` validates those declarations without reading a credential or contacting an endpoint.

| Adapter identity | Operation | Native request protocol |
| --- | --- | --- |
| openai-speech | Transcription | Multipart audio transcription |
| assemblyai-speech | Transcription | Audio upload, job submission and status polling |
| deepgram-speech | Transcription | Original encoded audio with explicit query options |
| openai-text | Summarization | Responses API and strict output schema |
| xai-text | Summarization | Chat completions with explicit structured-output mode |
| anthropic-text | Summarization | Messages API with native structured-output configuration |
| gemini-text | Summarization | GenerateContent with a response JSON schema |
| groq-text | Summarization | Chat completions with explicit structured-output mode |
| deepseek-text | Summarization | Chat completions in JSON-object mode |

The current adapter version is `1.0.0`, schema `1`. The additional text adapters require `model`, `language`, `maximum_output_tokens` and `summary_policy`. xAI/Groq also require `output_mode="json-schema"` or `"json-object"`; DeepSeek requires `"json-object"`. Models are explicit identifiers. A configuration containing a model name can pass local validation while the remote provider rejects an unavailable model or unsupported feature; the live qualification profile records the selected working combinations.

New adapters optionally accept `reported_models`, a unique nonempty list of accepted response model identities. This records an alias-to-reported-model relationship explicitly. OpenAI retains its existing exact/date-snapshot model matching. Deepgram reports descriptive model names and UUID-indexed model metadata; the name is preserved in provenance, and `reported_models`, when supplied, constrains it.

AssemblyAI and Deepgram require `model`, `language`, `timestamps` and `diarization`. `language="auto"` requests detection; an explicit language tag requests that language. AssemblyAI additionally requires a positive `poll_interval_milliseconds`. A declaration supplies exactly one AssemblyAI speech model. Model fallback and failed-request resubmission remain application choices.

Configuration ordering and fingerprints are deterministic. Changing the model, reported-model policy or protocol options changes the package identity. Unknown fields and invalid types are rejected. Credentials remain outside configuration values and package locks.

## Requests and authority

The host owns credentials and constructs authentication headers according to the adapter: Bearer for OpenAI/xAI/Groq/DeepSeek, Token for Deepgram, raw Authorization for AssemblyAI, `x-api-key` for Anthropic and `x-goog-api-key` for Gemini. Anthropic also receives its pinned API-version header. Credential values remain sensitive header data.

Each adapter selects its fixed method and path. Model and job identifiers are checked before path construction; Deepgram query values are encoded. The host applies the existing HTTPS-origin grant, DNS pinning, certificate validation, byte allowances and cancellation policy to every request. Redirects, automatic retries, system proxies and automatic decompression remain disabled in this execution profile.

The ordinary speech/text adapters make one request per call. AssemblyAI's three-stage protocol is described below. The same operation deadline covers encoding, transport, response parsing and finalization. Returned values are imported on the calling runtime thread through the managed-value transaction.

## Transcripts

Deepgram receives the original encoded recording. The response validator checks a single channel and alternative, provider metadata, transcript text, word or utterance timestamps and requested speaker labels. Segment order permits overlapping speech. Deepgram's confidence values remain exact optional Confidence values; a missing score remains absent. Recorded model names are preserved with the request/configuration identity.

AssemblyAI responses provide word and utterance times in integer milliseconds. These convert exactly to the language's Duration representation. Its whole-second `audio_duration` field is checked at its declared precision, separately from exact segment timing. WAV/FLAC frame timelines, compressed-audio padding, language metadata and required speaker fields receive the same source-value checks as the other speech profiles.

Segment endpoints are checked against the validated recording. Malformed intervals, unsupported response structure, invalid confidence, contradictory job identities and missing requested metadata produce typed outcomes. A silent recording can return an empty transcript. Input bytes with no audio frames fail before a service request.

## AssemblyAI job lifecycle

The host uploads the validated bytes once and checks the returned AssemblyAI upload location. It passes that location to the transcript submission endpoint without fetching it. Submission creates one job; status requests refer to that exact job ID. An interval separates polls, and the initial grant deadline spans the entire workflow.

A completed job returns Transcript. A provider-declared job error returns `Other` with code `assemblyai_job_failed`. A failure after job creation retains the known receipt:

```text
type PendingTranscription has
  receipt of ServiceReceipt
  issue of PendingSpeechIssue
```

`SpeechIssue.Pending` carries that value. PendingSpeechIssue distinguishes RateLimited, Unavailable, InvalidResponse and Other. Rate limiting preserves supplied RetryAdvice. The caller can retain the job identity for subsequent operator recovery instead of losing the accepted submission.

Cancellation and deadline expiry after submission carry `CommitState.Acknowledged` with the job receipt. A parseable completed response received during interruption retains its usable content in Incomplete. Failed upload/submission is returned directly; execution never creates an automatic replacement job. Status polling is read-only and verifies the returned job ID on every response.

## Summaries

All text providers use the same inner schema: `language`, `paragraphs`, `references` and `complete`. Source units are submitted as user data with IDs such as `unit:0`. JSON-object providers receive the complete schema in their instructions; local validation enforces the same result contract as native schema-constrained providers.

Provider envelope validation handles chat choices and finish reasons, Anthropic text blocks and stop reasons, and Gemini candidates and finish reasons. Reasoning-only fields are separated from returned summary content. Tool requests are rejected by the operation adapter. Refusal, incomplete generation, malformed JSON and unsupported response shapes remain distinct outcomes.

A complete Summary accounts for every submitted source unit. Invented or duplicate references are rejected. `summary_policy="complete"` returns usable partial content in Incomplete; `allow-partial` can return a settled Summary with `coverage.complete=false`. Provider-reported interruption or token exhaustion remains Incomplete under either policy. An incomplete JSON prefix is reported without constructing a replacement document.

Provenance retains the adapter/version, provider, requested and reported model, available request or response identity, configuration fingerprint, input identity and projection steps. An established response identity survives late cancellation and deadline finalization. Coverage records input accounting; application rules and review assess factual quality.

## Runtime and resource checks

Existing ServiceLimits control request, response, output, segment, source-unit and temporary-memory allowances. Native and reference execution use identical settings. Parser trees, concatenated text blocks, normalized records and wire buffers are included in the temporary-storage checks. Audio data remains under the separate checked-media contract.

Provider handles retain their originating grant through closures and scope transfers. Revocation interrupts active work and preserves observed commitment. Managed publication rolls back intermediate values on allocation failure. Repeated results release temporary graphs. No task scheduler or mail execution is added by these adapters; those increments build on this host boundary.

## Live qualification and email

Development qualification uses synthetic recordings, source text and local HTTPS servers. The source programs run through reference execution and relocated native executables. The tests check methods, routes, authentication placement, response normalization, request counts and failure lifecycles.

Real-provider qualification needs API keys and mail configuration from the operator. That profile selects the model, input fixture, endpoint, request/spending allowance and credential reference explicitly. Reports record actual execution, duration, receipts and outcomes. A missing credential leaves a live case unrun. Repository examples contain credential references only.

M06-03e adds configurable email delivery through SMTP and mail-service adapters. SMTP settings cover server, port, sender, TLS/STARTTLS and the authentication method required by the provider, including explicit OAuth2 configuration where applicable. Actual mail tests use the chosen recipients and retain submission receipts. The [mail guide](../guides/MAIL.md) describes the implemented SMTP and Resend operations.

The broader service guide is [INTELLIGENCE-SERVICES.md](../guides/INTELLIGENCE-SERVICES.md). [The library contracts](../spec/v0.1/LIBRARY.md#9-audio-and-text-intelligence-contracts) define the providers' protocols. Services, mail and their Linux qualification are complete.
