# Design 62 contract — package owners, selection and checked graphs

**Status:** Part of [Design 62](../62-package-identity-and-resolution.md). The schemas
below describe tool interchange, not new Rava source types.

## 1. Identity and immutable inputs

`Digest` is lowercase SHA-256 hexadecimal (64 characters). Canonical JSON follows
Design 56: ASCII-sorted object keys, no optional whitespace, escaped non-ASCII,
decimal integer counts, one final LF. Arrays sort by the keys stated below.
Hash records with an outer `{schema,version,value}` envelope, separating identity
kinds; readers reject unknown fields/versions and duplicate keys before use.

```text
SourceId = "source:" + 32 lowercase hexadecimal characters
PackageKey = "package:" + 32 lowercase hexadecimal characters
PrincipalKey = "publisher:" + 32 lowercase hexadecimal characters
PackageId = { source_id: SourceId, package_key: PackageKey }
Publisher = { source_id: SourceId, principal_key: PrincipalKey }
ReleaseId = { package: PackageId, version: Version, content_digest: Digest }
Publication = { release: ReleaseId, publisher: Publisher,
                authorization_digest: Digest, published_at: String }
PackageInstanceId = Digest
SemanticContext = { language_profile: String, standard_bundle_digest: Digest | null }
PublishedInstance = { release: ReleaseId, semantic_context: SemanticContext,
                      dependencies: [{ alias: Alias, instance: Digest }] }
LocalInstance = { local_content_digest: Digest, semantic_context: SemanticContext,
                  dependencies: [{ alias: Alias, instance: Digest }] }
ModuleOwner = { kind: "published", instance: Digest }
            | { kind: "local", instance: Digest }
            | { kind: "standard", bundle_digest: Digest }
ModuleId = { owner: ModuleOwner, domain: String }
NominalId = { module: ModuleId, declaration: [String] }
```

Source and package keys are assigned once by their owning admitted source and
never recycled. They are identifiers, not secrets or proof of authority. Host
source configuration binds a SourceId to its trust authority; a manifest cannot
establish that binding. the registry design supplies verified name/key records and publication
authorization. Publisher transfers preserve PackageId; every prior Publication
retains its original Publisher. A transport endpoint change preserves SourceId
only through its established authority/recovery procedure. Forking into another
source or package key creates a different package even with identical bytes.

Package names use lowercase ASCII `[a-z][a-z0-9]*(?:-[a-z0-9]+)*`, 1–64 bytes.
They label a stable key and are never lookup authority. Renames retain old names
as non-reassignable identity aliases/tombstones. A dependency's expected name
must match a verified current or historical name for its pinned key, otherwise
report the mismatch. The resolver never follows a changed display name to a
different key. `[project].name` retains its existing unrestricted nonempty String
contract and is independent of this published naming grammar.

The content digest binds a canonical payload index of normalized package
manifest data and an explicit published file list, each with relative path, length
and digest. the registry design defines the exact on-disk payload/index format and excluded transport
metadata; it must bind all compiler, documentation, license and native inputs.
The index has no self-digest and contains no absolute path, credential, extracted
timestamp or mutable support observation. Native source is immutable package
input. Produced native binaries, selected target and build output are separate
Design 61/Design 65 identities; a changed package-owned source input requires a new release.
The authenticated payload list is the ownership boundary, and every mapped module
and declared native/build/documentation/license input must be present. Extraction
does not discover or admit additional files. One PackageId/version has exactly one content digest forever. A conflicting
digest is an integrity failure, never another candidate or a tie-breaker.

Instances hash the corresponding record with schema `rava.package-instance`,
version 1, and an explicit `kind: "published" | "local"` member. Dependency
arrays sort by alias bytes and carry child instance digests. Duplicate aliases
fail. Hash leaf-first after cycle rejection. Aliases at a *caller's* import or
dependency edge do not change the imported instance. Changing aliases *inside*
a package changes its source manifest and content; that is a new snapshot.
Identical resolved instances initialize once across the graph. Acyclic package
and module graphs retain R066's deterministic dependency-first initialization;
ties order by canonical ModuleId bytes. `standard_bundle_digest` is null when no
package selects any standard module; the loader need not open an installed
stdlib. Otherwise it is the one verified compiler-matching bundle for the whole
graph, and every instance carries that context. Changing from no standard use to
selected standard use invalidates the graph context explicitly.

