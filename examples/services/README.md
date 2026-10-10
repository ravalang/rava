# Service examples

`transcribe.toml`, `summarize.toml` and `meeting.toml` demonstrate the M06-03d OpenAI adapters. Each program preserves initialization and operation failures in its own typed issue family. The meeting program includes the canonical audio-to-persistence function and retains completed analysis when saving fails.

Run `rava check --manifest <manifest>` to inspect a package without credentials or service requests. For actual provider execution, configure the `RAVA_OPENAI_KEY` reference, provide `input/input.wav` for audio packages, and create `output/` for the meeting package. The manifest explicitly selects models, endpoint, operation and allowances.

Additional provider manifests are alongside them. They reuse the same transcription and summary programs with explicit model placeholders and credential references. [Provider setup](PROVIDERS.md) describes launch arguments and the later live-test profile.

The [service guide](../../docs/guides/INTELLIGENCE-SERVICES.md) gives launch commands and result semantics. Automated tests execute the same source against synthetic local HTTPS responses and compare native and reference results.
