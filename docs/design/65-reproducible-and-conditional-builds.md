# Design 65 — Reproducible inputs and conditional builds

**Status:** Implemented in Rava 0.0.2 for named configurations, lock schema 3
(`rava lock --configuration`, `--migrate`) and native recipes built under
`native-host-v1` (Design 110). `rava fetch`, `rava vendor` and `rava update` are
planned. Native builds need no authorization record: an admitted build uses only admissions
the host policy selects, whose digests must equal the code being built, and a
qualification build runs its recorded campaign (Design 61). It builds on Designs
[54](54-configuration-and-authority.md), [56](56-bundled-standard-library.md),
[59](59-shared-tooling-metadata.md), [61](61-native-integration.md) and
[62](62-package-identity-and-resolution.md).

## Problem

Package selection alone cannot reproduce a build. Source, compiler/runtime,
target tools, conditional source selection, native recipes and trust observations
must refer to one explicit snapshot. Otherwise a cached object may belong to a
different configuration, an imported package may execute a build script the host never
admitted, or an unselected source branch may quietly lose its contract.

The current toolchain already has local source locks, explicit Clang/runtime
selection, atomic lock publication and paired native/reference execution. This
design extends those boundaries with one configuration and materialization model.
The [contract](65-reproducible-and-conditional-builds/CONTRACT.md) defines the
schemas, lifecycle and precise limits.

## Decisions

1. **Choose configuration before resolving packages.** A named root configuration
   fixes a qualified target, engine pair, optimization/debug profile and exact
   application feature set. Capture tool identities explicitly. Compatibility is
   calculated locally from verified candidate metadata; selection retains Design
   62's one-release-per-package algorithm and explicit update scope.

2. **Use whole-module alternatives with one public contract.** A finite manifest
   table chooses the source for a logical domain. All declared alternatives are
   original retained inputs and receive source/API checking. Public declarations,
   nominal layouts, labels, effects and rule definitions agree across alternatives.
   Ordinary Rava bodies implement the selected behavior. There is no textual
   preprocessor. Features belong to the root application; dependencies can vary
   implementations by qualified target without adding optional Rava dependency
   edges or feature-unification rules.

3. **Persist one selected immutable graph in lock schema 3.** Keep existing v1
   local and Design 56 v2 standard locks for their existing scope. The new lock
   records configuration, resolved instances, input indexes, selected source rows,
   toolchain/native identities and retained trust observations. Compilation reads
   a matching lock and local materialization; it does not fetch, update or rewrite
   one. Explicit migration and updates publish atomically after revalidation.

4. **Verify bytes before using caches, vendors or mirrors.** Package authority and
   origin survive every transport. A digest detects a mismatch; the admitted
   source supplies authenticated identity. Offline operation uses retained verified
   observations and reports their dates. A known block remains a refusal. Build
   outputs have separate keys and provenance; qualification products cannot enter
   the ordinary cache.

5. **Make native build execution an explicit host decision.** Authored recipes
   contain exact tools, argument vectors, declared inputs/outputs, environment and
   finite budgets. Cargo build scripts, procedural macros and C/C++ shims are code
   in that trusted closure. The first execution profile, `native-host-v1`, runs
   with the invoking account's OS authority.
   Private staging, clean environment and offline inputs reduce accidental ambient
   dependencies; they are not an OS sandbox. Admission/qualification records name
   that execution profile. Projects cannot start their own scripts through
   import, grants or manifest flags.

6. **Keep identity acyclic and generated sources inspectable.** Authored recipes
   use relative references, without their future package, descriptor or output
   digest. Resolve source first, derive descriptors/plans next, then compile.
   Pre-generated Rava files are explicit ordinary source inputs. Native generated
   intermediates belong to a build action and never become new package inputs or
   silently add Rava declarations. Build artifacts record byte reproducibility
   qualification separately from complete input identity.

## Shape and lifecycle

```text
explicit root configuration + captured tool identities
    → original local snapshots + verified candidate metadata
    → compatibility + Design 62 selection
    → verified materialized sources + all-alternative interface checking
    → derived native descriptors/plans + current host admission
    → explicit lock publication
    → private build → validated outputs → atomic publication
```

`rava lock`, the planned `rava fetch`, `rava vendor` and `rava update`, and
`rava build --configuration NAME` have separate responsibilities. Exact command
behavior is in the annex. Absence of a required lock, tool, payload, variant,
native admission or supported target fails at its owning
boundary with the missing identity and a concrete next action. An empty feature
set is valid; an unknown feature or undeclared configuration is an error.

## Scope and consequences

Conditional Rava dependency edges and independently selectable library features
need a later explicit resolver-request revision. This cut keeps Rava dependencies
unconditional while recording Cargo's target-specific source closure. Arbitrary
application build hooks, compile-time Rava execution, public source FFI and a
portable OS sandbox remain separate designs. A registry design owns registry
transport, authentication and publication envelopes; Design 64 supplies security
mechanisms.

| Implementation area | Change |
| --- | --- |
| Manifest/package loader | Versioned build table, finite module alternatives, all-input snapshots and selected-module maps. |
| Compiler/interface/tooling | Check alternatives and common public contract; distinguish build configuration from nominal owner; retain original spans. |
| Locks/cache/vendor | Schema 3, explicit migrations, verified content addressing, source observations and atomic publication. |
| Native builder/reference composer | Resolve inert recipes, require current admission, pin tools/inputs, settle child processes and validate outputs. |
| CLI/LSP/documentation | Shared selected configuration, explicit fetch/update workflows and useful missing-input/unsupported-target explanations. |
| Registry and release qualification | Consume verified transport inputs, publish the exact source inventory, test reproducibility and retain engine/target results. |

Tests include conditional coverage/overlap, private and public type drift,
all-source errors, empty/unknown features, relocation, local edit invalidation,
tool substitution, stale locks, symlink/path races, corrupted caches, offline
missing inputs, mirror origin confusion, yanks/blocks, interrupted publication,
unadmitted scripts, Cargo target closures, failed/overrunning build steps,
generated-source diagnostics and native/reference pairing. The
[test matrix](65-reproducible-and-conditional-builds/ACCEPTANCE.md) lists them.
