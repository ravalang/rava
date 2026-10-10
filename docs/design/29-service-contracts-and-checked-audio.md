# Design 29 — Service contracts and checked audio

**Status:** Implemented in Rava 0.0.2. The seven labelled service calls and the Transcript fields of `LIBRARY.md` section 9 are unchanged; this record gives their concrete representations. Designs 30–33 add transport, execution and mail on these shapes.

## Problem and ownership

Reserved service names currently lack executable shapes, configuration identity and checked audio. Programs need to inspect real audio and package authors need deterministic configuration checking before transport exists. `rava-media` owns pure decoding, `rava-services` owns configuration schemas/descriptors and checked service scalar contracts, the shared core shape registry owns source layouts, and runtime owns managed storage. The compiler reads declarative manifest data only. Configuration checking neither reads credential environment variables nor resolves origins.

## Source shapes and operations

All records below have the listed fields in order. Public records and issue variants are constructible data unless marked opaque. A constructed observation does not confer provider authority. Provider handles, Recipient and EmailDocument are opaque. Transcript's five canonical fields retain their exact names/types.

```text
opaque Audio; opaque Confidence
AudioInfo(container:AudioContainer, codec:AudioCodec, frames:Nat, rate:Nat,
          channels:Nat, selected_track:Nat, duration:Duration, encoded_identity:String)
AudioContainer = Wav | Flac | Mp3 | Mp4
AudioCodec = Pcm | Flac | Mp3 | AacLc
AudioIssue = UnsupportedContainer | UnsupportedCodec | MalformedMedia | LimitExceeded | AmbiguousTracks
ConfidenceIssue = OutOfRange
SpeechSegment(start:Duration, end:Duration, text:Text, speaker:Option<String>)
Transcript(content:Text, segments:List<SpeechSegment>, language:String,
           confidence:Option<Confidence>, provenance:ServiceProvenance)
InputCoverage(input_identity:String, references:List<String>, complete:Bool)
Summary(content:Text, coverage:InputCoverage, confidence:Option<Confidence>, provenance:ServiceProvenance)
ServiceProvenance(adapter:String, adapter_version:String, provider:String,
 requested_model:String, reported_model:Option<String>, request_identity:Option<String>,
 configuration_fingerprint:String, input_identity:String, requested_features:List<String>,
 transformations:List<String>)
ServiceReceipt(identity:String)
CommitState = NotSubmitted | Rejected | Acknowledged(ServiceReceipt) | Unknown
RetryAdvice(after:Option<Duration>, at:Option<Instant>)
SafeDiagnostic(code:String) — the existing runtime shape, reused unchanged
TerminationReason = Cancelled | DeadlineExceeded | Truncated | ProviderStopped
PartialTranscript(content:Transcript, coverage:InputCoverage, reason:TerminationReason, commitment:CommitState)
PartialSummary(content:Summary, coverage:InputCoverage, reason:TerminationReason, commitment:CommitState)
InitializationIssue = AdapterUnavailable | MissingCredential | IncompatibleVersion | InvalidConfiguration | Denied | UnsupportedFeature
SpeechIssue = UnsupportedFeature | UnsupportedLanguage | InvalidCredential | Denied |
 RateLimited(RetryAdvice) | Unavailable | DeadlineExceeded(CommitState) | Cancelled(CommitState) |
 Incomplete(PartialTranscript) | InvalidResponse | Other(SafeDiagnostic)
TextServiceIssue = UnsupportedFeature | UnsupportedLanguage | InvalidCredential | Denied |
 RateLimited(RetryAdvice) | Unavailable | DeadlineExceeded(CommitState) | Cancelled(CommitState) |
 Incomplete(PartialSummary) | Refused | InvalidResponse | Other(SafeDiagnostic)
MailObservation = Accepted | Delivered | Rejected | Unknown
MailScope = Submission | RecipientServer
RecipientReport(recipient:String, state:MailObservation, scope:MailScope, receipt:Option<String>)
DeliveryReport(identity:Option<String>, recipients:List<RecipientReport>, commitment:CommitState, provenance:ServiceProvenance)
PartialDelivery(report:DeliveryReport, reason:TerminationReason, commitment:CommitState)
MailIssue = InvalidRecipient | InvalidDocument | InvalidCredential | Denied | RateLimited(RetryAdvice) |
 Unavailable | DeadlineExceeded(CommitState) | Cancelled(CommitState) | Incomplete(PartialDelivery) |
 InvalidResponse | Other(SafeDiagnostic)
```

Executable pure operations: `decode audio(from:Bytes)->Outcome<Audio,AudioIssue>` (96), `audio info(from:Audio)->AudioInfo` (97), `audio bytes(from:Audio)->Bytes` (98), `confidence(from:Number)->Outcome<Confidence,ConfidenceIssue>` (99), `confidence value(from:Confidence)->Number` (100). Numeric codes are shared native/reference ABI operation identities. Confidence checks exact rational bounds inclusively. AudioInfo is a read-only observation in the sense that changing a separate constructed record never changes Audio. Service metadata validators validate nonnegative ordered segment times against a supplied timeline, confidence bounds and bounded identifiers; complete provider normalization belongs to Design 31.

