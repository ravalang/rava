# Design 69 — Evidence and identity binding

**Status:** Part of [Design 69](../69-e02-application-and-tooling.md). This binds Design 55's schema-4 extension
to Design 59's portable identities. The accepted diagnostic families, source
anchors and projection semantics remain in force.

## Shared identities

Module and SymbolKey are exactly the Design 59 records. One additive amendment
to Design 59's declaration-kind list is explicit here: add `builtin` for
catalog-owned types that have no source record/variant/alias declaration. Int,
Number, Bool, String, Unit and List use that kind and their canonical Core names.
Registered actual record/variant declarations retain those kinds. Function types
retain their function form. This avoids inventing a source declaration for a
primitive. Metadata schema 1 has not shipped; its first implementation includes
this added kind. The catalog digest covers these canonical type keys as well as
its operation records. No new Rava source declaration syntax is introduced.

For evidence, define an inline form of Design 59's normalized type: replace its
document-local TypeId references with recursively inline type forms. Nominal
layouts are never unfolded. Keep named declarations, ordered type arguments,
function parameter labels/effects, parameter owner/ordinal and validated-rule
identity/fingerprint exactly as checked. This representation can be constructed
without publishing a metadata Export.

```text
PublicTypeIdentity = { snapshot: Digest | null, form: InlineType }
PublicCaseIdentity = { snapshot: Digest | null, key: SymbolKey }
PublicOperationIdentity = { snapshot: Digest | null, key: SymbolKey }
InlineType = <Design59 Type.form with inline type references>
           | {kind:"opaque", token: Integer}
```

Case keys have kind case and an owner-qualified name; operation keys have kind
function. Snapshot is required if any contained key has project/standalone origin,
including keys nested in arguments, function types, parameter owners or rules.
It is the hash of the same compiler-produced Inputs as metadata. Core-only and
Standard-only identities can use null: catalog/bundle identities already pin
their declarations. A projector never invents a snapshot from display text.

A private type retains its exact identity internally. Its public evidence form
is only `{kind:"opaque",token:N}`, where N starts at zero and follows first
visited private identity order within this one report. Repeated private identity
uses the same token. It reveals no private name, member, generic arity or argument.
A public generic outer type preserves its public arguments, with opaque tokens
in private argument positions. Public types whose layout is opaque still retain
their public nominal identity and `opaque:true`; those are distinct cases.
Unknown private identity has an Unavailable omission, not an invented token.

Identity strings and rule names/fingerprints are atomic. Protected identity is
omitted with a Protected marker. An over-budget identity is omitted with Limit;
neither is clipped or renamed. The outer registered diagnostic reason/code/family
remains even if its optional identity fact cannot be retained. Portable metadata
privacy and diagnostic disclosure are checked separately; local visibility does
not authorize arbitrary payload disclosure.

## Schema-4 additions

Keep existing fact fields and Explanation.causes. Each new fact value has the
lowercase snake-case discriminator below and exactly the listed fields. Nested
enum tags also use lowercase snake case; optional fields are explicit null.

| kind | Fields |
| --- | --- |
| failure_reason | type_identity; case_identity |
| failure_context | operation; origin (producer/caller); context_type |
| write_progress | state ({kind:no_write}, {kind:partial_write,bytes:Nat}, or {kind:commit_unknown}) |
| service_progress | state (not_submitted/rejected/acknowledged/unknown); receipt_present |
| persistence_progress | completed (accepted/written/durable) |
| rule_result | name; fingerprint; passed |
| population_observation | visited; satisfied; failed; extent (complete/prefix); total |
| related_failure | relation (cleanup/concurrent); root_fact |
| evidence_omitted | cause (limit/protected/unavailable); amount |

All quantities typed Nat here are canonical decimal JSON strings: `0` or a
nonzero digit followed by digits, with no sign, exponent or leading zero. Source
byte indexes and local fact indexes retain their existing integer encodings.
Validate Design 55's arithmetic, receipt, knowledge, graph and extent invariants.
Unknown fields/discriminants, invalid decimal syntax, unsupported version and
broken identities/references are explicit compatibility/validation failures.

Add `clipped_fields: [String]` to serialized Fact, empty when no field was clipped.
Each entry is a path relative to that fact's value, beginning with `/`; escape
`~` as `~0` and `/` as `~1`. Sort and deduplicate paths. A path must identify a
retained free-text field whose scalar-prefix clipping actually occurred. Identities,
numeric quantities and discriminants cannot be named as clipped fields.

