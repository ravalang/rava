# Design 61 — Adapter interface contract

**Status:** Part of [Design 61](../61-native-integration.md), implemented in Rava 0.0.2.
An amendment adds Core-owned paired finite Float64 conversion hooks exclusively
for an admitted database bridge, retaining the public SDK opaque-layout boundary.
Existing private runtime symbols remain unsupported to package authors. Native
builds need no authorization record; section 2 describes the admission chain that
remains.

## 1. Support matrix and domain extension boundary

| Facility | External `value-v1` | Paired domain extension |
| --- | --- | --- |
| Exact numbers, String, Bytes, transparent immutable aggregates | Supported through checked generated bindings. | Same conversion rules. |
| Monomorphic synchronous pure callback on calling thread | Supported, scoped to its call. | Same transition unless a later contract explicitly extends it. |
| Grant or opaque resource parameter/result | Rejected. | Exact host-registered nominal kind and lifecycle contract required. |
| Ambient filesystem/network/environment/clock access | Prohibited. | Host-mediated operation with explicit effect/grant and domain contract. |
| Native-created thread, retained callback, async completion | Rejected. | Requires Design 63 scheduling/settlement design; no extension admitted yet. |
| New source-visible resource kind | Rejected. | Compiler/host/core registration and domain agreement required. |
| General C symbol lookup, dynamic plugin, arbitrary pointer | Rejected. | Separate FFI/isolation/embedding design. |

A domain extension is part of a reviewed paired runtime configuration. An external
package cannot add an effect bit, opaque-kind role, resource transfer privilege or
host method by declaring one. Design 63/Design 64/the database design own the meaning and surface of domain
operations; this section and section 7 own the common integration protocol they
must satisfy. Existing built-in providers/streams/tasks retain their current
contract and do not automatically become SDK plugins.

## 2. Identity, descriptor and explicit admission

Canonical JSON follows Design 56: ASCII-sorted object keys, escaped non-ASCII,
no optional whitespace, decimal integer fields and one final LF. Digests are
SHA-256 lowercase hex. Reject duplicate keys, unknown fields/version, invalid
references and conflicting IDs. Arrays sort by stable ID except parameters,
fields, cases, callback arguments and explicitly ordered recipe steps.

Design 62 exclusively defines `PackageId`, `ReleaseId`, `PackageInstanceId`,
`ModuleId` and `NominalId`. `Owner` below is exactly its `ModuleId`: its owner kind
is published, local or standard, independent of root/dependency position. A
publisher transfer preserves package identity; native target/build choices never
create new Rava nominal types. A local override has a local instance and cannot
inherit a published instance's admission. Design 59's project presentation origin
does not change this semantic owner.

The package stores an authored `Declaration`, never its own resolved Descriptor.
The declaration uses relative owner/module references, operation signatures in
source notation, the SDK contract number, declared native inputs/recipe references
and prerequisite requirements. It contains neither its own ReleaseId/content hash
nor its own instance digest or a selected toolchain digest. The compiler resolves
these references after Design 62 has fixed the source graph, verifies them against
the wrapper source and derives the Descriptor below. Source-manifest and native
closure digests are computed over the declared immutable inputs by the builder.
Descriptor, admission and build inventories are derived records outside the source
payload; their digests never feed back into that payload's own content digest.
Different toolchain/target selections can derive distinct Descriptors from the same
source release while preserving its package instance under Design 62.

```text
Declaration = {
  schema: "rava.native.declaration", version: 1,
  adapter_key: String, profile: "value-v1" | "domain-v1", sdk_contract: 1,
  owner_module: String, operations: [AuthoredOperation],
  native_inputs: [AuthoredInput], prerequisites: [PrerequisiteRequirement],
  recipe_paths: [RelativePath], license_inventory_path: RelativePath
}
```

```text
AuthoredOperation = {
  key: String, bridge_binding: String,
  signature: {parameters: [{label: String, type: SourceType}], result: SourceType},
  effects: [String], grants: [AuthoredGrantUse],
  resource_uses: [AuthoredResourceUse], callback_policy: "none" | "scoped-pure",
  limits: Limits, contract_symbol: [String]
}
SourceType = String
AuthoredGrantUse = {parameter: Nat, nominal_kind: SourceType, host_operation: String}
AuthoredResourceUse = {parameter: Nat, nominal_kind: SourceType,
                      use: "borrow-for-call" | "consume", host_operation: String}
AuthoredInput = {
  key: String, kind: "rust-source" | "native-source" | "static-payload" | "data",
  location: {kind: "own", path: RelativePath}
          | {kind: "dependency", alias: String, path: RelativePath},
  dependency_keys: [String], target: String | null, license_record: String
}
PrerequisiteRequirement = {
  key: String, target: String, kind: "system-library" | "framework",
  linkage_name: String, abi: String, qualified_versions: [String],
  detection: "declared-system-image" | "version-symbol"
}
```

