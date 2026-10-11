# Working with Rava modules

M04 loads a package from an explicitly supplied TOML manifest. Each mapped source file declares its own domain. Imports bind a local alias; exported declarations are reached through that alias. The compiler retains each source file separately, including its original byte offsets and revision.

A minimal package has three files:

```toml
# rava.toml
[project]
name = "module-example"
language = "0.0.1"
unicode = "16.0.0"
markdown = "commonmark-0.31.2-safe"

[grants]

[modules]
"Models" = "models.rava"
"Application" = "application.rava"
```

```rava
# models.rava
domain Models

let answer be 40 + 2

public type Item has
  value of Int

public def item() ret Item =
  return Item { value: answer }
```

```rava illustrative
# application.rava
domain Application
import Models as Models

def main() ret Int =
  let item be call Models.item()
  return item's value
```

Run the package with `rava run --manifest rava.toml`. The example returns `42`. `rava reference --manifest rava.toml` runs the checked program through the Rust reference evaluator. `rava build --manifest rava.toml -o application` creates its native executable.

`check` and `explain` accept the same manifest option and also work with library-only packages. Execution selects a unique monomorphic `main`. When several modules supply one, use `--entry Application.main`. M05 entries may declare effects and capability parameters; the launcher supplies explicitly selected grants as described in [RUNTIME-RESOURCES.md](RUNTIME-RESOURCES.md). Zero-parameter entries remain supported. Every declaration is checked, including private declarations and modules outside the entry's import closure.

Standalone commands such as `rava run example.rava` continue to work. Imports require an explicit manifest. `rava parse FILE`, or `rava check FILE --syntax-only`, checks source syntax without requiring later runtime facilities. The Rust parser covers the canonical examples and specification fences, including duration literals and native-format envelopes. M05 resource semantics are described in the runtime guide. Remaining media and task facilities retain their M06 availability diagnostics.

## Names and vocabulary

A declaration belongs to its defining module. Two modules can each declare an `Item` or a private helper without sharing identity. Imported records, generic types and constructors use spellings such as `Models.Item`, `Models.Box of (Int)` and `Models.Choice.Yes`. Public aliases preserve the underlying nominal identity. They also preserve construction and representation access. Public closed types expose their public operations; ordinary public records with private fields allow public projection and owner-only construction. Private nominals exposed through aliases or signatures retain their defining-module boundary. [Source concepts](SOURCE-CONCEPTS.md) gives complete examples and migration guidance. Function values use `function Models.item`. The explicit prelude namespace uses names such as `Core.as number` and `Core.Int`.

Declarations are private unless the grammar permits and supplies `public`. The canonical grammar permits public functions, types, aliases and narrative declarations. Top-level constants use private `let`. Import aliases are reserved against type declarations and generic parameters in the importing module. Local value bindings retain lexical shadowing.

Narrative vocabulary is local to each source module. To write sentences about an imported type, declare a local noun and members selector:

```rava illustrative
noun team names Models.Team
members administrators of Models.Team use Models.administrators
A valid team must have at least 3 administrators
```

The selector must have a pure unary signature returning a List or Set. Importing a module supplies qualified types, functions and public rules; each source declares the vocabulary used by its sentences.

## Initialization

Top-level constants are pure, monomorphic values. The compiler registers their types, checks every initializer and follows constant dependencies through functions, closures and rules. Cycles produce `E_INIT_CYCLE` at the original declaration.

Application startup evaluates each initializer once in deterministic dependency order. Independent constants use name order. Functions receive the immutable values they need through compiler-generated capture parameters, and closures retain them through the existing managed-value model. Recursive calls use those same values. Initialization is subject to the normal compiler and execution budgets.

## Locks and interfaces

`rava lock --manifest rava.toml` creates or refreshes `rava.lock` beside the manifest. The lock is versioned JSON with deterministic formatting. It records language and profile identities, adapter metadata, relative module paths, source hashes, public interface hashes and transitive dependency hashes. It also records the format profiles and M05's pending time-data binding.

A present lock is checked by ordinary semantic package commands. `--locked` additionally requires its presence. Source checking, building and running leave the lock unchanged. After an intentional source or manifest change, refresh it explicitly with `rava lock`.

Publication uses the advisory guard described below, writes and synchronizes a unique temporary, checks the observed lock and source snapshots, and atomically renames it into place. Concurrent Rava publishers receive `E_LOCK_CONFLICT`. A stale, malformed or tampered lock is rejected. Symlink lock targets are rejected. A directory synchronization error reports that publication has already occurred.

Internal interface version 2 contains labelled signatures, effects, nominal
layouts, aliases, vocabulary bindings, rule fingerprints and canonical concept
contracts. Complete reachable layouts participate even when private. Closedness,
construction/member access, key selection/signature/generic correspondence and
safety participate in the interface hash. Member order remains significant;
comments, source positions and independent declaration order do not. A key body
or other private implementation edit changes source and dependency hashes; a
rule's fingerprint also changes when one of its checked dependencies changes.
Public tooling uses a separate privacy-filtered projection. Lock envelopes retain
their existing schema and record the `rava.concepts/1` profile.

