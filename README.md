# Rava

Rava is a general-purpose, statically typed language in which programs express their
data, decisions and effects as a connected narrative. Programs compile ahead of time
to native executables; a reference engine runs the same programs for checking. The
compiler, runtime and tools are written in Rust.

Experimental. Maintained by ravalang. No support or response time is promised.

## Documentation

- [The language specification](docs/spec/v0.1/SPECIFICATION.md) defines Rava 0.0.3 and the retained
  0.0.2 and 0.0.1 language profiles through numbered rules.
  [LIBRARY.md](docs/spec/v0.1/LIBRARY.md) gives the standard-library contracts and
  [STANDARD-LIBRARY.md](docs/spec/v0.1/STANDARD-LIBRARY.md) the bundled modules.
- The guides in [docs/guides](docs/guides) show working programs and commands:
  [the native workflow](docs/guides/NATIVE-WORKFLOW.md),
  [the functional core](docs/guides/FUNCTIONAL-CORE.md),
  [narrative rules and collections](docs/guides/NARRATIVE-COLLECTIONS.md),
  [source concepts](docs/guides/SOURCE-CONCEPTS.md),
  [modules and packages](docs/guides/MODULES.md),
  [runtime resources](docs/guides/RUNTIME-RESOURCES.md),
  [HTML, Markdown and JSX](docs/guides/MARKUP.md),
  [application tooling](docs/guides/APPLICATION-TOOLING.md),
  [audio](docs/guides/AUDIO-SERVICES.md) and [text services](docs/guides/INTELLIGENCE-SERVICES.md),
  [provider transport](docs/guides/PROVIDER-TRANSPORT.md),
  [multiple providers](docs/guides/MULTI-PROVIDER-SERVICES.md),
  [mail](docs/guides/MAIL.md), [decisions](docs/guides/DECISIONS.md),
  [the editor](docs/guides/EDITOR.md) and
  [releases](docs/guides/RELEASE.md).
- [docs/design](docs/design) holds the design records that code and documents cite by
  number.

The bundled standard library has 27 modules, imported explicitly and listed in a manifest's
`[standard] modules`:

- text: `Rava.String`, `Rava.Bytes`, `Rava.Text`, `Rava.Pattern`;
- data and numbers: `Rava.List`, `Rava.Mathematics`, `Rava.Statistics`, `Rava.Binary`,
  `Rava.Codec`, `Rava.Json`, `Rava.Csv`, `Rava.Toml`, `Rava.Url`, `Rava.Http`, `Rava.Random`;
- programs and their inputs: `Rava.Arguments`, `Rava.Environment`, `Rava.Failure`,
  `Rava.Security`;
- resources and work: `Rava.IO`, `Rava.Work`, `Rava.Files`, `Rava.Console`, `Rava.Time`,
  `Rava.HttpClient`, `Rava.Database`;
- services: `Rava.Decisions`.

`Rava.Environment`, `Rava.IO`, `Rava.Work`, `Rava.Security`, `Rava.Files`, `Rava.Console`,
`Rava.Time`, `Rava.HttpClient`, `Rava.Database` and `Rava.Decisions` need language 0.0.2. [STANDARD-LIBRARY.md](docs/spec/v0.1/STANDARD-LIBRARY.md)
specifies every module.

## Build and test

The repository pins Rust 1.96.0 and builds offline from the locked, cached
dependencies:

```sh
cargo build --workspace --frozen
python3 -B tools/gate.py
```

`tools/gate.py` runs formatting, Clippy, the Rust tests, the Python harness
tests, the coverage registry and diagnostic catalog checks, the specification
reference suite, source-to-native regression checks and the Tree-sitter/Zed editor
gate. Use Python 3.11 or newer; set `PYTHON` to its executable when the system
default is older, and invoke that interpreter for the gate. Clang supplies native code generation and linking on macOS arm64
and Linux arm64. The gate reuses successful stages and test executables when their
inputs match. `--full` explicitly requests a fresh run; `cargo xtask verify` also runs
the uncached verification path.

Prepare the editor verification prerequisites once:

```sh
rustup target add --toolchain 1.96.0 wasm32-wasip2
python3 -B tools/install_tree_sitter.py
cargo fetch --manifest-path editors/zed-rava/Cargo.toml --locked
```

## Running programs

```sh
./target/debug/rava run examples/native/functional-search.rava
./target/debug/rava reference examples/native/functional-tree.rava
./target/debug/rava check --manifest examples/modules/rava.toml
./target/debug/rava format examples/native/narrative-report.rava --check
./target/debug/rava explain examples/native/narrative-report.rava --json
./target/debug/rava build examples/native/greeting.rava -o /path/to/new-executable
```

`run` compiles into a temporary directory and executes the program; `reference` runs
it on the reference engine; `build` publishes a native executable at a new path.
Packages declare their modules, dependencies and capability grants in `rava.toml`;
effects reach the host only through grants a launch supplies, such as
`--grant using=state`. The [examples](examples) folder holds complete programs for
each area above.

## License

Rava is licensed under either of the [MIT license](LICENSE-MIT) or the
[Apache License 2.0](LICENSE-APACHE), at your option. Third-party components keep
their own licenses; releases ship their notices.