Local content is canonical `{manifest, files}`: `manifest` retains the validated
project language/profile fields, package table when present, modules, standard
admission, Design 61 native declarations/inputs and direct dependency requirements;
it omits project display name,
source alias spellings, host grants/adapters and local dependency locator paths.
Resolve source aliases to SourceId and replace local locators by child instance
digests. `files` contains the sorted deduplicated union of files mapped in `[modules]`
and the explicit `[native].inputs` list defined by Design 61, with relative paths,
lengths and original-byte digests. The manifest itself is encoded
as normalized data and is not also indexed by its original bytes. No directory
crawl includes `target`, untracked files, documentation or a neighbouring project.
Design 61 defines optional `[native]` with required `declarations` and `inputs`
arrays of normalized package-relative paths. Every declaration and package-owned
file it references must appear in inputs; there are no globs or discovery. The
list covers Rust manifests/locks/sources, shims, payloads, data, declared recipes
and license inventories as applicable. External references name a direct
dependency alias and a path in that dependency's authenticated input list. Design 61
validates these declarations and references before computing package content.
Authored declarations contain no own instance digest; Design 61 derives the resolved
descriptor after package selection. Design 65 owns safe reading/materialization of this
exact set without changing membership. Thus relocating a complete project and its
dependencies preserves identity. Root host configuration remains in the compiler configuration/build identity; it
does not change a local nominal owner. The separately hashed LocalInstance also names
the dependency bindings for direct inspection. During discovery, canonical open
manifest identity detects aliases and cycles before content hashing. Distinct
directories with identical package content/bindings share an instance; changing
either copy creates a distinct instance. This is deliberate content identity,
and confers neither publisher attribution nor a claimed published version.
Even when equal instances share compilation, retain every explicit local locator,
opened file identity and original source snapshot in the local URI/revalidation
map. Formatting acts on the selected physical file, and editing either copy
invalidates its own snapshot; equal bytes cannot authorize writing another copy.
Local source reading preserves the package loader's regular-file, containment,
case collision and original-byte snapshot checks within each selected root.

Existing project-only semantic names remain unchanged to users. A compiler may
retain existing internal project names in that case; all package-aware consumers
must retain verified ownership before linking. Nominal equality compares owners
and declarations, never formatted names. Transparent aliases preserve the target
identity. Opaque private types may appear in checked signatures without making
their fields/cases/declarations publicly accessible. Rule fingerprints incorporate
resolved nominal/dependency identities while retaining their existing semantic
and private dependency rules.

## 2. Manifest and import contract

Existing required `[project]` and `[grants]`, optional `[modules]`, `[adapters]`
and Design 56 `[standard]` retain their contracts. Recognize Design 61
`[native]` under that design's exact schema. Add these optional
sections; reject unknown fields, duplicate keys and wrong TOML kinds at the
original source span.

```toml
[package]
name = "prices"
version = "1.4.0"
exports = ["Commerce.Money"]

[sources.community]
id = "source:11111111111111111111111111111111"

[dependencies.Prices]
source = "community"
package = "package:22222222222222222222222222222222"
name = "prices"
version = ">=1.4.0 <2.0.0"

# Alternative local form, in a development root or local dependency only:
[dependencies.LocalRules]
path = "../rules/rava.toml"
```

This excerpt illustrates fields; an application consuming Prices does not need
to declare itself as the prices package. Complete separated examples accompany
the main note. A `[package]` table requires all three fields; exported domains
are unique existing `[modules]` entries, at most 256. An empty list exports no
domain. Every mapped module is still checked. A manifest used as a dependency
requires this table; a root application may omit it. A local version is authored
metadata and cannot claim ReleaseId. Published payloads require `[package]`
name/version consistent with the verified publication record.

Each source table has only required `id`; a source alias is lowercase ASCII
`[a-z][a-z0-9_-]*`, 1–64 bytes. It references host-configured transport/trust and
contains no URL or credential. Dependency Alias is one capitalized ASCII domain
segment, 1–64 bytes, excluding `Core`. Aliases must be unique under existing
case-collision rules. Published dependency form requires exactly source, package,
name and version. Local form requires exactly path. Every referenced source
alias must exist in that manifest; root and dependency source aliases are scoped
locally and resolve to their explicit SourceId. A dependency cannot cause the
host to admit a new source. Source admission can be supplied locally/offline.

