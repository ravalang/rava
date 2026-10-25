# Working with Rava's functional core

The M02 implementation covers typed functions, generic data, closures, optional values, outcomes, matching and iteration. Every program passes through Rust source analysis, type and effect checking, normalization and core verification. Native generation and reference execution use that verified core.

The versioned language contracts are in [the specification](../spec/v0.1/SPECIFICATION.md). This guide shows the working source forms and their development commands.

## Build, check and execute

From the repository root:

```sh
cargo build --workspace --frozen
./target/debug/rava check examples/native/functional-search.rava
./target/debug/rava run examples/native/functional-search.rava
./target/debug/rava reference examples/native/functional-search.rava
./target/debug/rava build examples/native/functional-search.rava -o target/search-example
./target/search-example
```

Both execution commands print `present(14)`. `run` compiles and launches a native executable. `reference` executes the checked core using explicit Rust call frames. `build` publishes a native application at a fresh output path. Existing output paths receive an output-conflict diagnostic.

The Rust compiler and runtime use the pinned workspace toolchain and cached dependencies. Native generation uses the installed Clang driver. The reference command works directly from the source without invoking native build tools.

## Generic functions and immutable values

A function declares its parameter labels, parameter types and return type. `with any` introduces generic type parameters. Calls infer concrete arguments from the values and their expected result type.

```rava
def identity with any Item(value of Item) ret Item =
  return value

def main() ret Int =
  let number be call identity(value: 42)
  let description be call identity(value: "ready")
  return number
```

Each call instantiates the generic function independently. An ordinary local binding has one inferred type within its scope. A function value bound to a local variable follows the same monomorphic rule.

Generic bodies are checked against their declared parameters and constraints, including functions that are never called. Operations such as equality and ordering require the corresponding constraint when their operand type is generic:

```rava
def same with any Item(left of Item, right of Item)
    ret Bool
    where Item supports equality =
  return left is right

def main() ret Bool =
  return call same(left: [1, 2, 42], right: [1, 2, 42])
```

Transparent aliases give an existing type another name. Generic records and variants retain their nominal identity and concrete type arguments.

```rava
alias Count to Int

type Box with any Item has
  value of Item

def main() ret Count =
  let item as Box of (Count) be Box { value: 42 }
  return item's value
```

`Box of (Int)` and `Box of (String)` are distinct concrete types. Phantom type arguments still distinguish nominal instances. For this ordinary Box, equality support follows its stored fields. [Closed concepts](SOURCE-CONCEPTS.md) instead use their selected comparison contract and its generic requirements.

Aliases can refer forward to other types. Recursive structures pass through a nominal record or variant declaration. A cycle consisting entirely of aliases receives a type diagnostic.

## Default arguments

A parameter can declare a checked constant default. A direct call may omit that
label; an explicit argument overrides it. Defaults are checked at declaration time,
including functions that are never called.

```rava
def greeting(for name of String, punctuation of String default "!") ret String =
  return "Hello, " + name + punctuation

def main() ret List of String =
  return [call greeting(for: "Ana"), call greeting(for: "Ana", punctuation: ".")]
```

Explicit arguments keep their written evaluation order; omitted defaults are
supplied afterward. Defaults also work in pipelines. A function value retains its
complete signature, so calls through a function value supply every label. Defaults
accept checked literals, empty collections, `absent` and nullary variant cases;
they cannot read local variables, call functions or perform effects.

## Optional values and local inference

`Option of T` represents `present with value` or `absent`. An annotation, a return signature, a call argument or a later use can supply the element type of an absent value or empty list.

```rava
def value or default(from result of Option of Int) ret Int =
  return when result
    is present with value then
      yield value
    is absent then
      yield 42

def main() ret Int =
  let result be absent
  return call value or default(from: result)
```

The call establishes `result` as `Option of Int`. Conflicting uses produce a type error. A type parameter still unresolved at the end of checking produces `E_UNDETERMINED_TYPE`.

## Outcomes, recovery and propagation

`Outcome of T because E` contains either `perfect with value` or `imperfect with reason`. The reason type can be a domain variant, a record or another supported value type. Construction produces an ordinary typed value that can be stored, passed or matched.

```rava
type Issue is either
  Missing
  or Unavailable with String

def advance(from result of Outcome of Int because Issue)
    ret Outcome of Int because Issue =
  let value be result?
  return perfect with value + 1

def main() ret Int =
  let result be call advance(from: imperfect with Missing)
  return when result
    is perfect with value then
      yield value
    is imperfect with reason then
      yield 42
```

Postfix `?` extracts a perfect value locally. An imperfect value returns from the enclosing function with the same reason type. The successful result type may change between the operation and its enclosing function.

