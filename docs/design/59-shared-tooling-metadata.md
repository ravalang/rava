# Design 59 — Shared tooling metadata

**Status:** Implemented in Rava 0.0.2: `rava explain --metadata`, `rava doc` and
`rava test`. It is the common tooling contract for documentation, tests and
library help, and builds on Designs [54](54-configuration-and-authority.md),
[55](55-failure-and-evidence-contracts.md), [47](47-contextual-diagnostics.md)
and [56](56-bundled-standard-library.md). The
[contract annex](59-shared-tooling-metadata/CONTRACT.md) specifies the wire
shape, attachment grammar, discovery, limits and test cases.

## Problem

The compiler already owns resolved symbols, types, effects and original source
snapshots. CLI explanation and editor analysis expose those facts, while library
operation contracts, examples and test intentions remain separate documents.
Adding documentation, testing and library help independently would duplicate
signatures, lose source identity and give different answers about availability.

## Decisions

**1. Extend the existing compiler-to-tooling path.** `rava-tooling` joins checked
compiler/catalog facts with author documentation from the same immutable source
snapshot. One versioned export serves CLI, LSP and documentation. Signature,
labels, type identities, effects, visibility and actual availability come from
the compiler and verified catalog. Authors supply meaning, origin, absence,
failure, authority, lifecycle, cost, compatibility and verification prose.
Missing information is recorded as incomplete; a complete record means all
required fields are supplied. Test and release results are recorded separately.

These JSON records are structured tool interchange. They introduce no Rava
reflection operation, application metadata type, trait or effect. Existing
`rava explain --json` fields and behavior retain their meaning; explicit
`--metadata` adds a `tooling_metadata` object with its own schema version. Internal Rust APIs keep
their paired-release boundary.

**2. Retain exact source identity and existing module ownership.** Every exported
span is a half-open range of original UTF-8 bytes paired with a source digest.
The analysis identity covers all checked sources, interfaces, configuration and
toolchain identity. FileId/revision and editor version remain local handles.
LSP derives UTF-16 positions from the retained snapshot. Consumers reject stale
navigation or edits; they can display an explicitly historical reference.

Project identities follow the module rules. Standard identities follow Design 56.
Metadata cannot confer Standard origin, native admission or authority. Design 62
owns external package/publisher identities. Portable public exports exclude absolute host paths, private
declarations and hidden layouts; local authorized inspection retains its existing
visibility. A public signature referring to an inaccessible type carries an
opaque compiler identity, without making its representation discoverable.

**3. Attach documentation in opt-in source comments.** A contiguous block of
`##` comments beginning `## @rava 1` immediately precedes its declaration.
Markdown prose and fixed contract directives have one source owner. Signatures
are generated from the checked declaration. Ordinary comments, execution and
formatting retain their meaning. Malformed opted-in metadata fails metadata,
documentation or test requests; check/build/run still treat it as comments.
The LSP reports metadata diagnostics separately from compilation diagnostics.

An `@example ID check|test|illustrative` directive introduces a fenced complete
Rava module. `check` validates it as a public consumer; `test` additionally runs
its pure main and consumes its assertion result. `illustrative` remains visible
as unverified prose and is excluded from executable counts. Imports use
the selected package graph; no search, dependency fetch or lock update occurs.
Source mapping retains each original comment-line segment. There is no new
project manifest or sibling signature file.

**4. Discover tests as ordinary functions.** `## @test` marks a monomorphic
function. Discovery reads the explicitly selected project source or manifest
modules, including private tests; it does not scan directories or run dependency
tests. Test entries consume one of three checked return shapes:

| Return shape | Runner assertion |
| --- | --- |
| `Bool` | true passes; false fails at the test declaration. |
| `Outcome<Validated<T,r>,RuleViolation<T>>` | perfect passes; imperfect reports the existing rule evidence. |
| `Assessment<T>` | no concerns passes; any concerns fail with their existing evidence. |

