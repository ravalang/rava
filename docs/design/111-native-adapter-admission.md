# Design 111 — Native adapter admission

## Status

Implemented in Rava 0.0.2 on macOS arm64. It implements
[Design 61](61-native-integration.md) on top of [Design 110](110-authorized-native-builds.md) and
leaves Design 61's database amendment inactive. Native builds need no authorization record:
`rava native qualify` records its own campaign, and an admitted build uses only admissions the host
policy selects, whose digests must equal the code being built.

## The problem

With Design 110 a host can build native code, but no Rava program can call it. Design 61 fixes the rest.
A package's authored declaration is checked against its Rava wrapper and becomes a Descriptor.
Generated Rust bindings implement the declared operations. One composition build produces a runtime
archive and a reference runner that carry the same adapter table. Core verifies every
`AdapterCall`. Only an admitted record, selected by the host policy, lets ordinary `check`, `build`,
`run` and `reference` use an adapter.

Left open were which profile, version and targets to register, and whether to activate
external adapters at all. Domain extensions, the protocol that I/O and security build on, need the
same registration hooks.

## Decisions

1. **Activate one external profile, `value-v1` with SDK contract 1, on macOS arm64.** Both engines,
   native and reference, are required. `aarch64-apple-darwin` is the only target; every other target reports unavailability before
   entry. An external package
   that declares `domain-v1` is refused until a domain registers its host extension; [Design 112](112-e04-resources-security-generators.md) registers the first ones.

2. **The compiler derives Descriptors.** `rava check` of a package with `[native]` parses each
   declaration's source types in its owner module, derives the Descriptor (Design 61 section 2) and
   reserves the private bridge bindings in that module. Wrappers call them with ordinary labelled
   calls; nothing else can reach them. The contract digest excludes export snapshot, admission,
   build identity and availability. Derivation runs no native code.

3. **The SDK is a crate, and its sources ship with the release.** A new crate, `rava-adapter-sdk`,
   holds the owned value types, budgets, callback frame and fault boundary that generated bindings
   use. The binding generator follows Design 61 section 4's names exactly. Design 61 accepts no
   separately compiled Rust library across the pairing boundary, so the composition build compiles
   the runtime from source. The release therefore carries `share/rava/sdk/`: the SDK, `rava-runtime`,
   `rava-reference` and their vendored dependency closure, identified by `Toolchain.native_sdk`.
   Measured for this target: about 157 external crates, 14.6 MB compressed.

4. **One composition build produces both engines.** The host generates the composition crate (SDK,
   runtime, reference runner, adapters, static dispatcher, guards) as a host-generated recipe and
   builds it through Design 110's builder: in qualification mode for a campaign, in admitted mode
   for ordinary programs. Its plan depends on the adapter set, configuration and toolchain, not on
   the program's own Rava source, so one composition serves every program that uses that set. It produces a composed `librava_runtime.a` and a separate
   `rava-reference-runner` executable, both carrying `rava_adapter_set_<digest>`. A program that
   selects adapters links the composed archive, and `rava reference` runs it with the composed
   runner. A program without adapters keeps today's products and paths unchanged. The first
   composition of an adapter set compiles the runtime closure: a single-job release build of `rava-runtime` and `rava-reference` from source took 4 min 17 s, 212 CPU seconds, about
   490 MiB of peak memory and 500 MB of build output on this Mac. Later builds reuse the ordinary
   cache entry, keyed as Design 65 section 6 says, after rechecking the current policy.

5. **Calls are verified in core and checked at the boundary.** `AdapterCall` (Design 61 section 3)
   enters core with checks of index ownership, exact types, effects (empty for `value-v1`) and
   callback policy. At runtime a result is validated before it is published. Malformed results,
   panics, budget exhaustion and ownership violations are execution faults that poison the call;
   declared failures stay typed `Outcome` reasons. Callbacks follow Design 61 section 5;
   foreign-thread, retained and asynchronous callbacks are rejected.

6. **Registration hooks for domain extensions.** Design 61 section 7's `HostExtension` tables
   (grant kinds, resource kinds, host operations) are registered by the paired compiler, core, host
   and runtime from the toolchain's own catalog. A test-only extension exercises the protocol
   (acceptance rows N19–N22). Real extensions arrive with their domains: I/O and Work, and Security
   (Design 112).