Local paths are nonempty relative paths to a manifest, resolved from the declaring
manifest, and may explicitly name `..` sibling roots. Absolute paths, NUL and
network URL syntax fail. Canonical root identity is captured once; modules remain
contained within that selected package root. Design 65 retains the declared locator
and snapshot for repeatable local builds. Published payloads cannot contain local
path dependencies; publication must replace them with admitted immutable releases
explicitly. VCS/branch URL dependencies are outside this version of Design 62.

Dependency manifests require empty `[grants]` and no `[adapters]`; such host
configuration belongs to the root application. Libraries receive capabilities
and provider handles as explicit parameters. A project with grant configuration
may publish a separate library manifest over its reusable modules. `[standard]`
in a dependency declares its standard-module needs, validated against the one
selected bundle. The total admitted standard union/closure obeys Design 56's
64-module/4-MiB bounds. The compiler validates all mapped modules in every reached
package, including unused declarations. Merely fetching a package checks no
application code and performs no initialization.

```rava
domain Application
import Prices.Commerce.Money as Money

def main() ret Int =
  let amount be call Money.amount(value: 42)
  return amount's value
```

Resolution of an import written `A.B.C` enumerates: (1) an exact project module
domain; (2) an admitted exact Standard domain; (3) a direct dependency alias `A`
with exported domain `B.C`. Zero candidates report missing/undeclared/private
input. More than one reports both manifest bindings and asks for a distinct
dependency alias; no precedence silently changes an existing domain. A dependency
prefix must leave a nonempty domain. Single-module public packages still name
that domain. Imports inside a dependency use that dependency's own environment.
Cross-package imports require both exported domain and existing public declaration
visibility. Local module imports retain their existing visibility semantics.

An application importing `Checkout` cannot write `Checkout.Prices.Commerce.Money`
to traverse Checkout's dependency graph. If such a complete domain is deliberately
exported by Checkout, it denotes Checkout's domain only. Types flowing through a
public signature keep their defining dependency identity. They can be stored,
passed and used only through operations permitted by the type's existing visibility
rules. Naming the dependency directly requires declaring it directly. Public
export metadata includes the permitted signature closure; it does not make a
transitive package importable or expose a private layout.

## 3. Versions and requirements

Version grammar is `MAJOR.MINOR.PATCH` optionally followed by `-PRERELEASE`.
Each numeric component is decimal 0–4294967295 with no leading zero except `0`.
Prerelease is 1–64 total ASCII bytes in nonempty dot-separated `[0-9A-Za-z-]+`
identifiers. Numeric prerelease identifiers have no leading zeros and compare
by integer value; numeric identifiers precede nonnumeric identifiers. Nonnumeric
identifiers compare ASCII lexically; a shorter equal-prefix identifier list sorts
first. Release versions sort above their prereleases. Core numeric components
compare numerically in major/minor/patch order. Build metadata (`+...`), whitespace
and omitted components are rejected. Version is at most 96 bytes.

Requirement is exactly either a Version string (exact equality) or
`>=VERSION <VERSION` with one ASCII space and two stable release endpoints.
The lower endpoint must be less than the upper endpoint. Ranges include the
lower and exclude the upper endpoint, and select stable releases only. Exact
requirements may select a prerelease. Empty strings, wildcard, caret, tilde,
disjunction and implicit upper bounds are rejected with accepted examples.
Authors decide supported ranges; tooling cannot infer API compatibility from
version numbers alone. Before 1.0 the same arithmetic applies: `>=0.4.0 <0.5.0`
means exactly that interval. Language/profile support is separately validated.

## 4. Resolution inputs and deterministic selection

