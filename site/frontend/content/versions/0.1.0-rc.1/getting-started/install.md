# Set up Rava

Rava `0.1.0-rc.1` currently targets **macOS arm64** and **Linux arm64 GNU**. A public download channel has not been published yet, so the supported setup path for this documentation is a source build.

## Prerequisites

You need:

- Rust 1.96.0, selected by the repository's pinned toolchain file;
- Clang for native code generation and linking;
- Python 3.9 or later for the specification and toolchain checks.

The repository keeps its Rust dependency versions in `Cargo.lock`.

## Build the toolchain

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

## Check the source build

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
