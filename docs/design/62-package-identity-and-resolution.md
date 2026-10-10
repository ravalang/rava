# Design 62 — Package identity and resolution

**Status:** Implemented in Rava 0.0.2 for local packages: package and instance
identity, `[package]` exports, path dependencies, resolution over supplied
metadata and resolved graph envelopes. A registry, fetching and publication are
not part of this release. The [contract](62-package-identity-and-resolution/CONTRACT.md)
defines exact records, grammar, selection and bounds.

## Problem and authority

Rava currently checks explicit project modules and records their sources,
interfaces and graph in a local lock. External libraries introduce independently
owned names, versions, dependencies and native inputs. A spelling such as
`Commerce.Money` cannot identify which release defines its `Amount`, and a
dependency update must never silently replace that meaning.

Preserve specification R013–R015, R065–R068 and R071–R072, the module rules,
[Design 56](56-bundled-standard-library.md) and
[Design 59](59-shared-tooling-metadata.md). Existing project/standalone commands
and standard admission keep their contracts. This design extends module ownership
to package instances and requires tooling schema 2 for those origins; schema 1
remains valid for its existing scope.

## Decisions

1. **Identify a package independently of its current publisher or display name.**
   `PackageId` contains an admitted source authority ID and its stable package
   key. Publication records additionally identify the publisher principal,
   authorization and time. Transfers and credential rotation preserve package
   identity and old attribution. Manifest dependencies pin the source and package
   keys; a readable package name is a checked annotation. Mirrors retain the
   original identity. There is no default registry or name-only search.

2. **Bind every checked declaration to an exact instance.** A release identifies
   its package, version and immutable source payload digest. An instance also
   binds its exact dependency instances and semantic context. A module is that
   owner plus its declared domain; a nominal type adds its declaration identity.
   Aliases and installation paths cannot change or merge those identities.
   Publisher changes, documentation observations and native binary rebuilds do
   not independently change nominal types. Changed source releases, dependency
   bindings or semantic contexts do. Design 61's native admission/build identity binds
   this exact package instance plus the target, SDK and native inputs.

3. **Resolve one release per stable published package identity in an application.**
   Compatible diamonds share that release and its types. Incompatible requirements
   produce a conflict explaining both dependency paths. Different aliases cannot
   hide two versions of the same package. This makes shared types predictable and
   avoids duplicated package initialization. It also means an application must
   update or replace incompatible dependants before combining them. A future
   coexistence policy would need explicit nominal-identity and native-linking
   rules; this design promises no automatic multiple-version selection.

4. **Use explicit imports and package exports.** The manifest names each direct
   dependency with a capitalized alias. `import Prices.Commerce.Money as Money`
   selects domain `Commerce.Money` from dependency `Prices`; source inside that
   library still declares `domain Commerce.Money`. `[package].exports` lists the
   domains available across its package boundary. Existing `public` declarations
   control visibility inside those domains. Dependencies use their own direct
   aliases. A root cannot import an undeclared transitive dependency or traverse
   an alias through several packages. Reachable nominal types retain their real
   owner without exposing private members or private modules.

5. **Make selection a deterministic calculation over supplied inputs.**
   Requirements are an exact version or an explicit half-open version range.
   A finite authenticated metadata snapshot supplies complete candidate lists,
   dependency records and trust observations. The resolver explores packages by
   canonical ID and versions from greatest to least, returning the first complete
   assignment satisfying every constraint and the acyclic graph. Prior locked
   selections remain exact constraints until the user explicitly selects an
   update scope. Missing inputs, exhausted search limits and proven conflicts are
   distinct results. Resolution never downloads, runs a package, grants authority
   or publishes a lock.

6. **Keep local development and bundled modules explicit.** Path dependencies
   select a manifest directly, receive local content identities, and can never
   impersonate published or Standard origins. Identical local snapshots with the
   same bindings share an instance; a modified copy is a distinct local instance.
   Published packages contain no path dependencies. Standard modules remain
   selected through Design 56, with one matching bundle context for the graph.
   Dependency manifests supply code requirements; host grants and provider
   configuration belong to the application. No dependency initializes authority.

## Shape and Rava experience

The manifest additions and diagnostic examples are in the [contract](62-package-identity-and-resolution/CONTRACT.md#2-manifest-and-import-contract).
The [example](62-package-identity-and-resolution/examples/current/application.rava)
demonstrates that two aliases of one module share an ordinary public type. Its
external counterpart changes the manifest owner and import route while retaining
the same labelled calls and Rava values. Package bookkeeping introduces
no application-level registry handles, implicit casts or dependency container.

When two libraries require incompatible versions, the explanation leads with the
decision the programmer must make:

```text
These libraries need different releases of `prices`.

    Checkout → Prices   needs 1.4.0 up to, but excluding, 2.0.0
    Invoices → Prices   needs 2.1.0 up to, but excluding, 3.0.0

One application uses one release of this package.
Choose releases of Checkout and Invoices that share a supported Prices release.
```

The actual diagnostic includes original manifest spans and exact identities in
structured facts. It suggests concrete alternatives only when the supplied
candidate snapshot proves them; it never edits requirements automatically.

## Ownership, lifecycle and cost

| Question | Decision |
| --- | --- |
| Origin | Root manifests, explicitly selected local manifests, verified standard catalog and admitted source metadata supply the complete graph. |
| Absence | Empty dependencies mean no external graph; missing source admission, candidates, exports, snapshots or native admission have distinct failures. |
| Ownership | Authors declare requirements/exports; source custodians authorize publication; the application owner selects sources/updates; compiler verifies origins; host controls grants/native admission. |
| Lifecycle | Source edits invalidate affected instances; explicit updates select new releases; removing an edge removes unreachable instances; transfer/yank/block retain immutable release identity. |
| Reach | Loader/linker, nominal keys, interfaces, caches, diagnostics, tooling schema 2 and future lock/build/registry designs consume the same identity records. |
| Cost | Graph work is bounded; candidate search is exponential in the worst case and stops at a deterministic 100,000 candidate attempts. Limits yield incomplete-resolution diagnostics, never a fabricated conflict. |

## Deliberately outside this cut

Design 65 owns lock schema/migration, content-store/cache/vendor/mirror transport,
integrity enforcement at publication, target/feature graph selection and build
actions. A registry design owns service protocols, publisher enrollment, artifact
layout/authentication and source snapshots. Design 61 owns native ABI and
admission. This design gives each exact required inputs/outputs in the contract;
it adds no live registry, fetch command, plugin ABI or build script execution.

## Consequences and tests

| Artifact | Required implementation change |
| --- | --- |
| Manifest/parser/source map | Add strict package/source/dependency sections; preserve original entry spans and existing manifests. |
| Package loader/resolver/linker | Introduce owner-aware module/nominal keys; direct-dependency lookup; one-release solver; acyclic graph and bounds. |
| Interfaces, core and caches | Carry verified instances through symbols, rule identities, explanation and native labels; opaque public private types remain opaque. |
| Tooling export | Version 2 carries exact external/local owner identity. Version 1 rejects an external graph rather than dropping provenance. |
| Native, build and registry designs | Consume the versioned resolved-graph contract and shared package/native identity. |
| Existing local workflows | Retain existing commands and v1 local locks; external graphs require a new lock schema (Design 65), with explicit migration. |

Tests follow the [matrix](62-package-identity-and-resolution/CONTRACT.md#8-implementation-acceptance):
identity/transfer, range boundaries, diamonds, deterministic backtracking, bounded
search, offline gaps, yanks/blocks, visibility, local copies, initialization,
privacy, native admission, relocation and unchanged local workflows.
