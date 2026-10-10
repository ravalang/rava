# Design 65 contract

**Status:** Part of [Design 65](../65-reproducible-and-conditional-builds.md). Native builds need no authorization record: an admitted build uses only admissions
the host policy selects, whose digests must equal the code being built, and a
qualification build runs its recorded campaign (Design 61).
`rava fetch`, `rava vendor` and `rava update` below are planned. `Digest`, canonical JSON, PackageId/Instance/ModuleId/NominalId and
source visibility have their exact Design 62 definitions. Every schema below
rejects duplicate/unknown fields, unsupported versions and broken references.
Hash canonical bytes; do not include the resulting digest inside those bytes.

## 1. Configuration precedes selection

The selected configuration is immutable command input, captured once. Build,
check, explain, documentation and LSP use the same selected configuration; LSP
selection is an explicit workspace setting naming the same manifest row. A
manifest without `[build]` keeps its existing behavior. A manifest with `[build]`
requires `--configuration NAME` (or the explicit LSP equivalent); there is no
first-row, platform-detected or environment-selected default.

```toml
[build]
schema = 1
features = ["compact"]

[[build.configurations]]
name = "mac-standard"
target = "aarch64-apple-darwin"
features = []
profile = "development"

[[build.configurations]]
name = "mac-compact"
target = "aarch64-apple-darwin"
features = ["compact"]
profile = "development"

[modules]
"Application" = "src/main.rava"
"Application.Layout" = "src/layout.rava"

[build.modules."Application.Layout"]
alternatives = [
  { configuration = "mac-standard", path = "src/layout.rava" },
  { configuration = "mac-compact", path = "src/layout_compact.rava" }
]
```

`build` has exactly schema, features, configurations and optional modules.
features/configurations are required, including an empty feature list. Names
match `[a-z][a-z0-9-]*`, 1–64 ASCII bytes. Features are unique and at most six;
configuration names are unique, at most 64 rows. Each row has exactly name,
target, features and profile. Its selected features form a sorted unique subset
of the declared list. At most one row has a given (target, features, profile)
tuple. Profiles are `development` or `release`; their exact compiler optimization,
debug and path-remapping settings come from the selected qualified toolchain
catalog, never arbitrary manifest flags. Unknown profile/target is an error.

Initially supported targets remain the qualified macOS arm64 and Linux arm64
targets, represented by `aarch64-apple-darwin` and
`aarch64-unknown-linux-gnu`. A row may be source-checked on either host when its
paired catalog is available. Executing/qualifying it needs its declared target
host. Cross compilation requires a separately qualified toolchain/sysroot row;
listing a target does not establish that support.

```text
Configuration = {
  schema: "rava.build-configuration", version: 1,
  root_configuration: String | null, root_features: [String],
  target: String, profile: "development" | "release",
  language_profile: String,
  toolchain: Toolchain, expected_standard_bundle_digest: Digest,
  engines: ["native", "reference"], host_build_profile: "native-host-v1"
}
Toolchain = {
  release_version: String, compiler: Digest, core_catalog: Digest,
  runtime: Digest, reference_runner: Digest, private_bridge: Digest,
  native_sdk: Digest | null, rust_toolchain: Digest | null,
  native_tools: [{ key: String, digest: Digest }],
  target_image: Digest, profile_settings: Digest
}
```

Sort native_tools by key; every digest names an expected immutable inventory
selected explicitly from the paired release/host catalog. Expected identity and
locally provisioned bytes are distinct. Pure Rava graphs need no Rust toolchain
or external SDK: both nullable fields are null. Native source composition needs
their explicit expected identities; absence is unsupported native context. The
ordinary paired runtime/reference identities remain required. Checking source
does not open Clang, Rust or unused tool payloads. A build opens/verifies only
the tools its selected plans invoke; an absent expected tool is inputs_missing.
Toolchain.runtime and reference_runner identify the original base release
artifacts, before any external adapter composition. They never name the future
composed products. Resulting paired runtime/reference artifacts receive separate
BuildRecord output digests after composition; those outputs cannot alter the
preselection Configuration or create a configuration/composition hash cycle.
`target_image` binds the OS/SDK/sysroot and supported dynamic-library/framework
prerequisites, ABI, versions and retained qualification. It is a host-supplied
identity, not an assertion made by a package. A tool path is separate local
bookkeeping; capture the executable and all declared tool data/libraries, not
only its version banner. Existing RAVA_CLANG/RAVA_RUNTIME_LIB selection may
locate tools, but when that tool is needed a present selection must match the
chosen inventory or fail.
There is no fallback on mismatch. Missing standard files remain lazy until an
actual selected graph requires Standard, following Design 56.

