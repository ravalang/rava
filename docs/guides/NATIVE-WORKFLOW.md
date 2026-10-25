# Native development workflow

Rava's Rust toolchain compiles source into a checked core representation, emits LLVM IR, and uses the installed Clang driver to generate and link a native executable. The M04 profile includes the functional core plus narrative rules, quantified conditions, ordered queries, Sets and Dictionaries, optional paths, dynamic-tree operations and explicit packages. [The module guide](MODULES.md) covers manifests, imports, entries and lockfiles. [The functional-core guide](FUNCTIONAL-CORE.md) and [narrative collection guide](NARRATIVE-COLLECTIONS.md) cover these source forms.

## Build the toolchain

Run these commands from the repository root:

```sh
cargo build --workspace --frozen
./target/debug/rava --version
```

The workspace pins Rust 1.96.0 and commits its dependency lockfile. `--frozen` uses the local dependency cache. On this Mac, the required numeric, serialization, and system-interface crates were already cached; native code generation uses the installed Apple Clang and linker.

The build produces `target/debug/rava` and `target/debug/librava_runtime.a`. The compiler finds the runtime archive beside its own executable. `RAVA_RUNTIME_LIB` selects another archive, and `RAVA_CLANG` selects another Clang executable.

## Check, run, and build source

```sh
./target/debug/rava check examples/native/greeting.rava
./target/debug/rava run examples/native/greeting.rava
./target/debug/rava build examples/native/greeting.rava -o target/greeting
./target/greeting
```

The greeting prints `Olá, Lina!`. `check` runs source analysis. `run` compiles into an owned temporary directory, executes the program, and cleans the temporary build. `build` publishes a native executable at the selected path. Publication is create-only: choose a fresh output path for each build. Existing files, directories, and symlinks produce an output diagnostic.

The generated application contains the Rava runtime and uses the platform's system libraries. It runs independently of the compiler and source files on a compatible host. The native qualification suite verifies this by relocating executables into separate directories before running them.

## A complete pipeline

```rava
def greeting(for name of String) ret String =
  return take name
    then call concatenate(left: "Olá, ", right: it)
    then call concatenate(right: "!", left: it)
    yield it

def main() ret String =
  return call greeting(for: "Lina")
```

The `for` label supplies the function's `name` parameter. `take` establishes the pipeline's current value as `it`. Each `then` computes the next value, and `yield` supplies the pipeline result. The surrounding function returns that result.

Function arguments evaluate in their written order. Labels map the computed values to parameter slots. Nested pipelines establish their own current value and restore the outer subject when they finish.

## Exact values

Int uses arbitrary-precision signed arithmetic. Number represents exact rational values. Decimal literals are parsed from their digits, and conversion from Int uses `call as number(value: ...)`.

```rava
def main() ret Bool =
  return 0.1 + 0.2 is 0.3
```

This program prints `true`. A Number result of `0.1 + 0.2` prints `0.3`, a whole Number prints without a decimal point, and a Number whose decimal expansion never ends, such as `1.0 / 3.0`, prints as its exact fraction, `1/3`. Int prints decimal digits, Bool prints `true` or `false`, and String prints its contents. Each receives a final newline. Unit has empty standard output.

Strings preserve Unicode scalar sequences. A hole puts a binding's value in a String: `"Olá, ${name}! You have ${count} messages."`. A hole takes a String, a Text, an Int, a Nat, a Number (shown as results show it) or a Bool; `$$` writes a dollar sign. `+` and `plus` join two Strings, and `call concatenate(left: ..., right: ...)` joins computed pieces. A String never joins another type directly: `"Total: " + count` is refused, and `"Total: ${count}"` is the form. Comparisons use scalar order; composed and decomposed Unicode sequences remain distinct values.

## Nominal records

Record declarations give related fields a type and a stable layout. Constructors name each field, and their expressions evaluate in written order. The runtime stores fields in declaration order. Two separate declarations define different types even when their fields match.

```rava
type Customer has
  name of String
  and age of Int

def main() ret Customer =
  return Customer { age: 42, name: "Lina" }
```

This prints `Customer { name: "Lina", age: 42 }`. Nested records render recursively, with quoted String fields. A field can be accessed with `customer.age` or `customer's age`. Inside a single-parameter function or pipeline, `its age` and `their age` refer to the current subject's field.

`has fields (name as name, age as age)` binds selected fields in a match arm. A guard can use those bindings. Unguarded field patterns cover the record type; guarded patterns require coverage for the remaining cases. The bindings stay inside the arm.

Record values are immutable. Construct a new value to change a field, reusing existing fields where appropriate. Ordinary record equality compares every field under its component contract, including private fields. A query can order records by an ordered field. Closed records use their selected comparison key when one is declared; the [source concept guide](SOURCE-CONCEPTS.md) shows construction, access and whole-value order. Shared fields remain alive while their returned record, tail-call argument, or loop state retains them.

Run `examples/native/record-customer.rava`, `record-pattern.rava`, and `record-counter.rava` for nested data, field matching, and record-valued repetition. Record schemas support up to 1,024 types, 128 fields per record, and 16,384 total fields, within a 1 MiB schema budget. Record rendering is bounded to 4 MiB and 65,536 rendered values. Managed record nodes participate in the existing value and logical-heap budgets.

## Variants and typed cases

