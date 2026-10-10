# Design 59 — Export, documentation and test contract

**Status:** Part of [Design 59](../59-shared-tooling-metadata.md), implemented in Rava 0.0.2.
All names in this annex describe tool interchange or tooling behavior.
Existing application types retain their current source semantics.

## 1. Export identity and versioning

Use JSON schema name `rava.tooling`, integer version `1`. Reject unknown versions,
unknown fields, duplicate object keys, broken references and duplicate keys before
publishing an export. Schema changes increment the integer version; readers do
not reinterpret unfamiliar records. Existing explain and diagnostic schema
numbers remain independent. `rava explain ... --json --metadata` explicitly
requests the added export; ordinary explain requests do not validate metadata. LSP standard capabilities remain unchanged; its
internal adapter consumes this shared model without inventing an LSP extension.

Canonical JSON uses the exact canonical byte rules of Design 56: ASCII-sorted
object keys, no optional whitespace, non-ASCII Unicode escapes, decimal integer
counts and one final LF. Arrays sort by the keys below, except explicitly ordered
signature parameters, type arguments, record fields, variant cases, prose,
source segments and example lines. Hash with SHA-256 lowercase hexadecimal.

```text
Export = {
  schema: "rava.tooling", version: 1,
  snapshot: Digest, inputs: Inputs,
  sources: [Source], types: [Type], symbols: [Symbol],
  operations: [Operation], examples: [Example], tests: [Test] | null
}
Inputs = {
  toolchain: { version: String, compiler_digest: Digest, catalog_digest: Digest },
  language_profile: String, configuration_digest: Digest,
  modules: [{ module: Module, source_digest: Digest, interface_digest: Digest }]
}
Module = { origin: "project", domain: String }
       | { origin: "standalone", domain: String | null }
       | { origin: "core", catalog_digest: Digest }
       | { origin: "standard", bundle_digest: Digest, domain: String }
Source = { key: String, module: Module, path: String | null,
           digest: Digest, byte_length: Integer }
Span = { source: String, digest: Digest, start: Integer, end: Integer }
SymbolKey = { module: Module, kind: String, name: [String] }
SymbolRef = { snapshot: Digest, key: SymbolKey }
Symbol = { key: SymbolKey, visibility: "public" | "private",
           declaration: Span | null, type: TypeId,
           availability: "available" | "unavailable",
           availability_reason: String | null, documentation: Documentation | null,
           layout: Layout | null }
Layout = { kind: "record", fields: [{name: String, type: TypeId}] }
       | { kind: "variant", cases: [{name: String, payload: TypeId | null}] }
```

`snapshot` hashes canonical `Inputs`. The export digest is computed over the
whole canonical Export and stored by its consumer, outside the hashed document.
`configuration_digest` hashes the existing compiler configuration identity,
including selected manifest/profile/lock and standard context when applicable.
It contains no credentials or selected runtime grant handles. Project paths are
relative to the explicitly selected project root; standalone path is null.
No filesystem path contributes nominal module identity. Module/Source arrays
sort by canonical Module bytes and relative path. Source keys are the SHA-256
of canonical `{module,path}`. This identifies a logical source within this
snapshot; it is not a cross-project package identity. A standalone source with
no declared domain keeps its compiler entry-owner identity private.

Absolute paths, local URIs, FileId/revision, overlay version and open-file
identity belong to a separate in-memory map keyed by Source key. Diagnostic
objects retain their current local source model. Transporting a diagnostic
alongside metadata adds portable Span references through the same source map;
it never changes or fabricates the diagnostic's original anchors. A source's
digest and byte length must match before using its ranges. Validate
`0 <= start <= end <= byte_length` and UTF-8 scalar boundaries. Original CRLF,
combining sequences and BOM handling follow `SourceSnapshot`; do not normalize
before hashing or translating offsets.

