# Recording to saved report and email

`meeting-delivery.rava` is a complete service application. It reads the recording, validates its audio, transcribes it, summarizes the transcript, creates an HTML report and a UTF-8 email attachment, saves the report and submits the email. The same program uses configured provider handles for speech, text and delivery.

The result retains completed work. SummaryFailure contains the transcript; DocumentFailure contains the transcript and summary; PersistenceFailure contains the prepared report and email; DeliveryFailure adds the successful save receipt. DeliveredMeeting carries the saved report and delivery observations. An existing create-only report file returns AlreadyExists before a mail request is made.

Static checking and inspection are local:

```sh
./target/debug/rava check --manifest examples/workflows/rava.toml
./target/debug/rava explain --manifest examples/workflows/rava.toml --json
```

The manifest provides five explicit grants, with separate input and output directories. Replace the example account configuration, model choices and recipient addresses before account-backed execution. The included WAV is the repository's synthetic tone fixture, copied unchanged from `crates/rava-media/tests/fixtures/tone.wav`.

```sh
./target/debug/rava run --manifest examples/workflows/rava.toml \
  --grant input=reader --grant speech=speech --grant language=text \
  --grant output=writer --grant delivery=mail
```

This launch submits to the configured services. Automated qualification injects local scripted HTTPS/SMTP servers and synthetic credentials, then verifies the exact request counts, rendered file bytes, retained values and final result. It covers Resend, SMTP TLS and required STARTTLS, as well as missing input/credentials, malformed audio, incomplete/invalid service results, rate limits, deadlines, revocation, save failures and interrupted delivery.

The 33-scenario matrix is in `crates/rava-cli/tests/service_workflows.rs`. Each scenario executes through the Rust reference executor and a relocated native executable. The public operations and adapter contracts are described in [the audio guide](../../docs/guides/AUDIO-SERVICES.md), [the service guide](../../docs/guides/INTELLIGENCE-SERVICES.md) and [the mail guide](../../docs/guides/MAIL.md).
