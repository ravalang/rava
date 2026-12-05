# Install Rava

Rava 0.0.3-rc-7 is on [GitHub Releases](https://github.com/ravalang/rava/releases/tag/v0.0.3-rc-7) for macOS on Apple silicon, and builds for Linux on x86_64 and arm64 come next, along with a way to use them on Windows through WSL 2. On a Mac you can also build Rava from its source.

## Install the release

Download the archive and its checksum, check that they match, and unpack the archive:

```sh
curl -LO https://github.com/ravalang/rava/releases/download/v0.0.3-rc-7/rava-0.0.3-rc-7-aarch64-apple-darwin.tar.gz
curl -LO https://github.com/ravalang/rava/releases/download/v0.0.3-rc-7/rava-0.0.3-rc-7-aarch64-apple-darwin.tar.gz.sha256
shasum -a 256 -c rava-0.0.3-rc-7-aarch64-apple-darwin.tar.gz.sha256
tar -xzf rava-0.0.3-rc-7-aarch64-apple-darwin.tar.gz
```

Then add its `bin` folder to your `PATH` and ask Rava for its version:

```sh
export PATH="$PWD/rava-0.0.3-rc-7-aarch64-apple-darwin/bin:$PATH"
rava --version
```

Rava answers with the release it belongs to:

```text
rava 0.0.3-rc-7 (native AOT; formatter, semantic tooling, services and tasks)
```

Keep the unpacked folder as it is, because the compiler in `bin` finds its runtime library next to it and the standard library in `share/rava/stdlib`.

Rava compiles programs with Clang, so if your Mac does not have Apple's command-line tools yet, install them with `xcode-select --install`.

The archive is not signed by Apple yet, which means that macOS quarantines it when you download it in a browser instead of with `curl`, and you can lift the quarantine with this command:

```sh
xattr -dr com.apple.quarantine rava-0.0.3-rc-7-aarch64-apple-darwin
```

## Check and run a first program

Save this program as `main.rava`:

```rava
def main() ret Int =
  return 6 times 7
```

Check it, and then run it:

```sh
rava check main.rava
rava run main.rava
```

`rava check` prints nothing when the program is correct, and `rava run` prints the value that `main` returns:

```text
42
```

To make a native program that runs on its own, without the compiler or the source file, build it and start it:

```sh
rava build main.rava -o main
./main
```

The name after `-o` has to be new, because `rava build` never replaces a file that already exists.

## Build from source

To build Rava yourself on a Mac, you need Rust 1.96.0, which the repository selects for you, along with Clang and Python 3.9 or later. Get the source and build it with the dependency versions recorded in `Cargo.lock`:

```sh
git clone https://github.com/ravalang/rava.git
cd rava
cargo build --workspace --locked
```

The compiler and the language server are then in `target/debug`, and you can try the compiler you just built:

```sh
./target/debug/rava --version
```

Before you rely on a change to Rava itself, run the repository's full check, which covers formatting, Clippy, the Rust tests, the specification tests and the native regression tests:

```sh
cargo xtask verify
```

## Choose the native tools

Rava uses the `clang` on your `PATH` and the runtime library that came with the compiler. If you need different ones, `RAVA_CLANG` names the Clang command and `RAVA_RUNTIME_LIB` names a matching runtime library, as long as the compiler, the language server and the runtime all come from the same release.

## Where to go next

If you already program in another language, [the tour](/docs/tour/first-project) starts with your first project. [Think in Rava](/docs/think/start-from-the-words) follows one expense policy into a program, [Rava at a glance](/glance) shows fifteen short programs with Rava's answers, and the [specification](/docs/reference/specification) holds the exact rules of the language.