This is the runner's explicit assertion policy. `must`, `should`, matching and
unused-Outcome checks remain ordinary language operations. Tests of other typed
failures match them explicitly and return Bool. A result cannot be accepted merely
because it is named Outcome. The runner never prints a subject or reruns a rule. Rule/Assessment payloads
must be non-affine; tests settle exclusive resources before returning.

**5. Hosts supply test grants; each test owns an isolated launch.** Zero-parameter
tests need no grant. Other parameters must be existing, supported capability
types supplied by the selected host. CLI grant mappings use the existing launch
manifest and require explicit selection of one test entry. Missing authority
produces a blocked result and a failing command. Imports, annotations, paths and
fixtures cannot construct grants. Test replacements remain ordinary functions
and records supplied by application composition.

Each selected test has fresh module initialization, runtime and host lifetime.
Run tests in stable order; settle tasks and resources before recording completion.
Engine exhaustion, timeout and cleanup faults remain distinct from an assertion
failure. Test reports use `Diagnostic`/`Explanation`, Design 55 projection bounds
and Design 47 presentation. Empty discovery is an explicit `no_tests` result,
never a successful suite.

## Shape, ownership, lifecycle and cost

The version-1 export contains `inputs`, `sources`, `symbols`, `operations`,
`examples` and an optional local `tests` view. A symbol reference includes the
analysis identity, module origin and declaration key; operation fields retain
their author-source span. Compiler maintainers own semantic facts; library
maintainers own prose/examples; the host owns grants and execution receipts;
tools own projections. None can rewrite another owner's facts through a metadata
field. Runtime test results and support/provenance records are separate evidence
documents tied to the export digest; source annotations cannot award a passing
test or a support promise.

Changing a declaration, comment, dependency or profile invalidates the affected
metadata snapshot. Removal removes its current record; historical artifacts keep
their original identity. Documentation-only changes leave the public interface hash unchanged while
changing source and metadata digests. Existing
projects need no annotation migration; records start with documentation absent.

Extraction is linear in source/comment bytes plus checked declarations. Sorting
costs O(n log n); recursive type sharing uses table references. The annex bounds
blocks, examples, records, serialized output and test execution. Metadata uses
the existing bounded analysis cache rather than retaining an unlimited source
history. Limit exhaustion gives a diagnostic before publication.

## Deliberately not in this cut

Native debugger/value bindings and a public tooling SDK depend on Design 61.
Design 62 owns external resolution and package identity; publisher and support
policy belong to the stewardship design. Fixture scripting, property generators,
benchmarks, coverage and a streaming assertion sink need their own contracts. This cut supplies
test discovery, entry assertions and host admission. Richer rule population
traces require the separate representation change identified in Design 55.
Hosted docs/search and publication remain service work; this design supplies
their deterministic, visibility-filtered input.

## Consequences

| Area | Change |
| --- | --- |
| Compiler/package/catalog | Expose checked public declaration/type records and existing origins; preserve interface hashing and source ownership. |
| `rava-tooling`, source mapping | Extract opted-in metadata, validate attachment, assemble export, map example segments and invalidate caches. |
| CLI/LSP | Share metadata for docs/help/hover; add `doc` and `test`; preserve existing JSON fields and source/edit restrictions. |
| Runtime/reference/codegen/host | Paired internal test entry/result adapter, isolated launches, explicit host mappings and settlement receipts. |
| Diagnostics and guides | Register metadata/test reason schemas under the existing catalog; describe the commands and comment format. |
| Library/domain authors | Attach operation rows to declarations; codecs (Design 60) retain explicit codec records and Design 55 failures. |

## Tests

Tests require byte-exact Unicode/CRLF locations, alias/origin identity,
stale-cache rejection, private-layout exclusion, deterministic exports, unchanged
executable semantics, annotation errors, every assertion result, zero discovery,
missing/forged grants, isolation, cleanup and native/reference parity. The annex
gives concrete cases.