SourceType is parsed using the selected language's existing complete type grammar
in owner_module's checked import/type environment, without accepting declarations
or expressions. It must resolve to a closed type; aliases retain their resolved
identity. The compiler derives ClosedType, representations and the metadata digest
of contract_symbol (an ordered declaration path in that module) from checked source.
The contract digest covers the checked signature, authored operation sections and
source symbol identity only; it excludes export snapshot/configuration, selected
admission, native build identity and current availability, avoiding a metadata
identity cycle. The descriptor's module is owner_module. String contents retain an escape-aware map
to their original JSON source bytes; type errors anchor the offending original
substring/escape or the complete string when a narrower range is unavailable.
The descriptor parser uses the original declaration SourceSnapshot, never temporary
constructed-Rava offsets. Duplicate/unknown fields point into that same snapshot.

AuthoredInput digests come from the verified file bytes after dependency resolution;
input keys resolve dependency_keys within the selected adapter closure. RelativePath
is normalized, contained and no-follow under Design 62; archive extraction never
supplies a path outside that package. Target evidence supplies each prerequisite's
qualification digest, independently of the author's requirements. Recipe paths
refer to inert, declared build-plan data; they do not execute while resolving the
declaration. source_manifest hashes the sorted explicit input path/length/digest
inventory; the authored declaration itself is included in that inventory.

The owning package selects declarations through this optional manifest table,
distinct from the existing service-provider `[adapters]` table:

```toml
[native]
declarations = ["native/adapter.json"]
inputs = ["native/adapter.json", "native/Cargo.toml", "native/Cargo.lock",
          "native/src/lib.rs", "native/build-plan.json", "native/notices.json"]
```

Both arrays contain normalized contained relative paths; duplicates are rejected.
Every declaration file is included in inputs. Inputs include all package-owned
Rust/native sources, manifests/locks, static payloads/data, inert recipes and
license inventory referenced by declarations, with no globs/directory discovery.
Mapped Rava modules stay in `[modules]`. Hash the sorted path-deduplicated union
of native inputs and mapped modules for Design 62 local content; conflicting
physical aliases/case paths retain loader rejection. Published input lists must
match the authenticated payload manifest. An external dependency alias/path
reference must exist in that resolved child's explicit authenticated file list.
Undeclared Cargo/native/generated input fails the build plan; Design 65 cannot
expand source membership silently. Missing [native] means no external declarations.
This table bounds 256 declaration paths and 4,096 input paths, each <=4,096 UTF-8
bytes; package total source/payload limits remain applicable.

```text
Owner = ModuleId                         // exact Design 62 schema
ModuleKey = ModuleId
TypeKey = {kind: "declared", nominal: NominalId}
        | {kind: "core", catalog_digest: Digest, name: String}
ClosedType = {kind: "value", declaration: TypeKey, arguments: [ClosedType]}
           | {kind: "callback", parameters: [{label: String, type: ClosedType}],
              result: ClosedType, effects: []}
Descriptor = {
  schema: "rava.native.adapter", version: 1,
  owner: Owner, adapter_key: String, profile: "value-v1" | "domain-v1",
  sdk: {contract: 1, toolchain_digest: Digest, source_digest: Digest},
  source_manifest: Digest, rust_lock: Digest,
  operations: [Operation], native_inputs: [NativeInput],
  prerequisites: [Prerequisite], recipes: [Recipe],
  license_inventory: Digest
}
Operation = {
  key: String, module: String, bridge_binding: String,
  signature: Signature, representation: Digest,
  effects: [String], grants: [GrantUse], resource_uses: [ResourceUse],
  callback_policy: "none" | "scoped-pure",
  limits: Limits, contract_metadata: Digest
}
Signature = {
  parameters: [{label: String, type: ClosedType}], result: ClosedType
}
NativeInput = {
  key: String, kind: "rust-source" | "native-source" | "static-payload" | "data",
  digest: Digest, dependency_keys: [String],
  target: String | null, license_record: String
}
Prerequisite = {
  key: String, target: String, kind: "system-library" | "framework",
  linkage_name: String, abi: String, qualified_versions: [String],
  detection: "declared-system-image" | "version-symbol",
  qualification: Digest
}
Recipe = {
  target: String, engines: ["native", "reference"],
  rust_toolchain: Digest, native_toolchain: Digest,
  build_plan: Digest, output_contract: Digest
}
Limits = {
  input_bytes: Nat, output_bytes: Nat, scratch_bytes: Nat,
  foreign_bytes: Nat, value_nodes: Nat, value_depth: Nat,
  work_units: Nat, callback_calls: Nat, callback_depth: Nat,
  checkpoint_work_gap: Nat
}
```