7. **Admission is local and explicit.** The trust root from Design 110 holds Design 61 `Policy` and
   `Admission` records. `rava native qualify` is the full qualification campaign: it records each adapter's
   `QualificationCampaign`, composes both engines with the distinct
   `rava_adapter_qualification_<digest>` guard, runs the adapter's conformance suite and records the
   results with complete input identity. `rava native admit` writes an `Admission` from that
   evidence. It records a maintainer and a reviewer, one identity may hold both, and sets
   `next_review` at most 90 days ahead. Ordinary commands accept only an `admitted` record that matches descriptor,
   closure, toolchain, target, engines and prerequisites.

8. **Admission roles.** An admission names its maintainer and reviewer as accountable identities;
   the project's admissions name `ravalang` in both. No separate approval record is kept.

9. **Specification text.** The R066 clarification of Design 61 goes into
   `docs/spec/v0.1/SPECIFICATION.md` with the activation of adapters.

10. **The database Float64 conversion hooks stay inactive.** They activate with the database
    bridge.

## The shape

Records are Design 61's: `Declaration`, `Descriptor`, `Admission`, `Policy`,
`QualificationCampaign`, `PairedAdapterBuild`. New pieces:

```text
crates/rava-adapter-sdk                 SDK source contract 1
share/rava/sdk/                         SDK, runtime and reference sources, vendored closure
rava native admit --native-policy FILE --evidence DIR --maintainer NAME --reviewer NAME
                  [--state admitted|suspended|retired]
fixtures/native/value-witness/          the conformance witness package
```

The witness package declares `value-v1` operations over exact numbers, String, Bytes, a record, a
variant and a list; one scoped-pure callback; one declared typed failure; and, in its test build
only, operations that return a malformed result, panic and exhaust their budget. It is the adapter
every qualification run and every engine-parity test uses.

## Implementation notes

What implementation settled that the decisions above left open, and one amendment:

- **Amendment to decision 4: the reference engine stays in `rava`, and the composed runner
  serves adapter calls.** Running the whole program in a separate executable needs a byte format
  for the complete verified program: functions, data layouts, concept and ownership tables and
  their sources. None exists, every core type would need one, and every later core change would
  have to keep two encodings paired. The adapter boundary already copies arguments into owned SDK
  values and validates owned results before publication, so that boundary is where the process
  boundary goes. `rava reference` starts the composition's `rava-reference-runner`, sends the
  expected AdapterSetDigest (any other digest stops the run before evaluation) and forwards each
  adapter call, and each scoped callback in the other direction, over a private pipe protocol.
  The native engine is unchanged: the composed archive runs adapters in process. Consequences: the
  runner needs only the SDK, the adapters and generated code, so `share/rava/sdk/` carries the
  SDK and `rava-runtime`'s closure and not `rava-reference`; an adapter that crashes ends the
  runner, and the reference engine reports an execution fault of that call (process faults are
  never Outcomes, Design 61 section 6); each reference adapter call pays one pipe round trip.
- **The guard installs the dispatcher.** `rava_adapter_set_<digest>()` registers the composed
  static dispatcher with the runtime before module initialization; it runs no adapter code.
  Qualification products export `rava_adapter_qualification_<digest>()` instead.
- **Generated-code ABI.** A native adapter call is `rava_adapter_begin(adapter, operation,
  count)`, one `rava_adapter_argument(value, kind)` per argument and `rava_adapter_end(kind)`,
  which returns the published result. A callback argument is
  `rava_adapter_callback(closure, kind, site, result)` followed by one
  `rava_adapter_callback_parameter(kind)` per parameter. The program's entry registers one
  generated function, `rava_adapter_trampoline(site, closure)`, with `rava_adapter_callbacks`;
  the runtime calls it to run a callback, and it reads each argument with
  `rava_callback_argument(index)`. That registration is the only pointer crossing the ABI; values
  cross as runtime handles. `rava_adapter_end` runs in three phases: copy the arguments while the
  runtime is borrowed, call the adapter without the borrow (callbacks re-enter the runtime), then
  validate and publish the result.

Added while completing the qualification campaign:

