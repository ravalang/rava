# Native development workflow

Rava compiles checked source ahead of time to native executables. The toolchain parses and checks the program, verifies its core representation, emits LLVM IR, invokes Clang, and links the Rava runtime.

## Check a program

Use `check` when you want diagnostics without building or running the program:

```sh
rava check main.rava
```

Structured diagnostics are available as JSON:

```sh
rava check main.rava --json
```

For a package:

```sh
rava check --manifest rava.toml
```

Use `--syntax-only` with a manifest when you only need source syntax validation.

## Run a program

Run a standalone file with:

```sh
rava run main.rava
```

Run a package with:

```sh
rava run --manifest rava.toml
```

When a package has more than one eligible entry point, select one explicitly:

```sh
rava run --manifest rava.toml --entry Application.main
```

Programs that need host authority receive explicit grants:

```sh
rava run --manifest rava.toml --grant input=reader --grant output=writer
```

Effects describe what a function may do. Grants provide the corresponding authority at runtime.

## Build a native executable

Use `build` to produce an executable without launching it:

```sh
rava build main.rava -o main
```

The output path must be new.

A generated application contains the Rava runtime it was linked with and runs independently of the compiler and source files on a compatible target.

## Format source

Format a file in place:

```sh
rava format main.rava
```

Check formatting without changing the file:

```sh
rava format main.rava --check
```

Print formatted source to standard output:

```sh
rava format main.rava --stdout
```

Editor integrations can format an in-memory document with `--stdin-filepath`.

## Inspect meaning

Use `explain` to inspect checked source-level meaning:

```sh
rava explain main.rava
rava explain main.rava --json
```

See [semantic explanation](/docs/tooling/explain) for the structured fact model.

## Reference execution

The Rust reference evaluator provides a second execution path over the same checked program model:

```sh
rava reference main.rava
```

Native execution remains the normal application path. Reference execution is useful when comparing backend behavior or inspecting the toolchain.

## Parse and inspect the primitive catalog

Parse source without proceeding through the full compilation pipeline:

```sh
rava parse main.rava
```

Inspect the public operation catalog:

```sh
rava primitives
rava primitives --json
```

The catalog reports argument labels and types, result types, effects, ownership rules, authority requirements, availability, and diagnostic identity.

## Packages and locks

A package manifest maps domains to source files and defines requested grants, adapters, profiles, and limits.

Check a package and require its lockfile to be current:

```sh
rava check --manifest rava.toml --locked
```

Create or refresh the package lock:

```sh
rava lock --manifest rava.toml
```

The lock records source, interface, dependency, and selected configuration identities in deterministic form.

## Diagnostics and exit status

Compiler diagnostics carry a stable diagnostic code, file identity, original source range, and line and column information.

Source errors use process status 1. Command usage problems and native toolchain failures use status 2. A compiled application can report runtime resource-limit failures with status 70 and output failures with status 74.

JSON output is available on the commands that support machine-readable diagnostics.

## Runtime limits

The frontend bounds source size, parser nesting, token counts, generated IR expansion, numeric literal size, and string size.

Compiled programs also support explicit runtime budgets through environment variables:

- `RAVA_MAX_VALUES` for live managed values;
- `RAVA_MAX_FRAMES` for call frames;
- `RAVA_MAX_BITS` for numeric bit lengths;
- `RAVA_MAX_STEPS` for execution steps;
- `RAVA_MAX_HEAP_BYTES` for logical managed-value storage.

Each supplied value must be a positive integer.

## Check a source build

When working on the Rava compiler itself, run:

```sh
cargo xtask verify
```

This runs the repository's formatting, linting, Rust tests, source harnesses, specification checks, and native/reference regression checks.