Keys are nonempty UTF-8 Strings of at most 128 bytes, scoped to their containing
record. Native inputs form an acyclic graph and cover all transitive sources,
static payloads and data. No undeclared native build environment enters identity.
`Operation.module` equals its Owner domain. Core names come only from the paired
compiler catalog and their declared arity; spelling alone cannot assign a Core role. `Signature` has no unresolved type variables. `ClosedType` uses compiler nominal
keys and closed arguments, never display-text parsing. Primitive and aggregate
representations follow section 4. `representation` hashes that checked layout
closure; inaccessible private layouts are retained only in private build metadata.
The operation's public Design 59 export preserves visibility. `contract_metadata`
binds the operation's agreed twelve-section contract record and safe projector.

Each descriptor has at most 1,024 operations, 4,096 inputs and 256 prerequisites;
its canonical bytes fit 4 MiB. The selected closure has at most 256 descriptors
and 16 MiB of descriptor bytes. These are tooling admission ceilings, independent
of runtime value budgets. Domain owners may choose lower operation limits.
All Limits fields are finite and explicit; zero permits no corresponding work
or allocation, not an unspecified default. Callback-free operations use zero
callback counts/depth. Nonzero work requires a nonzero checkpoint gap no larger
than work_units. Value depth must be <=256; callback depth <=64. Existing lower
runtime frame, value, numeric, String and heap limits still apply.

```text
Admission = {
  schema: "rava.native.admission", version: 1,
  authority: String, policy_revision: String,
  descriptor_digest: Digest, owner: Owner,
  native_closure_digest: Digest, toolchain_digest: Digest,
  target: String, engines: ["native", "reference"],
  prerequisites_digest: Digest, evidence: [Digest],
  maintainer: String, reviewer: String,
  reviewed_at: Timestamp, next_review: Timestamp,
  state: "proposed" | "admitted" | "suspended" | "retired"
}
Policy = {
  schema: "rava.native.policy", version: 1,
  authority: String, revision: String,
  trusted_admissions: [{authority: String, digest: Digest}],
  launch: "frozen-build-snapshot"
}
```

Timestamps are UTC RFC3339 seconds. `next_review` is no later than 90 days after
review, and public publication may recheck sooner. Maintainer and reviewer name
accountable identities; one identity may hold both roles. An admission is immutable;
a renewed/suspended/retired observation is a new record selected by the host's
policy revision. Contradictory selected records for the same descriptor/target
are rejected. Latest timestamps do not resolve a conflict automatically.

The local first implementation receives an explicitly selected policy file.
Proposed CLI spelling is `--native-policy PATH` for check/build/run/reference when
external adapters are selected; a program argument cannot supply it. PATH's parent
is the selected trust root, pinned after the host's one deliberate canonicalization
of that directory, consistent with the host's root handling. The policy file
and `admissions/<digest>.json` are opened relative to that root with no-follow
component traversal. The directory, files and intermediate admission directory must
be owned by the effective user or root and must not be group/other writable; reject
symlinks, nonregular files, duplicate records and digest mismatches. Policy bytes
fit 1 MiB; each admission fits 1 MiB, with at most 256 selected records and 16 MiB
total. The host API can instead supply already verified owned bytes. The explicit
host selection is the trust decision; directory spelling alone does not confer it.
A package manifest/environment cannot select PATH or redirect its trust root.
Missing policy means native admission unavailable; no adapter build or
initialization runs. Existing bundled admission remains selected by the explicit
toolchain installation.

