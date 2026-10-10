# Working with audio and service contracts

The M06-03a/b profile provides checked local audio, confidence values, typed service observations and offline adapter configuration checking. Native and reference execution share the checked runtime operations. M06-03c adds executable local provider configuration and the shared HTTPS host boundary; speech and text payload execution is implemented in M06-03d. See [provider transport](PROVIDER-TRANSPORT.md) and [intelligence services](../guides/INTELLIGENCE-SERVICES.md); mail submission is implemented in [M06-03e](../guides/MAIL.md).

## Read and inspect audio

The runnable package at `examples/audio/rava.toml` reads synthetic PCM and returns the SHA-256 identity of its original bytes:

```sh
rava reference --manifest examples/audio/rava.toml --grant input=reader
rava run --manifest examples/audio/rava.toml --grant input=reader
```

`decode audio(from: Bytes)` returns `Outcome<Audio,AudioIssue>`. The `Audio` constructor and storage are private. `audio info(from: Audio)` returns `AudioInfo` with `container`, `codec`, `frames`, `rate`, `channels`, `selected_track`, `duration` and `encoded_identity`. The counts are Nat, duration is Duration and identity is the lowercase SHA-256 of all encoded bytes. `audio bytes(from: Audio)` returns the original immutable Bytes value. Audio keeps those bytes alive across scope and tail transfers.

| Family | Supported profile | Timing |
| --- | --- | --- |
| WAV / PCM | RIFF WAVE format 1 integer PCM, 8/16/24/32-bit, up to configured channels/rate | Exact data frames; valid zero-frame WAV succeeds |
| Native FLAC | Known nonzero total samples, ordered STREAMINFO block sizes, complete CRC-checked frames | Decoded count must match declared samples; supplied MD5 verified |
| MP3 | Complete contiguous MPEG Layer III frames, fixed rate/channel count, bounded optional ID3 | Decoded frames include priming/padding; first Xing/Info metadata frame omitted |
| M4A / MP4 AAC-LC | Nonfragmented single audio track, ordinary stsz/stsc/stco-or-co64/stts, one mp4a description, indexed sample rate, mono/stereo, 1024-frame AAC-LC | Decoded frames include priming/padding; only final sample duration may be shorter for tail padding; edit lists are not applied |

WAV extensible/floating PCM, unknown-total FLAC, MP3 free bitrate and unsupported codecs are outside this profile. Mixed audio/video MP4 returns UnsupportedContainer; two audio tracks return AmbiguousTracks. AAC channel layout and rate come from AudioSpecificConfig. The sample-entry channel count may be the conventional two-channel declaration used by mono M4A encoders; both dimensions are checked against limits, and decoded output must match AudioSpecificConfig. Sample-entry rate must match the config and media timescale.

Duration rounds `frames × 1,000,000,000 / rate` to the nearest integer nanosecond, with exact halves rounded upward. Frames/rate remain available for exact timing. One frame at 1024 Hz is 976563 ns. Synthetic tone fixtures have 4,096 frames at 16,000 Hz in WAV and FLAC, 5,760 decoded frames in MP3 and 5,120 in AAC. Lossy durations therefore differ from the source PCM duration in this profile.

Empty Bytes is MalformedMedia. Nonempty silence is valid audio. The issue variants are UnsupportedContainer, UnsupportedCodec, MalformedMedia, LimitExceeded and AmbiguousTracks. Header lengths, packet boundaries, declared counts and decoder results establish completeness; reaching EOF alone is insufficient. A complete MP3 prefix ending at a frame boundary can itself be a valid shorter stream when no retained Xing/Info total-frame or byte declaration contradicts it. Present Xing/Info totals are validated.

## Budgets and allocation

The host passes `rava_media::AudioLimits`. Native launch and CLI reference accept the following positive integer environment controls; checking and compilation do not read them.

| Control (`RAVA_MAX_AUDIO_` prefix) | Default |
| --- | ---: |
| ENCODED_BYTES | 20000000 |
| METADATA_BYTES | 1048576 |
| PACKET_BYTES | 1048576 |
| PACKETS | 200000 |
| FRAMES | 172800000 |
| SAMPLE_RATE | 192000 |
| CHANNELS | 8 |
| WORKING_BYTES | 8388608 |
| STRUCTURAL_ITEMS | 200000 |

