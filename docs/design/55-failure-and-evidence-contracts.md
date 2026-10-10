# Design 55 — Failure and evidence contracts

**Status:** Implemented in Rava 0.0.2 (`Rava.Failure`). It defines the failure
contracts of every library, runtime, native adapter and tool domain. The
[contract annex](55-failure-and-evidence/CONTRACT.md) supplies the exact data
shapes, projection rules and test cases.

## Problem and governing contracts

Rava already represents declared failures as typed values and has one structured
diagnostic model. As the library expands, a caller needs to retain the original
reason while adding its own context; tools need to explain the result without
losing partial work, inventing certainty or exposing payloads. Independent error
wrappers and logging-specific messages would separate that information again.

The [specification](../spec/v0.1/SPECIFICATION.md), especially R011, R025–R028,
R032, R055–R058 and R071–R072, and the
[library contracts](../spec/v0.1/LIBRARY.md) govern behavior. The resource and
task contracts and [Design 47](47-contextual-diagnostics.md)'s diagnostics stay in
force. This design adds a common composition and evidence contract; detailed
resource state machines remain in Design 63 and their owning domain designs.

## Decisions

### 1. Keep failure reasons typed through composition

`Outcome<T,E>` remains `perfect(T) | imperfect(E)`. Expected absence remains
`Option<T>`; a failed search can return `Outcome<Option<T>,E>`. Every operation
defines the meaning of each layer. A failure variant carries the lower-level
reason in its declared payload when that reason matters to recovery.

Add one ordinary standard-library record, `Failure<E,C>`, with fields
`reason: E` and `context: C`. `C` is a domain-defined value, such as a record
containing a destination and completed analysis. Use it where an API deliberately
adds context. Existing APIs retain their reason types and constructors. There is
no automatic wrapping, exception conversion, context capture or cause search.

Reasons and contexts remain accessible through normal typed matching and
projection. `?` retains its exact-situation-type requirement. A function changing
the reason family explicitly matches and constructs its own variant. Nested
variants provide typed causes; a dynamic collection of arbitrary errors is
unnecessary. Freely constructed failure records describe a result; validated
values and capability receipts keep their existing authority rules.

### 2. Preserve the result of work independently of the reason it stopped

A domain's imperfect variant carries any usable partial result and its completion
state. A wrapper cannot turn partial content into a perfect result. For example,
failure to persist a completed analysis can retain both the analysis and the
`FileWriteIssue`; reconstruction and acceptance remain explicit caller actions.

Keep `WriteState` and `CommitState` as separate types. `NoWrite` describes the
destination, `CommitUnknown` leaves publication/durability uncertain,
`NotSubmitted` describes submission, and `Acknowledged` records the service's
specified acknowledgement. None implies a stronger guarantee in another domain.
The evidence projection uses separate tagged facts for those types and retains
typed receipts. Task settlement and external commitment also remain separate.

Every external operation records where it can establish no work, partial work,
acknowledgement and unknown completion. Missing observation means unknown, never
success or rollback. Cancellation, timeout, cleanup and retry are explicit
operations; retry advice does not initiate another attempt. Cleanup failure is a
second typed result alongside the primary failure when both exist.

### 3. Use the existing diagnostic object for every presentation

Keep `rava-source::Diagnostic` and `Explanation` as the canonical report model.
Compiler, loader, type/effect checker, package tools, runtime, library reporting,
logging and test assertions use it. Existing family-specific schemas and codes
remain required by Design 47. The new evidence facts extend that model.

Each standard-library reason family supplies an explicit typed projection into
the report. Official packages supply corresponding projectors with their public
contracts. A projector matches the actual variant and selects declared fields;
it never scrapes prose or recursively formats arbitrary values. Domain causes
become causal edges, with the producing operation and any exact source origins.
The report is immutable and carries omitted-evidence counts when bounded
projection stops. Its machine-readable schema has a version.

CLI, LSP, JSON, test reporting and logging consume the same projected report.
They may select layout, severity and an explicitly narrower disclosure policy.
They cannot change the reason, promote uncertainty or generate new facts.
Design 47 continues to own line numbers, original-byte anchors, contextual help,
color, emphasis and source-excerpt behavior.