An authority string is an index into that host-owned selection, not a signature.
Verified signed records may later arrive through the same semantic interface
(Design 64 and a registry design); network authentication and key formats are not invented here. Only
exact locally selected records are trusted in v1. Policy checks happen before
native compilation and before executing `run`/`reference`. Admission freshness
uses the host clock; an unavailable trusted clock refuses new composition.

A shipped standalone executable records the policy/admission digests used at
build. Direct launch uses that frozen snapshot, which the application owner must
explicitly choose when building. It performs no network trust refresh. An existing
executable cannot discover later revocation by itself. A deployment requiring
current policy uses an external authorized launcher that compares its current
policy with the embedded build inventory before execution; such deployment is
separate from the frozen direct-launch mode. Build/run tools do not silently
replace that explicit deployment choice. Running tasks retain their selected host
controls. New builds/runs use the newly selected policy and reject suspended or
overdue admissions. Evidence displays its observation time.

### Qualification bootstrap

A native maintainer obtains evidence before ordinary admitted composition is
possible. `rava native qualify` runs one exact candidate's conformance campaign.
This is a separate host test action, not an admission state accepted by ordinary
check/build/run/reference. It records, create-only in the trust root:

```text
QualificationCampaign = {
  schema: "rava.native.qualification-campaign", version: 1,
  descriptor_digest: Digest, native_closure_digest: Digest,
  targets: [String], engines: ["native", "reference"],
  toolchain_digest: Digest, build_plan: Digest, harness_digest: Digest
}
```

The recipe's own limits fix process, time and storage bounds. The host that runs
the campaign accepts execution of this candidate as trusted native code. No
registry/dependency file can start the campaign. The harness composes both engines in private staging, uses a distinct
`rava_adapter_qualification_<digest>` guard and records results plus complete input
identity. Its products are marked qualification-only, excluded from normal cache,
release installation and ordinary admitted dispatcher selection. Candidate processes
remain subject to the host test process controls; this is not memory-corruption
containment inside their runtime.

The maintainer and reviewer assess the evidence; then the authority can issue an
admitted record for that exact descriptor/target/engine/input closure. Normal
composition still requires that record and rebuilds the ordinary guarded products;
it cannot promote a qualification binary by renaming it. Qualification identity
excludes the eventual admission digest to avoid a review-evidence hash cycle.
Production composition validates the same reviewed descriptor/native inputs and
runs its normal paired guard/conformance smoke before publication. A changed
candidate is a new campaign.

## 3. Compilation, dispatch and build products

An adapter package contains real `.rava` wrappers. A descriptor reserves a private
bridge binding in its owning module; wrappers call it using normal labelled-call
syntax. The compiler introduces that binding only from the checked descriptor and
admitted Owner. An ordinary same-spelled function remains ordinary source; a
collision inside the admitted module is rejected. Aliases, copied sources,
metadata annotations and re-exports cannot manufacture this binding or take its
function value. Generic wrappers can compose concrete bridge operations in Rava.

Resolution checks declaration visibility and the exact argument/result/effect
signature before lowering. The core operation is:

```text
AdapterCall {
  adapter: AdapterId, operation: OperationId,
  arguments: [Register], result_type: CoreType,
  origin: OriginalSourceSite
}
```

`AdapterId` is a table index into the verified descriptor/admission set;
`OperationId` indexes that descriptor. Neither is a raw symbol name or native
address. Core verification checks index ownership, exact concrete types, grants,
effects, supported representation and callback policy. A verified program carries
the table digest. Source checking reads these declarations without compiling or
loading native objects. Invalid/unadmitted bridges fail checking with a source
location and safe metadata context.

Sort selected descriptors by `(canonical Owner, adapter_key)` and operations by
key. `AdapterSetDigest` hashes toolchain identity, ordered descriptor/admission
and prerequisite digests, target, engine pair, recipe/build-plan and native input
closure. A generated static dispatcher routes each operation to its generated
Rust trait implementation. Emit `rava_adapter_set_<digest>()`; generated native
entry code calls that exact no-op symbol before module/host initialization. The
reference runner embeds and checks the same digest before evaluation. A wrong
`RAVA_RUNTIME_LIB` or reference runner fails before execution. This guard is
additional to Design 56's Standard bridge guard; it does not replace it.

The explicitly authorized builder receives all sources/locks/payloads by digest,
the selected Rust compiler/Cargo, native compiler/linker/sysroot and target triple.
It generates one composition crate with locked path dependencies on SDK and
adapters, static dispatcher, resource metadata and guards. It builds the runtime
static archive and the reference runner from that same composition. Rust edition,
SDK/dependency source versions and target ABI are part of the pinned build plan.
No independently compiled Rust `rlib` is accepted across this pairing boundary.
Native C/C++ libraries enter only through declared native shims and payloads.

