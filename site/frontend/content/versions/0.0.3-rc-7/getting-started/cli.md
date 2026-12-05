# Command-line interface

The Rava command line covers checking, native execution, native builds, the reference engine, semantic explanation, parsing, formatting, packages, capability grants, and the standard primitive catalog.

## Core commands

```text
rava check FILE [--json]
rava build FILE -o EXECUTABLE [--json]
rava run FILE [--json]
rava explain FILE [--json]
rava reference FILE [--json]
rava primitives [--json]
rava parse FILE [--json]
```

`check` parses and validates a program without executing it. `run` checks, builds, and launches a native executable. `build` publishes a native executable at a new output path. `reference` executes the same verified core through the Rust reference executor, which is useful for differential verification. `explain` presents compiler-owned semantic facts, with a stable machine-readable form under `--json`.

## Formatting

```text
rava format FILE [--check|--stdout] [--json]
rava format --stdin-filepath PATH
rava format --manifest PATH [--check] [--json]
```

The formatter is shared with editor tooling. `--check` verifies canonical formatting without rewriting the file. The stdin mode is the editor boundary: stdin is authoritative, while the path supplies source context.

## Packages and locks

```text
rava check --manifest PATH [--locked] [--syntax-only] [--json]
rava run|build|reference --manifest PATH [--entry Domain.main] [--locked]
rava lock --manifest PATH [--json]
```

A manifest maps Rava domains to source files. Imports use explicit aliases; public declarations form module interfaces; lockfiles record source, interface, and dependency identities.

## Capability grants

Effect declarations describe what a function may do. Resource authority is supplied separately:

```text
rava run|reference --manifest PATH --grant LABEL=NAME [--grant LABEL=NAME]
```

A program therefore needs both the relevant declared effect and a matching runtime capability handle for resource operations.

## Machine-readable operation

Commands that expose `--json` are intended for tooling and automation. Diagnostics retain stable codes, source spans, rule identities, and structured details. See [Semantic explanation](/docs/tooling/explain) and [Editor integration](/docs/tooling/editor) for the higher-level developer experience.