Audio privately contains its original Bytes child and checked metadata held by the runtime under the Audio handle. Construction/projection is forbidden in verified core; direct ABI operations validate both schema and registered storage identity. The bytes accessor returns the original Bytes handle. Reachability through the Audio child retains the allocation across scopes/tail transfer. Decoding reads a shared immutable byte buffer; no full PCM or second encoded copy is retained. Allocation failures roll back operation-created values and their auxiliary metadata.

## Audio profile, absence, limits and time

WAV accepts RIFF WAVE integer PCM (8/16/24/32 bit, including extensible PCM if structurally supported); native FLAC, MPEG Layer III and nonfragmented MP4/M4A AAC-LC are the other families. Unsupported formats/codecs return their named issues. Multiple audio tracks return AmbiguousTracks; no arbitrary selection. Empty input is MalformedMedia. A structurally complete zero-frame PCM WAV succeeds; nonempty silence has its actual frame count.

Decode limits are explicit Rust `AudioLimits` knobs: encoded_bytes 20,000,000; metadata_bytes 1,048,576; packet_bytes 1,048,576; packets 200,000; frames 172,800,000; sample_rate 192,000; channels 8; working_bytes 8,388,608; structural_items 200,000. Runtime uses these defaults narrowed by remaining managed heap for transient work. Encoded input is already charged to Bytes; Audio metadata is charged separately. Working limits cover input ring buffers, checked per-packet PCM dimensions and bounded parser tables. Third-party internal allocations are bounded by checked dimensions and format restrictions, rather than accounted byte-for-byte by the managed heap. Limits are checked before decoder creation and packet decode, including declared dimensions. Decoder allocation behaviour is inspected and recorded with the tests.

Preflight precedes Symphonia: verify RIFF chunk lengths, PCM block alignment and data length; FLAC metadata lengths/STREAMINFO and total frames; MP3 complete frame boundaries and stable stream parameters; MP4 box extents/depth/table counts, sample sizes/offsets and AAC dimensions. Reject malformed/truncated headers and frames. EOF alone never establishes validity: observed frames and packets must agree with independently preflighted complete media. FLAC requires a declared nonzero total sample count for this profile; unknown-total streaming FLAC is UnsupportedContainer. MP4 fragmented streams and unsupported sample-table layouts are UnsupportedContainer. Strict preflight may narrow accepted layouts explicitly in the working guide.

Frames count decoded frames before gapless trimming for MP3/AAC; encoder priming and padding therefore remain part of this profile's timeline. MP3 headers carrying a metadata-only seek frame are accounted separately when the decoder omits them. MP4 edit lists are not applied; duration is the decoded packet timeline. Lossless frames must equal the container's declared PCM frames. Duration is nearest integer nanoseconds, with exact half rounded upward: `(frames*1_000_000_000 + rate/2)/rate`, computed in u128; exact frames/rate remain available. Audio identity is lowercase SHA-256 of the complete original encoded bytes.

Validation precedence: encoded budget, structural/container validation and dimension limits, selected codec/track policy, complete decode and count consistency, then managed result publication. Errors within one malformed stream need be deterministic, rather than reveal parser internals.

## Adapter configuration and registry

Installed schema descriptors: `openai-speech` version `1.0.0`, schema `1`; `openai-text` version `1.0.0`, schema `1`; `resend-mail` version `1.0.0`, schema `1`. Designs 31–33 make them executable and add further adapters. No mock descriptor is production-executable. Descriptor availability explicitly distinguishes schema-only from executable.

`[adapters.NAME]` retains required implementation/version/grant, with optional nested config. A provider grant may bind at most one NAME; duplicates are static errors. No declaration for a grant means absent configuration and later AdapterUnavailable. Unknown implementation or unknown exact version is retained as unavailable, with absent or empty config. Nonempty config for an unavailable schema is rejected because its public/secret field semantics are unknown. Known exact schemas require config and reject missing/unknown/ill-typed keys. No implicit model is selected.

* openai-speech config: required `model`, `language`, `timestamps`, `diarization`; models `whisper-1`, `gpt-4o-transcribe`, `gpt-4o-mini-transcribe`, `gpt-4o-transcribe-diarize`; language is `auto` or lowercase ASCII language subtag (2–8 letters); booleans for timestamps/diarization. whisper-1 supports timestamps and forbids diarization; transcribe/mini forbid both; diarize requires diarization and timestamps and language auto. Required grant operation: transcribe.
* openai-text config: required `model`, `language`, `maximum_output_tokens`, `summary_policy`; model is explicit bounded nonempty identifier; language as above excluding auto; positive tokens ≤ 100,000; policy `complete` or `allow-partial`. Required grant operation: summarize. This is a declarative schema; provider model availability is checked by execution (Design 31).
* resend-mail config: required `sender`; bounded mailbox string without header controls; required grant operation send. Idempotency retention descriptor is 86,400 seconds; keyed execution is defined by Design 33.