The Inputs list covers the complete checked project graph, even private code.
It contains identity digests, not private bodies. Public symbols include only
exported declarations and the compiler-permitted visible members of public
types. Exposed private types get an opaque identity; compiler interface hashes
may cover additional private layout without exporting it. A local workspace
request may include its own private symbols/tests. Portable public exports set
tests to null and exclude private documentation, private member names, private
source excerpts and local grant requests. Exporting a public author's prose
is an explicit documentation operation; it does not automatically attach whole
source files or diagnostic payloads.

`kind` is the compiler's declaration namespace: function, record, variant, alias,
noun, members, rule, constant, field or case. Nested keys include the owning
declaration's name as an ordered qualified path, not a parsed display string:
`["triple"]` or `["Customer", "name"]`. Public exports include the visible
type-reference closure needed by their signatures. Opaque type layouts are null;
aliases carry their compiler-resolved target TypeId. Layout fields/cases are
ordered in declaration order and owned by their containing SymbolKey. Nested
field/case Symbol rows carry their qualified owner path and precise declaration
span; a null case payload means a nullary case. Layout and nested rows contain
only compiler-visible members. Private representation fields/cases are omitted
as a whole; never replace them with names, counts or placeholder types.
No user-supplied field changes origin or visibility. Import aliases resolve to
the same Module/key. A same-spelled project and standard declaration retains
different origins; Design 56 owns their admission/collision rules. External
origins are unsupported until Design 62 defines them and a schema revision carries
them. Publisher ownership, support and provenance may be linked by a separate
evidence document to an export digest; they are neither source identity nor an
authority bit in schema 1. Such observations identify their source and
verification provenance and an `observed_at` time. Missing observations mean
unknown. Offline tools display the recorded observation time and stale state
rather than promoting a cached observation to current status. Check, build,
documentation and metadata requests never fetch support or advisory state
implicitly; an explicitly invoked refresh is a separate future service workflow.

## 2. Types, signatures and operation records

TypeId is a document-local integer starting at zero without gaps. Assign it by
sorting canonical JSON of normalized compiler type expressions, using SymbolKey
and recursively normalized type arguments rather than TypeId references in that
sort key. Function keys preserve parameter order; generic keys use owner and
ordinal. Nominal keys name the declaration and do not unfold its layout. Memory
addresses and traversal order never enter these keys. The checker produces the
following records directly; consumers do not parse display text:

```text
Type = { id: TypeId, form:
  { kind: "named", declaration: SymbolKey, arguments: [TypeId], opaque: Bool }
| { kind: "parameter", owner: SymbolKey, ordinal: Integer }
| { kind: "function", parameters: [{label: String, type: TypeId}],
    result: TypeId, effects: [String] }
| { kind: "validated", value: TypeId, rule: SymbolKey, fingerprint: Digest }
}
Signature = { generics: [{name: String, type: TypeId,
                          constraints: ["equality" | "order"]}],
              parameters: [{label: String, binding: String, type: TypeId}],
              result: TypeId, effects: [String] }
Section = { state: "documented", text: String, origin: Span }
        | { state: "inapplicable", reason: String, origin: Span }
        | { state: "missing" }
Operation = { symbol: SymbolRef, signature: Signature,
              author_origin: Span | null,
              capabilities: [String] | null, since: String | null,
              profiles: [String] | null,
              sections: {meaning, origin, absence, failure, faults, authority,
                         lifecycle, cancellation, cost, interoperability,
                         compatibility, verification},
              completeness: "complete" | "incomplete" }
```

Every sections value has type Section. `author_origin` covers the complete
author block, or is null for catalog-owned primitives whose catalog identity
and entry key supply provenance. Source sections retain their precise comment
span. Catalog sections use the catalog's verified source snapshot when present;
otherwise their origin is null and provenance is the catalog entry key.
Accordingly Section.origin is `Span | null`, with null permitted only for that
catalog case. Symbols sort by canonical SymbolKey; operations by symbol key;
examples by owner key then id; tests by symbol key. Type rows sort by id.

