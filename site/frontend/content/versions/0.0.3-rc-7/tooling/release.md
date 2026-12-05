# Rava 0.0.3-rc-7

Rava 0.0.3-rc-7 packages the native compiler, language server, matching runtime, standard library, examples and editor assets. It is published for macOS on Apple silicon on [GitHub Releases](https://github.com/ravalang/rava/releases/tag/v0.0.3-rc-7), with a SHA-256 checksum beside the archive. Linux x86_64 and arm64 follow; Windows uses the Linux build under WSL 2. [Set up Rava](/docs/0.0.3-rc-7/getting-started/install) shows how to download, verify and install it.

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

Rava is available under the Apache License 2.0 or the MIT License, at your option; both texts are in the archive. The archives are not yet signed or notarized, so verify each one against its published SHA-256 checksum.