Producer-provided free text in new library reports stops at 4,096 Unicode scalars
and is admitted against the shared 32 KiB aggregate field budget before allocation.
Diagnostic message/notes retain their String wire fields; a schema-4 diagnostic
adds `presentation_clipping:{message:Bool,notes:[Bool]}` with exactly one flag
per retained note. Existing bounded static messages have false/empty flags.
Field and presentation clipping is recorded by the producer, not guessed later
by a renderer. All diagnostic sinks receive the same sanitized retained object.

## Bounded builder and omission ordering

Retain Design 55's root-first, declared-order depth-first traversal, eight levels,
128 causal edges, four parents and 32 KiB field budget. Track graph sharing by
producer identity; do not infer causality from timestamps or prose. Related
cleanup/concurrent failures remain separate relation facts.

A report with no omission may contain 64 ordinary facts. On the first omission,
reserve three terminal slots and keep at most the first 61 ordinary facts. Any
optional suffix removed by that reservation itself records Limit. Append at most
one EvidenceOmitted for each observed cause, in order Protected, Unavailable,
Limit. Unused slots remain unused. Reserve the small marker field budget before
admitting optional fields, while preserving the required root/outer reason.

Once bounded traversal stops, do not visit the discarded suffix to classify or
count it. Omission amount is exact only when every component is a complete,
public, producer-certified count; otherwise it is null. Protected omissions do
not reveal their cardinality. A quantity too large for the remaining encoding
budget contributes an unknown Limit omission without decimal expansion.

Finalize fact indexes after optional suffix removal; remove incident edges and
require every RelatedFailure target to precede that referencing relation. No
dangling/self/cyclic edge is published. The three marker causes are never folded
into a differently named cause. Allocation exhaustion remains R011; its pre-reserved
minimal fault path cannot recursively invoke the failing builder.

## Typed producer coverage

The retained [inventory](../../../fixtures/evidence/reason-families.json) pins baseline source
hashes and enumerates 31 current variant families / 113 cases, three record reason
families (RuleViolation, DuplicateKey, BatchIssues), Concern and a scalar fixture.
It separately preserves 188 existing diagnostic reason registrations and 19 Rust
condition enums. Those are different inventories and retain separate coverage.
Add ArgumentIssue's four cases and FieldIssue's eight cases, the Failure wrapper
and CodecContext projector.

For each reason family, maintain an exhaustive typed match with its registered
public fields, protected fields, typed causes and related results. Unknown E/C
does not acquire generic introspection. Domain adapters explicitly select their
known projectors/context fields. File write/service/persistence/task settlement
facts remain separate and can be emitted only from actual retained observations.
RuleViolation/Concern emit rule evidence with no subject and no fabricated
population trace. BatchIssues retain indexed independent failures.

The implementation ledger links every family/case to its adapter and test. The
existing language-wide diagnostic gate continues to cover its registered reasons;
new launch/init/metadata/test producers are added explicitly. Privacy sentinels
cover values, subjects, partial content, keys, URLs, foreign messages, receipts,
credentials and protected source excerpts. Coordinates-only sources retain valid
original identity/byte positions without retained excerpts.

## Runner transport size and semantics

Design 59's 64 KiB result limit applies to encoded bytes, including escaping and
structure. A 32 KiB field budget alone does not guarantee it. The transport sink
counts output against its actual bounded buffer before publishing a frame. It
may narrow optional evidence through the same builder with a Limit marker while
retaining the assertion state and root reason. If the mandatory frame cannot fit,
use the bounded protocol-fault path. Do not allocate an arbitrarily large String
and then test its length, emit a partial frame or turn truncation into a pass.

The test body and predicates are never rerun for evidence. Native/reference
transport carries the same sanitized facts and exact original source map.
Final assertion and settlement states remain separate; invalid transport is a
fault even when a user function returned true.

## Required boundary checks

Test all 61/62/63/64/65-fact cases, first omission after 64 retained rows, all three
causes, unknown suffix cardinality, protected counts, shared causes, trimmed
relations, field/depth/edge limits, atomic identity overflow and huge Nat values.
Verify public generic/private argument identities, primitive kinds, Standard
bundle distinctions and every project-origin snapshot requirement. Exercise
non-ASCII/CRLF/tabs and missing/protected snapshots through CLI, JSON, LSP and
test receipts. Mutation checks must reject a removed producer case, disclosed
protected field, false completed state and schema/version disagreement.