Each named primitive and carrier, including List/Option/Outcome, uses its
compiler/catalog identity. `Validated` retains the checked rule fingerprint.
Recursive nominal layouts use SymbolKey references; serialization never expands
recursive fields indefinitely. Type table rows retain enough layout only for
visible record fields/cases; opaque rows have no layout. Symbols representing a
function carry its function TypeId and Operation signature. Effects and
constraints are sorted by canonical spelling; parameter and case ordering is
preserved. The active compiler rejects an unsupported effect before export;
metadata does not activate a language revision by itself.

The sections map one-to-one to the library's operation rows. `origin` includes
configuration/defaults; `authority` includes disclosure; `lifecycle` includes
ownership/cleanup; `cancellation` includes admission/deadline/commit/retry;
`interoperability` includes native parity. `failure` explicitly says whether an
Outcome family exists, identifies its closed typed reasons and the mapping of
causes/context; `faults` retains R011. `cost` states units, growth, allocation,
sharing, buffering and hard limits. Inapplicable is allowed only for authority,
cancellation and interoperability and requires a reason. Pure operations still
document cost, absence and the lack of declared failure. Every other section
requires nonempty prose. Empty capabilities/profiles arrays are explicit values;
profiles must be nonempty for completeness. `since` is the author's introduction
release reference, not qualification evidence. Capabilities are sorted unique
map IDs; an explicit empty list serves local APIs outside the ecosystem map.

Completeness requires all sections, since, capabilities, profiles and at least
one example marked check or test. Actual example check/run results remain
separate evidence; a mode annotation cannot supply a successful result. It describes supplied documentation, not correctness
of prose or release qualification. Core primitives use the existing maintained
primitive catalog as their author record; source wrappers use source comments.
No public operation has two editable metadata owners. A future bundled catalog
may carry a generated digest/index of its source metadata under Design 56's
catalog evolution; it must not become a parallel handwritten signature store.

The codec design (Design 60) adds the ordinary record `ValueCodec<R,T,E>`, retaining
Core.Codec<T>, TreeSchema and ValidatedTree and explicit Json/DataTree conversion.
ValueCodec function fields retain labelled, pure function types; type metadata does not
derive codecs. Existing Core.Codec<T> keeps its current identity and arity.
The codec's `Failure` reason/context, profile and limits appear under failure,
interoperability and cost; explicit typed projectors remain Design 55's mechanism.
Registered operation/codec identifiers are safe evidence; arbitrary data field
names, subjects and partial input remain protected under the codec contract.
Proposed codec tables are design inputs, never `available` compiler exports.

## 3. Source attachment

An opted-in block begins with the exact column-zero comment `## @rava 1` and
continues through consecutive lines starting `##`, immediately followed by one
top-level declaration. Remove `##` and at most one following ASCII space from
each line; retain original byte segments. A blank source line, ordinary comment
or import/domain between the block and declaration makes it unattached and is
a metadata error. The directive attaches to the entire `public` declaration.
Old comments without this marker remain ordinary comments.

Content before the first directive is Markdown documentation. Support the
existing Markdown profile and escape raw markup in tool presentation. Fixed
directives begin at column zero of stripped content and are recognized only
outside fenced code:

| Directive | Meaning |
| --- | --- |
| `@capabilities` followed by a JSON string array | Unique capability IDs; `[]` is explicit. |
| `@since` followed by one JSON string | Introduction reference. |
| `@profiles` followed by a JSON string array | Documented supported profile names. |
| `@SECTION` | Multiline prose through the next directive; SECTION is one of the 12 section keys. |
| `@SECTION inapplicable` | Multiline explanation, for the three permitted sections. |
| `@example ID MODE` | Exactly one following Rava fence; ID matches `[a-z][a-z0-9-]{0,63}`, MODE is check, test or illustrative. |
| `@test` | Discover the attached function as a test. No arguments. |

Fields/directives other than examples occur at most once. Each example ID is
unique within its declaration. Unknown directives, empty required prose,
malformed JSON, duplicate fields, unsupported version and invalid attachment
produce a source metadata diagnostic. `@test` is valid only on functions;
operation contract directives are valid only on functions; documentation and
examples may attach to any top-level declaration. `@rava` is the block marker,
not a repeatable content directive. Tests need only the marker and @test;
documentation completeness is not required to run a private test.