Configuration contains no package instances, resolved descriptor/admission,
build outputs, source locator, timestamp, secret or runtime grants. Its digest
is the preselection value supplied to Design 62 CandidateCompatibility. Root
feature names affect only root module selection. A dependency manifest used as
a library must have an empty feature list and empty row feature sets. Libraries
choose target/profile alternatives; a target/profile pair must select exactly
one row. Authors needing application features can provide a separate root
manifest over the same library sources. This avoids hidden feature unions and
keeps one package instance per Design 62 selection.

## 2. Source alternatives and complete checking

A build.modules key must name an existing `[modules]` domain. Its only field is
alternatives, a nonempty array with exactly one entry for every configuration
row; each entry has exactly configuration and path. No fallback/overlap/priority
rules exist. Paths obey current contained relative regular-file rules and are
original `.rava` inputs. The ordinary `[modules]` path must occur among its
alternatives. Domains without alternatives use their fixed file in every row.
Two different domains cannot select the same file. Every file must declare the
mapped domain. A shared file may be reused by multiple configurations of that
same domain. At most 256 distinct nonstandard source files and 16 MiB are
admitted across the entire selected package graph, including every alternative.

For build schema 1, extend Design 62's normalized manifest and explicit file
inventory with the complete validated build table and every alternative path.
That is an explicit addition to its earlier modules/native-only membership.
The original LocalSourceSnapshot also contains that union before resolution.
Selected rows never remove files from content identity. The package instance
algorithm and NominalId remain unchanged: one source bundle and one resolved
dependency binding define the owner; selected target/feature configuration is a
separate compilation identity. No generated output feeds this source digest.

Each package's explicit `[standard].modules` admission must cover imports in
every source alternative, including currently unselected alternatives. Design
62's metadata selection unions those declared admissions across the selected
package graph before fixing SemanticContext; it never derives Standard need from
only the active source row. Actual source checking verifies that every alternative
obeys that admission, and Design56 expands the same verified transitive closure.
A missing declaration is diagnosed rather than implicitly adding a module after
resolution. Standard payloads are unnecessary only when this whole checking
union is empty; an inactive branch cannot hide a required bundle or silently
obtain Standard ownership through a project-domain spelling.

Every alternative receives source/type/effect/ownership checking against the
same resolved dependency instances and their common checked interfaces. Parse
every alternative, then check packages dependency-first and modules in each
declared row's acyclic import order. A cycle in any row fails. This front-end
check uses the exact selected language profile/catalog, including all ten labels
only when that explicitly versioned profile supports them; it neither executes
native code nor asserts native availability on the row's target. Nominal
references in every alternative use the same resolved child instance identities.
An incompatible source requires an explicit dependency/lock correction, never
fallback to an older release.

An explicit `rava check --all-configurations` also calculates target/native
compatibility for every root row over the retained graph. A missing compatible
dependency row or target/tool inventory is reported per row as unsupported or
inputs_missing; it cannot relabel a row source-checked as target-qualified.
Ordinary check/build requires target compatibility only for the selected row,
and validates all-alternative interface evidence against every source digest.
Without that exact evidence it performs the source checks locally. This split
lets a target-independent Rava interface be checked without executing another
platform's native implementation, while preserving the full declared source
contract. No unselected branch is accepted as equivalent without checking it.
This operation does not resolve another package graph: every row retains the
selected lock's exact instances/pins. Each row derives an in-memory Configuration
from its explicit row and the host's expected inventory for that target, then
recomputes CandidateCompatibility for those exact selected releases. A mismatch
reports that row and requires a separate explicit lock operation/check-out for
a different selection. There is no cross-product of dependency features. Each
package's at most 64 source rows is checked once against child common interfaces;
therefore aggregate source checking is bounded by 64 times the total bounded
source graph, rather than 64 raised to the number of packages.

An implementation cannot generate the common interface by reading the selected
row alone. Compare canonical compiler-derived contracts for every alternative:
public declaration names/kinds, generics, parameter labels/order/types, return
types/effects, declaration visibility, exported field/case order and types,
aliases and narrative nouns/members, plus rule fingerprints and their checked
private dependencies. Every nominal type declared in the domain, including
private types, must retain its name/kind/layout across alternatives. Private
ordinary helper functions may vary. This deliberate same-owner rule avoids
configuration-dependent representations under one NominalId. Diagnostics show
both original declaration spans on mismatch. Function bodies/ordinary constant
values may implement different explicitly documented feature behavior.

