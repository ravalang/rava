# Set up Rava

Rava `0.0.3-rc-7` is published for **macOS on Apple silicon** on [GitHub Releases](https://github.com/ravalang/rava/releases/tag/v0.0.3-rc-7). Linux builds for x86_64 and arm64 come next. On Windows, use the Linux build under WSL 2 once it is published. You can also build the toolchain from source.

## Install the release

Download the archive and its checksum, verify it, and extract it:

```sh
curl -LO https://github.com/ravalang/rava/releases/download/v0.0.3-rc-7/rava-0.0.3-rc-7-aarch64-apple-darwin.tar.gz
curl -LO https://github.com/ravalang/rava/releases/download/v0.0.3-rc-7/rava-0.0.3-rc-7-aarch64-apple-darwin.tar.gz.sha256
shasum -a 256 -c rava-0.0.3-rc-7-aarch64-apple-darwin.tar.gz.sha256
tar -xzf rava-0.0.3-rc-7-aarch64-apple-darwin.tar.gz
```

Add its `bin` directory to `PATH` and check the version:

```sh
export PATH="$PWD/rava-0.0.3-rc-7-aarch64-apple-darwin/bin:$PATH"
rava --version
```

Keep `rava`, `rava-lsp` and `librava_runtime.a` together in `bin`, with the standard library in `share/rava/stdlib`. Native builds use the installed Clang, so install the Xcode command-line tools first (`xcode-select --install`). An archive downloaded with a browser is quarantined by macOS; remove the mark with `xattr -dr com.apple.quarantine rava-0.0.3-rc-7-aarch64-apple-darwin`.

## Build from source

### Prerequisites

You need:

- Rust 1.96.0, selected by the repository's pinned toolchain file;
- Clang for native code generation and linking;
- Python 3.9 or later for the specification and toolchain checks.

The repository keeps its Rust dependency versions in `Cargo.lock`.

### Build the toolchain

From the Rava source directory:

```sh
cargo build --workspace --frozen
```

The debug compiler and language server are then available at:

```text
target/debug/rava
target/debug/rava-lsp
```

Run the compiler directly from the build directory while developing Rava itself:

```sh
./target/debug/rava --version
./target/debug/rava --help
```

If you install the binaries on `PATH`, the shorter command works as expected:

```sh
rava --version
rava --help
```

### Check the source build

Run the repository verification command before relying on a source change:

```sh
cargo xtask verify
```

It runs formatting, Clippy, Rust tests, the specification reference suite, toolchain checks, and source-to-native regression tests.

## Run a Rava program

Create `main.rava`:

```rava
def main() ret Int =
  return 6 times 7
```

Then check and run it:

```sh
rava check main.rava
rava run main.rava
```

The program prints:

```text
42
```

Build a standalone native executable with:

```sh
rava build main.rava -o main
./main
```

The output path passed to `rava build` must be new. The generated executable runs independently of the compiler and source file on a compatible target.

## Native toolchain selection

Rava normally uses the installed Clang command and the runtime built with the compiler. Two environment variables are available when an explicit toolchain location is required:

- `RAVA_CLANG` selects the Clang command;
- `RAVA_RUNTIME_LIB` selects a matching Rava runtime archive.

Keep the compiler, language server, and runtime from the same toolchain build.

Continue with [your first Rava program](/docs/getting-started/first-program), or open the [command-line reference](/docs/getting-started/cli) for the full developer workflow.
