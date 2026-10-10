# Design 31 — Speech and structured summarization

**Status:** Implemented in Rava 0.0.2. Designs 29–30 and `LIBRARY.md` section 9 govern it. This record fixes the wire and value contracts.

## Purpose and ownership

The existing media and HTTPS layers now support the two payload operations. `transcribe audio(from: Audio, using: SpeechProvider)` and `summarize text(from: Text, using: TextProvider)` become executable Network operations, using shared core identities 104 and 105. Rust request builders and response validators live in rava-services. The host combines them with the existing grant, credential, cancellation and transport lifecycle. The runtime imports validated results into the existing source shapes. Mail is Design 33.

Inputs originate in checked Audio or structured Text and explicitly configured provider handles. Configuration selects the model and requested features; credentials remain host-owned. Empty audio or whitespace-only text returns an operation-specific Other code before transmission. Invalid or revoked handles return Denied. Execution makes one request, and every test uses synthetic inputs and controlled local HTTPS responses.

## Wire requests

Speech sends the original encoded recording using bounded multipart/form-data. File extension and MIME type follow the checked container. Boundary selection is deterministic and collision-checked against every field and file. The complete multipart entity must fit both the operation allowance and grant before allocation/transmission. whisper-1 uses verbose_json, including segment timestamp granularity when requested. The two configured gpt-4o transcription models use json. The diarizing model uses diarized_json and explicit server-side auto chunking. Model, format, language and requested features follow the versioned schema already installed. Local resampling, trimming and splitting stay outside this adapter profile.

Text sends a Responses API request with the explicit model, max_output_tokens, store=false, stream=false, background=false, tools=[] and tool_choice=none. Structured Text is projected to plain text, split at double LF into stable indexed source units, and accompanied by its language. This projection is recorded in provenance. The instructions request a concise summary in the configured language, treat source text as data, and require the strict output schema: language, paragraphs, references, complete. References name submitted unit IDs. The output schema rejects additional fields. Full-input policy requires every source unit to be accounted for; allow-partial permits a completed provider response to return an explicitly partial coverage value.

## Response validation

The shared exact JSON parser validates UTF-8, duplicate keys, number syntax, nesting, nodes and scratch allowance. Numerical timestamps stay rational until checked against the validated audio duration; nearest-nanosecond conversion rounds exact ties upward. No token log-probability is converted into Confidence. Missing confidence remains absent.

A speech reply requires text, the requested timestamp/speaker structure where applicable, and valid ordered segment starts with start <= end within the checked timeline. Overlapping speech is permitted. Returned language tags and the pinned Whisper language-name mapping normalize to a language tag; absent language metadata uses und, while a reported language conflicting with an explicitly requested language produces UnsupportedLanguage. Reported model identity, when present, must match the requested model or its date-pinned snapshot. The reported duration describes input audio. Lossless input duration must agree with the checked frame timeline within one millisecond of serialization rounding. MP3/AAC decoder frames include priming and padding, so a shorter positive provider timeline is admissible; both input and reported timelines bound segment ends. A duration mismatch yields InvalidResponse. Interrupted execution preserves usable transcript content in Incomplete. A complete text-only speech response can have no segments where timestamps were not requested.

Responses API parsing validates object/id/model/status, one assistant message and its output_text or refusal, with reasoning items retained only as ignored envelope structure. Tool-call and unrelated output items are rejected. Structured content validates language, paragraph strings, unique submitted-unit references and complete coverage. A completed partial summary is perfect only under allow-partial, with coverage.complete=false. Provider status incomplete always produces Incomplete when usable structured content exists; an incomplete response without usable content has Other(incomplete_response). Refusal maps to Refused. Malformed or contradictory replies map to InvalidResponse.

ServiceProvenance records the existing adapter/version, provider, requested/reported model, request ID when supplied, configuration fingerprint, input identity, requested features and transformations. Request ID headers must be unique and well formed. Ordinary result Text carries its language and a provenance entry. Remote text remains content throughout document construction.

## Failures and resource lifecycle

401 maps to InvalidCredential, 403 to Denied, 429 to RateLimited and transient server status to Unavailable. Recognized provider codes distinguish unsupported language/feature. Other statuses map to a bounded fixed diagnostic code. Retry-After accepts a duration or an HTTP date; parsing reads no clock and performs no retry. Duplicate or malformed advice is absent. Cancellation/deadlines preserve transport commitment. A fully parseable, validated partial body may be retained as a typed partial; incomplete JSON is never repaired. Other transport faults use fixed operation codes, including request/response limits, invalid encoding and admission pressure.