The formatter preserves comment payloads and may normalize surrounding
whitespace as already specified. Its output forms a new source snapshot and
metadata is re-extracted. Never retain old offsets after formatting. Check,
build, reference and run continue to ignore comment metadata, including malformed
markers. `doc`, `test`, and requested metadata export validate every opted-in
block in the selected project scope; errors abort that request before execution
or publication. Ordinary `explain` retains its established behavior; an explicit
`--json --metadata` request validates metadata and a metadata failure produces
diagnostics and `tooling_metadata: null` while retaining valid existing semantic
fields. CLI returns nonzero for that explicitly requested metadata failure.
`--metadata` requires explain and --json; other uses are usage errors. LSP uses the same parser and
publishes these diagnostics with source `rava-metadata`; compile results remain
independently identified.

## 4. Examples and source mapping

```text
Documentation = { markdown: String, origin: Span }
Example = { owner: SymbolRef, id: String, mode: "check" | "test" | "illustrative",
            text: String, content_digest: Digest,
            segments: [{generated_start: Integer, generated_end: Integer,
                        original: Span}] }
```

For check/test require a complete module with explicit domain and one main.
Its domain must differ from all loaded domains. Each example is checked
separately, with the already-selected public module graph plus this one bounded
ephemeral project input. It receives no access to private declarations of the
documented module. Imports and admission retain the module and Design 56 rules. Standalone
examples can use Core or admitted standard modules; project imports require a
manifest. The example source never overwrites a mapped source. No package file,
lock or source manifest is generated on disk.

Only the fenced source becomes the example input: omit fence lines and strip
the documented prefix, preserving payload and line endings. Segment maps cover
each content line including its original line ending. A diagnostic crossing
several stripped segments produces multiple original labels; a zero-width gap
maps to that content line's nearest end boundary. Generated-only anchors have
no original span and use the example block as related context. Never collapse
cross-line byte ranges across stripped prefixes into a misleading source span.

`check` type-checks every declaration without execution. `test` additionally
requires main to be monomorphic, zero-parameter and pure, with one accepted test
result shape; it executes under the same isolated runner rules below.
`illustrative` is retained/rendered with its explicit status and contributes no
checked or passing count. Documentation generation checks executable examples
but does not execute them. `rava test --doc` runs test examples and reports check
examples as checked-only; it is a separate mode from source function discovery.
Zero runnable doc tests gives no_tests even if check examples exist.

## 5. Discovery, assertions and grants

Proposed command forms reuse FILE/`--manifest PATH`, `--locked` and JSON handling:

```text
rava doc FILE|--manifest PATH [--json]
rava test FILE|--manifest PATH [--list] [--entry Domain.function] [--json]
rava test --manifest PATH --entry Domain.function --grant LABEL=NAME [--json]
rava test FILE|--manifest PATH --doc [--json]
```

Every test execution form additionally permits `--reference` and
`--timeout-ms N`. They are invalid with `--list`; `--doc` is exclusive with
`--list`, `--entry` and `--grant`. Source selector and entry/grant values follow
the existing command parser's OS-argument and exact-name rules. Names containing
spaces are passed as one shell argument, for example
`--entry 'Checks.positive result'`. There are no inferred source selectors.

The default doc output is a terminal reference; JSON exports the public view.
`explain --json --metadata` produces the local workspace view, including its
private symbols/tests. `doc --json` produces the visibility-filtered public
view with tests null. A local test run records the digest of its local export;
public documentation records the public export digest. These distinct views
share the same snapshot identity and compiler facts.
There is no default site/directory write. File selection contains one project
source; manifest selection contains every explicitly mapped project module.
Standard/dependency modules are available to resolve calls but their tests are
outside selection. A future external project model uses Design 62's owner distinction.
Test keys are `(Module, function declaration key)`; spellings are not globally
unique. Repeated annotation or duplicate declaration is an error, never a second
test. `--entry` uses existing exact entry selection and must name an annotated
function; missing, ambiguous and unannotated selectors fail discovery. Private
tests are valid test entries, without changing their source visibility or export.

