# Application inputs, codecs and tests

This guide describes the application and tooling surface defined in Design 69. Both
supported platform gates and extracted releases passed on the same implementation
source.

## Start a project

```sh
rava init my-project
rava run --manifest my-project/rava.toml
```

The project contains `rava.toml` and this `application.rava`:

```rava
domain Application

def main() ret Int =
  let scores be [10, 20, 30]
  let total be from scores as score
    keep those where score > 10
    then calculate sum of score
  return total
```

It prints `50`. The parent directory must exist, and the destination must be
absent. Use `--name NAME` to choose a name independently of its directory, or
`--json` for a publication receipt. Creation stages and validates the complete
project before publishing it. Existing files, directories and links are preserved.

## Receive arguments

```rava
import Rava.Arguments as Args

def main(supplied of Args.Arguments)
    ret Outcome of (List of String) because Args.ArgumentIssue =
  return call Args.argument strings(from: supplied)
```

```sh
rava run arguments.rava -- hello "two words"
rava reference arguments.rava -- hello "two words"
rava build arguments.rava -o arguments
./arguments -- hello "two words"
```

The separator after the source or manifest selection begins application input.
Every following value belongs to the program, including `--help`, `--json`, empty
values and a second `--`. The entry's Arguments parameter may have any label and
may appear alongside capability parameters. Grant only the capability parameters:
with a launch policy or the `--read` and `--write` flags (see [Grants](GRANTS.md)),
or with a manifest's legacy `--grant LABEL=NAME`. An entry accepts at most one
Arguments parameter.

Arguments retain ordered bytes, including duplicates and invalid UTF-8. Use
`argument bytes(from:)` to retain those bytes, or `argument strings(from:)` for
strict UTF-8 decoding. The latter returns the first `InvalidEncoding` index and
leaves the original input available. `arguments(from:)` constructs the same
immutable value from an explicit `List of Bytes`. Count admission precedes byte
limits, which precede NUL validation: at most 4,096 arguments, 1 MiB per argument
and 1 MiB in total. Input supplies data; capability grants supply authority.

## Carry failure context and convert data

`Rava.Failure.Failure of (Reason, Context)` is an ordinary immutable record with
`reason` and `context` fields. A caller can preserve the original reason and add
its own context explicitly. Constructing or propagating the record performs no
output or recovery.

`Rava.Codec.ValueCodec of (Representation, Value, Reason)` holds pure decode and
encode functions. `decode value`, `encode value`, `compose codecs`,
`constrain codec` and `validate representation` call those functions with their
checked labels and types. Composition preserves evaluation order and the first
failure. Codecs describe explicit conversions; domain validation stays in the
application's functions and rules.

For structured input, `record fields` checks the permitted field names,
`required field` selects a required value, and the five scalar decoders retain
missing, null, wrong kind, fractional and negative distinctions.
`at codec field` and `at codec element` add typed path context. `check tree limits`
checks the supplied node, depth, string-byte and exact-number limits.

`Rava.Json.json tree` converts a checked Json value into a DataTree;
`make json` converts a DataTree back. Both preserve exact numeric values and use
canonical object ordering. Existing JSON parsing, literals and rendering remain
available. The [standard library reference](../spec/v0.1/STANDARD-LIBRARY.md)
lists the imported functions and their owners.

## Declare and run tests

```rava
domain Arithmetic

## @rava 1
## @test
def multiplication works() ret Bool =
  return 6 times 7 is 42
```

```sh
rava test arithmetic.rava
rava test arithmetic.rava --reference
rava test --manifest rava.toml --list --json
rava test --manifest rava.toml --entry Arithmetic.multiplication\ works
```

An explicit `@test` attachment selects an ordinary function. Private functions
can be tests. The accepted results are Bool, Rule of a subject type, and
Assessment of a subject type. False, a violated rule, or retained concerns fail
the assertion. Arbitrary Outcomes remain application values and can be checked
inside a function returning one of these three shapes.

Each selected test runs once in its own process and fresh runtime. Capability
parameters require explicit grants and a single `--entry` selection. Missing
or unusable grants produce blocked receipts. The default execution deadline is
30 seconds; `--timeout-ms` sets it explicitly. Preparation precedes that deadline.
The runner owns cancellation, output bounds and process settlement, and retains
assertion outcome separately from execution or cleanup failure. Forced termination
keeps settlement unknown. An empty selection returns `no_tests` and a nonzero exit.

`--json` emits a versioned test report with the checked export identity,
discovery, receipts, timings and structured diagnostics. Per-test stdout/stderr
are bounded and kept outside the typed assertion channel. A truncated report
retains an omission diagnostic and a failing status.

## Share checked documentation

Opted-in `## @rava 1` comments attach documentation and examples to the following
declaration. `rava doc FILE` or `rava doc --manifest PATH` renders the public
reference; `--json` exports the same checked facts. Examples marked `check` are
compiled, `test` examples are compiled and can run through `rava test --doc`, and
`illustrative` examples are displayed without an execution claim. Diagnostics
from checked examples map back to their original comment bytes. On a program's
`main`, one `## @grant LABEL TEXT` line per grant argument says why the program
needs it; `rava inspect --permissions` shows the text and `rava build` carries it
in the executable (see [Grants](GRANTS.md)). A label that names no grant argument,
or appears twice, fails `rava check`.

```sh
rava doc --manifest rava.toml
rava doc --manifest rava.toml --json
rava test --manifest rava.toml --doc --reference --json
rava explain --manifest rava.toml --json --metadata
```

Metadata includes declaration identities, types, labels, effects, source locations
and explicit documentation. `explain --metadata` keeps the ordinary semantic
explanation fields and adds `tooling_metadata`. Metadata errors retain available
semantic facts, return a null metadata section with diagnostics, and exit nonzero.
The LSP uses the same compiler-derived metadata and reports attachment errors
separately from normal compilation diagnostics.


Concept metadata uses `rava.tooling` version 3 and the active `project-v1`
identity profile. Named types include construction, representation visibility,
comparison eligibility and inferred safety. Public docs keep private layouts
and key identities hidden; a mixed-private record shows its visible fields and owner-only
construction. The [source concept guide](SOURCE-CONCEPTS.md#tooling-interfaces-and-delivery)
describes these records, local owner views and format compatibility.
