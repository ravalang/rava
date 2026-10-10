# Design 55 — Exact composition and evidence contract

**Status:** Part of [Design 55](../55-failure-and-evidence-contracts.md), implemented
in Rava 0.0.2. Mathematical type notation describes the interfaces.

## 1. Typed composition

```text
Failure<E,C> = record { reason: E, context: C }

PersistContext<A> = record { result: A, destination: RelativePath }
PersistIssue<A> = variant {
  WriteFailed(Failure<FileWriteIssue, PersistContext<A>>)
}

CleanupResult<X> = variant { Completed | Failed(X) }
InterruptedUse<E,C,X> = record {
  primary: Failure<E,C>,
  cleanup: CleanupResult<X>
}
```

Only `Failure<E,C>` is a shared public type. `PersistContext`,
`PersistIssue`, `CleanupResult` and `InterruptedUse` show shapes owned by an
operation's domain; they are not four additional standard-library abstractions.
Resources define whether cleanup ran, was unnecessary, succeeded or failed in
their own result. A resource with a meaningful unattempted cleanup state must
name that state rather than using `Completed`.

The [composition example](COMPOSITION.rava) uses a local ordinary record named
Failure and an explicitly supplied typed function. It checks that this shape
fits the existing rank-1 type system; the bundled `Rava.Failure` import is separate.

The record constructor stores its arguments once in written order and projects
them unchanged. It creates no report, reads no clock, records no stack and
performs no I/O. Its ownership/transfer behavior follows that of E and C. It
does not make affine payloads copyable or transferable.

Mapping E into a different type F is an ordinary explicit match. The mapper
chooses whether the old reason becomes an F payload; a projector does not perform
this mapping. A function returning `Outcome<T,Failure<E,C>>` cannot use `?` on
`Outcome<U,E>` until it has explicitly constructed the matching situation type.

An empty context is `Unit`; an optional context field uses `Option`. Missing
context means no observation was supplied. Causes are the nested typed reasons
selected by the projector, not an inferred chronological relation. Multiple
independent failures remain indexed results or named fields, as in existing
batch/task contracts. The report distinguishes causal links from concurrent or
cleanup-related failures.

## 2. Report schema extensions

Extend the existing `FactValue` sum with these variants; retain `Fact`,
`Knowledge`, source spans, existing fact kinds and `Explanation.causes`.

```text
FailureReason {
  type_identity: PublicTypeIdentity,
  case_identity: Option<PublicCaseIdentity>
}
FailureContext {
  operation: Option<PublicOperationIdentity>,
  origin: Producer | Caller,
  context_type: PublicTypeIdentity
}
WriteProgress { state: NoWrite | PartialWrite { bytes: Nat } | CommitUnknown }
ServiceProgress {
  state: NotSubmitted | Rejected | Acknowledged | Unknown,
  receipt_present: Bool
}
PersistenceProgress { completed: Accepted | Written | Durable }
RuleResult { name: String, fingerprint: String, passed: Bool }
PopulationObservation {
  visited: Nat, satisfied: Nat, failed: Nat,
  extent: Complete | Prefix,
  total: Option<Nat>
}
RelatedFailure { relation: Cleanup | Concurrent, root_fact: FactIndex }
EvidenceOmitted { cause: Limit | Protected | Unavailable, amount: Option<Nat> }
```

Public identities use the existing module/declaration/operation identities, with
the qualified public spelling for display. Package-instance identity is added by
Design 62; spelling equality alone cannot merge nominal types from distinct packages.
These are structured schema fields, not a new reflection API. Each producer
registers its exact schema and semantic meaning in the diagnostic catalog.
Variant reasons have a case identity; record and scalar reasons have absent
case identity. RuleViolation, DuplicateKey and String reasons retain their
actual type identity without an invented variant. Arbitrary scalar contents
remain protected unless the typed projector explicitly selects a public field.

Only `PartialWrite` carries a verified written count. A content hash or receipt
identifier stays protected unless its owning schema explicitly approves export.
`ServiceProgress.Acknowledged` requires a retained typed receipt and
`receipt_present=true`; other states have `receipt_present=false`. The report
may acknowledge the existence of a receipt while omitting its payload.
`PersistenceProgress` records the level actually completed, independently of
the operation's requested level or later interruption.