```text
Test = { symbol: SymbolRef, result: "bool" | "rule" | "assessment",
         parameters: [{label: String, capability_type: TypeId}],
         effects: [String] }
```

Reject generics, arbitrary value parameters and every return type outside the
three main-note shapes at discovery. Resolve aliases by nominal type identity.
For the rule shape, the success type must be Validated<T,r>, and the failure
type exactly the existing RuleViolation<T>. There is no source-defined substitute.
In both rule and Assessment result shapes, T must be compiler-classified as
non-affine and contain no exclusive resource transitively. Reject a result
carrying a stream, affine handle or aggregate containing one at discovery.
The test body must settle such resources through ordinary consuming operations
and return one of the admitted result shapes. Its immutable non-affine result
can be retained through evidence projection and released by normal value
lifetime rules. The adapter gains no permission to copy or discard affine data.
For Assessment<T>, the runner explicitly judges its concerns; its value remains
program data and is excluded from report projection. Outcome<Bool,E>, Unit,
an arbitrary variant named Outcome, and custom failure families are unsupported
entry assertion shapes in version 1. The user writes an ordinary matching
function returning Bool to test such values.

Bool false emits a registered assertion diagnostic at the declaration; it says
the test returned false. It does not claim an executed return location or an
expected/actual value it did not observe. Rule failure and concerns use typed
Design 55 projectors, preserving fingerprints/explanations and excluding subjects.
Native and reference adapters consume the typed result directly, through their
paired internal test entry protocol; they never parse rendered stdout. The
adapter's report is the explicit assertion consumer envisaged in Design 55.
Calls to must/should elsewhere in a body retain ordinary reachability checks and
their result is not automatically reported. The body runs exactly once.

`--list` validates discovery only, creates no host and emits sorted Test records.
An empty selection returns `no_tests`, with status 1 including in list mode.
Normal runs are sequential, sorted by Module then declaration key. A request
with discovery/compile/metadata errors starts no tests. Missing grant mappings
block only affected tests; other admitted tests continue and the suite fails.
`--grant` requires one `--entry`; using grants for an unfiltered suite is a usage
error. Within that selected test, every capability label has exactly one
compatible existing manifest mapping; extra/wrong-kind/duplicate mappings use
the shared launch validation. A grants-free suite can therefore exercise all
pure tests and report effectful tests that need an explicit launch.

Host admission receives the checked Test record, selected manifest requests and
explicit mappings. It creates opaque runtime values, retaining source labels,
host/kind/generation and revocation exactly as ordinary launches do. A deterministic
test host may supply its own bounded fixture grants through this same internal
host boundary. Source metadata cannot select a host factory, fixture script,
environment switch or successful result. Public scripted-fixture configuration
and a public embedding SDK are deferred; no second host manifest is introduced.
Design 54 Arguments/Environment support requires its own identities and language
profile before a later schema accepts them.

## 6. Execution receipts, lifecycle and limits

Each test owns fresh module initialization, runtime memory, task scopes and
host resources. Function replacement data is created through ordinary program
composition; captured mutable state cannot leak between tests. CLI uses one
isolated execution process per test and the ordinary paired toolchain/runtime.
Default engine is native; `--reference` explicitly selects the reference engine.
The test adapter and report transport remain internal paired-release protocols;
this does not establish public FFI/debugger bindings.

The host supplies a 30,000 ms per-test deadline by default; `--timeout-ms N`
permits 1–3,600,000. It covers initialization, invocation and settlement, excluding
compilation. Runtime limits remain in force. Cancellation requests ordinary
settlement; after the deadline the process may be terminated. Report interrupted
execution and any uncertain external commitment; process death cannot establish
rollback. Closing/settlement failure makes completion faulted even if the
assertion passed. Native OS grants can affect external resources exactly as
ordinary explicit launches do; isolated process state does not undo those effects.

