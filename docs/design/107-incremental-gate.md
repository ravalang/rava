# Design 107 — Incremental gate

## Status

Implemented in `tools/gate.py`. The aim is an efficient, robust and safe test battery that
never repeats a run whose exact inputs already passed.

Measured on macOS arm64, six jobs: a run that ran every stage took 11 minutes at a load average near
10 and 58 minutes near 150; the same commit again took 31 seconds (all 200 Rust test executables
and 105 stages reused); a docs change plus a one-line tool change took 30 seconds. Every run
reported the same counts: 3,561 Rust tests, 1 doc test, 197 native, 37 package and 54 smoke
checks.

## The problem

`cargo xtask verify`, driven by `tools/qualify_stdlib.py`, is one indivisible
run bound to the whole 4,066-file source manifest. Any changed byte discards
every earlier result. On 3 October one compiler fix and one gate-setting change
cost four full gates of 40–70 minutes each. The passed gate at six jobs took
56 minutes: Rust tests, Python tests and the standard-library check 35 minutes,
the E02 check 10, the native smoke 4, and five further product checks about 1
each. A result must stay bound to the exact files it depends on. It must not be
bound to files it never reads.

## Decisions

1. **The gate is a set of named stages.** The stages are today's `xtask verify`
   steps, split as in the table under *The shape*. Each stage runs the same
   program it runs today. Rust test execution is split per test executable
   (decision 5).
2. **A result is never recomputed for the same key.** Each stage has a key: the
   SHA-256 of its stage name, its program, its key environment (decision 4) and
   its inputs (decision 3). A stage whose key has a stored passed result is
   reused and does not run, on any branch, worktree or commit.
3. **Inputs are every tracked file, minus explicit exclusions.** A stage
   lists the files it does *not* read, never the files it does. Its inputs are
   all other tracked files, with built executables standing in for source where
   decision 5 or 6 says so. This is the safe direction: a forgotten exclusion
   costs a rerun, a forgotten input could cost a stale pass. The starting
   exclusions are below the table.
4. **The key environment is an explicit list.** It contains the `rustc -vV`
   output, the clang and Python versions, the tree-sitter binary's SHA-256,
   `SDKROOT`, `RAVA_CLANG`, the Cargo profile settings, and, for Rust test
   stages only, `RUST_TEST_THREADS`. It excludes `CARGO_BUILD_JOBS`, `TMPDIR`,
   paths of output folders and anything time- or process-dependent. Build
   parallelism does not change what a test checks; a random temporary path would
   make every key unique.
5. **Rust tests are keyed per test executable, on its bytes.** The gate builds
   every test executable with `cargo test --workspace --all-targets --no-run
   --message-format=json`; Cargo already rebuilds only what changed. It then
   runs each executable whose key has no stored pass. The key covers the
   executable's SHA-256 and the non-Rust inputs of decision 3. A change to one
   test file reruns one executable; a compiler change reruns exactly the
   executables that contain compiler code. Executables run with
   `--no-fail-fast` semantics, so every passing executable stores its result
   even when another fails.
6. **Stages that use the built product are keyed on the product's bytes.** The
   standard-library, E02, native-smoke, native-source-smoke, property, schedule,
   package, M05 and complete-program stages key on the SHA-256 of the `rava`
   executable, `librava_runtime.a` and `rava-stdlib-payload` they run, plus
   their own script, the `tools/` modules it imports and their data inputs. A
   change that leaves those executables byte-identical, such as a test-only
   change, reuses them.
7. **Native qualification follows the same rule.** The release build is keyed
   on its source inputs. The native profiles key on the release archive's
   SHA-256, the helper's SHA-256, the plan, the Xcode and SDK identity, the tool
   hashes, the macOS build version and the dyld shared-cache UUID that native
   capture records. Publication, readback and the public CLI campaign key on the
   digests of the packs and catalog they consume. An OS update therefore reruns
   native capture; a docs change does not.
8. **Always run:** `cargo build`, `cargo fmt --check`, `cargo clippy` and the
   source-manifest check. Cargo already skips unchanged crates and replays
   their warnings, so these take seconds when little changed and stay exact.
9. **Independent stages run concurrently**, at most six at a time, sharing the
   machine with the six-thread Rust test runs. Ordering is kept only where one
   stage consumes another's output.
10. **A stored result carries its own evidence.** The store holds, for each
    passed key, the result record and the stage's complete log, written
    create-only. A stored result is reused only if its log is present and its
    hash matches. Logs no longer depend on run folders that may be compressed or
    deleted later.
