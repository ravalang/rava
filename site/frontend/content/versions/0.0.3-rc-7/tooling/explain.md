# Semantic explanation

`rava explain` shows the compiler's checked understanding of a Rava program without executing it. It presents source-level concepts such as functions, calls, argument roles, field projections, query stages, vocabulary, and control exits.

## Human-readable output

Run:

```sh
rava explain main.rava
```

For a package:

```sh
rava explain --manifest rava.toml
```

The terminal view is grouped by source file and uses one-based source positions.

Typical facts look like:

```text
function report : Function (...) ret (...)
call summarize(group: Group of (String, Sale)) -> RegionalReport
field Sale.region : String
query group as sale: List of (Sale) -> List of (Group of (String, Sale))
return -> function report
```

When a fact refers to another declaration, the explanation can include that declaration's source location. Imported calls therefore point to the Rava declaration that defines them.

## JSON output

Add `--json` when another tool needs structured facts:

```sh
rava explain main.rava --json
rava explain --manifest rava.toml --json
```

The JSON document includes schema version 1 and the checked program's major semantic collections:

- `sources`;
- `types`;
- `variants`;
- `records`;
- `functions`;
- `narrative`;
- `facts`;
- `calls`;
- `queries`;
- `exits`.

Every source-linked fact retains the source identity, revision, and original byte range used by the compiler. Editor integrations can convert those byte positions into their own coordinate system without re-resolving the program.

## Declarations and references

Semantic facts cover records, variants, aliases, constants, functions, parameters, local bindings, query subjects, pattern bindings, and loop state.

References resolve to their checked declaration when one exists. Tooling consumes that result rather than implementing a second name resolver.

## Calls and argument roles

A call fact records the resolved callable, result type, required effects, source arguments, and the parameter role selected by each argument label.

Argument source order is retained even when labels are written in a different order from the declaration.

## Field projections

Projection facts identify the owner type, field, checked field type, and source location of the field declaration.

## Query stages

Query facts identify the operation, active row binding, input carrier type, output carrier type, and selected schedule.

## Vocabulary

Rule and vocabulary facts retain the checked subject type together with selector, counting policy, threshold, fingerprint, and dependency information where those concepts apply.

## Control exits

Exit facts distinguish `return`, `yield`, outcome propagation, and loop exits. Each fact identifies the function, match, repeat, or iteration construct that receives the control transfer.

## Invalid programs

Malformed or semantically invalid source returns the ordinary compiler diagnostics. Semantic explanation is produced from successfully checked program state.

Standalone source that imports another domain needs its package manifest. Use `rava explain --manifest` when the module graph is required.

## Bounds

The semantic index is bounded:

- at most 262,144 semantic facts;
- retained source ranges must belong to the exact source revisions used by the checked program;
- semantic text rejects control characters and is limited to 16 MiB in total;
- fact order is deterministic.

The same semantic index is used by the command-line explanation and the language server.