Cargo build scripts, procedural macros, native compilation and code generators
are explicit host build actions with their own Design 65 grants. Their presence,
inputs and outputs belong to the build plan; they cannot execute during import or
metadata inspection. The builder uses a bounded private staging directory, an
explicit environment allowlist and offline dependency closure. No shell-string
interpolation is required. Design 65 implement recipe execution, cache selection
and packaging; these input/output constraints govern that implementation.

Successful output is a `PairedAdapterBuild` inventory containing AdapterSetDigest,
all input hashes, target/toolchain/prerequisite identities, runtime archive hash,
reference-runner hash, generated binding hash, notices and qualification digests.
Validate output inventory before publication. Failed compilation, conformance or
linking discards staging and preserves prior output. Static payload constructors
and ELF/Mach-O initialization hooks that perform work before Rava admission/entry
are prohibited; native initialization occurs only in the explicit call/domain
lifecycle. Qualification examines native inputs for that behavior.

A redistributable library is shipped as an exact static payload/source closure.
A target-provided prerequisite is identified by OS/system image and qualified ABI
or an explicit version-symbol probe; it is not fetched or replaced automatically.
Missing, unqualified or mismatched prerequisites produce an availability failure
before entry initialization. The build records the detection result. Installation
checks the declared platform matrix. Changes in system-provided bytes/ABI require
renewed target qualification according to the owning admission; immutable packaged
payloads are preferred when the prerequisite cannot be reliably identified.

## 4. Generated Rust binding and value representation

The SDK generates a bindings crate per descriptor containing trait
`AdapterOperations`, one associated function per concrete operation and its owned
Rust value types. Functions and matching modules are named `op_` plus the six-digit
zero-padded index in the operation table sorted by authored operation key bytes.
Each module exports source-stable aliases `Argument0`, `Argument1`, ... and `Output`
for its signature roles. Callback aliases carry the generated scoped lifetime.
Parameters/fields use ordered `arg_0`/`field_0` names; variant constructors use
`Case0`, `Case1`, ... in declaration order. The module also exports `types::Type0`,
`Type1`, ... for reachable owned aggregate types. Assign these numbers by first
encounter in a depth-first walk: parameters in signature order, then result;
record fields, variant cases and tuple elements in declaration order. On revisiting
a nominal type with the same closed arguments, reuse its number without unfolding
it again. Counts/indexes, not digest sort order, determine names. Every generated
name stays in its reserved module/namespace; authored names never enter Rust
identifier construction, so keyword and spelling collisions cannot occur.

Adapter source implements these role aliases and reachable field/case types; it
never needs its own instance, declaration or descriptor digest in source text.
Changing only Rust implementation bytes leaves all these names unchanged. Resolved
digests remain in private generated validation/dispatch metadata. A changed public
signature/order can require regenerating bindings and updating the adapter source,
as an ordinary reviewed contract change. Recursive aggregate edges use owned Box
indirection in generated Rust fields/payloads; this layout follows the same
source-stable traversal and does not expose managed-runtime pointers.

The function takes `&mut CallContext`, owned input records and scoped Callback
references, returning `Result<op_000000::Output, AdapterFault>` for operation zero.
An adapter crate exports `pub type Implementation = ...` implementing this trait;
no adapter instance or constructor is invoked. Associated functions implement the
operation directly. The bindings crate depends only on the pinned SDK. The adapter
depends on that bindings crate and SDK; the composition depends on all three plus
the runtime. The build plan fixes these injected generated dependency identities
without a package/source-hash cycle. The Rust trait is a source interface compiled
together, never a C-compatible vtable. Source maps/docs preserve Rava names/labels.

```rust
// Human-readable equivalent of one generated associated function.
trait AdapterOperations {
    fn op_000000(
        context: &mut CallContext,
        arg_0: op_000000::Argument0,
    ) -> Result<op_000000::Output, AdapterFault>;
}
```

`op_000000::Output` aliases a generated enum reflecting the declared Rava Outcome
and reason variants. Returning its imperfect case is a normal successful SDK return.
`AdapterFault` is one of `Budget { resource, maximum, observed }`, `Cancelled`,
`InvalidResult { check }`, or `Implementation { check }`. Resource/check are SDK
registered identifiers, not arbitrary native text. Platform error strings stay
private; typed domain mappings and Design 55 projectors control disclosure.