All public native wrappers must resolve to the same source operation contract.
Target recipe/prerequisite selection can change native implementation, while
Design 61 still enforces that one contract in native and reference engines.
Public tooling exports carry the selected Configuration digest in the existing
Inputs.configuration_digest and original selected sources; other alternatives
are separate configuration snapshots. No synthetic source location replaces a
retained file. Rule/type/compiler caches include the complete configuration and
source/interface closure even though nominal owner identity excludes target.

### Resolver compatibility

Design 62 ResolveRequest/ResolvedGraph version 1 remains sufficient: dependencies
are unconditional and PackageId/version ordering, pins and search limits do not
change. CandidateCompatibility evaluates language/profile, declared target row,
empty dependency features, available paired toolchain/SDK/prerequisite metadata
and syntactically valid native recipes against Configuration. It does not run
tools, inspect undeclared files or grant admission. The actual source and native
admission checks occur after resolution. A candidate's invalid source never
triggers fallback to an older release. If future work adds conditional Rava
edges/library features, it must version the resolver request as required by 62.

## 3. Lock and input records

Use lock schema 3 when external/local dependency instances, build schema 1 or
external native recipes are selected. Retain v1 byte shape for existing local
scope and Design 56 v2 for its standard-only extension. Users may explicitly
migrate either to v3; a new reader never silently downgrades or discards origin.

```text
Lock = {
  schema: "rava.lock", version: 3,
  configuration: Configuration, configuration_digest: Digest,
  graph: ResolvedGraph,
  sources: [InputIndex], selected_modules: [SelectedModule],
  standard: StandardInputs | null,
  native: [NativeSelection], observations: [TrustObservation],
  interface_evidence: [InterfaceEvidence]
}
InputIndex = {
  instance: Digest, manifest_digest: Digest,
  files: [{path: String, length: Integer, digest: Digest}],
  generated: [{path: String, provenance_digest: Digest}]
}
SelectedModule = {module: ModuleId, path: String, source_digest: Digest}
StandardInputs = {bundle_digest: Digest, unicode_profile: String,
  private_bridge: Digest, modules: [{domain: String, path: String,
    source_digest: Digest, interface_digest: Digest, dependencies: [String]}]}
NativeSelection = {owner: ModuleId, descriptor: Digest,
  recipe: Digest, executable_plan: Digest, admission: Digest,
  closure: Digest, prerequisites: Digest}
TrustObservation = {kind: "source" | "native", authority: String,
  record_digest: Digest, observed_at: String, next_review: String | null}
InterfaceEvidence = {instance: Digest, all_sources_digest: Digest,
  configuration_family_digest: Digest, compiler_digest: Digest,
  common_interface_digest: Digest, checked_contexts: [Digest]}
```

ResolvedGraph/instances retain exact Design 62 schemas. Sort source/evidence
records by instance, modules by canonical ModuleId, files by path, generated by
path, native by canonical owner/descriptor, observations by kind/authority/digest.
All counts are nonnegative integers. Paths are canonical relative POSIX paths
with no empty, `.` or `..` components, NUL, absolute prefix or backslash; original
local dependency locators remain separate local bookkeeping and retain 62's
explicit sibling-root permission. Times use UTC RFC3339 seconds. The lock digest
is external SHA-256 of its full bytes; it is not a field in Lock.

`manifest_digest` is the normalized identity manifest digest of Design 62.
Original manifest bytes/digest and local locator/open-file identities remain in
revalidation bookkeeping, not persistent absolute lock paths. Published indexes
must exactly match the authenticated the registry design payload index; local indexes match the
explicit source/native/alternative union. Generated provenance is optional
evidence about an already indexed file; its digest is included in the build
record, never used to infer or bypass the file's actual byte identity. A lock
does not authorize network, native execution or application resources.

The graph's configuration digest must equal the Lock value. Recompute every
instance bottom-up from source indexes, normalized manifests and dependency
references, rather than trusting serialized digests. Verify source metadata and
payload indexes, tool inventory, Standard closure and native descriptors/plans.
Native admission freshness is checked against the currently selected host policy
before a new build/run, even when the lock retains an older observation. A
different admission record requires explicit lock refresh; a suspended/overdue
one refuses activation. Frozen direct executables retain Design 61's build-time
snapshot behavior. Interface evidence is usable only when every listed digest
matches; untrusted imported evidence triggers local checking instead.

## 4. Materialization, cache, vendor and offline operation