Most steps call an operation whose reason has another type. `? because Case` passes the failure on as one case of the function's own reason, so each step stays one line:

```rava
type ReportIssue is either
  Location with PathIssue
  or Reading with FileReadIssue
  or Decoding with DecodeIssue

def report(using notes of FileRead)
    ret Outcome of String because ReportIssue
    requires [FileRead] =
  let file be (call path(value: "meeting.txt"))? because Location
  let bytes be (call read file(from: file, using: notes))? because Reading
  let written be (call decode utf8(from: bytes))? because Decoding
  return perfect with written
```

`? otherwise replacement` keeps going with a replacement instead of failing: the value when the step is a perfect Outcome or a present Option, and the replacement otherwise. The replacement is evaluated only when it is used.

```rava
import Rava.Console as Console
import Rava.IO as IO

def label(from bytes of Bytes) ret String =
  return (call decode utf8(from: bytes))? otherwise "?"

def first value(in values of List of Int) ret Int =
  return (extract first from values)? otherwise 0

def finish reading(
    reader of IO.Reader of (Console.ConsoleIssue, Console.ConsoleIssue)
)
    ret Unit
    requires [Console] =
  return (call Console.close console reader(reader: reader))? otherwise ()
```

An arm whose body is one `yield` or `return` can stay on the arm's line, which keeps small matches short:

```rava
def value or default(from result of Outcome of Int because String) ret Int =
  return when result
    is perfect with value then yield value
    is imperfect with reason then yield 42
```

A full match remains the form for arms that do real work, and for a value with an indented block of its own, which starts on the next line under `then`.

Matching can provide a replacement value and continue with the surrounding computation. Each locally yielding arm supplies the same type. A `return` arm exits its function and can coexist with value-producing arms.

The checker tracks the use of bound Outcome values across completion paths. A result is consumed by handling it, returned, or forwarded into a value or call that carries it onward. A reachable completion path that leaves a bound outcome unused produces `E_UNCONSUMED_RESULT`. This analysis also covers closures, loop-local bindings and loops whose body may never execute.

The complete known/missing workflow is in `examples/native/functional-outcomes.rava`. Its normal entry produces `perfect(43)`, while the acceptance suite also runs the missing-input path and checks its domain-specific reason.

## Exact arithmetic

`Int` has arbitrary precision. `Number` is an exact rational; decimal literals are parsed directly into that representation. Arithmetic between the two types uses an explicit conversion through `as number`.

Division returns `Outcome of Number because ArithmeticIssue`:

```rava
def main() ret Outcome of Number because ArithmeticIssue =
  let first be (1 divided by 3)?
  let second be (1 divided by 6)?
  return perfect with first + second
```

The result is `perfect(1/2)`. Division by zero produces `imperfect with ArithmeticIssue.DivisionByZero`, which the caller can handle through ordinary matching.

## Function values and closures

`function name` creates a reference to a declared function. A function expression creates a closure whose environment holds its referenced outer bindings.

```rava
def make adder(from offset of Int)
    ret Function(value of Int) ret (Int)
    requires [] =
  let saved be offset
  let callback be function(value of Int) ret Int =
    return value + saved
  return callback

def main() ret Int =
  let callback be call make adder(from: 40)
  return call callback(value: 2)
```

The closure remains valid after `make adder` returns. Separate calls create separate environments. Function values can appear in records, variants, lists, pairs and optional values. Calls preserve explicit argument labels and written evaluation order.

A single-parameter function establishes its own `it`. Functions with zero or multiple parameters use named bindings. To preserve an enclosing subject for a closure, bind it to a name before constructing the closure, as shown in `examples/native/functional-closure.rava`.

Function signatures include their effect sets. A pure callback can occupy a function type that permits a larger effect set; invoking that typed value requires the declared effects. Function values and data containing callable fields do not support structural equality.

Named functions can recurse directly or mutually. Local closure initializers use bindings already in scope. Their immutable environments are sealed before publication, so a closure cannot acquire an uninitialized self-reference or a later mutable back-reference. The runtime tests these construction boundaries directly.

## Lists, pairs and recursive data

A List is an immutable ordered collection. `is empty` matches its empty case; `has first as head and rest as tail` separates a nonempty list. The tail shares its remaining values with the original list.

Pairs use `(left, right)` with typed `left` and `right` fields. A pair pattern binds both components locally. Records and variants can use pairs and lists as fields and payloads.

The recursive generic tree in `examples/native/functional-tree.rava` combines these features. Its branches contain pairs of trees, its leaf type is generic, and its sum function evaluates the complete tree to `7`.

