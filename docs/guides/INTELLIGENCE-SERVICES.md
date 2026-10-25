# Speech transcription and structured summarization

M06-03d executes `transcribe audio` and `summarize text` through configured OpenAI, AssemblyAI, Deepgram, xAI, Anthropic, Google Gemini, Groq and DeepSeek adapters according to the service family. Rava programs receive typed Transcript and Summary values, together with language, provenance, coverage and explicit failure situations. Both operations have the Network effect and require the corresponding initialized provider handle.

The host controls credentials, permitted origins, request and response limits, deadlines and cancellation. The existing Rust reference executor and native AOT backend use the same service boundary. Mail submission is implemented in M06-03e; see [the mail guide](MAIL.md).

The [multi-provider guide](MULTI-PROVIDER-SERVICES.md) describes every adapter, configuration template, authentication method, job lifecycle and live-test preparation.

## Complete programs

Three packages are provided under `examples/services`: `transcribe.toml` reads and transcribes `input/input.wav`; `summarize.toml` summarizes the source text supplied in its entry function; `meeting.toml` transcribes a recording, summarizes it and saves `output/report.txt`.

Static checking and compilation use the declared configuration and source files:

```sh
./target/debug/rava check --manifest examples/services/transcribe.toml
./target/debug/rava check --manifest examples/services/summarize.toml
./target/debug/rava check --manifest examples/services/meeting.toml
```

The example manifests select `whisper-1` for transcription and `gpt-4o-mini` for structured summaries. Deployments select their model and configure the `RAVA_OPENAI_KEY` credential reference in the host environment. The input and output directories must exist before launching file grants. Actual execution makes a provider request and uses the account's service allowance.

After setting up those inputs and authorizing execution, the launch forms are:

```sh
./target/debug/rava run --manifest examples/services/transcribe.toml \
  --grant input=reader --grant using=speech
./target/debug/rava run --manifest examples/services/summarize.toml \
  --grant using=text
./target/debug/rava run --manifest examples/services/meeting.toml \
  --grant input=reader --grant speech=speech --grant language=text --grant output=writer
```

The automated qualification runs these programs with injected local authority, synthetic recordings and controlled HTTPS replies. The public API endpoints in their manifests are checked statically; the test host supplies the explicit loopback endpoint and fixture certificate trust for execution.

## OpenAI speech input and request profiles

`transcribe audio(from: Audio, using: SpeechProvider)` accepts the checked Audio value supplied by M06-03b. Multipart construction preserves its original encoded bytes, chooses its filename extension and MIME type from the validated container, and checks the complete entity size before transmission. Empty audio returns `Other` with code `empty_audio` before a request is started.

| Configured model | Wire result | Features |
| --- | --- | --- |
| whisper-1 | verbose_json | Optional segment timestamps and explicit language |
| gpt-4o-transcribe | json | Text transcription and explicit language |
| gpt-4o-mini-transcribe | json | Text transcription and explicit language |
| gpt-4o-transcribe-diarize | diarized_json | Speaker-labelled segments and explicit server-side auto chunking |

These are the versioned configuration profiles selected in design 29. Additional provider models and features enter through a reviewed adapter configuration change. The current adapter sends the original media; local resampling, trimming, channel mixing and splitting remain separate media operations.

## Transcript values and timing

Transcript contains structured `content`, ordered `segments`, `language`, optional `confidence` and `provenance`. Segment start/end values use exact rational parsing followed by nearest-nanosecond conversion with upward ties. Starts are nondecreasing, overlapping speech is allowed, and segment ends must fit the checked audio timeline. Requested speaker labels and timestamps must be present.

Reported language codes and the pinned Whisper language-name mapping normalize to language tags. A reported language conflicting with the requested language returns UnsupportedLanguage. Responses without language metadata retain `und`. OpenAI token log probabilities remain outside the Confidence field. Deepgram and AssemblyAI preserve their optional provider confidence values.

OpenAI's duration field describes input audio. WAV and FLAC durations must agree with the validated frame timeline within one millisecond of serialization rounding. MP3 and AAC frame counts include priming and padding, so a shorter positive provider playback duration is allowed. Segment ends also fit the reported duration with that same rounding allowance. Duration disagreement returns InvalidResponse. Partial transcript content is retained when cancellation, a deadline or a truncated transport supplies evidence of interrupted execution.

## Structured summaries

`summarize text(from: Text, using: TextProvider)` projects structured Text into its plain-text content and language. Double-line-feed boundaries define source units with stable IDs such as `unit:0`. The request supplies those units as user data and asks for the configured language, paragraphs, source references and completion flag. The projection and source-unit convention are included in provenance.

The default request asks for a focused narrative targeting 120 words. To choose detail,
length or reader focus, admit `Rava.Summary` in `[standard].modules` and import it:

```rava
import Rava.Summary as Summaries

def summarize notes(from notes of Text, using provider of TextProvider)
    ret Outcome of Summary because TextServiceIssue requires [Network] =
  return call Summaries.summarize(
    from: notes,
    using: provider,
    style: SummaryStyle.Detailed,
    length: SummaryLength.Automatic,
    focus: "Decisions, owners and unresolved questions"
  )
```

Omitting the last three arguments selects `SummaryStyle.Focused`, `SummaryLength.Brief`
(the 120-word target), and the source's main information. `SummaryLength.Words with 200`
requests another positive target. `SummaryLength.Automatic` lets the provider choose
the length. Zero produces `Other` with code `invalid_summary_length` before submission.