## Input boundaries and primitive discovery

The manifest parser uses pinned TOML 0.8.2 and validates the canonical TOML 1.0 schema. Unknown fields, unsupported profiles, nonpositive limits, invalid grant references and provider endpoints that are not HTTPS origins produce manifest diagnostics. Grant execution and enforcement belong to M05.

A package admits at most 256 modules and 16 MiB of source and manifest bytes. Module paths must be relative `.rava` files inside the package root after symlink resolution. The loader rejects case collisions, duplicate resolved paths, filesystem identity aliases and import cycles. Every mapped module participates in checking and lock generation.

`rava primitives --json` exposes the public operation catalog: argument labels and types, result type, effects, ownership and authority requirements, availability, diagnostic identity and implementation milestone. Available labels, parameter and result types, generic relationships, constraints and effects are tested against the compiler's checked signatures. Entries assigned to M05/M06 remain unavailable. Where the canonical prose delegates a signature to an adapter or leaves a detailed report shape for that milestone, `signature_details` records that boundary. Compiler-generated intrinsic names remain private.

The routine gate is `tools/gate.py` (Design 107), run by `tools/qualify_stdlib.py` with six build jobs and six test threads. It runs the `cargo xtask verify` steps as stages and reuses any stage whose exact inputs already passed, from the store `RAVA_GATE_STORE` names; `--full` reruns everything. `cargo xtask verify` still runs the whole gate once, without reuse. `tools/qualify_macos.py` (Design 109) qualifies macOS in one command: the gate, native release and profiles, pack review with the controlled cases and publication, the Rust readback, the public CLI campaign and the scenario joins, reusing any finished step whose key is unchanged, and writes `QUALIFICATION.json`. Builds use the pinned toolchain, Cargo.lock and cached dependencies. Modules are verified on macOS arm64 and Linux arm64 with Rust 1.96.0.

## Explicit toolchain selection and build rows

Manifest commands accept `--toolchain FILE`. The file is a host selection: it
identifies the admitted catalog, local input bindings and cache, selected target
and profile, and approved qualification. The same selection supplies checking,
execution, documentation and tests. Native builds use the catalog's admitted
tools and artifacts. Runtime capability grants continue to use the manifest and
explicit `--grant LABEL=NAME` arguments.

Create the configured lock before running commands with that selection:

```sh
rava lock --manifest rava.toml --toolchain selection.json
rava check --manifest rava.toml --toolchain selection.json
rava reference --manifest rava.toml --toolchain selection.json
rava build --manifest rava.toml --toolchain selection.json -o application
```

These reads require a matching v3 lock and retain the exact configuration digest.
When the manifest declares named build rows, add `--configuration NAME` to every
command. Names match exactly, including case. Every declared row is checked when
the lock is produced; the selected row determines the application to execute.

```sh
rava lock --manifest rava.toml --toolchain selection.json --configuration compact
rava run --manifest rava.toml --toolchain selection.json --configuration compact -- input.txt
rava test --manifest rava.toml --toolchain selection.json --configuration compact --reference --json
rava doc --manifest rava.toml --toolchain selection.json --configuration compact --json
rava format --manifest rava.toml --toolchain selection.json --configuration compact --check
```

`lock --migrate` converts an existing ordinary lock to v3 while preserving and
checking its recorded pins. Source or manifest changes that invalidate those pins
must be resolved before migration. Configured commands keep local dependency and
Standard originals in their selected graph; formatter publication applies to
Application sources. Formatting leaves the lock unchanged, so refresh the lock
after publishing a source change.

Configured test reports use version 2 with the configuration digest, selected
row, target and resolved source identity. Reference and native test workers retain
that same configuration. Library callers provide their explicit environment and
working directory through `LaunchContext::from_values` and
`rava_cli::execute_with_launch_context`. The executable captures its launch context
during startup.

## Native code in packages

A configured package declares native code with Design 61's `[native]` table:
the declaration files and every native input, listed explicitly. Native inputs
join the package's content identity beside its mapped modules and appear in
the lock's source index. Declarations and recipes are inert data; checking and
locking never start a native process.

Native work needs the host trust root named by `--native-policy FILE`. Its
`policy.json` (the admissions the host selects) and `native-tools.json` (the
Rust toolchain, `ar`, `cc`, `cxx`, `ranlib` and the SDK, each with an inventory
in `inventories/`) are host-owned. With `--native-policy` the configuration names those composition
tools; without it, a graph with native code is refused.

```sh
rava native plan --manifest rava.toml --toolchain selection.json --native-policy trust/policy.json
rava native qualify --manifest rava.toml --toolchain selection.json --native-policy trust/policy.json --output-root builds
```