```text
ResolveRequest = {
  schema: "rava.resolve-request", version: 1,
  root_manifest_digest: Digest,
  context: { language_profile: String, expected_standard_bundle_digest: Digest },
  local_snapshots: [LocalSourceSnapshot], sources: [SourceSnapshot],
  compatibility: [CandidateCompatibility],
  previous: ResolvedGraph | null,
  selection: { kind: "fresh" }
           | { kind: "retain" }
           | { kind: "update", packages: [PackageId] },
  selected_build_configuration_digest: Digest
}
SourceSnapshot = {
  source_id: SourceId, snapshot_digest: Digest, observed_at: String,
  packages: [{ package: PackageId, names: [String], complete: true,
              candidates: [Candidate] }], trust_observation_digest: Digest
}
Candidate = {
  release: ReleaseId, manifest_digest: Digest,
  manifest: normalized validated manifest,
  publication: Publication,
  state: "available" | "yanked" | "blocked" | "withheld",
  state_reason: safe String | null
}
CandidateCompatibility = {
  release: ReleaseId, selected_build_configuration_digest: Digest,
  state: "supported" | "unsupported", reason: safe String | null
}
ResolvedGraph = {
  schema: "rava.resolved-graph", version: 1,
  request_digest: Digest, root: Digest,
  instances: [Instance], modules: [ModuleId], standard_requirements: [String],
  publications: [Publication], source_observations: [Observation],
  selected_build_configuration_digest: Digest
}
```

`LocalSourceSnapshot` is input evidence, separate from a final LocalInstance:

```text
LocalSourceSnapshot = {
  node: Integer, input_digest: Digest,
  manifest: retained original manifest snapshot,
  files: [{ path: String, length: Integer, digest: Digest }],
  local_edges: [{ alias: Alias, node: Integer }]
}
```

The local request graph assigns root node 0 and subsequent nodes by breadth-first
traversal of dependency aliases in byte order; aliases of one canonical opened
manifest share its discovery node. Retain all locator/opened-source mappings in
local bookkeeping. `input_digest` binds the original manifest bytes and exact
explicit source files before any version selection. Node numbers identify only
this request's discovery graph; they are not package/type identities. Validate
local cycles before selection. Once published releases are selected and the
whole graph's SemanticContext is fixed, calculate normalized local content and
LocalInstance digests leaf-first. Thus request construction never needs a
resolved child instance or the output of its own calculation. `files` retains
the original source map separately; it contains no synthesized diagnostic spans. `Instance` is PublishedInstance or
LocalInstance plus its computed digest and explicit kind. `Observation` contains
source ID, snapshot/trust digests and observed_at. Modules and instances sort by
canonical identity bytes. ResolvedGraph.modules lists manifest-declared
local/published modules only; `standard_requirements` is the sorted unique union
of their manifest selections. The compiler expands/verifies the standard catalog
closure during materialization and records those modules in its checked source
graph and tooling Inputs; metadata selection does not read undeclared catalog
files. Standard byte/module bounds apply at that later checked admission boundary. A complete source package list is complete for that
source snapshot's verified observation, never a promise of current online state.
the registry design specifies verification/completeness encoding; unverified self-asserted JSON
is not an admitted SourceSnapshot. Reject duplicate source IDs, package entries
and versions, even identical duplicates. A nested PackageId must match its
containing SourceId; candidate Publication.release must equal candidate ReleaseId.
Candidate manifest name/version must match the verified name history/release.
Contradictory state, digest, publication or manifest records fail before sorting;
normalization never chooses among them.

Compiler/Design 65 input preparation supplies exactly one CandidateCompatibility per
provided candidate, computed from its manifest language/profiles, selected
toolchain/target/engine and declared native requirements. These records bind the
selected build-configuration digest and reject unknown or duplicate releases.
They are local checked decisions, never a registry's self-asserted support flag.
The resolver consumes their explicit supported/unsupported state; an absent
decision is inputs_missing. The compiler later checks selected source and Design 61
admission even when metadata compatibility is supported. Design 65 selects the
effective configuration before invoking this calculation. The request context names the compiler-expected bundle digest without requiring
its files to be opened. After selection, derive one SemanticContext: null bundle
when the selected standard union is empty, otherwise that expected digest. Design 65
and the compiler verify the actual selected catalog/payload before checking or
running source; solver metadata alone does not establish installed availability.
Version 1 has no conditional dependency syntax. Design 65 must version the request if it changes effective-graph
inputs or candidate semantics.

