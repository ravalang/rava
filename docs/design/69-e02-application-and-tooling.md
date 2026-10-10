# Design 69 — Application and tooling delivery

**Status:** Implemented in Rava 0.0.2: `Rava.Failure`, `Rava.Arguments`,
`Rava.Codec`, `Rava.Json`, `rava init`, metadata, `rava doc` and `rava test`. The
project starter presents Rava's narrative identity in a few lines.

## Problem and authority

The bundled-library foundation supplies verified sources and the complete String
surface (Design 56). This delivery's behavior is defined in Designs
[54](54-configuration-and-authority.md), [55](55-failure-and-evidence-contracts.md),
[59](59-shared-tooling-metadata.md) and [60](60-explicit-codecs.md). The remaining
decisions are public module ownership, project creation and the implementation
boundaries shared by those four parts. Today native standard calls are restricted to Rava.String;
entry parameters are all treated as grants; metadata consumers lack the
structured declaration export. Independent changes to those boundaries would
produce incompatible nominal identities, launch behavior and test reports.

Design 56 and the specification continue to govern source identity and delivery.
This design completes their bindings and preserves the public operation
signatures and behavior.

## Decisions

1. **One imported owner for each public type.** Add `Rava.Failure` exporting the
   ordinary record `Failure<E,C>`; `Rava.Arguments` exporting opaque `Arguments`,
   `ArgumentIssue` and the three Design 54 operations; `Rava.Codec` exporting
   Design 60's nine nominal types, `FieldFailure` alias and 15 operations;
   and `Rava.Json` exporting the two checked Json/DataTree bridges. `Rava.Codec`
   imports the single `Rava.Failure.Failure` identity. Existing Core identities
   and `Rava.String` remain available under their existing contracts.
2. **Keep evidence production typed and explicit.** Implement all nine Design 55
   fact variants and advance the existing explanation schema from 3 to 4.
   Typed producer adapters use the shared `Diagnostic` and its bounded facts.
   Test and documentation tools consume those records. Public Rava code receives
   `Failure` as ordinary data; this design adds no public generic `Diagnostic`
   conversion or reflection operation. Every current typed reason family and every
   new reason receives a recorded projection/disclosure disposition.
3. **Admit Arguments through the verified standard boundary.** Its module uses
   the existing alias syntax and a private, catalog-attested kernel type binding.
   Compiler, verified core and native metadata independently preserve opacity,
   equality, transfer and the single optional Arguments entry slot. The binding
   is unavailable to project source. Launch inputs are lossless bytes, supplied
   explicitly to both engines; grant mapping considers only grant parameters.
4. **Create a small complete project with `rava init DIRECTORY`.** The command
   accepts optional `--name NAME` and `--json`. It creates `rava.toml` and
   `application.rava`, with domain `Application` and a short narrative query:
   keep scores above 10, calculate their sum and return 50. The destination must
   be absent and its parent must exist.
   The default project name is the destination's nonempty UTF-8 basename;
   `--name` overrides it. An unrepresentable default requires an explicit name.
   Stage, validate and publish the two files without replacing an existing path.
   [The contract](69-e02-application-and-tooling/CONTRACTS.md) defines publication,
   interruption, output and failure behavior.
5. **Use one compiler-derived metadata model.** Implement Design 59's contracts:
   checked declaration/type identities, opted-in `## @rava 1` comments,
   `explain --json --metadata`, `rava doc`, and isolated `rava test` execution.
   Tests retain the three result shapes and capability-only parameters.
   Add the explicit `builtin` declaration kind for catalog-owned primitive types
   without a source declaration, as specified in the
   [identity binding](69-e02-application-and-tooling/EVIDENCE-BINDING.md).
   A private typed result channel remains separate from stdout/stderr. Retrofit
   the 16 String operation records and annotate all 20 new public operations.
