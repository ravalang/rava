# Rava 0.1.0-rc.1

Rava 0.1.0-rc.1 packages the native compiler, language server, matching runtime, examples, and editor assets for macOS arm64 and Linux arm64 GNU.

Public distribution will be added when the project repository and release channel are published. Until then, the supported development path is the source setup described in [Set up Rava](/docs/0.1.0-rc.1/getting-started/install).

## Bundle layout

A release bundle keeps these components together:

```text
bin/rava
bin/rava-lsp
lib/librava_runtime.a
share/rava/
```

`rava` checks, runs, explains, formats, and builds programs. `rava-lsp` provides editor language services. Native executables link against the matching runtime archive.

## Using an extracted bundle

When a release archive is available, verify its SHA-256 checksum, extract it, and add its `bin` directory to `PATH`.

```sh
export PATH="/path/to/extracted-rava/bin:$PATH"
rava --version
rava check /path/to/program.rava
rava run /path/to/program.rava
rava build /path/to/program.rava -o /path/to/new-executable
```

Build output paths must be new. A generated executable runs independently of the source checkout and compiler. Package execution keeps Rava's manifest, lockfile, and explicit capability-grant model.

`RAVA_CLANG` selects the installed Clang command. `RAVA_RUNTIME_LIB` selects an explicit matching runtime archive when the default bundle layout is not used.

## Zed

The bundle includes the Rava grammar, queries, snippets, and extension source. With Python 3.9 or later and Git installed:

```sh
python3 /path/to/extracted-rava/share/rava/editor/prepare.py
```

The preparation command creates the local grammar mirror and extension manifest inside the extracted bundle. In Zed, choose **Install Dev Extension** and select the printed `zed-rava` directory. Zed must be able to find `rava-lsp` and `rava` on `PATH`, or their paths can be set in the existing Zed configuration.

## Integrity and notices

A release archive carries checksums for its payload and notices for bundled dependencies. The release metadata records the toolchain and binary identities needed to keep the compiler, language server, and runtime together.

Signing, notarization, public package hosting, and the final project license presentation belong to the public release channel and will be documented when that channel is available.