Before selection, validate all supplied schemas, identities, conflicting release
digests, source admission and root/local manifest data. Design 65 verifies a previous
graph/lock against its retained input identity before supplying it. Root source
edits may change requirements; previous release assignments serve only as pins.
New source requirements cannot inherit admission from a name match. Every needed
candidate manifest/dependency list is supplied and verified before evaluating
that candidate. Missing entries or an incomplete list produce `inputs_missing`;
they cannot prove a version absent or justify silently preferring an older one.

**Pins and update scope.** Fresh requires no previous graph and considers all
admissible candidates. Retain pins every previously selected PackageId still
reachable to its exact ReleaseId. Update requires a nonempty sorted unique set
present in the previous graph; it unlocks those IDs and their previous forward
dependency closure. All other reachable prior releases remain pinned. New
dependencies are free to resolve; unreachable prior packages disappear. If an
update would require changing an outside pin, show the conflicting path and the
additional package that must be explicitly included. Root requirement edits do
not silently unpin a dependency. Design 65 maps these intents to explicit lock/update
commands and atomic publication. Ordinary compilation consumes a supplied
resolved graph and never invokes fresh selection implicitly.

**Algorithm.** Keep a partial assignment `PackageId → ReleaseId` and accumulated
incoming requirements, starting with root and local dependencies. At each step:

1. Propagate dependencies of all assigned releases and selected local snapshots;
   retain requirement origin/path evidence. Reject a branch with incompatible
   assigned requirements, a package dependency cycle, or an unsupported context.
2. If every reachable published PackageId is assigned, validate each manifest
   export table against its declared modules and return this complete assignment. Unused assigned IDs created by
   a discarded branch are removed when restoring the prior state.
3. Otherwise choose the lexicographically least unassigned PackageId by
   `(source_id, package_key)`. Filter its complete candidate list by requirements,
   pins, context and state; try candidates from greatest to least Version.
4. Extend the assignment with each candidate, recursively apply these steps,
   and restore the previous assignment/requirements when a branch is rejected.
   Return the first complete solution. If every candidate branch is disproven,
   return a dependency conflict. Preserve enough bounded evidence to explain a
   deterministic conflicting set; minimal unsatisfiable cores are not required.

This is ordered backtracking, not an assertion that the result maximizes every
version simultaneously. At each branch, the least *currently reachable* unassigned ID is chosen,
and its candidates are explored in descending order. A selected candidate can
introduce an earlier-sorting child ID; that child does not reorder decisions
already made. For example, if root Z2 introduces A1 while Z1 introduces A2,
this traversal selects Z2/A1 when feasible. It does not globally maximize A. No result depends on network completion order,
hash-map iteration, filesystem enumeration or elapsed time. Source and candidate
arrays are normalized first. Repeated requests over identical verified input
records have identical result/digests. Selection needs metadata, not downloaded
source payloads; compilation and publication must subsequently verify all selected
payloads and reject mismatches. The compiler then parses/checks the complete
selected module graph, actual imports, visibility and source declarations with
original-source spans. Invalid source or a module cycle in a selected release
fails compilation; it never causes the resolver to silently try another version.

Known blocks are fatal when they affect a retained exact selection and exclude
new selection. Design 62 provides no bypass. Withheld payloads cannot be selected for
a new materialization without explicit verified availability supplied by Design 65.
Yanked releases are excluded from range selections; a pinned previous release
or explicit exact requirement may keep/select one and carries its yank reason
in the result. An exact requirement grants no exception to integrity blocks.
Offline mode consumes supplied verified snapshots/payloads and reports their
observation time. Network access and trust-refresh exceptions remain explicit
Design 65/the registry design workflows. No withdrawal changes the bytes or identity of a release.

## 5. Limits, costs and failure results

| Input/work | Version 1 bound |
| --- | --- |
| Selected package instances, including root/local | 256 |
| Declared direct dependency edges per manifest / selected total | 64 / 4096 |
| Unique PackageIds in complete candidate closure | 4096 |
| Candidate releases per PackageId / total candidate records | 256 / 16,384 |
| Candidate attempts during ordered search | 100,000 |
| Verified candidate metadata / individual manifest | 32 MiB / 256 KiB |
| Package dependency depth | 64 |
| Selected nonstandard modules / source bytes | Existing total 256 / 16 MiB |
| Selected standard modules / source bytes | Design 56 total 64 / 4 MiB |
| Retained conflict origins | 64; report total count when truncated |