6. **Keep source composition and native mechanisms distinct.** Failure and codec
   composition use ordinary Rava. Seven private bridge operations supply the
   three Arguments operations, exact Number-to-Int inspection, bounded tree
   traversal and the two Json bridges. A closed multi-module bridge table replaces
   the String-only table. Exact module/source/bundle attestations govern access;
   a `Rava.*` name alone confers none.
7. **Close all four parts together.** Qualification uses one committed source on
   macOS arm64 and Linux arm64, plus extracted offline releases.

## Shape and work order

The [contract annex](69-e02-application-and-tooling/CONTRACTS.md) fixes import
bindings, private bridge allocation, checked entry metadata and project creation.
The [evidence binding](69-e02-application-and-tooling/EVIDENCE-BINDING.md)
specifies schema-4 identity, clipping and omission encoding; the [test protocol](69-e02-application-and-tooling/TEST-PROTOCOL.md) binds preparation,
execution and settlement. Designs 54, 55, 59 and 60 remain the governing operation
and wire-schema contracts, with the explicit builtin-kind amendment above.

The shared admission and identity interfaces come first. Failure/evidence and
Arguments then advance independently, and metadata and codecs consume the Failure
producer.

## Origin, absence, ownership, lifecycle and cost

Library values originate in explicit calls; Arguments originate in an explicit
constructor or the launcher-selected suffix. Imports perform no acquisition.
Absent evidence stays unknown, an empty Arguments value remains valid, zero tests
returns `no_tests`, and an omitted metadata section remains incomplete. Existing
project paths are preserved. A failed project publication reports whether a
complete directory was published, allowing the caller to inspect the right state.

Programs own ordinary immutable values under existing affinity and task rules.
Tools own sanitized evidence, immutable source snapshots and per-test processes.
Metadata signatures come from the checker, documentation from their attached
source comments, and test results from separate receipts. Updated source creates
new snapshot/export/bundle identities; no old span or cache entry is repurposed.

Retain Design 54's 4,096 arguments and 1 MiB byte limits; Design 55's 64 facts,
128 edges, eight cause levels, four parents and 32 KiB field budget; Design 59's
metadata/example/test/output bounds; and Design 60's exact numeric and tree costs.
The project template contains two fixed files and uses existing manifest/source
limits. Repeated conversions, codecs and tests pay their documented costs;
no implicit memoization or relaxed test deadline is introduced.

## Scope boundaries

Environment/Secret and expanded effects come with language 0.0.2 (Designs 54 and
64). Command option parsing, configuration APIs, console/exit semantics and log
sinks belong to later designs, as do database drivers, public package resolution,
registry operation and native FFI. Test v1 accepts the defined result and parameter shapes;
Arguments does not become an injected test parameter. This cut adds no new
reflection, derivation, generic constraint or source-language opaque syntax.

## Consequences and tests

| Area | Change |
| --- | --- |
| Bundled sources/catalog/bridge | Four new modules; exact dependencies; seven private operations; one admitted opaque type; updated identity closure |
| Compiler/core/host/runtime/reference/codegen | Structured declarations, qualified opaque identity, selected-entry descriptors, lossless launch and typed test execution |
| Source diagnostics/renderers/catalog | Schema 4 facts, bounded typed projectors, new launch/init/metadata/test reasons and unchanged source anchors |
| Tooling/CLI/LSP/Zed | Shared metadata, docs/examples, test runner, init/forwarding, public opacity and source-linked editor behavior |
| Library/specification/delivery | Exact available surface, operation comments, migration notes and relocated offline bundle checks |
| Qualification | All four unit matrices, the integrated application, both platform gates and exact artifact identities |

Tests include old invocation compatibility, hostile opaque/bridge forgery,
all operation cases and limits, native/reference equality, privacy across sinks,
test isolation/settlement, zero-test failure, original-byte positions, deterministic
metadata, project publication races and all Design 60 C01–C14 cases. One integrated
package takes explicit Arguments, decodes JSON with a ValueCodec, preserves a typed
Failure, and has canonical tests and checked documentation. Installed-bundle
tests repeat that composition without checkout or development overrides.