- **Bridge bindings.** Operation `key` of a declaration owned by module M reserves the private
  binding `_rava_adapter_<key>` in M, with `-` spelled `_`. It is attested by its span, as Standard
  intrinsics are, and only a labelled call in M reaches it; a function reference, alias,
  re-export, copied wrapper or same-spelled function elsewhere does not. `value-v1` represents
  Unit, Bool, Int, Nat, Number, String, Bytes, Index, Position, List and Pair, and records and
  variants (Option and Outcome among them) that the owner module declares or that another module
  exports without making them opaque. Set, Dictionary, Group, Text, Json, FiniteDecimal, Float64
  and validated types are refused at derivation, as is another module's private or opaque type.
  Callback parameters must be scoped-pure functions.
- **Generated bindings crate.** Each adapter gets `rava-adapter-bindings-<key>` (version 1.0.0;
  `key` matches `[a-z][a-z0-9-]{0,63}`). Its declared types are numbered across the crate as
  `types::TypeN`, in the order a depth-first walk of the operations first meets them; record
  fields are `field_N` and variant cases `CaseN`. The SDK crate is `rava-adapter-sdk` 1.0.0 (SDK
  contract 1). An adapter's `Cargo.toml` depends on `rava-adapter-sdk = "1"` and its bindings crate
  `"1"`, which the composition patches to the shipped sources; any other dependency must be an
  exact version from the SDK's vendored closure, because composition never downloads.
- **Pure-Rust adapters need no recipe.** A declaration may list no recipes; the composition build
  compiles the adapter crate itself. Recipes still build in a qualification campaign, but no
  composition links their outputs in this cut, so admission selection refuses a declaration with
  a recipe for the target. Declarations with prerequisites are refused.
- **Campaign shape.** `rava native qualify` records one QualificationCampaign per declaration.
  Its `build_plan` is the digest of the sorted recipe plan digests (of an empty list for a
  pure-Rust adapter). The composition's basis is the AdapterSetDigest. The AdapterSetDigest preimage, schema `rava.native.adapter-set`, holds the toolchain,
  SDK, target, engines, the qualification flag and, per adapter, the Descriptor, basis,
  prerequisites, build plans and native closure.
- **The composition is a generated Cargo workspace.** Members: `set` (the static dispatcher),
  `runtime` (the `rava-composed-runtime` static archive with the guard), `runner`
  (`rava-reference-runner`) and one bindings crate per adapter, with `[patch.crates-io]` entries
  for the SDK and bindings crates. The host resolves its lock offline against the SDK's vendored
  index before planning. The plan has one Cargo step; the SDK closure is staged as a verified tree
  input at `inputs/dependency/sdk`. Cargo steps are given `ar` as well as `cc` and `rustc`, because
  `ring`'s build script runs it.
- **SDK closure contents.** `tools/native_host/make_sdk.py` copies the workspace manifests and
  lock, `stdlib/`, every compiler identity input and Standard bridge identity input, the local
  crates `rava-runtime` and `rava-adapter-sdk` build from, and their vendored registry closure.
  Files are taken as they are on disk, tracked or untracked but not ignored, so a test of
  uncommitted work composes that work.
