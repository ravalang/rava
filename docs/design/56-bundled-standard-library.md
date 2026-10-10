# Design 56 — Bundled standard-library identity and delivery

**Status:** Implemented in Rava 0.0.2. It binds the bundled standard modules to
an explicit import identity and owner, which Designs
[52](52-text-and-unicode-contracts.md),
[54](54-configuration-and-authority.md) and
[55](55-failure-and-evidence-contracts.md) need. The first surface was the
complete String contract of Design 52.

## Problem and governing behavior

Current package imports resolve only domains declared in the manifest's
`[modules]`. Standalone compilation rejects imports. Adding library operations
therefore needs an explicit module source and identity shared by compilation,
locks, editor analysis and release delivery. Project paths, formatter publication
and editor overlays currently assume that every loaded module belongs to the
project. Installed library sources need a separate owner.

Retain the specification's module/privacy, source-identity and compatibility
rules. Existing project domains, import aliases, Core names, effects and lexical
evaluation retain their meaning. The standard library ships with its compiler
and runtime.

## Decisions

### 1. Explicit package admission and ordinary imports

The first bundled module is `Rava.String`. Packages select it through one optional
manifest section:

```toml
[standard]
modules = ["Rava.String"]
```

Source uses existing syntax:

```rava
domain Application
import Rava.String as Strings

def main() ret Nat =
  return call Strings.grapheme count(of: "é")
```

The result is `1`.

`modules` is the section's only field and is required when the section exists.
It is an array of unique exact catalog domain names, at most 64 entries. An empty
array admits no standard modules. Unknown names, duplicates, wrong value kinds
and unknown fields produce manifest diagnostics at the original entry. Import
without admission explains the missing `[standard]` entry. No dependency fetch
or lock rewrite occurs during checking, building or running.

Selection admits the verified transitive standard dependency closure. Every
admitted standard module is checked, including unused exports. It uses Core and
imports only standard catalog modules. Source imports make qualified names available
through the chosen alias; they do not add unqualified names or narrative nouns.

An admitted standard domain cannot collide exactly or under the existing
case-collision rule with a project domain. Report both identities and the relevant
manifest entries. Without standard admission, an existing project domain named
`Rava.String` continues to resolve to its project source. `Rava.*` is the naming
convention owned by the standard catalog, not a new global source-name ban.

Standalone files may import exact catalog domains without a manifest. They use
the same standard graph loader, linker and visibility checks. Other imports
still require an explicit project manifest. A standalone source's own domain
cannot collide with one of its admitted standard modules. Formerly valid
standalone programs and existing project-only packages keep their behavior.
The graph gives a domain-less standalone source a private entry-owner identity;
it is not exposed as a new source domain. Its main selection, declaration names,
source snapshots and diagnostics retain their existing user-visible behavior.

### 2. Identity includes verified origin

Every loaded module has a compiler-established origin:

```text
Project { domain, project_root }
Standard { bundle_digest, domain, source_digest }
```

Project roots locate input files; they do not enter relocatable lock identities.
Standard nominal identity follows its bundle instance, defining module and
declaration, independently of import alias and installation path. The compiler
retains that origin through public interfaces, semantic symbols and caches.
Spelling a project domain `Rava.String` cannot give it standard ownership or
intrinsic access. Collision rejection keeps the current flattened linker names
unambiguous; origin metadata remains explicit for later package-instance work.

The Rava release maintainers own the catalog and its reviewed contents under the
`ravalang` project. Applications choose admitted modules; they cannot replace an
admitted module or manufacture the compiler's Standard origin. Importing a module
confers no host grant. General publisher ownership, support policy, third-party native trust and
registry admission belong to the stewardship, package (Design 62) and registry
designs.

### 3. One verified library context for every consumer