ServiceLimits explicitly bound entity bytes, output text, segments, source units and parser scratch. Defaults fit the existing 1 MiB document parser, and embedding hosts may narrow them. Native and reference execution receive the same positive launch controls. Managed publication uses the existing transactional collection boundary, reclaiming intermediate values on failure. Service processing owns only bounded request/response Rust values; publication creates language values on the calling runtime thread. An embedding host may supply cancellation to service calls; native task cancellation follows the task contracts.

## Native embedding and tests

Add a safe Rust native-host installation API using the same pre-execution Host/Grant boundary as the reference executor. It is callable only after native initialization and before launch; the native launch consumes its one installed configuration instead of reading process arguments. Source programs cannot invoke it. Tests link a Rust embedding wrapper around the generated native entry; the only IR adaptation is the host installation call before rava_launch and renaming the executable entry. Generated program functions and runtime operation calls stay unchanged. This permits real HTTPS tests with explicit loopback and test-root policy without adding trust overrides to Rava source or normal CLI environments.

Tests cover request shape/bytes, multipart collisions and limits, exact timestamps, language/model mismatch, missing features, structured refusals/partials, duplicate JSON keys, malformed responses, deadline/cancellation/HTTP status mapping and retry advice. Local HTTPS workflows verify authorization placement and request counts, native/reference agreement, complete meeting reports, save-failure retention, repeated calls, source effects and private-value rejection. Tests release servers and successful executables.

## Consequences

rava-services gains pure OpenAI request/response normalization and a bounded service profile. rava-host gains typed speech/text methods over its existing transport. Core/catalog/runtime register and execute operations 104–105. Provider descriptors distinguish executable speech/text from mail initialization. Native/reference launch controls and the Rust embedding hook share host authority. The library contracts, guides and coverage registry advance together.

Primary contracts: the OpenAI file transcription guide and transcription API reference; OpenAI structured outputs guide. These define verbose_json/diarized_json, multipart fields, response status and refusal handling. Model identifiers remain the explicitly configured initial registry set.

https://developers.openai.com/api/docs/guides/speech-to-text
https://developers.openai.com/api/reference/resources/audio/subresources/transcriptions/methods/create
https://developers.openai.com/api/docs/guides/structured-outputs

## Concrete execution allowances

ServiceLimits defaults are request_bytes 32000000, response_bytes 1048576, output_bytes 262144, segments 2048, units 2048 and scratch_bytes 33554432. The host narrows entity allowances to the grant; the runtime narrows temporary storage to its remaining heap. Every value is configurable through the corresponding RAVA_MAX_SERVICE_* positive-integer launch setting. Nested structured-summary parsing deducts the live outer JSON reservation. Request serialization checks conservative construction storage as well as the final entity length. Reference membership is checked against submitted IDs locally; its JSON Schema uses strings rather than enumerating every ID, keeping large source collections within the provider schema profile.

The existing transport gains an internal dispatch entry carrying the operation's start time and narrowed response allowance, so encoding and validation use the same grant deadline as I/O. Existing direct transport calls retain their interface. The adapter rechecks cancellation and deadline after validation before returning its result; available validated content is retained as a partial observation.

## Boundary refinements

The API reference defines transcription duration as input metadata. The initial shorter-duration-as-partial rule is replaced above: duration disagreement is checked independently from execution termination. A completed response with contradictory segment/duration data is InvalidResponse. A complete response for compressed input can use a shorter playback timeline while its segment ends still fit that timeline. Partial transcripts require cancellation, deadline or truncated transport evidence. This keeps silence and codec padding separate from service completion.

After response validation, late cancellation or deadline finalizes every outcome consistently. A validated complete or partial result retains its content and any known acknowledgement; an invalid result without usable content returns the interruption situation with its observed commitment. Request receipts survive this finalization. Summary incomplete_details must contain a recognized termination reason (max_output_tokens or content_filter) in the pinned response profile.

Request construction budgets reserve proportional storage for JSON escaping, source-unit maps, both serialized layers and the final wire body. Response parsing reserves the outer tree, nested content tree and normalized result together. Publication uses the existing transactional managed-value boundary. Validation tests exercise the rounding, commitment and temporary-storage boundaries directly.

Lifecycle: invalid or revoked handles are denied during entry-time validation. Revocation while transport is active returns Cancelled with its observed commitment; a validated partial body remains Incomplete with cancellation reason and its receipt. This aligns transport-error handling with successful-response finalization and the existing mail/AssemblyAI paths.