Count a candidate attempt immediately before adding a candidate to an assignment,
including a candidate immediately rejected by newly introduced constraints.
Filtering/propagation scans are bounded by input counts and attempts; deduplicate
canonical requirements, and do not expand every distinct path through a diamond.
For each constraint retain one canonical shortest origin path, tie-broken by alias
bytes, plus direct original-manifest span. Hashing is linear in source/index
bytes; graph traversal is O(P+E), candidate sorting O(C log C). Backtracking is
exponential in P in the worst case. Its deterministic attempt limit bounds it;
implementations also bound stack/depth and metadata allocation before parsing.
Admitted count/byte limits are whole-request limits, never per-source loopholes.

Failure reasons are `invalid_input`, `source_not_admitted`, `inputs_missing`,
`conflict`, `cycle`, `unsupported_context`, `limit`, `integrity`,
`module_not_exported` and `name_collision`. A `limit` reports the exhausted budget,
observed count, involved package context and that no complete selection was
produced. It cannot say the requirements are incompatible. Missing manifests,
hash mismatch and unavailable targets do not become parse/type errors in user
source. Every source-attached fact uses a retained original source snapshot/span.
Registry-only records use portable identity/evidence references, never invented
source coordinates. Design 55 handles redaction; diagnostics show public package
names, requirements and safe reasons, never credentials or private registry URLs.

## 6. Shared boundaries

| Owner | Exact required boundary |
| --- | --- |
| Design 61 | Admission/build records reference ReleaseId and instance digest without redefining them. Package instance, adapter contract/SDK/toolchain, target/engine and complete native input closure are separate fields. Resolution yields no native admission. Different builds of one Rava instance must satisfy one public contract. |
| Design 65 | Persist ResolvedGraph plus full toolchain/target/native/source identities in a new lock schema; verify payloads, prior pins, cache/vendor/mirror provenance and atomic updates. Preserve existing local v1 locks and refuse external-origin loss in old schemas. Explicitly materialize selected inputs before offline compile. |
| Design 65 | Produce the selected effective configuration and supported-context decisions before resolution; keep input digest and API checking consistent. No package hook runs during metadata selection. Conditional edges need explicit schema/version design. |
| the registry design | Verify stable source/package/principal bindings, publication immutability, complete metadata snapshots, source/trust observations and yanks/blocks. Deliver immutable inputs without changing solver policy. Endpoint and mirror changes retain origin identity only through the admitted authority. |
| Design 59 | Emit `rava.tooling` version 2 for package graphs. Apply the exact schema 2 extension below. Version 1 remains unchanged and rejects external graph export. Symbol/type/privacy/span rules stay intact. |
| FMT-02 / Design 60 | Public codec types refer to nominal owner identity; same-spelled record/codec types from distinct PackageIds never coerce automatically. No serialization or schema identity can substitute for package nominal identity. |

### Tooling schema 2 extension

Design 59's `rava.tooling` version 2 keeps all schema 1 fields, constraints and
canonicalization except these explicit additions/replacements:

```text
Export.version = 2
Inputs.package_graph = { root: PackageInstanceId,
                         instances: [Instance] } | null
Module = { origin: "project", instance: PackageInstanceId, domain: String }
       | { origin: "local", instance: PackageInstanceId, domain: String }
       | { origin: "published", instance: PackageInstanceId, domain: String }
       | { origin: "standalone", domain: String | null }
       | { origin: "core", catalog_digest: Digest }
       | { origin: "standard", bundle_digest: Digest, domain: String }
```

A manifest request always supplies `package_graph` and marks its root modules
project; local/published dependency modules use the corresponding origin. A
standalone request uses null and never contains local/published/project modules.
`Instance` has the exact definition in section 4; sort by instance digest and
verify kind, content/release and dependency references before accepting the
export. Project/local modules must reference a LocalInstance, published modules a
PublishedInstance. The graph includes all checked dependency instances; retained
source hashes and public interface hashes remain in `Inputs.modules`. The normal
Inputs digest therefore includes package graph identity. No SourceId, package key
or public source module text can manufacture these verified owner records.