Input materialization copies verified immutable snapshots into a private staging
directory, then publishes a content-addressed object create-only. Pin directory
handles and use no-follow opens for every component below an explicitly selected
root. Refuse symlinks, hardlinks, devices, sockets, path aliases/case collisions,
executable source surprises and undeclared extracted files. Read each source
through a regular-file handle, verify bounded size/hash, then retain those exact
bytes. A changed pathname after open cannot replace the snapshot. Publication
revalidates local manifest/file identity and bytes; conflicts keep the old lock.

Input cache layout is `objects/sha256/<digest>` with digest-verified object bytes
and a separate canonical `indexes/<digest>.json`. Cache roots are explicit host
configuration or the toolchain's documented per-user data directory. Cache paths
and access time do not enter identities. Only the creating user owns a writable
cache root; reject unsafe ownership/write permissions. Every read verifies hash
and length; there is no mtime-only trust. Conflicting existing bytes are an
integrity error; quarantine uses a fresh private name and does not replace the
object under its claimed key. Cleanup only deletes unpinned objects, under the
cache's advisory writer guard, never an active build snapshot.

The required object closure includes each complete canonical normalized manifest
(the object named by InputIndex.manifest_digest), every indexed file, source
index, selected profile/tool inventory record, graph and verified trust record.
A digest alone cannot materialize an omitted manifest or recipe. Canonical
manifest objects can be parsed without regenerating TOML. Retain original local
TOML bytes in the source snapshot map; an authenticated published original
manifest supplied by the registry design is retained alongside its normalized object and must
normalize to that exact identity. If no original published TOML was supplied,
metadata diagnostics identify the verified record and field; they never invent
TOML line/column positions. Rava source files always retain their actual bytes.

`rava vendor` writes a create-only directory containing `vendor.json` plus the
exact selected public input objects/indexes and portable trust observations.
The vendor manifest is `{schema:"rava.vendor",version:1,lock_digest,objects:[{
digest,length,kind}]}`, sorted by digest; kind is source/index/tool-data/admission.
`source` includes indexed source/data bytes; `index` includes canonical manifests,
source indexes, graph/profile/inventory records and retained source observations;
`tool-data` includes redistributable required native input data; `admission`
contains portable native review records requiring independent host validation.
It excludes host tools, runtime credentials, local absolute paths and private
policy roots. Redistribution of private source is an explicit owner action.
Validation uses origin/trust records from the host; possession of vendor.json
cannot make an unknown authority trusted. A mirror is another location for the
same authenticated source/package/content identity. Mirror substitution, private
source credentials and transport/authentication are the registry design's verified-input boundary.

Offline is the default for check/build/run/reference, lock solving and vendor.
No DNS, HTTP, registry refresh, tool installation or native fetch occurs in those
operations. Required absent objects produce inputs_missing with safe package,
digest and command guidance. Cached metadata reports its observed_at. A locally
known blocked release is refused even when a stale vendor says available;
combining observations takes the latest host-verified source state under the registry design's
ordering, never filesystem modification time. A stale/missing trust policy
cannot be repaired by a package-supplied timestamp.

### Explicit command lifecycle

`rava fetch`, `rava vendor` and `rava update` are planned; the other commands exist.
Earlier commands retain their old scope.

| Command | Reads and mutations |
| --- | --- |
| `rava lock --manifest P --configuration N` | Uses locally supplied verified metadata/inputs, selects fresh only when no prior lock; otherwise retain pins, checks sources/interfaces and native admission, publishes matching v3. No native execution. |
| `rava update --manifest P --configuration N --package SOURCE/KEY` | Repeatable package selector supplies exact stable SourceId/PackageKey pairs; delegates only that set and its previous forward closure to Design 62; materialization/admission must exist before atomic lock replacement. No fetch. |
| `rava fetch --manifest P --configuration N [--package SOURCE/KEY]` | Explicit host network request through the registry design; refreshes verified metadata and payloads for the in-memory selected graph. With no package selectors it uses retain when a prior lock exists, otherwise fresh. Repeatable selectors require a previous lock and select update with exactly Design 62's explicit unlock set/previous forward closure. It never writes a lock or executes source/native code. Later lock/update repeats the same intent against retained inputs. |
| `rava vendor --manifest P --configuration N --output DIR` | Requires matching lock and verified local inputs; create-only portable vendor publication. Missing bytes require explicit fetch first. |
| `rava lock --manifest P --configuration N --migrate` | Reads supported v1/v2, verifies original scope, preserves exact existing source/Standard pins, then writes v3; external additions need their explicit verified metadata. Unknown schema refuses. |
| `rava build --manifest P --configuration N --locked -o FILE` | Requires exact v3 and materialized inputs; verifies current native policy, builds private outputs, publishes create-only executable. |
| `rava check --manifest P --configuration N --locked` | Same source/configuration checks; never runs native build hooks. |