Ship the catalog, source files, profile data identities and notices under
`share/rava/stdlib`, relative to the release root that contains `bin`.
Compiler and LSP locate that root from their canonical executable path.
An explicitly supplied `RAVA_STANDARD_LIBRARY` selects an alternative absolute
stdlib directory for development/testing; a present empty or relative value is
an error when standard context is first needed. Embedding APIs accept the same
context explicitly and then read no environment override. CLI/LSP capture root
selection once at startup: explicit embedding context, otherwise the override,
otherwise the executable-relative directory. The selected root
must match the compiler's expected identity; an override relocates the payload
without changing which library is accepted.

The shared compiler embeds the expected catalog schema, complete bundle digest,
Unicode profile and private bridge ABI identity. A release version string alone
is insufficient because development builds may share a version. Root selection
does not search the working directory, project ancestors, home, PATH or network.
If standard modules are unused, their payload need not be loaded. If selected
files are absent, altered or incompatible, stop with a contextual installation
diagnostic; never fall back to project code or another installation.

The catalog is versioned, deterministic JSON with toolchain version, language
profile, Unicode profile and data-manifest digest, bridge digest, and sorted entries containing domain,
relative source path, byte length, SHA-256 and sorted standard dependencies.
Canonical JSON sorts object keys by their ASCII spelling, uses `,` and `:` with
no optional whitespace, escapes all non-ASCII characters using JSON Unicode
escapes, writes integer counts in decimal and ends with exactly one LF. Arrays
of modules, dependencies and input identities are sorted by domain/path. Unknown
fields are errors. The expected bundle digest is SHA-256 of those bytes. The catalog
contains no self-digest. Hash the catalog before trusting its paths. Source paths
are relative `.rava` paths with no empty, dot or parent segments. Pin the selected
directory and refuse symlink traversal below it; open regular files through
no-follow handles, verify length/hash and retain the exact bytes in immutable
source snapshots. A change after loading cannot replace the checked snapshot.

The catalog admits at most 64 modules, 256 KiB of catalog bytes and 4 MiB of
aggregate source bytes. Project limits remain 256 modules and 16 MiB; the combined
graph has separate bounded standard admission and existing compiler/core limits.
Read/verify work is linear in selected source bytes plus dependency edges.
Shared immutable snapshots avoid copies across one analysis revision. Native
Unicode tables remain compiled runtime data and retain their own pinned manifest.

### 4. Readable sources and a closed runtime bridge

`Rava.String` declares the records, variants and 16 public functions agreed in
Design 52. Its `.rava` source contains real wrappers around a closed set of private
String intrinsics. A compiler-owned signature table admits those intrinsics only
while linking a verified Standard module, checks the exact argument/result/effect
types and lowers them to verified core operations. Ordinary project code cannot
call them through Core, import aliases, copied library files or function values.
Bridge calls are direct calls to `_rava_string_` followed by the public operation
name with spaces replaced by underscores: for example
`_rava_string_grapheme_count`. Labels and types are exactly those of Design 52.
The linker resolves them to a typed intrinsic identity carrying verified origin;
it never enables an intrinsic from a qualified-name string alone. Coincidentally
named project functions remain ordinary source functions. Standard wrappers
cannot take a private intrinsic's function value or re-export its binding.

These intrinsics belong to the paired compiler/runtime implementation. They do
not expose an FFI or accept arbitrary native symbol names. Public declarations,
completion and documentation describe the exported Rava operations. Definition
navigation opens their real wrapper source. Empty placeholder function bodies
whose declared meaning differs from execution are forbidden.

Reference and native execution share the bounded String kernel and Unicode 16
data. The bridge digest hashes a canonical JSON identity record containing the
exact signature/opcode table, Unicode data-manifest digest, pinned adapter
dependency identities and SHA-256 identities of the bridge/core-contract/runtime
adapter implementation sources. Its generator uses the same canonical rules as
the catalog. Compiler and runtime builds consume the same record. The runtime
exports a no-op symbol `rava_standard_bridge_<64 lowercase hex digest>()`;
generated code using standard intrinsics directly calls that exact symbol at
entry initialization. This enforces pairing at link time. A mismatched runtime
archive fails the build before publishing an
executable, including an explicitly selected `RAVA_RUNTIME_LIB`. The executable
contains its required library/runtime implementation and needs no stdlib source
directory when later executed.