The existing RAVA_MAX_HEAP_BYTES budget separately limits managed values. Runtime narrows the audio working allowance to remaining managed heap. Budget exhaustion during media validation returns AudioIssue.LimitExceeded. Exhaustion while allocating the managed result follows the ordinary runtime allocation failure contract and rolls back operation-created values.

Encoded data is charged once to Bytes. Audio adds 256 bytes of retained metadata accounting and a managed graph edge to Bytes. Packet tables grow geometrically with capacity checked before reserve. The working allowance includes 262144 bytes of codec state, 32 bytes per packet-index capacity entry, the largest encoded packet, and 32 bytes per maximum packet frame/channel for sample and verification buffers. Structural tables have their own count/capacity prechecks. Symphonia internal allocations are bounded through these conservative checked dimensions; they are outside the managed allocator's exact byte accounting. Full decoded PCM is never retained.

Rava's structural preflight produces packet boundaries and invokes Symphonia 0.5.5 codec decoders directly. This avoids the demuxers' unbounded allocations from untrusted sample-table counts and their resynchronization/EOF policies. The dependency has default features disabled and only wav, pcm, flac, mp3, aac and isomp4 enabled. [Pinned API documentation](https://docs.rs/symphonia/0.5.5/symphonia/) describes the codec boundary. FFmpeg is used only by the committed synthetic fixture regeneration recipe.

## Configuration and service values

Each provider grant binds at most one named adapter configuration. The registry contains versioned speech, text and mail adapters with executable initialization and service operations. They share static configuration checking and host-controlled authority. Speech and text normalization is implemented in M06-03d; mail submission is implemented in [M06-03e](../guides/MAIL.md).

```toml
[adapters.speech]
implementation = "openai-speech"
version = "1.0.0"
grant = "speech"
[adapters.speech.config]
model = "whisper-1"
language = "auto"
timestamps = true
diarization = false
```

The referenced provider grant must declare operation `transcribe`. Speech requires model, language, timestamps and diarization. whisper-1 supports timestamps and forbids diarization; gpt-4o-transcribe and gpt-4o-mini-transcribe forbid both features; gpt-4o-transcribe-diarize requires both and language auto. These are the versioned initial configuration profiles.

Text requires an explicit model identifier, a lowercase language subtag, maximum_output_tokens in 1..100000 and summary_policy `complete` or `allow-partial`; its grant operation is `summarize`. Mail requires a bounded sender mailbox and grant operation `send`. The Resend descriptor records 86400 seconds of idempotency retention for future keyed execution. Every installed schema rejects unknown/missing/ill-typed fields. Language subtags contain 2–8 lowercase ASCII letters; speech additionally permits `auto`.

Absent declarations and unknown exact adapter versions/implementations remain unavailable. Unknown schemas accept absent or empty config; nonempty config is rejected because its field semantics are unknown. No implicit model or adapter is selected. Compilation reads no credential environment variable and resolves no network endpoint. Configuration fingerprints contain only the declared public fields and exact descriptor/schema identity. Canonical ordering is stable; config or binding changes invalidate a package lock. Adapter-less package locks retain their existing interpretation.

`confidence(from: Number)` checks the inclusive exact interval [0,1] and returns `Outcome<Confidence,ConfidenceIssue>`; the sole issue is OutOfRange. `confidence value(from: Confidence)` returns the exact Number. The Rust service crate also supplies bounded provenance and segment-timing validators.

Transcript retains content, segments, language, optional confidence and provenance. Summary carries content, input coverage, optional confidence and provenance. Typed partials retain available content, coverage, termination and commitment. CommitState distinguishes NotSubmitted, Rejected, Acknowledged with receipt, and Unknown. Cancellation and deadline cases retain that state. RetryAdvice preserves optional provider duration/instant. Mail observations separate submission acceptance from recipient-server delivery. [The library contracts](../spec/v0.1/LIBRARY.md#9-audio-and-text-intelligence-contracts) list every exact field and case. Existing SafeDiagnostic remains the shared code-only record.

## Qualification and related services

Fixtures and their reproducible integer PCM recipe live in `crates/rava-media/tests/fixtures`. Every native test releases its successful executable. Focused tests cover all four families, native/reference agreement, source opacity, forged core/ABI storage, scope/tail lifetime, rollback, limits, malformed data, exact timing and offline package identity.

The [provider transport guide](PROVIDER-TRANSPORT.md) covers provider grants, credential resolution, HTTPS transport, deadlines and cancellation. Speech and text execution, mail submission and complete workflows build on it, and the assembled services are qualified on macOS arm64 and Linux arm64.