11. **A guard check protects the exclusions.** Before stages run, the gate
    scans the code each stage executes (`crates/**/*.rs`, build scripts,
    `xtask/`, the stage's Python modules) for string literals naming an excluded
    path. Any hit fails the gate with the stage and the file, and the exclusion
    must be narrowed before the run continues.
12. **Absence and doubt mean run.** No store entry, an unreadable entry, a
    missing or changed log, a key computed from an unreadable input, or a stage
    with no definition all mean the stage runs. Nothing is ever treated as passed
    without a stored passed result for the exact key.
13. **Records say what ran and what was reused.** `run.json` gains a `stages`
    list with `name`, `key`, `status` (`ran` or `reused`) and, for reused
    stages, the commit, store path and log SHA-256 of the run that produced the
    result. Completion records may rely on reused results.
14. **`--full` ignores the store and is never required.** It reruns every stage
    and still stores results. It exists for diagnosis and for anyone who wants
    one fresh run before a public release.

## The shape

Store: `~/Dev/rava-gate-store`, outside every target folder,
so `cargo clean` and cache retirement never touch it. `RAVA_GATE_STORE`
overrides the location, and `qualify_stdlib.py` passes it through with
`RAVA_CLANG` and `RAVA_TREE_SITTER`. One entry per passed key:

```text
rava-gate-store/<stage>/<key>/result.json
rava-gate-store/<stage>/<key>/log.txt
```

```json
{"schema":"rava.gate-stage-result","version":1,"stage":"rust-test:rava_compiler-lib",
 "key":"<sha256>","commit":"<40 hex>","status":"passed",
 "counts":{"passed":1132,"failed":0,"ignored":0},
 "log":{"file":"log.txt","sha256":"<sha256>","bytes":123456},
 "inputs":{"files":4031,"excluded":35,"executables":{"<name>":"<sha256>"}},
 "finished_at":"<ISO 8601>"}
```

A concurrent writer that finds the entry already present keeps the existing
entry and records its own result as reused.

| Stage | Key inputs besides the key environment |
| --- | --- |
| `build`, `fmt`, `clippy`, `source` | always run |
| `rust-test:<executable>` | executable bytes + non-Rust tracked files minus exclusions |
| `rust-doc:<crate>` | all tracked files minus exclusions |
| `launch-capture` | `launch_capture` example bytes + non-Rust inputs |
| `python-unit:<module>` | `tools/**` + product executables + non-Rust inputs |
| `registry`, `diagnostics-check`, `spec-check` | all tracked files minus exclusions |
| `export-check` | every tracked file, notes and markdown included ([Design 128](128-published-citation-gate.md)) |
| `editor` | all tracked files minus exclusions (it builds `editors/zed-rava` itself) |
| product stages of decision 6 | product executables + script + imported `tools/` modules + non-Rust inputs |
| native, publication, readback, public CLI | as decision 7 |

Starting exclusions, for every stage: `**/*.md` outside `docs/spec/**` and
`examples/**`, and every file under `docs/` outside `docs/spec/`, which are notes no
stage reads unless its code names them. Fixtures and gate inputs live outside
`docs/` (`fixtures/`, `tools/`). The guard of decision 11 checks the exclusions on
every run.

`tools/gate.py` runs the stages. `xtask verify` keeps working unchanged for
anyone who wants the old single run, and `qualify_stdlib.py` calls `tools/gate.py`.

## Expected time

- Nothing changed: build, fmt, clippy and source checks only, about 1–2 minutes.
- Docs or notes only: the same.
- A test-only or `tools/` change: the affected executables or Python modules, a few minutes.
- A compiler change: rebuild, the test executables that contain compiler code
  (about 1,500 of 3,562 tests), and every product stage. The product stages run
  concurrently, so this is bounded by the E02 check, about 10–15 minutes at
  today's load. Parallelising inside E02 and the native smoke is the next lever,
  in a later cut.

## Implementation notes

Implementation settled these points; they refine the decisions above.

- **Rust tests (5)** run through `cargo test --workspace --all-targets --no-fail-fast` with
  `tools/gate_runner.py` set as Cargo's target runner. Cargo keeps its normal build, environment and
  working directory; the runner keys each executable and either replays the stored stdout and stderr
  of an identical pass or runs it. Replayed logs keep the gate log identical in shape, so existing
  log binders still read every test line.
- **Rust data inputs (3)** leave out `crates/**/*.rs` and `xtask/**/*.rs`, which the executable bytes
  already capture, and `tools/`, `editors/` and the documentation. Rust tests read some `.rs`
  files at runtime (for example `tests/support/mail_host.rs`), so every `.rs` path a Rust string
  literal names stays an input.
- **Rust data inputs are per package.** Each package's digest uses the literals in its own code and
  its workspace dependencies' code, so xtask, which names the gate scripts, does not make every
  crate depend on `tools/`. A literal naming a file or folder inside an excluded root keeps only
  that file or folder; a bare folder word such as `"tools"` counts as a path only on a line that
  builds a workspace path (`root`, `CARGO_MANIFEST_DIR`, `../`, `Path::new`, `PathBuf::from`),
  because elsewhere it is an enum value, a JSON key or a staging folder name.
- **Fixed-name dynamic imports** (`__import__('json')`, `import_module('x')`) resolve like imports;
  only a computed module name makes a Python stage depend on every Python file.
- **Product stages run after the Cargo chain**, two at a time. Run beside the six-thread Rust tests
  on a loaded machine, E02's per-process deadlines expired.
- **`rava_host`'s library tests run single-threaded.** They fork children with `pre_exec` while
  other tests hold flock locks; a child holds those locks until exec, so lock-publication tests
  race when threads run side by side. The runner lists this executable and keys its thread count.
- **The guard (11) narrows instead of failing.** An excluded path that a stage's code names stays an
  input for that stage, and `gate-stages.json` lists the exclusions kept. A missed reference is the
  residual risk; `--full` remains the cross-check.
- **Doc tests** are one keyed stage over all inputs. Running them per crate would build dependencies
  with different feature sets.
- **The editor check always runs.** Qualification hashes the WASI artifact it builds, and it takes
  about a minute.
- **Product stages** keys include the workspace path, because their reports and process logs name it; results therefore
  carry over between runs in one worktree, not between worktrees.
- **Every key includes the OS version** (`sw_vers`), not only the native ones.
- **Native steps (7)** are reused in place, not copied. Native evidence names the folder it was
  produced in, so `tools/gate_native.py` records, per key, the step's output folder and the SHA-256
  of its receipt; a later step with the same key returns that folder if the receipt is unchanged.
  The native key covers the source inputs, the key environment, the plan's tool hashes, the SDK
  settings, the clang resource files and the header of the macOS shared cache. Publication, readback
  and the public CLI campaign use the same helper with the digests they consume.
  `execution_platform.py` is unchanged.
- **Python unit tests** run one module per stage, concurrently. A module's key covers every input
  except Python files outside its import closure; a module that imports dynamically keeps them all.

## Deliberately not in this cut

- Splitting the work inside one stage (E02's 156 commands, the native smoke's 197
  cases) across processes. That changes those programs; it is the next cut.
- Selecting individual test functions inside an executable.
- A store shared with other machines or GitHub runners.
- The Linux container path, which keeps its full run until it is redesigned.
- Pruning old store entries. The store grows by one small result and one log per
  new key; pruning can follow when it matters.

## Consequences

| File | Change |
| --- | --- |
| `tools/gate.py` (new) | Stage definitions, exclusions, key computation, guard, store, concurrent scheduler, `--full` |
| `tools/qualify_stdlib.py` | Call `tools/gate.py`; pass `RAVA_GATE_STORE`; write `stages` into `run.json` |
| `tools/gate_native.py` (new) | Key native, publication, readback and CLI steps and reuse a finished step's folder in place (decision 7) |
| `tools/test_gate.py` (new) | Tests below |
| `docs/guides/MODULES.md` | Describe stages, the store, reuse and `--full` |

## Tests

- Unchanged tree: the second run reuses every keyed stage and runs only the always-run steps (2, 8).
- A changed `docs/discussions` file or design note text reruns nothing (3).
- A changed fixture under `docs/design/**/fixtures` reruns the executables and stages that read it (3).
- A changed test file reruns only its own executable (5).
- A compiler change reruns exactly the executables whose bytes changed and all product stages (5, 6).
- A test-only change that leaves `rava` byte-identical reuses the product stages (6).
- Changing `CARGO_BUILD_JOBS` or `TMPDIR` changes no key; changing `RUST_TEST_THREADS` changes only Rust test keys (4).
- A failed executable stores nothing and reruns; the passing ones are stored (5, 12).
- A stored result whose log is missing or altered is rerun (10, 12).
- A stage file that names an excluded path fails the guard (11).
- A different macOS build or dyld cache UUID reruns native capture (7).
- Two concurrent writers of one key leave one entry (shape).
- `run.json` lists `ran` and `reused` stages with their sources (13).
- `--full` runs everything and stores results (14).

## Data dependency refinement — 25 October 2026

The approved per-package dependency guard now also excludes `site/`, top-level
`examples/` and top-level `fixtures/` from Rust test data unless the package or its
workspace dependencies name them. A named file stays an input; a named directory
keeps its complete subtree; a dynamic name under a known root keeps that whole
root. Compiled Rust and embedded data remain bound by executable bytes. Specification
files, package-local non-Rust inputs and standard-library inputs retain their
existing conservative scope. Product and source-publication stages keep their inputs.

The run saves a per-package receipt with the dependency closure, data digest, file
count and paths restored by the guard. Mutation checks cover unrelated site assets,
changed fixtures, directory scans and interpolated paths. The existing exact
executable/environment checks, verified stored logs and run-on-missing behavior
remain in force. The first run under a changed input policy produces new keys;
subsequent unrelated fixture, example and site edits reuse the unaffected passes.