- **Conformance suite.** The adapter package's `@test` functions are its conformance suite. `rava
  native qualify` compiles each as an ordinary entry, binds it to the qualification composition and
  runs it on both engines; each must print `true` on both, and the report lists every result.
  Native conformance executables link the composed archive with the host's verified `cc`, under
  `<output root>/conformance/<build record digest>/`.

Settled before implementing admission and ordinary use. Design 61 section 2 and
Design 65 sections 3, 4 and 6 fix the records; these are the choices they leave open:

- **Evidence.** `rava native qualify` always writes a create-only `rava.native.qualification-
  evidence` version 1 record at `<output root>/evidence/<digest>.json`: `adapter_set`,
  `qualification_inputs`, the sorted QualificationCampaign digests, `adapters` (owner,
  descriptor, native closure and prerequisites digest, sorted by owner and descriptor), the sorted
  BuildRecord digests of the recipe builds and the composition, `conformance` (test, reference
  output, native output, in export order), `passed`, `target`, `toolchain_digest`, `engines` and
  `recorded_at`. It names no admission, so review evidence never depends on the admitted record
  (N25).
- **`rava native admit`** takes `--manifest`, `--toolchain`, `--configuration` as the other native
  commands do, plus `--evidence DIR` (a qualification output root), `--maintainer`, `--reviewer` and
  `--state admitted|suspended|retired` (default `admitted`). For
  `admitted` it uses the latest passing evidence record in `DIR/evidence/` whose adapters, toolchain
  and target equal the package as derived now; suspended and retired records need no evidence. It
  refuses a missing maintainer or reviewer. For each declaration it writes an Admission
  (`reviewed_at` now, `next_review` 90 days later) to `admissions/<digest>.json`. It then replaces `policy.json` with revision
  `admitted-<unix seconds>`, which the new admissions name: the selection drops rows whose record
  has the same descriptor and target and adds the new rows, so two selected records never
  contradict each other. Suspending or retiring is the same act with another state.
- **Ordinary commands.** `rava lock`, `check`, `build`, `run` and `reference` accept
  `--native-policy FILE` for a graph that declares native code; its trust root supplies the
  composition tools, as for `rava native`. `build`, `run` and `reference` also take
  `--native-output-root DIR`, the admitted composition's output root. Without `--native-policy` a native graph is refused as before.
- **Selection.** Each declaration needs exactly one policy-selected Admission with its derived
  descriptor and the configuration's target. That record must be `admitted`, satisfy
  `reviewed_at <= now < next_review`, name the policy's authority, and bind the owner, native
  closure, toolchain (the configuration digest), both engines and the prerequisites digest.
  Anything else refuses with `native_not_authorized` before native code runs (N03).
- **Lock entries.** `rava lock --native-policy` writes one `NativeSelection` per declaration:
  `recipe` is the declaration's build plan digest (the digest of its sorted recipe digests, as in
  its QualificationCampaign), `executable_plan` is the admitted composition's plan digest, and
  `admission`, `closure` and `prerequisites` are the selected record's. It adds one `native`
  TrustObservation per admission. One entry per declaration, not per recipe, because a pure-Rust
  adapter has no recipe and every adapter is compiled by the one composition plan; the
  owner/descriptor sort key stays unique. The qualification inputs record's native entries follow
  the same rule, with the qualification composition's plan. `build`, `run` and `reference` need
  that lock, since admitted builds take `inputs.kind: locked`. They recheck the current policy and
  refuse, asking for a lock refresh, when it selects other admissions than the lock records.
- **Admitted composition and cache.** `build`, `run` and `reference` build the admitted
  composition, whose basis is the admitted AdapterSetDigest, on first use, with BuildInputs `{kind: locked, digest: <lock digest>}`, and index the
  result at `<native output root>/cache/<key>.json`. The key is the digest of the lock's native
  selections, the composition plan digest, the build-record version, mode, engines and tool
  inventory digests. This
  supersedes, for composition outputs only, Design 65 section 6's key, which hashes the whole lock
  digest: the composition does not depend on the program's sources, and keyed by the lock digest
  every source edit would rebuild it, against decision 4. The BuildRecord still names the lock it
  was first built for. A hit re-verifies the BuildRecord and output bytes and rechecks the current
  policy (Design 65 section 6).
  Qualification products sit under other output roots, carry the other guard and are never
  selected (N25).
- **Linking and running.** A configured native build of a program with adapters links the composed
  archive in place of the catalog runtime: the bound plan replaces only the runtime slot, and the
  catalog runtime inventory is still observed with the other native inputs. The archive is opened
  without following links, and its length and SHA-256 are checked against the BuildRecord before
  and after linking. The reference
  engine checks the runner the same way before starting it. A program without adapters keeps the
  catalog runtime.

Settled before implementing decision 6, the registration hooks. Design 112 makes
the first extensions bundled domains (`rava.io/v1`, `rava.work/v1`, Security), compiled into the
paired toolchain, so this cut provides what they register into and proves it with a test-only
extension:

- **Registry.** `rava-core` defines Design 61 section 7's tables (`HostExtension`, `GrantKind`,
  `ResourceKind`, `HostOperation`, `GrantUse`, `ResourceUse`) and one compiled-in list,
  `registered()`. It holds nothing until the I/O, Work and Security domains add theirs. Tests exercise the
  protocol with `rava.test/v1`, a constant they pass explicitly and that no build registers. (A
  first version enabled it through a Cargo feature that only tests requested; Cargo unifies
  dev-dependency features into every `cargo test` build of the workspace, so test and ordinary
  builds compiled the compiler stack differently, and the qualification gate saw its `rava` binary
  change during a stage.) The registry's source is a compiler identity input, so the tables are
  part of the paired build's identity.
- **Registration checks (N19).** A registry is refused when an id, kind or operation repeats; when
  an effect is not in the selected language profile; when an operation uses a grant or resource
  kind that its extension does not define; when a resource kind's close operation is not an
  operation of the same extension that consumes it; when `release_on` is empty; when
  `checked-immutable-share` is declared for a task-local-exclusive kind; or when a cancellation
  contract digest names no contract the extension carries. Built-in grants and resources keep
  their existing tables and checks.
- **Declarations.** External `domain-v1` declarations stay refused: no registered domain accepts
  external adapters in this cut. A `value-v1` operation that lists an effect, grant or resource use
  is refused before code runs, naming the unknown role.
- **Host resource protocol (N20-N22).** `rava-host` keeps extension resources in a private table.
  A token names host, kind, slot and generation and carries no pointer. Acquisition publishes a
  token only after the driver opened completely; a failed open rolls back. A borrow is checked for
  host, kind, generation, owning task, state and grant revocation; consume invalidates the token.
  `close`, `cancel` and the host-only `release` run serialized per resource, and `release` runs
  exactly once, after work stops; the generation then advances, so stale tokens fail. A close
  failure keeps its typed commitment evidence and leaves the resource `faulted`, never `closed`. A
  task that ends normally while owning a task-local-exclusive resource is reported as a leak, and
  the resource is still released. Sharing requires an immutable-shareable kind with an approved
  share hook; a shared resource keeps its grant's revocation and its charged bytes.
- **Test extension.** `rava.test/v1` defines one grant kind and one task-local-exclusive resource
  kind whose driver can be told to fail opening, closing or cancelling. Rust tests drive the
  table through every N20-N22 case. The Rava surface (Standard modules, generated host traits)
  arrives with the real domains (Design 112).

Settled while proving Design 61's acceptance matrix:

- **One call boundary.** Both engines prepare and publish through the same runtime functions.
  Values count as the SDK counts them (`Value::nodes`, `depth`, `copied_bytes`); Nat, Index and
  Position are one Int value each. Before native entry a call reserves its argument copies and the
  operation's declared output, scratch and foreign bytes against the logical heap; nested calls
  add their own reservation. Callback arguments are charged as ordinary values inside that
  reservation, so the bound is conservative. A result that fails validation releases what was
  built from it. A fault latched in the call context is the call's result even when the adapter
  then returns success.
- **Amendment: checkpoints debit only the operation's work units.** Design 61 section 5 also
  debits "the existing runtime execution-step allowance when enabled". The two engines count
  different steps (the native runtime's execution steps, the reference engine's core
  instructions), and the composed runner would need a pipe round trip per checkpoint to debit
  either. Each call's work is already bounded by its admitted `work_units`, so a program's adapter
  work stays bounded by its call count times that allowance. Checkpoints therefore debit
  `work_units` and poll cancellation only.
- **Cancellation.** A call polls its task's cancellation token: no call starts in a cancelled task,
  a running call stops at its next checkpoint, and a result returned after cancellation is not
  published. The composed runner sees cancellation as the client reported it, at the call and after
  each callback; a runner call without callbacks finishes within its work allowance and its result
  is then discarded.
- **Amendment: captures are inert rather than checked.** Design 61 section 5 rejects callback
  captures that contain Cells, exclusive resources or host grants. Function types carry no capture
  information, and wrappers pass function-typed parameters through, so the compiler cannot see a
  callback's captures at the bridge; a runtime walk of every closure graph on every call would be
  the only check. It is not needed in value-v1: core already refuses an affine owner in any
  reusable closure, a callback is pure (`requires []`) and so cannot read a Cell or use a grant,
  and neither has a value-v1 representation, so neither reaches the adapter or returns from the
  callback.
- **No native code before entry (N16).** A composed runtime archive whose objects register
  initializers (`__mod_init_func` or `__init_offsets` sections) is refused after the composition
  build, in qualification and admitted mode alike.
- **A lock refresh restores native inputs.** Refreshing `rava.lock` restores the previous lock's
  request from the input store and validates that lock against it. The request recorded only module
  files, so every refresh of a lock with native inputs failed. Now each request node with native
  inputs lists them in a `native` array after `manifest`: `declaration`, `digest`, `length` and
  `path`, sorted by path. A node without native inputs keeps its earlier record, so existing
  requests and their digests are unchanged. The lock retains each declaration's JSON as an input
  object, as it retains module sources, and restoring attaches declarations with their bytes and
  other native inputs as identities only. The restored rows must match the manifest's
  `[native].inputs` and `declarations`. Validation of the previous lock accepts the native
  selections it recorded: they were checked when it was published, the restored package has no
  directory to derive them from, and the refreshed lock takes its selections from the host policy
  and is checked against the package as it is now.

## Deliberately not in this cut

- Linux arm64.
- A policy-aware launcher for executables already built (Design 61 N05). After a suspension,
  `lock`, `check`, `build`, `run` and `reference` refuse; an executable built earlier is a frozen
  static program and keeps running. The observation dates live in `rava.lock`.
- Foreign exceptions and `longjmp` (N15): no C or C++ code links into a composition in this cut,
  so the only foreign unwinding is a Rust panic, which the SDK boundary contains.
- An adapter page in the documentation tools (the documentation half of N23). `rava native plan`
  reports each operation's labels and representation, and `rava.lock` and the admission records
  carry availability and evidence.
- Official publication rules for adapters (the publication half of N24), which wait for a
  registry.
- Linking C recipe outputs into a composition, and declarations with prerequisites: an adapter is
  pure Rust over the SDK closure in this cut.
- External `domain-v1` adapters, until a domain registers its host extension.
- The database hooks.
- Dynamic plugins, general C calls, embedding, foreign-thread callbacks: separate designs.
- Signed admissions and registry transport.
- Byte-identical reproducibility records: possible once two admitted compositions exist.

## Consequences

| File | Change |
| --- | --- |
| `crates/rava-adapter-sdk` (new) | SDK contract 1 |
| `crates/rava-compiler` | Descriptor derivation, private bridge bindings, binding generator |
| `crates/rava-core` | `AdapterCall`, verifier checks, adapter table digest, extension registration |
| `crates/rava-runtime`, `crates/rava-reference` | Dispatcher entry, guard, call state, callback transition, fault boundary; the reference engine's pipe client for the composed runner |
| `crates/rava-codegen` | Guard call before entry initialization; linking the composed archive |
| `crates/rava-host/src/native_build/` | Composition recipe, qualification campaign, Policy and Admission validation |
| `crates/rava-cli` | `rava native admit`; `reference` dispatch to the composed runner |
| Release producer | Ship `share/rava/sdk/` and record `native_sdk` |
| `docs/spec/v0.1/SPECIFICATION.md` | R066 text from Design 61 |
| `docs/guides/MODULES.md` | Describe adapters |

## Tests

Every row of Design 61's acceptance matrix (N01–N25) runs against the witness on macOS arm64 with
both engines. In addition:

- An external `domain-v1` declaration is refused; another target reports unavailability before
  entry; an adapter with only one engine is refused (1).
- The Descriptor digest does not change with export snapshot, admission or build identity; a
  same-spelled ordinary function, an alias, a re-export or a copied wrapper cannot reach the bridge
  binding; malformed declarations point at their original JSON bytes (2).
- The witness's generated names match Design 61 section 4; the release's SDK inventory matches
  `native_sdk` (3).
- Both engines give identical results and failures for the witness; a wrong archive or runner fails
  before execution; a program without adapters links today's runtime as before (4).
- Forged results, wrong types, oversized values, panics and budget exhaustion become execution
  faults; declared failures stay typed; nested calls keep the parent's reservations (5).
- The test-only extension passes N19–N22; an external package requesting a new effect, grant kind or
  resource role is refused before code runs (6).
- A changed input, toolchain, target or engine set cannot reuse an admission; suspended, retired and
  overdue admissions refuse new builds; a qualification product cannot be promoted by renaming; a
  cache hit rechecks the current policy (7).
- One identity as maintainer and reviewer is admitted; a missing one is refused (8).