| Rava boundary value | Generated owned representation and checks |
| --- | --- |
| Unit / Bool | `()` / `bool`; validate tag when entering from native ABI. |
| Int | SDK `Integer`: sign plus canonical little-endian u32 magnitude limbs; zero has positive sign and no limbs, no high zero limb; enforce runtime bit limit. |
| Nat / Index / Position | Integer magnitude with no negative sign; Position additionally requires >=1. Keep distinct checked nominal wrappers. |
| Number | SDK `Rational { numerator: Integer, denominator: Natural }`; denominator positive, gcd normalized, zero denominator rejected as malformed result. |
| String | Owned UTF-8 bytes validated once, exact scalar sequence, no normalization/NUL termination; enforce existing String byte limit. |
| Bytes | Owned arbitrary byte sequence, no text decoding. |
| List | Ordered owned vector of generated element values; finite depth/node budgets. |
| Tuple | Generated ordered Rust tuple with the compiler-checked arity and closed element types; validate arity/each element without reordering. Core Tuple argument order is part of ClosedType. |
| Set / Dictionary | Rejected by v1: wrappers can select an explicit List representation and preserve equality/duplicate policies. No SDK hash/equality substitute. |
| Record | Generated named struct in declaration field order with owning nominal type identity. |
| Variant / Option / Outcome | Generated closed enum in declaration case order; exact payload type for each case. |
| Text / Json / FiniteDecimal / Float64 / Validated / host opaque kinds | No raw layout in v1. Use explicitly exported owning operations to convert to a supported representation; conversion must retain the domain's typed failure/precision rules. |
| Function | Only a top-level scoped Callback parameter with supported concrete input/result types and empty effects. Functions nested in data/results are rejected. |

SDK Integer/Rational wrapper constructors validate canonical form; accessors expose
immutable limbs/sign or copied values. Checked helpers construct them from signed
machine integers or limb vectors. The adapter must perform range checks before
converting to machine widths; truncation/wrapping, decimal-to-binary conversion
and foreign lengths interpreted as negative are prohibited implicit conversions.
UTF-8 validation precedes String publication. Invalid result metadata is a fault,
not a replacement character or invented absent value.

Transparent aggregates must have a finite acyclic value graph. Recursive nominal
types are supported within depth/node limits. Private records/variants may cross
only a bridge owned by their declaring module; generated private bindings are
visible to that exact adapter implementation. Foreign-module private types stay
opaque and are rejected as layout-bearing bridge inputs/results. Public callers
may still pass opaque values through ordinary Rava functions.
The bridge cannot create Validated or another owner's private authority by copying
its fields. Representation and nominal identity are independently checked.

The runtime traverses/copies supported values before entering native code and
validates the complete returned graph before publishing. Logical occurrences
count even if source nodes share storage; copying may flatten sharing. Empty
strings/bytes/lists and nullary variants remain valid data. No managed handle,
address, allocator identity or generation token escapes in these values.

## 5. Call state, budgets and synchronous callbacks

A value call follows `checked → reserved → copied → running → validating →
published → settled`. On ordinary Outcome failure it follows the same states.
On budget/cancellation/representation/implementation fault it follows
`running-or-earlier → faulted → settled`, releasing all call-local resources.
Publication occurs once and only after validation. Input values survive failed
construction. A fault during settlement retains the original failure and records
the settlement fault; it cannot become success.

The runtime reserves each operation's declared output + scratch + foreign bytes
and charged copies against its existing remaining logical heap allowance before
native entry. Input-copy charging uses actual admitted bytes. Callback retained
values count in the same reservation; nested adapter calls acquire additional
reservations without releasing the parent. Native libraries using their own
allocator require a reviewed input-derived peak bound no larger than foreign_bytes
and allocator-failure mapping; libraries whose growth cannot be bounded are not
admitted to this in-process profile. This accounting is a checked logical envelope,
not a process allocator sandbox. All growth uses fallible reservation where the
native library supports it; abort-on-OOM libraries require a separately reviewed
fault profile and are unavailable in value-v1.