`PopulationObservation` requires `visited=satisfied+failed`. Complete requires
`total=present(visited)`; Prefix permits absent total or a known total at least
visited. A prefix can have visited the last element without proving that the
enclosing computation completed. No observation field is fabricated from a
generic RuleViolation. Existing RuleViolation/Concern projects `RuleResult` and
rule identity only. Absence of `PopulationObservation` has the exact meaning
"this value contains no recorded population observations."

`Knowledge::Established` means established by the producer within its contract;
caller context uses its separate origin. Neither provenance nor a freely
constructed report grants authority or manufactures a `Validated` value.
Conflicting and incomplete observations retain their existing Knowledge states.

Advance the existing explanation/analysis schema from 3 to 4 when these fields
ship. Existing fields/codes/ranges preserve their meanings; the new Nat encoding
applies to the new facts defined here. Version 4 readers validate the declared
variant and required fields; unsupported versions produce an explicit tooling
compatibility result. The release migration documents the new fields for JSON
consumers. Existing LSP protocol fields retain their standard representations.

## 3. Projector operation contract

The following is an implementation interface, with borrowing shown explicitly;
Design 59 defines its public tooling exposure.

```text
ObservationOrigin = record {
  operation: Option<PublicOperationIdentity>,
  source: Option<SourceSpan>,
  supplied_by: Producer | Caller
}
project<E>(reason: &E, origin: Option<ObservationOrigin>,
           policy: DisclosurePolicy) -> Diagnostic
```

For each E, the owning library implements an explicit typed projector. Its fixed
input type and exhaustiveness checks follow every public case. Projectors are
pure and bounded: they cannot read ambient environment, perform I/O, retry,
mutate the reason or call arbitrary user predicates. Domain code selects the
projector explicitly; a universal object conversion or typeclass is unnecessary.

For `Failure<E,C>`, the domain adapter selects known fields from C, calls the
projector for E and adds caller context. Unrecognized C contributes its public
type identity and an omitted-evidence marker, with no value introspection. A
standard generic wrapper cannot infer the semantic meaning of arbitrary C.

The origin is supplied explicitly: a FileWriteIssue value alone cannot establish
whether save or replace produced it. Missing operation/source information remains
absent; a projector never captures a stack or infers an origin from reason prose.
The caller supplies an immutable original source span when one is known. A
producer-provided exact operation site takes precedence for that operation;
caller context adds a related span rather than replacing it. No span is derived
from transformed output. Missing snapshots retain identities and byte offsets
and leave derived positions unavailable under Design 47.

Projectors construct the root reason first. They then visit typed cause payloads
depth first in the owning variant/record's declared order, followed by caller
context and related independent failures in their recorded order. Fact indices
refer to this immutable order. Existing causal-graph validation rejects dangling
edges, self edges and cycles; a repeated shared cause references its existing
fact. Cleanup and concurrent relations do not become causal edges.

New library evidence projection limits are 64 facts including root/omission
markers, 128 edges, eight cause
levels including the root, four causal parents per fact and 32 KiB aggregate
UTF-8 field content. The field-content budget counts string bytes and numeric
encodings, including arbitrary-precision Nat values, before allocation. Use the
exact decimal representation in the versioned schema, encoded as a decimal
string so consumers cannot silently round through an IEEE-754 JSON number.
Determine whether a number fits from its magnitude with bounded work before
allocating its decimal expansion. Keep the exact number or omit its whole fact
with an omission marker; never clamp, approximate or truncate a quantity.
The fact/edge limits separately bound structural encoding overhead. Preserve the
root reason's required facts before admitting optional context and cause details;
the existing compiler report/analysis limits are unchanged.
Reserve the last fact for an omission marker when necessary.
Individual free-text fields stop at 4,096 Unicode scalars, on a scalar boundary;
retain an explicit clipped flag in serialized evidence. Identity strings are
atomic: omit a fact containing an over-budget identity and record omission
rather than changing its identity by clipping. The outer reason code and family remain.
Existing stricter source/diagnostic budgets also apply.

