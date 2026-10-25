# Rava release

This archive holds the Rava native compiler, language server and matching runtime,
the bundled standard library, examples, editor support and the adapter SDK.
`release.json` names the toolchain release, its source and the platform it was
qualified on.

Versions are semantic versions. A package selects its language with `language` in
its manifest's `[project]` table: `"0.0.3"`, `"0.0.2"` or `"0.0.1"` (also accepted as `"0.1"`).
Language 0.0.3 adds shorter Outcome handling, multiline literals and String interpolation
and joining. Existing projects retain the profile declared in their manifest.
Language 0.0.2 adds the Environment and Secret effects, `Rava.Environment`
(environment variables a manifest grant selects), `Rava.IO`, `Rava.Work`'s
scoped workers and channels, `Rava.Security` (hashing, message authentication,
signatures, sealed envelopes, password records, secrets, keys and system entropy),
and the modules built on `Rava.IO`: `Rava.Files` (paths, directories, file readers and
writers under a grant), `Rava.Console` (standard streams, terminal presentation, exit
status) and `Rava.Time` (stopwatches, waits, dates, zones and time text).

All three language profiles offer `Rava.List`, `Rava.Mathematics`, `Rava.Statistics`,
`Rava.Binary` (hex, base64, fixed-width integers), `Rava.Pattern` (bounded regular
expressions), `Rava.Url`, `Rava.Http` (header and cookie values), `Rava.Csv` and
`Rava.Toml`, beside `Rava.String`, `Rava.Bytes`, `Rava.Text`, `Rava.Codec`, `Rava.Json`,
`Rava.Arguments`, `Rava.Failure`, `Rava.Random` and `Rava.Summary`. Language 0.0.2 and later also
provide `Rava.HttpClient`, `Rava.HttpServer`, `Rava.Database` and `Rava.Decisions`.
The bundled library contains 29 modules; the installed documentation and site reference
list their signatures and checked examples. [HTTP clients and API servers](HTTP.md)
explains the client and server APIs. `rava init` creates 0.0.3 projects.

Native compilation uses the platform Clang toolchain named in `release.json`;
execution uses ordinary platform libraries.

## Install and run

Verify the archive's SHA-256 sidecar, extract the `.tar.gz`, and add its `bin`
directory to `PATH`. Keep `rava`, `rava-lsp` and `librava_runtime.a` in `bin` and
the matching standard-library payload in `share/rava/stdlib`:

```sh
export PATH="/path/to/extracted-rava/bin:$PATH"
rava --version
rava check /path/to/program.rava
rava run /path/to/program.rava
rava build /path/to/program.rava -o /path/to/new-executable
```

Build output paths must be new. Generated programs run independently of the source
checkout and compiler. Package execution keeps Rava's manifest, lockfile and
explicit capability-grant model. `RAVA_CLANG` selects the installed Clang command;
`RAVA_RUNTIME_LIB` is available for an explicitly selected matching runtime.

`import Rava.String as Strings` selects the bundled Unicode 16.0.0 String module.
Its catalog and digest-qualified native bridge match the compiler and runtime in
the same bundle. Definition navigation opens its installed Rava wrappers; those
files are read-only to project formatting and editor overlays. Native executables
retain their behavior after the bundled sources are removed.

`import Rava.Random as Random` selects reproducible generation:
`seeded generator(from:)` turns an explicit 32-byte seed into a `Generator`, and
`generate bytes(count:using:)` returns the next bytes of its RFC 8439 ChaCha20
stream with the advanced `Generator`. The same seed always gives the same bytes on
both engines; these bytes are not secure entropy.

The examples under `share/rava/examples` cover exact arithmetic, tail recursion,
records, tree traversal, parsing, collections and narrative rules. Use
`rava reference FILE` for the reference engine and `rava explain FILE --json` for
resolved semantics and query schedules. Requested parallel queries currently use
the sequential reference schedule.

## Zed

The bundle ships the Rava grammar, queries, snippets and extension source. With
Python 3.9+ and Git installed, run:

```sh
python3 /path/to/extracted-rava/share/rava/editor/prepare.py
```

The script creates a local grammar Git mirror and an extension manifest inside the
bundle. In Zed, run **Install Dev Extension** and select the printed `zed-rava`
directory. Zed's normal development-extension prerequisites apply, including its
Rust/WebAssembly and Tree-sitter tooling. Ensure Zed can find the bundle's
`rava-lsp` and `rava` on `PATH`, or set the language-server binary path in your
existing Zed settings. The script preserves personal and project configuration.

Moving the prepared bundle changes its local file URLs. Extract a fresh copy at
the new destination and run the preparation script there.

## Identity, license and notices

Rava is licensed under `MIT OR Apache-2.0`; `LICENSE-MIT` and `LICENSE-APACHE`
hold the texts. `release.json` binds the source, pinned Rust toolchain, Clang
version, optimization setting and binary hashes. `SHA256SUMS` covers every payload
file. `share/rava/notices` contains dependency identities, license expressions and
upstream license/notice texts, plus Rust standard-library notices. Tree-sitter
header notices are retained alongside those headers in the editor assets.
Additional notice downloads are pinned to the source revisions recorded in their
crate archives. Dependency source distributions remain available from the registry
source and exact package versions listed in `dependencies.json`.
Workspace-patched dependencies have portable `path+third-party/…` identities; their notices
include the original package identity and patch description, and their sources are in the SDK.

## Adapter SDK

`share/rava/sdk` is the source closure that native adapter compositions build from
(Design 111): the adapter SDK, `rava-runtime` and the local crates they use, the
compiler and Standard bridge identity inputs, and the vendored registry packages of
the closure. `release.json` records its inventory digest as `native_sdk`; a host's
trust root names the same closure in `native-tools.json`, and the installation check
recomputes the digest.

## Rebuild and qualify

From a clean committed checkout, use pinned Rust 1.96.0, the locked cached
dependencies, Python 3.11 or newer, and the qualified Clang toolchain. The
verification tools use Python's standard `tomllib`; set `PYTHON` when `python3`
selects an older interpreter:

```sh
export PYTHON=/path/to/python3.11
"$PYTHON" -B tools/gate.py --summary target/qualification/gate.json
cargo xtask dist --output target/release-candidate
```

The gate reuses matching successful evidence; pass `--full` only when a fresh run is needed.
The release command builds offline with host paths mapped to neutral prefixes,
packages sorted files with normalized archive metadata, checks identical archive
bytes on a second packaging pass, and executes a clean-install test outside the
checkout. That test verifies checksums, compiler commands, formatting, semantic
explanation, the example outputs through both engines, and every case in the
shared String operation matrix. It also checks package locks, rejects a mismatched
native bridge, exercises the installed language server's completions, hover,
signatures, definitions and read-only source handling, and runs relocated
executables after source removal. Failed reports are retained; existing output
directories are preserved. Deterministic packaging applies to identical staged
files. Compiler outputs from different hosts are identified separately.