```text
TestReceipt = { schema: "rava.tests", version: 1,
  export_digest: Digest, test: SymbolRef | {owner: SymbolRef, example: String},
  engine: "native" | "reference", target: String,
  status: "passed" | "failed" | "blocked" | "faulted" | "interrupted",
  assertion: "passed" | "failed" | "not_observed",
  settlement: "completed" | "failed" | "unknown",
  diagnostics: [Diagnostic], duration_ms: Integer }
```

The suite envelope covers selection-wide results without fabricating a test
symbol:

```text
TestReport = { schema: "rava.test-report", version: 1,
  export_digest: Digest | null,
  mode: "list" | "functions" | "documentation",
  status: "listed" | "passed" | "failed" | "invalid" | "no_tests",
  discovered: [Test],
  examples: [{owner: SymbolRef, id: String,
             status: "checked" | "failed" | "illustrative",
             diagnostics: [Diagnostic]}],
  receipts: [TestReceipt], diagnostics: [Diagnostic] }
```

Arrays use the same stable declaration/example order as metadata. Discovery or
compilation errors give invalid with no receipts; export_digest is null if no
valid export exists. List mode contains discovered records, no receipts and
listed if nonempty. Documentation mode has no discovered function tests; examples
records the compile/proposed disposition, and receipts covers only executed
mode-test examples. Zero runnable examples gives no_tests, even when examples
contains checked-only entries. Source suites put their selected entries in
discovered. A nonempty execution suite is passed only under the completion rule
below; otherwise failed. Selection-wide diagnostics describe absent tests or
failed setup. No acquired resources means settlement completed for a blocked
test; failed admission after acquisition requires normal rollback/settlement.

Child stdout/stderr use separate pipes from the paired typed-result transport.
The parent drains both concurrently, counting bytes with checked arithmetic;
each stream admits 65,536 bytes per test. The first excess byte records E_LIMIT,
requests cancellation and marks the test faulted, retaining unknown external
commit/settlement if forced termination occurs. Capture at most the allowed
bytes, keep them host-private only until that test completes, then discard them.
Default reports contain stream name, admitted/observed byte counts and the limit,
excluding captured payloads; they never interleave child text with CLI JSON.
No source annotation authorizes disclosure or raises this host cap. Test result
transport has its own 64 KiB serialized diagnostic allowance under Design 55;
invalid, absent or oversized typed messages are a fault, not an assertion result.
Rendering/report limits retain a truncation marker and cannot award a pass.

Receipts are separate from deterministic metadata; duration and host execution
facts do not enter source/symbol identity. Native/reference results are compared
by assertions, typed diagnostics and settlement, excluding elapsed duration and
process-local handles. A suite passes only with at least one runnable test and
every selected test passed with completed settlement. A checked-only example,
blocked test, truncated report, unavailable API or absent test is never a pass.
Status 0 means that suite condition; status 1 means a discovery/test/host failure;
status 2 is invalid command usage, matching the command family's policy.
A nonempty successful list request returns status 0 without execution.

Retain diagnostic projection limits from Design 55 (64 facts, 128 edges, eight
cause levels, 32 KiB UTF-8 fields, four parents per fact). Existing analysis and
renderer limits remain active. Additional metadata admission bounds are:

| Input/output | Bound and failure |
| --- | --- |
| Opted-in comment block | 64 KiB original bytes; reject oversize at marker. |
| Metadata blocks and exported symbols | 16,384 each per request; reject the first excess record. |
| Examples | 32 per declaration, 1,024 total; 64 KiB each, 4 MiB total extracted bytes. |
| Selected tests | 4,096 including runnable doc examples. |
| Export bytes | 16 MiB canonical JSON; stop counting before additional allocation and publish no partial export. |
| Type/signature graph | Existing compiler/core type-depth/fact bounds plus 65,536 shared type rows. |