New v3 scope requires a matching lock even without `--locked`; the flag remains
accepted and documents the requirement. A missing lock is a concrete request to
run lock, not an implicit fresh resolution. Root/local source edits invalidate
the whole-source lock exactly as current local locks do. Explicit lock retains
published pins while rechecking edited local snapshots. Selecting a different
configuration requires an explicit new lock; one manifest has one selected lock
in this version. Concurrent configurations use separate checkouts/worktrees.

LSP analysis preserves the existing unsaved-local-source workflow. An explicit
editor preview retains the selected lock's dependency/configuration graph while
replacing only editor-owned local Rava snapshots with their original overlay
bytes. Recompute local semantic/instance identities in memory and label that
analysis `local-preview`; keep diagnostic ranges tied to overlay versions. A
stale saved local source receives the same preview treatment. It cannot publish
a lock, trusted interface evidence, native build output or release; normal CLI
check/build still requires the exact saved lock contract. Changed dependency or
configuration manifests produce a need-to-refresh diagnostic while retaining
safe syntax/local analysis, never implicit package resolution. Published,
Standard and native-input overlays cannot acquire trusted ownership or native
admission. This preview status is local tooling state outside the portable59/62
export; export of a preview as locked build evidence is refused. Normal live
diagnostics therefore continue after each keystroke.

The package selector literal is the SourceId followed by `/` and PackageKey,
for example `source:11111111111111111111111111111111/package:22222222222222222222222222222222`.
The stable identity avoids ambiguous aliases or mutable display names. Diagnostics
also show readable names. A --configuration flag on a manifest without build
rows is rejected; its v3 configuration uses root_configuration=null and empty
features from explicit host target/profile selection.

To update a locked package whose new payload is absent, run fetch with the same
explicit --package selectors intended for update, then run update with those
selectors. Fetch downloads that candidate graph without changing prior pins on
disk. A subsequent update consumes the retained complete metadata/payloads and
atomically replaces the lock after validation. With no prior graph, fetch takes
fresh intent and rejects --package rather than pretending there is an update
scope. Ordinary retain-fetch remains useful for filling missing bytes of the
current lock without upgrading it. Source-state changes between the commands
are revalidated and can require another explicit fetch; they never permit silent
outside-scope updates.

Lock publication uses the existing OS advisory lock, unique sibling temporary,
fsync and atomic replacement. Recheck source snapshots and prior lock bytes
under that guard immediately before replace. A killed writer loses its advisory
ownership automatically; stale staging files carry no exclusion authority.
Failure before replacement leaves the old lock; failure after replacement but
before directory synchronization reports published=true and uncertain durability.
No command automatically retries a possibly published action.

## 5. Authored recipes and derived native execution

Design 61's `recipe_paths` point to these inert records; all files referenced as
own inputs are in `[native].inputs`. Dependency inputs identify a direct alias
and authenticated child path. Rust/Cargo transitive source inventories are
explicit native inputs or admitted immutable toolchain objects, not an online
resolver invocation. Recipe digest means SHA-256 of the authored canonical
recipe bytes. **That is the digest stored in Design 61 Recipe.build_plan.**
This clarifies that field: an expanded execution plan has its own later digest.

```text
Recipe = {
  schema: "rava.native.recipe", version: 1,
  key: String, target: String, engines: ["native","reference"],
  steps: [Step], outputs: [Output], limits: BuildLimits
}
Step = {
  key: String, after: [String], tool: String,
  arguments: [Argument], cwd: RelativePath,
  inputs: [InputRef], outputs: [RelativePath],
  environment: [{name: String, value: String}],
  cargo: CargoClosure | null
}
Argument = {literal: String} | {input: InputRef} | {output: RelativePath}
         | {tool: String} | {generated_bindings: "rust"}
InputRef = {own: RelativePath} | {dependency: Alias, path: RelativePath}
CargoClosure = {manifest: InputRef, lock: InputRef, vendor_index: InputRef,
  packages: [String], features: [String], default_features: Bool,
  selected_packages: [{name: String, version: String, source_digest: Digest,
    role: "target" | "build" | "proc-macro", features: [String]}]}
Output = {path: RelativePath, kind: "static-archive" | "object" | "data",
  max_bytes: Integer}
BuildLimits = {steps: Integer, processes: Integer, concurrent_processes: Integer,
  cpu_seconds: Integer, elapsed_seconds: Integer, memory_bytes: Integer,
  staging_bytes: Integer, log_bytes: Integer, output_bytes: Integer}
```