Canonical config is recursively sorted TOML data converted to JSON; known keys cannot contain secrets. Unavailable schemas accept only an empty config; installed schemas accept only their enumerated public keys. All schemas reject secret-looking key names (secret, token, password, credential, api_key) and nondeclarative/nonfinite values. Fingerprint is SHA-256 over implementation, exact version, schema identity (or unavailable), and canonical config, including explicit model. Lock entries carry descriptor/schema/config fingerprints and grant binding. Config ordering is stable; changed values invalidate locks. Adapter-less package lock interpretation remains unchanged.

## Dependencies and fixtures

Symphonia is pinned at =0.5.5, default-features=false, features wav/pcm/flac/mp3/aac/isomp4, with its exact codec closure recorded in the lock. Synthetic fixtures are made with FFmpeg; WAV source samples and frame/rate expectations come from a deterministic Python recipe. The small fixtures, their regeneration script and hashes are committed. FFmpeg is never linked or invoked at runtime.

## Consequences and tests

| Area | Change |
| --- | --- |
| Cargo workspace/lock | Add rava-media and rava-services, exact codec closure |
| Core registry/compiler | Register value shapes and five pure operations; reserve seven signatures consistently |
| Package manifest/lock | Config schemas, deterministic binding and identity; old adapter-less packages preserved |
| Runtime | Checked audio storage, shared encoded bytes, scalar validation, rollback/lifetime accounting |
| Native/reference | Shared operations through current checked runtime boundary |
| Tests/examples | Four codec families, zero/empty/silence, exact timing, malformed/foreign/truncated and dimension/packet bombs; deterministic byte matrix; forged ABI/core; lifetime/tail/rollback; source diagnostics; config required/unknown/duplicate/features/model/lock/absent-secret cases |
| Working guide | Supported local profile |

Transport, credentials, live calls and mail submission are outside this design (Designs 30–33).

### Decoder integration decision

Source inspection found unchecked `Vec::with_capacity(entry_count)` in Symphonia MP4 sample tables and FLAC demux resynchronization buffers. Rava therefore preflights and indexes packets itself, then calls the pinned Symphonia **codec decoders directly**. Third-party demuxers/metadata readers do not receive untrusted media. Packet index storage is charged against working_bytes before reserve. WAV chunks, FLAC CRC-checked complete frames, contiguous MPEG frames and MP4 sample tables establish exact packet boundaries. FLAC metadata other than STREAMINFO is skipped within the metadata budget. MP4 permits one AAC-LC sample description and ordinary stsz/stsc/stco-or-co64/stts tables; unsupported layouts are explicit. AAC-LC uses 1024-frame packets, mono/stereo, indexed sample frequencies; program-config elements, 960-frame mode and explicit-frequency extensions are UnsupportedCodec. PCM accepts ordinary format1 only in this first profile (extensible WAV is UnsupportedCodec). MP3 metadata-only Xing/Info frames are omitted explicitly from decoded frame totals. FLAC frame CRC16 and header CRC8 plus final stream MD5 (when supplied) supplement decode errors. These restrictions bound decoder inputs before allocation and replace demuxer EOF assumptions with independently checked packet completeness.

Further rules: preserve the existing code-only SafeDiagnostic. Mixed audio/video MP4 is UnsupportedContainer; AmbiguousTracks requires two audio tracks. A short stts duration is permitted only for the final AAC sample (encoder tail padding); every earlier sample spans1024frames. FLAC STREAMINFO minimum block length must not exceed maximum. Packet/atom vectors grow geometrically within checked capacity budgets.

Runtime budget controls: `AudioLimits` is an explicit host configuration value, copied into the runtime before entry. Native launch and CLI reference accept positive integer `RAVA_MAX_AUDIO_ENCODED_BYTES`, `METADATA_BYTES`, `PACKET_BYTES`, `PACKETS`, `FRAMES`, `SAMPLE_RATE`, `CHANNELS`, `WORKING_BYTES`, and `STRUCTURAL_ITEMS` (each suffix uses the same `RAVA_MAX_AUDIO_` prefix). Omitted controls use the defaults above. The pure media crate receives a supplied lookup closure when constructing this value and never reads the environment itself. Compiler checking does not load runtime limits. Embedders may set the same limits before starting execution. Media budget exhaustion returns AudioIssue.LimitExceeded; inability to allocate even that managed outcome follows the existing runtime allocation failure contract.

MP3 completeness includes Xing/Info total-frame and encoded-byte declarations when their flags are present. A complete prefix is admissible only when no retained declaration contradicts its length. Untrimmed decoding still omits the metadata-only first frame. Bounds checks apply to the complete optional Xing header inside its frame.