Count the visited graph only; omit with `amount=absent` if counting the rest
would exceed the same bound. Rendering source excerpts retains the existing
120-column budget. Allocation failure follows R011; a pre-reserved minimal fault
report retains a static code without recursively invoking the failing projector.

## 4. Disclosure and consumers

A registered projector labels each selected field Public or Protected; an
unclassified field is Protected. Public fields include operation/type/case
identities and schema-approved structural observations. The owning contract
decides whether counts or target names reveal protected information. Disclosure
policy is `PublicOnly` by default; sink configuration may further suppress fields.
There is no "show all" policy that bypasses a grant.

Applications that intentionally disclose ordinary context values select and
render those fields explicitly. Protected credentials still require their
authorized export operation. Rava provides no implicit secret detection for an
ordinary String; native adapters must classify external data before constructing
Public fields. Raw foreign messages, request/response bodies, headers and full
URLs are never copied by the default projector. Catalogued safe codes map to
registered descriptions; an unknown code is emitted as an escaped opaque code.

Public report serialization never contains omitted protected values, including
hidden JSON fields, causal nodes, debug strings or retained source excerpts.
SourcePresentation coordinates-only behavior applies to protected source input.
Snapshots retained for presentation contain only the permitted excerpt.

Consumers receive that same sanitized Diagnostic. CLI/LSP preserve semantic
facts while laying them out; JSON emits the structured facts; logging adds its
explicit event metadata outside the diagnostic; assertions add test identity
and expected success/failure outside the projected reason. Severity belongs to
the caller's context: a handled failure can be an informational log event and
a failed assertion can be an error. Severity never changes the underlying E.

## 5. Migration and tests

Existing Outcome, RuleViolation, Concern, Assessment, WriteState and CommitState
layouts remain unchanged. `SafeDiagnostic` remains the code-bearing foreign
fallback; it is not widened into an arbitrary native error container. Existing
rendering is switched to projectors family by family with diagnostic-catalog
coverage. Public consumers belong to Design 59 and an observability design; their
unavailable status stays explicit until they exist.

| Test | Required outcome |
| --- | --- |
| Exact cause and context | A high-level variant retains its original FileWriteIssue and completed analysis; matching still distinguishes every original case. |
| Every reason representation | Variant, record and scalar reasons project their actual type; only variants carry a case identity. Unknown producing operations and source origins stay absent. |
| Explicit propagation | `?` accepts equal E; E to Failure<E,C> and E to another domain require explicit construction. |
| Ordinary rule values | Discarded must stays a type error; imperfect must remains data; should preserves its subject and concerns without output. |
| No repeated predicates | Projecting rule evidence invokes no predicate; absent counts remain absent; a prefix cannot render as a whole-population count. |
| Partial/unknown work | Fault injection before publication, after publication and during sync retains the corresponding WriteState and completed persistence observations. |
| Service commitment | Acknowledgement, rejection, cancellation before submission and timeout after send retain their distinct states in every sink. |
| Primary plus cleanup | Both reasons survive; the cleanup failure is related, without replacing or becoming the asserted cause of the primary failure. |
| Fault separation | Allocation exhaustion and runtime invariant failure do not produce a recoverable arithmetic/service outcome; task interruption retains settled siblings. |
| Privacy | Sentinel secrets placed in payloads, context, foreign errors, URLs and protected sources appear in neither terminal, JSON, LSP, log nor assertion output. |
| Bounds | Deep/shared causes, long fields and budget exhaustion terminate deterministically, keep root identity and report omissions without walking the discarded suffix. |
| Exact large quantities | Nat counts beyond JSON's exact numeric range round-trip as decimal strings; over-budget magnitudes are rejected before expansion and reported as omitted facts. |
| Source identity | Unicode, tabs, missing snapshots and imported origins preserve original-byte spans and Design 47 display behavior. |
| Complete families | The current language-wide catalog remains covered; every new domain reason case adds an exhaustive projector case and reference/native equivalence test. |
