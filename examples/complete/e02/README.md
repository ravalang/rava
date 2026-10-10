# E02 configuration application

This three-module package combines the five bundled modules. `App` receives one
JSON document through `Rava.Arguments`, parses it, decodes it through the explicit
`Configuration.settings codec`, re-encodes it and checks the round trip. It uses
`Rava.String` to inspect the rendered document. Field failures retain the shared
`Rava.Failure.Failure` reason and path context across module boundaries.

`cases.json` records eight application inputs as exact OS argument bytes. The
success case prints `7`; invalid encoding, malformed JSON, missing/unknown/wrong
field values, domain rejection and incorrect argument count have distinct typed
application outcomes and printed status values.

`Checks` contains seven annotated tests using Bool, Rule and Assessment. Two are
deliberately unsuccessful and must produce settled native/reference receipts with
`test.rule_violation` and `test.concerns`. The public codec also has one checked,
executable documentation example. These failures are part of the expected test
report; the application package requires no host grant or live service.

The shared `tools/check_e02.py` verifier runs these exact files in both the normal
qualification gate and extracted installations. It records package lock, public
documentation, semantic explain/metadata, test discovery, both engines, formatting
round trips and all 36 public operation examples from the installed bundle. It
returns the generated native programs for an additional execution after sources
and the installed payload are removed. The release harness separately verifies
LSP features, mismatched installations and archive reconstruction.

From a configured checkout, the shared verifier accepts:

```sh
python3 tools/check_e02.py --workspace . \
  --compiler target/debug/rava --runtime target/debug/librava_runtime.a \
  --payload-tool target/debug/rava-stdlib-payload --report target/e02.json
```

The Python harness requires Python 3.11 or newer. Commands retain separated,
bounded stdout/stderr logs and use the existing 180-second qualification watchdog.
The canonical runner's body deadlines and preparation protocol remain unchanged.
