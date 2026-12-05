# Execution backends

Rava has two execution paths with one language contract.

The native backend is the deployment path. It lowers checked Rava programs to LLVM IR, invokes Clang, links the Rava runtime, and produces a native executable.

The reference evaluator executes the same checked program model inside the Rust toolchain. It is useful for semantic inspection, differential testing, and development workflows where comparing behavior matters more than producing a deployable artifact.

## Native execution

Build a program with:

```sh
rava build main.rava -o main
```

Run a source file directly with:

```sh
rava run main.rava
```

`rava run` performs the native build and then launches the resulting program.

The supported native targets for this documentation release are:

- macOS arm64;
- Linux arm64 GNU.

Generated applications contain the Rava runtime they were linked with and run independently of the compiler and source tree on a compatible target.

## Reference execution

Use the reference evaluator with:

```sh
rava reference main.rava
```

For a package:

```sh
rava reference --manifest rava.toml
```

The reference evaluator uses the checked Rava program directly rather than emitting and linking native code.

## Conformance

Both execution paths are governed by the same rules for values, exact arithmetic, labelled calls, evaluation order, outcomes, matching, effects, capabilities, resource ownership, and control flow.

A backend may choose a different internal representation or schedule only when the observable Rava behavior remains the same.

The [conformance reference](/docs/reference/conformance) defines the shared requirements.

## Query scheduling

A finite pure query may request `in parallel`. Parallelism is a scheduling request, not a change in query meaning.

When the selected backend cannot establish an equivalent parallel schedule, it uses the reference schedule. Result order, grouping, joins, exact arithmetic, short-circuit behavior, and termination rules remain those of the language contract.

`rava explain` reports the selected query schedule and can show when a parallel request is using the sequential reference schedule.

## Choosing an execution path

Use native execution for applications and ordinary development runs.

Use reference execution when you want a second execution path for comparison, semantic investigation, or toolchain testing. The program itself does not change between the two.