Validate counts/lengths before allocation, checked integer arithmetic throughout.
Traversal is O(source bytes + annotation bytes + checked nodes); sorting is
O(n log n); serialization is O(export bytes). Examples repeat bounded compiler
work per example; reuse immutable dependency snapshots without claiming constant
compile cost. Bound each ephemeral example graph by the existing project and
standard limits including the added source. Cache in existing rava-tooling
analysis/source LRUs (currently 32 analyses/1,024 sources); evictions retain only
snapshots actively owned by a request. Publish nothing from an incomplete export.

## 7. Human and structured diagnostics

Extend the existing catalog with code `E_METADATA` and reasons
`metadata.version`, `metadata.attachment`, `metadata.directive`,
`metadata.reference`, `metadata.limit` and `metadata.stale_source`. Each uses
existing Syntax, Requirement, Budget or Source facts as appropriate and the
exact offending original span. Use code `E_TEST` with reasons
`test.entry`, `test.no_tests`, `test.assertion_false`, `test.rule_violation`,
`test.concerns` and `test.interrupted`. Entry/no-tests reports use checked
signature or selection facts; false uses the declaration and observed false;
rule/concern reports use the Design 55 typed projector. Interruption reports
observed deadline/process state and unknown settlement when applicable.
Grant, source, compiler, limit and cleanup diagnostics retain their existing
owning codes/reasons, attached to the test receipt. Execution faults stay R011.

Examples of human headlines are “This test returned false.”, “No tests were
found in the selected project modules.” and “This documentation block needs a
declaration immediately after it.” Render them through Design 47, with the
relevant source excerpt and useful next action. Exact sentence wording can
improve independently of reason IDs and typed facts. Tools never generate
expected values, full-population counts, subjects or failure causes from those
headlines. JSON/LSP/terminal retain the same reason and evidence; narrower
presentation can remove protected fields but cannot add observations.

## 8. Acceptance cases

| Case | Required observation |
| --- | --- |
| Compiler authority | Editing prose cannot change labels, effects, visibility, type layout or availability. Renamed parameters appear identically in CLI and LSP. |
| Source fidelity | Unicode scalar/UTF-16/byte distinctions, CRLF and combining marks map exactly; stale hash/revision, multisegment examples and missing sources never borrow another file's span. |
| Origin/privacy | Aliases share identity; relocated project/standard sources preserve logical identity; forged Standard/publisher fields rejected; private tests/layouts/prose excluded publicly. |
| Determinism | Repeated export and reordered discovery produce identical canonical bytes; parameter/case order remains significant; documentation edits change metadata/source hashes only. |
| Annotation lifecycle | Unsupported version, duplicate directive/example, detached block and malformed field fail relevant tools; unchanged check/build/run and formatter payload preservation verified. |
| Public examples | Public import succeeds, private helper access fails, colliding domains fail, illustrative samples excluded, check never executes, pure test executes once; no lock/source writes. |
| Assertions | true/false; exact must perfect/imperfect; empty/nonempty should concerns; forged names/generic/custom Outcome rejected; explicit matching covers codec domain failures. |
| Discovery | All mapped project modules, private tests, zero tests, duplicates and exact selector; imported standard/dependency tests excluded. |
| Authority | No/extra/duplicate/wrong grant, revoked/foreign grant, source attempts to construct grant; deterministic host fixture grants and OS mappings share admission checks. |
| Isolation/settlement | Affine return payload rejected; per-test initializers run once; no Cell/task/handle leak; primary failure plus cleanup failure retained; deadline interruption/unknown commit preserved. |
| Presentation/parity | Same Diagnostic/Explanation facts in CLI/JSON/LSP and both engines; false declaration anchor; subjects/raw codec keys/credentials absent; truncation visible. |
| Console/report transport | Separate stdout/stderr/result channels, 65,536/65,537-byte cases, hostile JSON-looking output, simultaneous writers, bounded host-only capture and typed-message failure. |
| Bounds | Each bound and bound+1, recursive type sharing, adversarial block/fence/type shape; error before partial export or resource acquisition. |
| Composition | A Design 60 decode with missing/null/wrong field returns its typed failure, caller matches explicitly, test reports result using shared evidence and source identities; no reflected codec derivation. |

The implementation supplies focused compiler, source, tooling and host tests for
each row.