`plan` shows each recipe's exact execution plan and digest, and each adapter's
derived Descriptor; with `--output DIR` it writes the descriptors and the
generated bindings crate an adapter implements. `qualify` records each
adapter's campaign (its descriptor, closure, recipes, toolchain and harness) in
the trust root's `qualifications/`, writes the qualification inputs and runs
each build under `native-host-v1`: read-only staged inputs, a clean
environment with private HOME, Cargo home and temporary directory, tool shims
verified against their inventories, one process group per step with CPU, time,
memory, process, log and staging limits, and TERM, grace, KILL and reaping.
Outputs are validated (paths, sizes, arm64 objects and archives) and published
with a build record under the output root, never into an ordinary cache.

An adapter (Design 111) is a Rust crate behind a `value-v1` declaration. Each
operation reserves a private bridge binding, `_rava_adapter_<key>`, in the
declaration's owner module, and a Rava wrapper there calls it with an ordinary
labelled call. The compiler derives the Descriptor from the wrapper's types.
The adapter crate depends on `rava-adapter-sdk` 1 and its generated
`rava-adapter-bindings-<key>` crate and implements `AdapterOperations`. One
composition build compiles every adapter with the runtime from the SDK source
closure (`native-tools.json` names it) and produces a composed runtime archive
and `rava-reference-runner`. `qualify` builds the qualification composition,
runs the package's `@test` functions on both engines (each must print `true`)
and writes an evidence record under `evidence/`.

```sh
rava native admit --manifest rava.toml --toolchain selection.json --native-policy trust/policy.json \
    --evidence builds --maintainer ravalang --reviewer ravalang
rava lock --manifest rava.toml --toolchain selection.json --native-policy trust/policy.json
rava run --manifest rava.toml --toolchain selection.json --native-policy trust/policy.json \
    --native-output-root native-cache
```

`admit` writes an Admission per declaration from the latest passing evidence
and a new policy revision that selects it. `--state suspended` or `retired` replaces
the selection. `rava lock --native-policy` records each declaration's admitted
selection; `check`, `build`, `run` and `reference` recheck it against the
current policy. The first build of an admitted adapter set builds its
composition and caches it under
`--native-output-root`; a native program links the composed archive, and the
reference engine forwards adapter calls to the composed runner. No adapter code
runs before a program's entry: a composed archive whose objects register
initializers is refused in qualification and admitted builds alike.

Both engines share one call boundary (Design 61 sections 4 and 5). Before
native entry a call reserves its argument copies and the operation's declared
output, scratch and foreign bytes against the runtime's logical heap; a nested
call adds its own reservation, and publication releases it. Values count once
each, as the SDK's `Value::nodes`, `depth` and `copied_bytes` count them. A
result is validated completely before publication, and an invalid one releases
whatever was built from it. A fault the call context latched (a refused
checkpoint or reservation, a callback fault) is the call's result even when the
adapter then returns success. Checkpoints poll the task's cancellation: a
cancelled task makes no call, a running call stops at its next checkpoint, and a
result returned after cancellation is not published. The composed runner sees
cancellation as the client last reported it, at the call and after each
callback.

## Diagnostic phases and routine regressions

A late, repeated or post-import domain declaration is rejected by the parser with `E_PARSE`. A missing or mismatched mapped domain reaches package validation and produces `E_MODULE_DOMAIN`. An import alias used as though it were re-exported, such as `M.B.answer`, produces `E_SCOPE`; import graph failures use `E_IMPORT`. Invalid ordinary binding names also produce `E_SCOPE` during binding validation.

The canonical expression grammar parses `Lib.hidden` as a nullary constructor followed by field projection. It has no bare qualified constant-value expression. That spelling therefore produces `E_SCOPE` for the unresolved constructor. A qualified call or function reference to a private constant uses value resolution and produces `E_PRIVATE`. Constants remain private under the canonical `let` grammar.

The package smoke gate executes forward and dependent closure constants, captures through generic and higher-order functions, nested closures and rules, cycles, privacy checks, shared imported type identities and module-local vocabulary. Explicit `Core` calls bypass local bindings. Source-map tests require the original file and revision identities, including layout and explanation origins. Input tests cover replacement files, symlinks and FIFOs before reading.

## Lock publication recovery

Lock writers use an OS advisory lock on `.rava.lock.guard` and uniquely named
publication files. The operating system releases ownership when a writer exits,
including abrupt termination. A later `rava lock` can proceed normally. Live
concurrent writers receive a conflict, and source/baseline changes are rechecked
before publication. Legacy `.rava.lock.pending` files and abandoned temporary
files are retained and do not reserve new-protocol ownership. Concurrent writers
must all use the current protocol; stop older compiler writers during an upgrade.

The guard is local coordination state. Keep `.rava.lock.guard` out of version
control and leave it in place while lock writers are active. The versioned
package artifact remains `rava.lock`.