### 4. Rule checks remain values; reporting is explicit

`satisfies` returns Bool. `must` returns its specified outcome containing
`Validated` or `RuleViolation`; `should` returns `Assessment`. These operations do
not print, throw, terminate a test or silently consume their results.

The `RuleViolation`/`Concern` projectors preserve rule identity and explanation;
default presentation excludes the subject. A test assertion consumes the existing
result and submits its report to the runner. Logging a handled reason is another
explicit operation. Design 59 defines assertion entry points and runner behavior;
an observability design defines sinks and delivery. Both consume this evidence contract.

Population counts or counterexamples may be reported only when the producer
recorded them during the specified evaluation. A short-circuited predicate yields
observations of a prefix, not a count for the whole population. Reporting never
reruns a predicate. Existing rule values currently retain no population trace;
their reports say which rule failed and leave those observations absent. A richer
rule-trace producer requires a named representation and compatibility change,
specified with Design 59 before it becomes an implementation deliverable.

### 5. Distinguish declared failures, execution faults and disclosure

Declared host-operation failures map to their `Outcome` family. Engine resource
exhaustion, invalid verified-runtime state and implementation defects remain
execution faults under R011. Native and reference fault adapters report them
through the same diagnostic model without converting them into a recoverable
application reason. An existing task supervisor may retain an interrupted job
under its documented contract; execution does not resume inside the failed job.

Default report projection includes registered identities and selected structural
facts. Payloads, credentials, subjects, partial content, native buffers and foreign
messages are excluded. Field disclosure is explicit in each projector; unknown
fields default to protected. Secret references keep R055's authorized-export
boundary. Output policy can remove evidence but cannot authorize an export.

## Shape, ownership and cost

`Failure<E,C>` is ordinary immutable program data owned by the caller. Capturing
it retains its reason and context graph, with their existing copy/affinity and
task-transfer restrictions. Metadata is created by the operation that knows the
fact; caller-added context is identified separately from producer observations.
Reports own sanitized snapshots of selected facts and source identities, and
retain no live stream, secret handle or callback after projection.

Bound new library evidence projections to 64 facts, 128 causal edges, eight cause
levels and 32 KiB of aggregate UTF-8 field content, including exact numeric
encodings, with at most four parents per fact. Keep the root reason even when
evidence is truncated. Projection costs are linear in the
visited evidence within those limits; graph sharing uses local visited identities.
The annex defines ordering, field clipping and graceful exhaustion. Existing
compiler-analysis and renderer budgets stay in force.

## Consequences and tests

| Area | Required implementation change |
| --- | --- |
| Library reference and standard module | Add `Failure<E,C>` as an ordinary record; preserve existing Outcome/Assessment/reason layouts and signatures. Module binding follows Design 62. |
| `rava-source`, diagnostic catalog/schema | Add typed reason/context/progress/rule-observation facts and validate their fields, edges, bounds and knowledge. |
| Host/services/runtime/reference | Supply equivalent typed projectors; preserve stage-specific commitment, receipts, fault distinctions and source origins. |
| Shared renderer, CLI, JSON and LSP | Consume the same report; preserve Design 47 styling and source fidelity; version additional structured fields. |
| Design 59 testing and observability | Define explicit consumers, test-host authority, severity and sink behavior using this report; preserve ordinary checking semantics. |
| Domain and package API records | Declare typed cause mapping, evidence projection, disclosure, bounds and compatibility alongside each operation. |

Adding `Failure` requires an explicit standard-module import and preserves
existing project/Core resolution. Public failure-case additions, evidence layout
changes and serialized-schema changes follow the library's compatibility rules.

Tests cover exact typed cause preservation, unchanged `?`/`must` semantics,
all diagnostic families, partial/unknown commitment, dual failures during cleanup,
privacy in every sink, original-source positions, native/reference equality and
bounded behavior. The annex gives concrete cases. Transport retries, resource
protocols, log sinks, test discovery, public reflection and new rule-trace storage
belong to their named designs because each changes a separate public contract.