The functional prelude includes `size`, `append`, `concatenate lists`, `total`, `average`, `minimum`, `maximum`, `map outcomes` and `process sequentially`. Numeric totals retain their numeric type. `average` returns an optional exact Number. Empty minimum, maximum and average results are absent. `map outcomes` retains each callback outcome in input order.

`extract first from values` returns an Option. Indexed extraction takes a checked Index. `Nat`, `Index` and `Position` remain distinct types. `as natural`, `index`, `position`, `as index` and `as position` supply the explicit conversions.

## Iteration and lexical control

`repeat` carries a typed state. `next with` replaces that state, and `finish with` completes the repeat expression. A pair can hold a remaining list and an accumulator:

```rava
def sum values(in values of List of Int) ret Int =
  return repeat with state be (values, 0)
    when state.left
      is empty then
        finish with state.right
      has first as head and rest as tail then
        next with (tail, state.right + head)

def main() ret Int =
  return call sum values(in: [10, 20, 12])
```

`for each` processes a List in order. `skip` advances the nearest enclosing loop, `stop` completes it, and `return` exits the function. Optional `with index offset` and `at position ordinal` bindings produce Index and Position values.

```rava
def first positive(in values of List of Int) ret Option of Int =
  for each value in values
    when value <= 0
      is true then
        skip
      is false then
        return present with value
  return absent

def main() ret Option of Int =
  return call first positive(in: [-1, 0, 42])
```

Control destinations remain lexical when matches, pipelines, repeats and for-each loops are nested. A nested function establishes a new control boundary. A match arm completes with `yield`, `return` or another valid transfer. In a statement match, use `yield ()` for local completion.

## Memory and implementation limits

The runtime stores managed values behind checked handles. Function returns, tail calls and loop-state changes retain the reachable graph and reclaim the remaining values from completed scopes. Closures retain their referenced captures; list tails share immutable structure. These rules apply to mixed graphs containing records, variants, lists, pairs and function environments.

Native programs accept positive integer limits in `RAVA_MAX_VALUES`, `RAVA_MAX_FRAMES`, `RAVA_MAX_BITS`, `RAVA_MAX_STEPS` and `RAVA_MAX_HEAP_BYTES`. The heap limit measures logical managed-value storage. Reference execution accepts the same settings, plus `RAVA_REFERENCE_MAX_INSTRUCTIONS` and `RAVA_REFERENCE_MAX_REGISTERS`.

Both engines also read the input budgets of Design 75 decision 5: `RAVA_MAX_STRING_BYTES` (1,048,576 bytes per String), `RAVA_MAX_COLLECTION_ENTRIES` (1,048,576 elements a kernel reads), `RAVA_MAX_COLLECTION_WORK` (1,048,576 ticks, only for the pairwise scans of `unique values`, dictionary construction, `checked dictionary`, grouping, uniqueness and Set and Dictionary equality), `RAVA_MAX_TRAVERSAL_EDGES` (by default the heap budget divided by 16, so no value within the memory budgets is refused), `RAVA_MAX_RENDER_BYTES` (4 MiB) and `RAVA_MAX_RENDER_VALUES` (65,536) for a rendered result. Kernels whose work follows from these bounds have no work maximum of their own; their ticks count toward `RAVA_MAX_STEPS`, and they stop within 65,536 ticks of a cancellation.

The compiler bounds inference work, generic specialization, parser depth and expanded types. Type materialization checks its 128-level depth and 16,384-node limits before expanding child trees. Limit errors identify the source request that exceeded the budget. This keeps small but rapidly expanding generic and alias programs bounded.

## Development and verification

```sh
cargo xtask verify
./target/debug/rava explain examples/native/functional-closure.rava --json
./target/debug/rava reference examples/native/functional-tree.rava --json
```

The routine gate runs the canonical M02 programs through native and Rust reference execution, along with source diagnostics, parser and runtime tests, formatting, Clippy and the specification checks. Reference JSON includes its output and peak frame, value, heap and register counts.

The wider campaign compares complete source programs against an independent canonical-grammar evaluator and both Rust execution paths:

```sh
python3 -B tools/functional_acceptance.py \
  --compiler target/debug/rava \
  --runtime target/debug/librava_runtime.a \
  --generated 128 --malformed 256 --boundaries --reference \
  --timeout 90 --report target/qualification/functional.json
```

[Narrative rules and collections](NARRATIVE-COLLECTIONS.md) build executable rules and collection queries on this functional foundation; [modules](MODULES.md), [runtime resources](RUNTIME-RESOURCES.md), [markup](MARKUP.md) and [services](INTELLIGENCE-SERVICES.md) follow.