Arguments are ordered, passed directly without shell interpolation. The initial
registered tool kinds are `cargo`, `rustc`, `cc`, `cxx`, `ar` and `ranlib`, each
bound to an exact Toolchain executable/data inventory. Except cargo's host-owned
invocation below, argv is the exact trusted authored vector; its complete bytes
are reviewed through the recipe/plan digest. Literal strings are
public UTF-8 arguments without NUL, never expanded as a shell, response file,
environment or command substitution by Rava. The invoked tool may interpret
them; any such input (including a response file) must be declared and supplied
through a structured input reference. This trusted profile uses source/recipe
review to verify those tool semantics; it supplies no generic flag sandbox.
Uninventoried tool kinds require a later profile extension. cwd and output
paths are contained paths in private staging. Inputs are immutable copies in
read-only staging, and no source checkout path is supplied to a subprocess.
Each step's after list forms an acyclic graph and every intermediate input must
name one prior declared output; represent it as `{step: String, path: RelativePath}`
as an additional InputRef form. An own/dependency file cannot be overwritten.
Outputs have exactly one writer. Steps run in sorted-key dependency order in v1;
the process budget includes tool-created children.

```text
ExecutablePlan = {schema:"rava.native.execution-plan",version:1,
  recipe_digest:Digest, configuration_digest:Digest, owner:ModuleId,
  input_inventory_digest:Digest, generated_bindings_digest:Digest,
  tool_inventory_digest:Digest, steps:[ExpandedStep], limits:BuildLimits}
```

ExpandedStep contains the same key/after/tool/argv/cwd/environment fields, with
input references replaced by verified object digests and relative staging paths,
tool replaced by inventory key+digest, and generated bindings by their content
digest. It contains no Descriptor or Admission digest. Derive source instances,
checked bindings and recipe first; then plan; Descriptor references authored
recipe digest and known input/tool identities. Admission binds Descriptor and
the derived plan through retained evidence. Neither admission nor output hashes
feed back into package, recipe, binding or execution-plan identity. A
qualification campaign uses Design 61's descriptor/recipe references and this
exact plan, without needing the future admitted record.

A build matches its mode to its inputs before spawning anything: an admitted build
takes a lock's inputs and requires the current exact admitted Descriptor selected
by the `--native-policy` trust root; a qualification build takes its campaign's
inputs, retains distinct guards and output roots and cannot publish ordinary cache
entries. A package can request no broader authority. Recipe limits are the
execution ceilings, each within the build-limit maximum; the build runs at exactly
those ceilings without silently reducing them or producing a different plan.

`native-host-v1` is trusted code execution as the invoking OS account. Running it
grants that account's filesystem/network/process authority: clean environment/read-only inputs do not confine malicious scripts
or prevent direct system calls. Hosts requiring containment must refuse this
profile and use a separately qualified isolated worker profile. No portable
sandbox is claimed or silently approximated. Recipes are required to use only
declared input/tool/environment data; qualification reviews code and repeats
builds in clean workers. Violations revoke admission. A locked build records
these host prerequisites so its input claim can be assessed precisely.

No secrets, credentials, inherited environment, HOME, user Cargo config,
RUSTC_WRAPPER, compiler wrapper or ad hoc PATH enters recipe execution. Set a
private HOME/CARGO_HOME/TMPDIR, fixed locale/timezone and PATH containing only
inventoried tool shims. Environment names are unique; supplied values are public
build configuration. Host adapters define reserved names and reject overriding
them. Empty values are explicit. The host preflights Cargo configuration along
all ancestors of its private work directory and uses only generated inventoried
configuration; it rejects additional config rather than merges it. A native script
still has trusted host authority; source code can violate this
contract and must be reviewed accordingly.