`CallContext` exposes only SDK-managed allocation/reservation, `checkpoint(units)`,
`remaining_work()` and scoped callback invocation. It exposes no Host, runtime
handle table, arbitrary raw pointer, environment or filesystem API. Work units are
a declared operation-specific measure (for example decoded bytes plus produced
nodes); the contract fixes that measure and its worst-case growth. Each checkpoint
debits work_units and the existing runtime execution-step allowance when enabled,
and polls task cancellation. Native loops/shims must reach checkpoints within
the admitted gap. A noninterruptible segment must have finite input and a declared
worst-case work bound inside that gap; unbounded blocking is rejected. Checkpoints
do not establish a hard wall-clock deadline or protection against malicious code.

An SDK callback has signature `Callback<Input, Output>` with invocation
`invoke(&mut CallContext, owned_input) -> Result<owned_output, AdapterFault>`.
It is neither Clone nor Send/Sync and its constructor is private. It carries a
call generation and owning thread/runtime identity. It cannot be stored beyond
its lifetime or passed to a foreign worker. Even unsafe native code is required
to obey these rules; this is part of its trusted admission.

Before invocation the bridge:

1. validates call/thread/generation, remaining call/depth budget and cancellation;
2. publishes checked callback input into a bounded fresh managed frame;
3. pins the closure/captures and releases the runtime's mutable `STATE` borrow;
4. invokes the checked Rava closure through the generated owner-thread trampoline;
5. captures its value or execution fault at the original callback source site;
6. reacquires the runtime, validates/copies the result and leaves the callback frame;
7. restores the adapter call frame and decrements callback depth.

Native input buffers are owned copies, so no borrowed managed slice survives step
3. A callback may invoke another admitted operation; nested reservations and depth
limits apply. Captures containing Cells, exclusive resources or host grants are
rejected transitively by value-v1's compiler/core check. Other immutable captured
values remain runtime-owned and invisible to the adapter. Normal local mutable
bookkeeping in native implementation does not confer a Rava State effect.

Rava callback faults are terminal for this call: the context latches them, every
later SDK action returns that fault, and a returned native success is discarded.
The callback cannot be retried after a fault. Pure typed Outcome failure remains
an ordinary callback return and the operation's agreed algorithm decides how to
use it. The first execution fault owns the primary source site; cleanup evidence
is secondary. A missing callback, wrong signature/effects or reentry bypassing the
trampoline fails before any callback body executes.

## 6. Foreign faults and cancellation

Rust adapter panics are caught by the generated Rust invocation boundary and
reported as implementation execution faults after unwinding call-local guards.
The runtime is discarded after that fault; no application continuation uses
potentially poisoned native state. A foreign C function must not longjmp through
Rust/Rava frames. C++ exceptions must be caught inside a C++ shim and mapped to a
declared typed reason or implementation fault before returning. Rust unwinding
must not cross a non-unwinding foreign ABI. Signal handlers cannot recover a
memory-corrupted runtime into a Rava Outcome.

Segfault, abort, stack corruption and allocator abort remain process faults.
The SDK does not catch them as successful cleanup. In-process trust admits this
boundary explicitly. Unsupported external code requires a separately designed
worker/OS isolation contract; neither package verification nor callback wrapping
provides that containment.

Cancellation is observed before entry, at checkpoints and before publication.
A pure operation that completes while cancellation is pending discards its result,
settles scratch and reports cancellation. Existing task semantics join and settle
children before returning. Native code cannot detach work or report settlement
while work still holds a buffer. If defective native code never reaches a checkpoint,
this profile cannot forcibly reclaim its thread; qualification and trusted code
review enforce the promised bounded work. The limitation is visible in admission.

## 7. Shared domain-host extension protocol

A future domain supplies a `HostExtension` registered by the paired compiler/core/
host/runtime, with the following required tables. It uses the same descriptor,
source bindings, admission, conversion checks and call identity as value-v1.

```text
HostExtension = {
  id: String, version: Nat, language_profile: String,
  grant_kinds: [GrantKind], resource_kinds: [ResourceKind],
  host_operations: [HostOperation], evidence_schema: Digest
}
GrantKind = { nominal_type: TypeKey, host_kind: String, revocation: "each-use" }
ResourceKind = {
  nominal_type: TypeKey, owner: ModuleKey,
  affinity: "task-local-exclusive" | "immutable-shareable",
  close_operation: String,
  release_on: ["explicit-close", "scope-exit", "fault", "cancel"],
  transfer: "reject" | "checked-immutable-share"
}
HostOperation = {
  id: String, signature: Signature, effects: [String],
  grant_uses: [GrantUse], resource_uses: [ResourceUse],
  commit_evidence: TypeKey | null, settlement_evidence: TypeKey,
  cancellation_contract: Digest
}
GrantUse = {parameter: Nat, nominal_kind: TypeKey, host_operation: String}
ResourceUse = {parameter: Nat, nominal_kind: TypeKey,
              use: "borrow-for-call" | "consume", host_operation: String}
```