### 5. Source ownership governs writes, locks and caches

CLI formatting publishes only project-origin files. Standard sources remain
available to diagnostics and go-to-definition as ordinary local file locations,
but project overlays cannot replace them. Direct tooling requests against an
installed standard source receive a read-only result for edits; inspection uses
the verified snapshot. Resolve direct file requests and filesystem aliases
against the selected library's canonical paths and opened file identities before
formatting or applying overlays. `format --check` can inspect these sources;
`format FILE` refuses publication even if the source is already formatted.
`format --stdin-filepath PATH` is pure text transformation; PATH identifies
diagnostics and supplies no trusted source origin. LSP formatting/code-action
edits for library URIs are refused. The owning
checkout can edit its stdlib sources as project
development input before producing a new catalog/compiler identity.

Retain lock schema 1 and its byte shape for packages without standard admission.
Packages selecting standard modules use schema 2, retaining project fields and
adding bundle/profile/bridge identity, selected domains and standard
source/interface/transitive hashes. Serialize logical domains and relative
standard paths, never installation paths. Relocating an intact bundle preserves
the lock; changing its identity requires explicit `rava lock`. Lock publication
revalidates the selected bundle and project snapshots before its existing atomic
publication. New lock readers reject unsupported schemas explicitly. Existing
tools reject the new manifest or lock through their existing validation; their
current whole-lock mismatch diagnostic remains `E_LOCK_STALE`.

Analysis, public-interface and cache configuration identities include the bundle
digest and profile. CLI, standalone/package compilation and LSP use the same
context and source set. Imported diagnostics keep their actual file/revision and
byte offsets; they cannot be attached to the caller's source merely because the
entry command began with one file. Missing bundle state invalidates previous
successful analysis instead of leaving stale results available. Before returning
a cached analysis using standard modules, revalidate the selected catalog and
source identities through bounded reads. One request retains its verified
snapshots to completion; the next request observes removal or replacement.

## Scope and implementation order

This design establishes the bundled-library portion of package identity
(Design 62), its namespace owner and the corresponding bundled-input lock record
(Design 65). It has one compiler-matched library set, with no version selection
or conditional module features. Package version solving, diamonds, community
packages, registry protocols and signing belong to other designs. The
Environment effect and the general native-adapter interface follow Designs 54
and 61.

The implementation order was: shared library identity/loading and module
origins; the complete Design 52 surface and bounded Unicode kernel; tool and
release delivery. One source/context model holds throughout.

## Consequences and tests

| Area | Required change and evidence |
| --- | --- |
| Manifest/package loader | Standard admission, trusted origins, bounded verified sources, graph closure and compatible collision diagnostics. |
| Compiler/core/reference/runtime/codegen | Exported String signatures/types, closed intrinsic admission, shared bounded Unicode behavior and private ABI pairing. |
| Standalone and CLI | Standard-only graph loading, full source-set diagnostics and unchanged project-file semantics. |
| Lock/interface/cache | Versioned standard identity; relocation stability; explicit refresh; no host paths in persisted identities. |
| Formatter/LSP | Project-only edits/overlays, standard symbol completion/hover/definitions and current-source invalidation. |
| Release/verification tooling | Catalog/source/notices in payload checksums; explicit development context; extracted offline bundle qualification. |
| Specification, catalog and guides | New admission/import rules, all 16 operation contracts, limits and troubleshooting. |

Test missing/tampered catalog and sources, wrong profiles/runtime, path escapes,
symlinks, duplicate/case collisions, preserved project `Rava.String`, private
exports, alias identity, copied-source intrinsic attempts, standalone/package
parity, readonly formatting, overlay refusal, relocated locks and LSP definitions.
Run all Design 52 semantic/conformance/limit/cost cases through both engines.
Verify extracted installation without checkout paths or development overrides,
and execution after its source directory is removed.