For Cargo steps, the host owns invocation: pinned cargo/rustc, `--frozen --offline`,
explicit target/profile, private target dir and generated source replacement to
the exact vendor index. Cargo steps require arguments=[]; packages and features
are sorted unique exact Cargo selector strings (no glob, at most128 each),
default_features is explicit. The builder passes `cargo build --manifest-path
<staged manifest> --frozen --offline --target <target> --profile <dev-or-release>
--jobs 1 --message-format json`, appends each package via `--package`, joins
features for one `--features` argument, and adds `--no-default-features` when
false. Empty packages/features add no selector; the authored workspace defaults
then remain part of the declared source contract. Only the private environment
supplies target/Cargo-home directories. In the same build,
`cargo metadata --format-version 1 --frozen --offline --filter-platform <target>`
with that manifest/feature selection validates the declared selected closure;
metadata comparison covers the selected packages and their transitive roles,
using source digests, and occurs before compilation. Source checking/locking
validates the inert declaration; a later closure mismatch fails the build.
build dependencies and procedural macros use the host triple, target crates the
selected target. Cargo.lock plus vendor files retain the complete immutable
source universe, including target-specific dependencies; the derived selected
closure records actual roles/features/target. Missing checksum/source, unexpected
build.rs/proc macro/tool or attempted fetch fails. Build scripts and procedural
macros are executable trusted source of the build. Their
generated files remain declared bounded staging outputs; generated link-search,
link-lib and compiler configuration instructions are validated against the
recipe/prerequisite inventory before composition, and unexpected ones fail.
There is no package-level switch that bypasses this validation.

On macOS/Linux the owning builder creates a process group, applies supported
CPU/address-space/file-size limits, observes wall time and aggregate staging/log
size, and owns TERM → grace → KILL → wait/reap. Hard process/memory isolation is
not provided by this trusted profile; a host policy requiring those hard limits
must refuse it. processes/concurrent_processes are trusted declared ceilings,
observed by the worker supervisor where supported and checked in qualification.
Any observed budget breach fails the action and discards outputs. Close logs and
settle all owned children before returning. Escaped/detached processes violate
the profile and block qualification; a successful direct child alone is not
settlement evidence. Cancellation retains stage/exit evidence and never publishes
partial output. OS kill/reap failures remain explicit host failures.

Native output validation checks declared exact paths, regular/no-follow identity,
length, archive/object format, target/ABI, generated adapter guard and expected
symbol surface before linking. Unlisted output files in designated output trees
fail; temporary compiler internals stay in designated scratch trees, excluded
from publication. Both engine products reference the same Descriptor table and
configuration. Linker outputs publish create-only under existing Rava rules.

## 6. Build outputs, generated source and reproducibility

```text
BuildInputs = {kind:"locked", digest:Digest}
            | {kind:"qualification", digest:Digest}
BuildRecord = {schema:"rava.build-record",version:1,
  inputs:BuildInputs, execution_plans:[Digest],
  outputs:[{path:String,length:Integer,digest:Digest}],
  mode:"admitted" | "qualification", target:String,
  engines:["native","reference"],
  reproducibility:{state:"unqualified" | "byte-identical",
                   evidence_digest:Digest | null}}
```

In admitted mode inputs.kind must be locked and its digest names a fully
validated ordinary v3 Lock. Qualification bootstrap instead writes an immutable
private `{schema:"rava.qualification-inputs",version:1,...}` record. Its fields
are exactly Lock's configuration, configuration_digest, graph, sources,
selected_modules, standard, observations and interface_evidence, plus native.
Each qualification native entry has exactly owner, descriptor, recipe,
executable_plan, closure and prerequisites from NativeSelection; there is no
admission field. Observations may contain admitted source trust, but no candidate
admission is fabricated. The record is derived by source/interface/descriptor
checking under Design 61's exact QualificationCampaign, which binds the same
descriptor, closure, toolchain and recipe as the build's expanded plan and target;
mismatches refuse before execution. Qualification inputs do not contain the future
admission, outputs or review evidence digest, so their computation precedes those
records without a cycle.

A qualification BuildRecord uses inputs.kind=qualification and that record's
digest. Every ordinary lock/check/build/run/reference/cache/vendor consumer
rejects this kind. The qualification harness alone can consume it. Its separate products and
evidence allow review and then an admitted record. Only afterward can rava lock publish an ordinary Lock
with NativeSelection.admission and an admitted build create ordinary outputs.
Neither a renamed qualification input file nor a changed mode string can satisfy
the ordinary admitted validation/guard requirements. The input graph algorithm
is the same in both modes; the authority and product identities stay distinct.