Targets guide the provider; returned content stays complete even when longer than
requested. The configured output-token and response-byte limits still apply.
Detailed and Automatic can cost more. Each call makes one request, with no automatic
retry to shorten the response. The style, target, focus digest and complete request
body digest are recorded in provenance. Coverage policy remains independently
configured: a complete source-ID list establishes input accounting, while factual
faithfulness and useful brevity require review against the source.

The OpenAI Responses API request uses the configured model and output-token allowance with a strict JSON schema, `store=false`, synchronous nonstreaming execution and an empty tool list. The adapter validates one assistant message. Refusal returns Refused; unexpected tool output returns UnsupportedFeature. Extra fields, invented or duplicate source references, conflicting language/model metadata and malformed JSON produce typed failures.

Summary coverage records the submitted input identity, returned source-unit references and completion. A complete summary must account for all source units. `summary_policy="complete"` returns an Incomplete value when only part of the input is covered. `allow-partial` permits a completed provider response to return a Summary with `coverage.complete=false`. An API response whose status is incomplete retains usable structured content in Incomplete regardless of that policy.

Coverage describes input accounting and the provider's returned references. Applications can apply Rava rules and their own review criteria to assess factual accuracy and usefulness. Malformed partial JSON receives the fixed code `incomplete_response`; parsing does not reconstruct missing output.

## Outcomes, partial values and provenance

Authentication failures map to InvalidCredential, denied requests to Denied, rate limits to RateLimited, and temporary server failures to Unavailable. Recognized provider codes distinguish unsupported features and languages. Unclassified errors use bounded diagnostic codes rather than raw response bodies. RetryAdvice carries a supplied integer delay or HTTP-date instant; the caller decides whether and when to retry.

OpenAI, Deepgram and the text adapters perform one HTTP attempt. AssemblyAI uploads, submits and polls one job within the same deadline; a failed poll retains its receipt in SpeechIssue.Pending. The grant deadline covers request construction, connection, response reading and validation. Cancellation before submission carries NotSubmitted. Interrupted transmission preserves the transport's observed commitment. A valid response received before a late cancellation or deadline retains its content and any established acknowledgement in a typed partial result.

ServiceProvenance carries the adapter and version, provider, requested/reported model, available request identity, configuration fingerprint, input identity, requested features and transformations. Constructed Text also carries a provenance entry. Credentials remain inside the host provider state.

The meeting-report example uses the canonical `prepare meeting report` function. Successful execution returns Transcript, Summary and WriteReceipt. Save failure returns those completed analysis values together with the FileWriteIssue. The native/reference tests cover both create-only persistence and the subsequent AlreadyExists outcome while preserving the saved file.

## Limits and ownership

`ServiceLimits` supplies configurable operation allowances. Native execution and the reference CLI accept the same positive integer controls:

| Environment control | Default |
| --- | ---: |
| RAVA_MAX_SERVICE_REQUEST_BYTES | 32,000,000 |
| RAVA_MAX_SERVICE_RESPONSE_BYTES | 1,048,576 |
| RAVA_MAX_SERVICE_OUTPUT_BYTES | 262,144 |
| RAVA_MAX_SERVICE_SEGMENTS | 2,048 |
| RAVA_MAX_SERVICE_UNITS | 2,048 |
| RAVA_MAX_SERVICE_SCRATCH_BYTES | 33,554,432 |

The host narrows entity limits to the granted allowance. Runtime scratch is also narrowed to available managed heap. Encoding reserves a conservative bound for source units, escaped JSON and the wire body; response parsing accounts for the outer JSON tree, nested structured content and normalized result. The shared JSON parser's current format profile also applies. Media limits remain the separate AudioLimits contract.

Managed publication uses the existing collection transaction. Allocation failure releases newly constructed intermediate values while preserving prior results. Tests exercise repeated publication, nested scopes, direct malformed operation inputs and failed allocation at several points. A 32-call service loop runs in each engine with a 1 MiB managed heap, 512 live values and eight runtime frames.

Rust embedding hosts can install explicit authority with `rava_runtime::install_native_host` after native initialization and before launch. Installation is consumed once and enforces the same grants as reference execution. Normal CLI launches continue through the manifest and explicit grant mappings. The embedding API supports local TLS qualification without adding certificate or endpoint bypasses to Rava source.

## Verification and references

The focused tests cover exact response semantics, malformed and duplicate JSON, service limits, refusals, partial results, wire encoding, local HTTPS failure paths, native/reference agreement, source effects and durable persistence. The versioned contracts are in [the library contracts](../spec/v0.1/LIBRARY.md#9-audio-and-text-intelligence-contracts); provider authority is described in [the transport guide](PROVIDER-TRANSPORT.md). The assembled services and workflows are qualified on macOS arm64 and Linux arm64.

Primary API references inspected on 20 September 2026: [file transcription](https://developers.openai.com/api/docs/guides/speech-to-text), [transcription response types](https://developers.openai.com/api/reference/resources/audio/subresources/transcriptions/methods/create), [structured outputs](https://developers.openai.com/api/docs/guides/structured-outputs) and the [Whisper language map](https://github.com/openai/whisper/blob/main/whisper/tokenizer.py).