A variant represents one of several named cases. Each case has either one payload type or no payload. Constructors use `Case with value`; qualification with `Type.Case` resolves names shared by different variants.

```rava
type Customer has
  name of String
  and points of Int

type Lookup is either
  Found with Customer
  or Missing
  or Unavailable with String

def lookup(for available of Bool) ret Lookup =
  return when available then (Found with Customer { name: "Lina", points: 42 }) otherwise Missing

def describe(for result of Lookup) ret String =
  return when result
    is Found with customer then
      yield customer.name
    is Missing then
      yield "Customer not found"
    is Unavailable with reason then
      yield reason

def main() ret String =
  return call describe(for: call lookup(for: true))
```

This example prints `Lina`. Each match handles every case in its subject type. Payload bindings belong to their arm, and guards run after a case matches. A guarded arm leaves the remaining values available to later arms. Unqualified case names resolve when they are unique within the module.

Records and variants can refer to one another recursively. `examples/native/variant-tree.rava` defines a tree whose branches hold a record of two child trees and sums its leaves. Ordinary variant equality compares the active case and its payload. Ordinary variants consisting entirely of payload-free cases also support declaration-order comparisons. Closed variants keep case access in their defining module and use their selected comparison contract.

The runtime carries the active payload graph through function returns, tail calls and repeat-state changes. Native type tables and case indices are checked before payload access. `rava explain FILE --json` includes the variant names, cases, payload types and source-linked operations.

## Matching and iterative state

A block match evaluates its subject once and examines arms in source order. Literal patterns use exact value equality; `is anything` or `otherwise` covers the remaining values. Guards use pure Bool expressions and are evaluated after their pattern matches. Each arm ends with an explicit local yield or a transfer to an enclosing target. Statement matches use `yield ()` for local completion.

```rava
def main() ret Int =
  return repeat with state be 0
    when state
      is 42 then
        finish with state
      otherwise
        next with state + 1
```

This program prints `42`. The repeat state keeps one type throughout its iterations. `next with` supplies the next state, and `finish with` supplies the repeat result. Nested repeats retain separate targets; `return` exits the function through all active scopes. Match-arm `yield` remains local to the match. The runtime reclaims completed iterations' temporary values while retaining the next state and values owned by enclosing scopes.

## Diagnostics and explanations

```sh
./target/debug/rava check examples/native/answer.rava --json
./target/debug/rava explain examples/native/pipeline-values.rava --json
```

Source diagnostics include a stable code, governing rule, file identity, revision, byte range, and line/column information. Byte ranges refer to the original source, including CRLF and bare-CR files. Terminal rendering escapes control characters in diagnostic text. JSON output carries structured diagnostic data.

Source errors exit with status 1. Command usage, missing native tools, linking, and output publication failures exit with status 2. Compiled programs report runtime resource limits with status 70 and output failures with status 74.

## Resource controls

The frontend limits source files to 16 MiB and bounds parser nesting, token counts, and generated IR expansion. Numeric source literals have a 4,096-digit limit, and decimal exponents range from −4,096 to 4,096. String values have a 1 MiB UTF-8 byte limit.

Compiled programs accept `RAVA_MAX_VALUES`, `RAVA_MAX_FRAMES`, `RAVA_MAX_BITS`, `RAVA_MAX_STEPS`, and `RAVA_MAX_HEAP_BYTES`. These configure live managed values, call frames, numeric bit lengths, execution steps, and logical managed-value storage. Each supplied value is a positive integer. Tail calls transfer live arguments and replace their allocation frame; stress tests exercise 100,000 recursive steps with a small frame budget.

## Verification

Run `cargo xtask verify` for the complete local gate. It includes formatting, Clippy, Rust tests, Python self-tests, registry and specification checks, the platform toolchain probe, and 112 native/reference smoke checks (62 source cases and 50 reference executions). `cargo xtask native-smoke` runs the Rava source and reference smoke cases. `cargo xtask toolchain-smoke` checks C compilation and linking.

The native runner also accepts explicit artifact paths for isolated qualification:

```sh
python3 -B tools/native_smoke.py \
  --compiler target/debug/rava \
  --runtime target/debug/librava_runtime.a \
  --report target/qualification/native-smoke.json
```

Larger campaigns use `tools/native_qualification.py`, `tools/numeric_qualification.py`, `tools/value_qualification.py`, `tools/control_qualification.py`, `tools/repeat_control_qualification.py`, and `tools/record_qualification.py`. Reports record the input seed, compiler and runtime hashes, platform, per-case result, and failures with their source. The test runners have their own standard-library self-tests:

```sh
python3 -B -m unittest discover -s tools -p 'test_*.py'
```

[Narrative collections](NARRATIVE-COLLECTIONS.md), [runtime resources](RUNTIME-RESOURCES.md) and [services](INTELLIGENCE-SERVICES.md) build on this workflow.

The variant campaigns are available through `tools/variant_qualification.py` and `tools/variant_payload_qualification.py`. Run native campaigns sequentially with a compiler and runtime archive from the same workspace build.

## Reference execution

```sh
./target/debug/rava reference examples/native/functional-search.rava
./target/debug/rava reference examples/native/functional-closure.rava --json
```

Reference execution uses the verified core directly and reports its output and resource counters. Native builds remain the application deployment path. Both modes are exercised by the routine verification command and the full functional campaign.