An ordinary output cache key hashes lock digest, plan digests, mode, engine and
tool inventory. Current policy is rechecked on a hit; a cached admission success
is not current admission. Verify output bytes and BuildRecord, and validate
guard/target/ABI before use. Qualification outputs have a disjoint namespace.
Only records written by this host's builder into its owner-only cache
are reusable build evidence. A same-user attacker can modify that cache and is
inside this host trust boundary; hashes are not authentication against that actor.
An imported vendor/cache JSON record never receives that builder status. Imported
source inputs need admitted source verification; imported binary outputs require
a separately admitted artifact/provenance scheme from the registry design and are unavailable
as cache hits in this version. A vendor may carry native admission bytes, but
Design 61's current host-selected authority must independently admit the record.
Do not cache failed or partially settled actions. Credentials, secret bytes and
their hashes never enter keys or logs; secret-dependent build recipes are
unsupported in this version.

Input reproducibility means the same retained records select the same verified
source/configuration/tool/native closure. `byte-identical` additionally requires
two clean admitted executions under the same target image, in different absolute
staging paths, with byte-identical declared outputs and a retained qualification
record. That host-owned record is canonical `{schema:"rava.build-reproducibility",
version:1,lock_digest,plan_digests,tool_inventory_digest,target_image_digest,
first_execution_record_digest,second_execution_record_digest,outputs:[{path,length,
digest}],maintainer,reviewer}`; one identity may hold both roles. Execution records
bind the plan, input inventory and output hashes. The host verifies both
records/output bytes and the recorded review before setting state
to byte-identical. The record excludes the final BuildRecord digest, avoiding
an evidence cycle. Imported or self-authored JSON does not establish review authority.
Toolchain settings remove paths/timestamps/random build identifiers when
supported; qualification checks actual bytes. Otherwise state remains unqualified.
No cache hit or identical --version banner proves byte reproducibility. Binary
signing/notarization is a separate release action with its own output identity.

Pre-generated Rava source is admitted only as an explicit modules/alternative
file that already exists before snapshot capture. Optional provenance is a
declared native input JSON record `{schema:"rava.generated-source",version:1,
path,source_digest,generator_identity,declared_inputs:[Digest]}`; it points to
the generated bytes, whose identity never incorporates this record recursively.
Its diagnostic source is that exact .rava file. A future generator/source-map
design may add original-template navigation, but invented template spans are
prohibited. Native build outputs cannot become modules mid-compilation.

## 7. Bounds, failures and migration

| Work/input | Limit |
| --- | --- |
| Configuration rows / root features | 64 / 6 |
| Manifest / lock bytes | 256 KiB / 16 MiB |
| Graph metadata/instances/edges/source totals | Design 62 limits unchanged, alternatives count in source totals |
| Native files / total materialized native payload | 4096 per adapter, 65,536 files and 1 GiB per whole build |
| Recipe / steps / arguments per step | 1 MiB / 256 / 4096; each string ≤4096 UTF-8 bytes |
| Environment per step | 128 public entries / 64 KiB total |
| Maximum recipe limits | 1024 processes; 64 concurrent; 3600 CPU and elapsed seconds; 8 GiB memory; 4 GiB staging/output; 16 MiB logs |
| Tool inventories / retained evidence | 64 MiB / 16 MiB; large tool bytes counted separately in host provision |

Every limit is finite and positive for work requiring it; zero permits no work
or allocation. Check counts and lengths before allocation/extraction. Content
hashing is O(bytes); source and action graph traversal O(vertices+edges).
Alternative checking is at most 64 complete bounded graph checks, memoized by
exact source/configuration; no unbounded feature powerset. Existing lower
compiler/runtime limits continue to apply. Resolution keeps its 100,000-attempt
bound. Materialization/build output limits are explicit host/tooling limits,
separate from application runtime budgets.

Reasons are invalid_configuration, missing_configuration, unsupported_context,
variant_coverage, interface_mismatch, inputs_missing, lock_stale,
unsupported_schema, integrity, source_changed, native_not_authorized,
unsupported_build_profile, build_limit, build_failed and publication_failed.
Carry original manifest/source spans when applicable, stable source/package/tool
identities otherwise. Show selected row, missing input or mismatched declaration,
expected/observed identity and a concrete action. Retain stage, known publication
state and child exit/settlement facts; omit credentials, private endpoints,
environment values and arbitrary subprocess output from ordinary explanations.
Bounded raw logs are explicit local developer artifacts, never auto-uploaded.

Existing standalone and v1/v2 package flows retain current behavior. New build
tables/lock versions require an explicitly compatible toolchain. Documentation
and schema tests name the source-inventory extension, Recipe.build_plan
clarification and target/feature restrictions above. No specification-level
effect or source syntax change is introduced. Conditional Rava dependencies,
library feature unification, arbitrary generator hooks, secret-bearing builds,
new targets and isolated worker execution each need their own extension.