Design 59's Source key, SymbolKey, types, spans and sorting use the new Module
without other changes. A ReleaseId is available through its instance. Publisher,
support, trust observation and current official designation remain separate
provenance documents as in schema 1; this extension grants no authority bit.
A schema 1 request over a graph with local/published dependencies returns an
explicit unsupported-schema diagnostic, never an export with missing ownership.
An implementation may continue exporting schema 1 for its existing project-only
scope; schema 2 is explicitly requested and version checked.

A locally checked dependency does not receive writable project ownership in LSP;
edits/formatting target only explicitly owned local sources, while immutable
published/bundled sources remain read-only. Test selection retains Design 59's
explicit application module scope and never discovers dependency tests through
import. Running a dependency's tests requires selecting its own manifest as the
root project, with fresh root authority choices.

## 7. Compatibility and migration

Existing manifests without additions continue to parse and behave identically.
Design 56 standard admission remains additive, including compatibility for a
project domain named `Rava.String` without Standard collision. Standalone files
retain their current project-free semantics plus standard imports;
external dependencies require an explicit manifest. No heuristic registry search
is added to unresolved imports.

Implement package owners through typed identities in compiler/interface/core
data before enabling external imports. The current dotted-name linker alone is
insufficient: two different packages may both declare `Commerce.Money.Amount`.
An internal native label may encode a digest, but diagnostics must recover the
readable package/domain/name plus its exact identity. Owner checks apply to type
arguments, constructors, projections, functions/closures, rules, narrative members,
explain, formatter/LSP and verified-core references.

Cross-package public APIs exposing dependency types should declare compatible
requirements on that dependency. The solver enforces shared selection; it does
not infer a maintainer's semantic compatibility promise. Type/field privacy stays
compiler-enforced even when signature reachability needs an opaque private nominal
reference. Packages may wrap values in their own public types to reduce their
callers' dependency coupling through ordinary Rava code.

## 8. Implementation acceptance

| Case | Required result |
| --- | --- |
| Two aliases / relocation | Same release and child bindings produce one instance/type/initializer; paths and aliases at the consumer do not alter it. |
| Same name / other owner | Different PackageIds remain nominally distinct even with identical source bytes and module names. |
| Transfer / credential rotation | Package/type identity stable; prior publication attribution retained; unauthorized new release rejected. |
| Name replacement / forged origin | Pinned key is never replaced by name lookup; source/private package cannot forge Standard origin or native admission. |
| Exact/range boundaries | Lower endpoint included, upper excluded, prerelease exact-only, malformed requirement rejected at manifest span. |
| Compatible diamond | One greatest feasible release satisfies both paths; one initialization. |
| Incompatible diamond | Conflict carries both original requirements/paths; alias renaming cannot bypass it. |
| Backtracking | A greatest candidate introducing an impossible child is abandoned; next feasible candidate chosen deterministically. |
| Pinned / scoped update | Retain never unpins; update only unlocks explicit IDs and prior descendants; outside pinned conflict explains required wider scope. |
| Missing / exhausted | Missing metadata and search/input limits produce separate non-conflict results; no output lock or partial graph publication. |
| Cycles / bounds | Local physical-root aliases and published cycles rejected before instance recursion; counts/bytes/depth exact at boundaries. |
| Offline / states | No network; observation time visible; exact yank retained with reason; known block rejected even locked. |
| Visibility | Only direct dependency/exported domains/public declarations resolve; transitive/private members remain inaccessible. |
| Local identity | Equal source/bindings copies share; modifying either retained locator splits its instance; LSP/format/revalidation preserve the selected physical source; local cannot impersonate published release; published path edge rejected. |
| Standard composition | One expected bundle; transitive standard union bounded; project spelling retains existing collision behavior. |
| Native composition | Solver success cannot load/build native code; absent or mismatched admission rejected by Design 61 before native activation. |
| Tooling / diagnostics | Metadata v1 never drops external origins; v2 exact ownership and original spans; private layouts and credentials omitted. |
| Compatibility | Existing standalone/project/v1 local lock/native/reference campaigns pass unchanged; no automatic fetch or lock rewrite. |

Each case needs compiler-level and CLI/tooling integration tests where applicable.