These are finite compiler-owned tables hashed into the paired build. Effect names
must exist in the selected language profile. A new effect requires the coordinated
profile/version change already required by Design 54. A domain must specify every
operation's signature, limits, commitment states and typed reasons before its
extension may be registered; a hash pointing to an absent contract fails admission.
Registration extends the owning language catalogs and verifier explicitly.

The generated host trait gives each operation a scoped `HostCall`, validated
GrantRef/ResourceRef arguments and its declared value inputs. Constructors are
private. Only host operations enumerated for that adapter are callable; no generic
OS handle lookup or raw Host escape is supplied. GrantRef binds host identity,
kind, slot, generation and revocation state. Validation occurs at acquisition and
every use, including each asynchronous continuation if a later Design 63 extension
supports one. An adapter cannot mint or retain a grant beyond its declared scope.
Credentials and selected roots remain host-owned; native libraries receive only
bounded borrowed/copy data and scoped handles required for that exact operation.

ResourceRef binds host identity, resource kind, slot, generation, owner task and
state. Native pointers live only in the host's private resource table. Shared
lifecycle states are `opening`, `open`, `in-use`, `settling`, `closed`, `faulted`.
Acquisition publishes a token only after complete success; partial acquisition
rolls back before returning its domain failure. Borrow-for-call temporarily enters
in-use; consume invalidates the caller's source/core ownership and moves to
settling or another domain-specified owned result. Generation changes on release;
stale tokens cannot access a reused slot.

The generated driver must implement `close`, `cancel`, and `release` hooks for its
registered resource kind. `close` performs the explicit domain close contract and
returns typed settlement evidence; `cancel` requests the declared interruption;
`release` is an idempotent host-only finalizer that frees native storage exactly
once after work has stopped. The host serializes these hooks for the resource.
No free occurs while an operation/callback still holds it. Native close errors
are translated into domain evidence; finalizer defects are execution faults.
`faulted` retains the owning table entry until settlement attempts and evidence
are complete. It never masquerades as a successfully closed resource.

A normal Rava exit still requires the existing explicit affine consumption/close.
`scope-exit` cleanup is a host finalization trigger after legal consumption, or on
fault/cancellation unwinding; it cannot make an otherwise-invalid dropped Stream
program legal. A driver finalizer is never an implicit successful source `close`.

Task-local-exclusive resources and records/closures containing them retain source
and core affinity checks and cannot cross task boundaries. Immutable-shareable
resources require a separately qualified share hook that retains the same grant
origin/revocation and accounts retained bytes; a thread-safe foreign pointer alone
is insufficient. No extension may transfer Cells. Parent and child settlement
remain under the existing TaskScope owner. Asynchronous buffers, callbacks and
backpressure need Design 63's explicit protocol before an extension can choose them.

Commitment belongs to the domain: file persistence retains existing receipts and
NoWrite/PartialWrite/CommitUnknown meanings; database transaction commitment is
the database design's decision. A hook that cannot determine commitment returns the domain's
unknown state, never a retry-safe failure by default. Pending cancellation cannot
erase a completed receipt. This protocol provides the attachment points without
inventing a second universal resource/Outcome type visible to Rava programs.

## 8. Metadata, maintenance and acceptance boundary

Design 59 records checked source declarations, signatures, original byte spans
and availability. Native identity/support evidence is separately joined by export
and operation identity; it cannot relabel a package as Standard. A failed bridge
reports the Rava wrapper/call or callback site, domain reason and registered safe
facts under Design 55. Native symbol names, pointers, payloads and arbitrary error
strings remain private unless a specific disclosure contract authorizes them.

The native maintainer owns input inventory, prerequisite drift, upstream advisories
and correction releases. Changed native inputs, semantics, budgets, privileges,
SDK or targets require reviewed admission for those changes. The authority records
review evidence and supports suspension/retirement. Registry acceptance remains
independent. The acceptance matrix is mandatory before any external adapter is
advertised as usable. None of these records substitutes for a license choice or an operational support
appointment.
