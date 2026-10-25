# Design 81 — Source concepts and shared contracts

**Status:** Implemented in Rava 0.0.2: closed types, private fields and selected
comparison, with the [source concepts guide](../guides/SOURCE-CONCEPTS.md). It
gives [Design 80](80-concepts-types-and-representations.md)'s concepts their
source spelling, comparison account and shared representation. The exact
native-resource bridge, Time/Files operations, generation and runtime
descriptions are separate. Comparison clauses have inline, standalone and grouped
spellings (S1).

The [source contract](81-source-concepts-and-shared-contracts/SOURCE.md),
[shared contract](81-source-concepts-and-shared-contracts/SHARED.md), and
[test matrix](81-source-concepts-and-shared-contracts/QUALIFICATION.md) are
normative parts of this design.

## Problem

Design 80 establishes what a protected concept means. Implementers still need
one spelling, one account of generic comparison, and one representation shared
by the compiler, core verifier, runtime and tools.

The current runtime compares records and collections structurally inside Rust.
Adding a key to type metadata alone would leave sets, dictionaries and nested
records using the stored representation. Current tooling exports also cannot
describe a record with visible fields and an owner-only constructor. These
boundaries must change together.

## Decisions

**S1. Keep one type boundary and comparison contract, with explicit source placement.**

```rava
public closed type Day has
  ordinal of Int
  supports order using function day key

def day key(from day of Day) ret Int =
  return day's ordinal

public type Account has
  name of String
  and private reference of Int
```

`Day` is an illustrative local concept, separate from the pending Time API.
Its owner supplies public factories and observations as ordinary functions.
The comparison clause is optional and names one pure owner function. It can
appear last inside the type, stand separately as `Day supports order using
function day key`, or appear under a separate `for Day` block. These are alternate
placements of one association; a repeated association reports both locations.
A closed type without a comparison selection supports neither equality nor order.
An ordered key supplies both. `Account.name` remains readable; construction
requires its owner's factory because `reference` is private.

`closed` and `private` are contextual. Existing identifiers with those spellings
remain valid. Closed variants support the same comparison placements. Aliases
retain their target's identity and permissions.

**S2. Keep generic comparison explicit and finite.** A selected function has one
parameter of the owning type and a one-to-one mapping of its generic parameters.
Its existing `where Item supports …` constraints determine which instantiations
support comparison; they do not restrict constructing the type. The key result
must establish its comparison capability without depending on the same selected
obligation again. Ordinary recursive structural equality remains available.
This finite-support rule is an additional source decision of this design.
Types storing functions remain comparison-ineligible in this revision because
function types do not establish the safety of captured state. Task transfer keeps
its existing capture-aware checking.

**B1. Preserve one checked account of identity and access.** Extend existing type
metadata with construction/member access, selected comparison and inferred
safety. Source ownership comes from the verified module/source map. Generics,
aliases, lowering helpers and imported names preserve that owner. Hidden resource
and task restrictions remain visible to the compiler.

**B2. Execute selected comparisons as ordinary verified Rava core calls.**
Generate concrete comparison helpers and the affected collection algorithms.
The left key runs, then the right key, once per comparison. Nested values use
the same dispatch. Existing runtime kernels remain for types whose comparison
graph contains no selected key. Generated helpers have checked recipes and
narrow representation access. Existing work, allocation and cancellation limits
remain enforced.

**B3. Version the semantic projection and execution contract.** Tooling schema 3
adds the new facts and explicitly identifies the active identity format.
Source readiness uses today's project identities. Design 62's package-instance
identities activate through its own unit. Internal interface records move to
version 2; compiler/runtime semantic registration gains a paired version 1
contract and link guard, including for programs using no standard-library calls.
The delivered bridge schema 2 and its existing bindings remain unchanged.

## Boundaries and consequences

This source foundation covers closed records/variants, selective field privacy,
comparison, transitive safety, tools and complete execution integration. It also
applies the owner boundary to private variants exposed through aliases.
It preserves current Rule/Validated composition and adds no automatic validation.

Exact native resource registration still needs acquisition, borrowing, consuming,
tracing, transfer and settlement records for each admitted kind. Splitting that
part of B prevents source closed types from depending on unrelated pending
bridge operation mechanisms. CivilDate and TemporaryDirectory consume the shared
facts when their native/domain contracts are ready. Generator APIs and public
runtime descriptions are subsequent consumers of these facts.

| Area | Change |
| --- | --- |
| Specification, parser, formatter, Tree-sitter | Contextual declarations, three equivalent comparison placements and exact source spans |
| Elaboration, generics and package linking | Owner checks on every representation path; selected capability checking |
| Shared source/core metadata and verifier | Type facts, source provenance, comparison plans and checked helper recipes |
| Reference engine, runtime and native generation | Helper execution, work accounting, runtime guards and paired registration |
| Tooling, LSP, docs, interfaces and caches | Schema 3 projection, filtered layouts and interface version 2 |
| Release and migration material | Private-variant alias correction, closed-type compatibility and artifact pairing |

Private key/body changes invalidate executable dependencies. Key selection,
visibility or signature changes also invalidate public semantic interfaces.
Adding private storage may leave a public projection unchanged while changing
the internal layout digest. A new nominal declaration remains an identity change.

## Tests

The shared shapes come first, then syntax/tooling, checking and execution against
those exact records. The test matrix covers complete programs as well as direct operations:
protected generic/recursive concepts, comparison inside collections, evidence,
privacy across modules, malformed core, public metadata and both engines. The
final gate includes editor/WASI delivery, package/cache checks, both supported
platforms and an extracted release.
