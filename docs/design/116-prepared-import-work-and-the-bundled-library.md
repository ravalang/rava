# Design 116 — Prepared import work and the bundled library

## Status

Implemented in Rava 0.0.2. Four limits that the bundled library outgrew as it gained
`Rava.Bytes`, `Rava.Text` and the larger `Rava.String` of
[Design 72](72-string-and-bytes-completion.md). [Design 159](159-full-http.md) raises the shared
package-metadata allowance to 128 MiB for the expanded HTTP library.

## The problem

A package loaded through a host session with a toolchain configuration prepares its imports
under one work cursor: the language server, `--toolchain` runs, locked configured runs and their
test workers. Bundled modules are prepared through the same cursor as project modules, so the
steps grow with the library. A minimal configured package (one function, language 0.0.1) needs,
with the limit lifted for measurement:

| Admitted modules | Source bytes | Steps |
| --- | --- | --- |
| `Rava.Json` | 4,817 | 53,803 |
| `Rava.Arguments` | 5,655 | 136,174 |
| `Rava.Random` | 4,279 | 143,606 |
| `Rava.String` (16 functions) | 37,514 | 618,184 |
| `Rava.IO` | 15,192 | 622,053 |
| `Rava.Codec` | 45,870 | 1,170,620 |
| `Rava.String` (38 functions) | 84,948 | 1,308,073 |
| `Rava.String`, `Codec`, `Json`, `Random` and `Arguments` | | 3,627,916 |

The cursor stopped at 1,000,000 steps, so a configured package admitting `Rava.Codec` failed with
`E_LIMIT`, and the growing `Rava.String` would have failed too, while plain `rava check`, `run`
and `lock`, which do not use this cursor, passed. The bundled-module limits admit 64 modules and
4 MiB of their source; at the measured 11–33 steps per source byte, the cursor admitted about
60 KB of it, one large module.

Three more limits of the same kind appeared: the package metadata allowance, the language used
for configured packages, and the read of the release report by the native capture.

## The decisions

1. **The prepared-import work cursor is 16,000,000 steps.** The measured cost is linear in the
   admitted declarations. Every bundled module of language 0.0.1 together (String, Bytes, Text,
   Codec, Json, Random, Arguments and Failure) takes 5,461,163 steps, a third of the limit, with
   the rest left for project and dependency code. The single cursor, its exact charges and its
   refusal behaviour are unchanged; only the constant changes. A test admits every bundled
   module, so when a module pushes the bundle past the limit, that test fails and the limit is
   decided again with the measurement. Drawback: a package can spend sixteen times more
   preparation work before it is refused; the bound stays finite, and a step is one bounded
   comparison or lookup of a few bytes.

2. **The package metadata allowance is one constant of 64 MiB.**
   `rava_source::package_identity::PACKAGE_METADATA_BYTES` bounds the metadata one package may
   hold, its caller's retained baseline included. Written as eighteen separate 32 MiB
   constants, it could disagree with itself: a caller that sized its baseline from one layer's
   maximum handed it to a layer with a smaller one. Every layer now names the one constant.
   Limits that measure something else keep their own values: the test capsule's resolved
   sources, the diagnostics test sources, configuration files and wire encodings.

3. **A configured package is checked under its manifest's language**, as a plain package is.
   The configured path checked everything at 0.0.1, so no package run by the language server or
   with `--toolchain` could admit a 0.0.2 module. The configured module set names the root
   manifest's `language`, and the places that check its modules use it: materialization and
   activation, and the two linkers for bundled modules and package rows.

4. **The native capture reads a release summary bound to the whole report.** After the report,
   `tools/release.py` writes `summary.json` (schema `rava.release-summary`, version 1): the run's
   status, target, source identity and archive, and the report's SHA-256 and size. The capture
   reads the summary with a 64 KiB bound, checks it as it checked the report, and hashes
   `report.json` without decoding it; any difference is refused. The report lists every command
   the extracted qualification runs, so it grows with the library (1,158,487 bytes with the
   Design 72 modules); through the summary the capture peaks at 662 KB, and its cost no longer
   grows with the library. Drawback: the capture no longer reparses the report's own fields,
   which `release.py` checks when it writes them. The alternative, a 4 MiB read bound and a
   320 MiB capture metadata limit, would be repeated at the next growth.

## Deliberately not in this design

- A per-module cursor, or preparing bundled modules outside the shared cursor. That would be the
  right long-term shape, but it is a redesign of the captured Standard owner.
- Changing any charge of the cursor.

## Tests

- A configured package admitting every bundled module of language 0.0.1 prepares within the
  limit, and one admitting `Rava.Codec` no longer fails.
- The exact and one-step-short refusal tests use the limit constant rather than a literal.
- Every layer that bounds package metadata names `PACKAGE_METADATA_BYTES`, and a caller holding
  the whole allowance is refused at the next byte.
- A configured package with language 0.0.2 admits `Rava.Environment`, `Rava.IO` and `Rava.Work`
  through the language server and `--toolchain` runs.
- The native capture accepts a summary whose digest matches the report and refuses a changed
  report, a changed summary and an oversized summary.
