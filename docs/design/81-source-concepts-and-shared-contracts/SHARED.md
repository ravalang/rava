# Shared checked and execution contracts

**Status:** Normative part of [Design 81](../81-source-concepts-and-shared-contracts.md). Field names below define the
shared shape; existing identity, source, Type and FunctionId definitions retain
their meanings. No public reflection or native resource registration API is added.

## 1. Checked facts and authority — B1

Extend each existing source nominal declaration's checked metadata:

```text
ConceptFacts {
  declaration: SymbolKey,
  representation: Ordinary | Closed,
  members: ordered RecordFields | ordered VariantCases,
  comparison: Structural | None
            | EqualityKey { function: SymbolKey, substitution, result: InlineType }
            | OrderedKey  { function: SymbolKey, substitution, result: InlineType },
  construction: Public | Owner,
  safety: DerivedSafety
}
RecordField { name, type: InlineType, access: Public | Owner, source: Span }
VariantCase { name, payload: InlineType | null, source: Span }
```

Ordinary variants use existing structural equality and enum ordering where
eligible. Closed variants use the selected contract, including the none default.
Private nominal visibility composes with member access: Public in an ordinary
private layout does not make it accessible outside its owner. The canonical
owner is `declaration.module`; no parallel owner string is stored. An alias
resolves to the same target facts. Key substitution is the checked ordinal
bijection in SOURCE; its constraints are retained with the function signature.

All source paths resolve access before lowering. The loader/frontend creates a
build-internal `SourceOwnershipTable` mapping each retained
`(FileId, revision, content_digest)` to its ModuleIdentity and collected
`(SymbolKey, kind, declaration_span)` entries. It is carried into linked core
verification with the original snapshots. Generic/lifted source functions retain
their originating declaration and module:

```text
FunctionOrigin = Source {
  declaration: SymbolKey, type_arguments: [Type],
  derivation: Body | Lambda { ordinal } | SourceLowering { ordinal },
  source: SnapshotRef, declaration_span: Span
} | Generated { recipe: HelperRecipe }
```

Each snapshot has one owner; entries must have matching module, declaration kind
and original-byte spans. Source function/type facts require a corresponding
entry. Multiple specializations may cite the same declaration; they cannot
change its owner. The verifier checks table/snapshot/metadata consistency. The
loader and frontend remain the authority that collected the declarations; core
verification does not independently reparse their source semantics.

Full local compiler metadata contains actual layouts. Public projections are
defined in section 5. Source permissions do not authorize a native binding to
inspect a layout; the existing admitted bridge remains the native boundary.

## 2. Core normalization and safety

Keep `TypeRole::Nominal = 0` for ordinary and closed source types. Extend existing
`TypeMetadata` with `semantics` under `rava.concepts/1`:

```text
TypeSemantics {
  access: Ordinary { fields: [Public | Owner] } | Closed | RuntimeOnly,
  construction: Public | Owner | RuntimeOnly,
  comparison: None | Structural | ExistingBuiltin { contract_id }
            | EqualityKey { function: FunctionId, result: Type }
            | OrderedKey { function: FunctionId, result: Type },
  safety: DerivedSafety
}
```

The ordinary field vector matches the full record's field order. An ordinary
variant uses an empty vector and its existing all-public representation rule,
subject to nominal visibility. RuntimeOnly uses a verified existing catalog
contract. Primitive non-nominal Types use existing builtin contracts. Source
identity, native-kind codes, display labels and roles remain distinct.

DerivedSafety contains `copyable`, `comparison_safe` and `transferable`
prerequisite expressions. Each is true, false, or a conjunction of argument
properties; transfer may additionally require actual-value capture checks.
`comparison_safe` means the stored value contains no affine resource, task-local
mutable identity or Function. Existing catalog capability/opaque kinds excluded
from comparison remain false unless their admitted comparison contract explicitly
establishes value behavior. Ordinary scalar data is true. Source records/variants
conjoin their members' comparison_safe facts regardless of their own equality
selection; aliases preserve the target. A closed immutable type with no key can
therefore be comparison_safe without supporting equality.
Derive these by a bounded fixed point over complete instantiated
layouts, including private storage, with seeds from identity-validated existing
catalog types. The core verifier recomputes the summary; serialized flags cannot
grant permission. Preserve existing affine resource accounting and task-local
Cell behavior. Source closed wrappers introduce no new resource seed.

Selected-key equality/order conjoins comparison_safe with the key's explicit
result/constraint requirements. These inherent safety prerequisites are inferred;
the function's own required equality/order constraints remain explicitly written.
Any representation containing a Function is comparison-ineligible in this
revision, because function types do not establish immutable capture safety.
Closure transfer retains source value-flow capture analysis and runtime traversal
of actual captured/returned values. A function signature alone cannot prove its
closure transferable. A summary may retain a value-dependent obligation; it
must not turn an unknown capture into an affirmative type flag.

Verify ordinary source representation operations against FunctionOrigin and
TypeSemantics. A source owner may construct/inspect its own closed layout.
Consumers may use only permitted ordinary members. A generated comparison recipe
may inspect private ordinary fields to implement structural equality, but that
permission is specific to its verified recipe. No arbitrary helper inherits
blanket owner access. Existing affine borrow/consume checks remain applicable
after access checking.

## 3. Comparison execution — B2

Build a bounded plan graph per concrete instantiated type:

```text
ComparisonPlan = None
 | Legacy { type: Type, capability }
 | Structural { type: Type, ordered_children: [PlanId], container_rule }
 | SelectedKey { type: Type, function: FunctionId, result: Type,
                 result_plan: PlanId, capability: Equality | Order }
HelperRecipe = {
  version: 1, operation: Equality | Order | Collection(CollectionOp),
  types: [Type], plans: [PlanId]
}
```

`container_rule` is the existing representation's comparison rule: record field
order, variant tag/payload, List sequence, Set membership, or Dictionary mapping.
The verifier derives children from complete layouts and checks every supplied
edge. Structural order is permitted only where existing R015 permits it;
this shape does not introduce record/list lexicographic order.

`needs_source_comparison` is true at a SelectedKey and propagates through child
plans. Legacy comparisons/kernels may run only when it is false for every type
the operation actually compares. Unsupported plans reject during checking and
core verification. Existing runtime wrappers reject an attempted raw structural
comparison of a selected-key graph as an invalid internal operation.

For selected-key graphs generate monomorphized core helpers. Equality returns
Bool. Order returns an internal Int result in {-1, 0, 1}; its recipe fixes that
range and callers use it for the requested relation. An ordered type's equality
compares the same left/right keys for equality. Original operands are evaluated
once before entering the helper. A SelectedKey helper calls its function with
the left operand, then the right, then calls the result plan. Structural helpers
visit children in the existing order and short-circuit normally.

No handle-identity shortcut, symmetric pair cache or memoization is permitted
on a comparison graph containing a selected key. A key may fault or diverge,
including when both operands are the same value. Ordinary recursive helpers
reserve identities before emitting bodies, with the existing structural cycle
rule. Selected capability cycles are rejected under SOURCE section 4.

Emit affected collection algorithms as ordinary core calls, branches, loops,
record/variant construction and managed Lists. Existing core operations provide
these building blocks. Set/Dictionary use their existing List-backed carriers.
Their private carrier construction is allowed only for checked helper recipes
that establish uniqueness/duplicate handling. This adds no user constructor.

| Algorithm | Required behavior on a selected-key graph |
| --- | --- |
| Set construction/union/intersection/difference/contains | Existing encounter-order scan and uniqueness/membership policy; compare candidate with prior values using the plan |
| Dictionary construction/checked construction/lookup | Existing duplicate replacement or typed duplicate rejection policy and scan direction; key comparison uses its plan |
| Group/Unique | Existing first-group/first-row behavior and output order |
| Ordered values/entries; ascending/descending sort | Stable bottom-up merge sort; compare left/right candidates without hoisting selected keys |
| Record/variant/List equality | Existing field/case/item order and short-circuiting, with child-plan calls |
| Set/Dictionary equality | Check sizes; find one-to-one equal keys using encounter-order candidates and a managed used-index set/list; dictionary values also compare |

All source sugar, generic operations, query joins and generated comparisons
resolve through these plans. Audit every comparison call site before activation;
the table covers the current comparison-dependent CollectionOps, not a license
for other paths to bypass dispatch. Comparison-free size/extraction keeps its
existing kernel. Written query `sort by`/`unique by` expressions retain their
once-per-row evaluation before comparing the resulting keys.

The implementation stores canonical helper templates with their verifier in
`rava-core`. The compiler instantiates them. Verification regenerates the
template from recipe/types/plans and compares its structure after canonical
register/block renumbering; source spans are checked separately. It rejects
extra instructions, changed iteration/duplicate behavior, wrong plans and
unlisted representation access. This prevents a generic trusted-helper flag.
Selected functions are normal owner-source functions, independently type/effect
checked; recipes do not replace checking their bodies.

Both engines execute the same helpers as ordinary core calls. Native code never
calls back into Rava while holding a Rust runtime borrow. Results, runtime
faults and cancellation retain existing semantics. A runtime fault is not
converted into an Outcome; a checked duplicate-key Outcome stays ordinary data.

## 4. Work, roots and paired runtime registration

Key work is paid per comparison; there is no retained key cache. Stable sorting
uses O(n log n) comparisons; encounter-order uniqueness/mapping and unordered
equality retain their possible O(n²) comparison cost, multiplied by key cost.
Managed temporary structures add bounded-by-input storage and normal heap
charges. Generated code/plan size grows with distinct instantiated type/operation
recipes; intern and reuse them under existing compiler specialization limits.

Original values, the first key while computing the second, both results and
temporary collection state remain in ordinary rooted registers/frames. Renew
loop scopes using existing managed-lifetime operations. No untraced native side
vector may hold Rava handles across a key call.

Add three internal core operations, each yielding Unit and admitted only in
validated generated recipes:

- `BeginSemanticWork`: join an active semantic region or establish one.
- `SemanticWorkTick`: charge one visited aggregate node, candidate equality
  pair or merge decision at the exact template site; poll task cancellation.
- `EndSemanticWork`: leave that nesting level and release an outer region.

Keep the current maximum of 1,048,576 work units per outer generated operation.
Use a separate semantic-region object with a monotonic counter, distinct from
the existing native `collection_work` counter. Frames track region membership
and nesting ownership, never a restorable copy of its counter. Nested generated
helpers share all consumed units; return/fault cleanup cannot refund units in a
still-live region. The outer owner releases the region when leaving it. Existing native
collection transactions retain their current own-call accounting; Design 75's
budget rules apply to them. Tick increments the semantic
counter and invokes existing Runtime.tick/global step accounting and cancellation
polling; native transactions cannot reset the semantic counter. Allocations retain
ordinary heap charges. Other runtime work
performed inside a key keeps its own existing charges. Templates define the new
path's counts; legacy and generated implementation instruction counts need not
match. Runtime frames restore region membership on faults/cancellation/unwind;
the verifier checks balanced normal exits. Counter overflow is a limit failure.

The compiler and runtime share an internal semantic-registration schema version
1 and a link guard `rava_semantics_v1_<digest>`. The digest covers the canonical
registration schema, work-operation ABI and helper recipe version. Emit the
guard for every native program under this profile, including pure programs.
The current stdlib bridge guard alone is insufficient because it is emitted
only for certain standard operations/types.

Before schema sealing, register exactly one semantic row per aggregate native
kind: `{kind, comparison: none|legacy|generated, needs_source_comparison,
safety_contract}`. `safety_contract` identifies the validated existing native
seed or structural layout-derived plan, including value-dependent closure checks.
Rows must match the verified core table and referenced layout graph. Missing,
duplicate, mismatched or post-seal rows reject. The reference engine receives the
same checked rows directly. No FunctionId/address is exposed as a runtime public
descriptor or invoked by these rows; executable helpers remain ordinary code.

Keep native type roles/codes and bridge schema 2 unchanged. New host kinds require
the separate exact B-native/R records, including trace/borrow/consume/transfer
and settlement behavior. Existing Arguments and other qualified bindings preserve
their contracts. No row may claim a new resource role through a display name.

## 5. Tooling schema 3 — B3

The current `rava.tooling` schema 1 is strict. Design 62 reserves schema 2 for
package-instance identity. Keep those historical definitions and use version 3
for this semantic extension. Required Inputs additions:

```text
Inputs.identity_profile = "project-v1" | "resolved-v2"
Inputs.package_graph = null | Design62PackageGraph
```

`project-v1` selects exactly the existing Project/Standalone/Core/Standard forms
and requires a null graph. `resolved-v2` selects exactly Design 62's identities/instance references and graph
rules. Each document has
one profile, and mixed forms/extra fields reject. Standalone graph-null behavior
under resolved-v2 remains exactly Design 62's rule.

Each named Type row gains a required `contract`; other Type forms have no such
field. Aliases continue to point at the resolved target TypeId. Attaching facts
here covers private nominal targets that have no exported Symbol row:

```text
contract = {
  representation: "ordinary" | "closed" | "builtin",
  construction: "public" | "owner" | "runtime",
  layout_visibility: "complete" | "partial" | "hidden" | "inapplicable",
  comparison: {
    mode: "structural" | "none" | "equality_key" | "ordered_key" | "builtin",
    equality: Eligibility, order: Eligibility
  },
  safety: { copyable: Eligibility, comparison_safe: Eligibility,
            transferable: Eligibility }
}
Eligibility = { state: "yes" } | { state: "no" }
 | { state: "dependent", arguments: [{ordinal, property}], value_dependent: Bool }
property = "equality" | "order" | "copyable" | "comparison_safe" | "transferable"
```

Dependent arguments are sorted/unique conjunctive prerequisites. Each ordinal
indexes this Named form's `arguments` array: on Box<List<T>>, ordinal 0 means
the required property of List<T>, not a free-standing T or the caller's generic
position. Resolve concrete arguments to yes/no when possible; preserve an
unresolved prerequisite against that exact argument form. `value_dependent` is permitted only for transfer
of closure-containing values and requires actual capture checks. An empty
dependent list with false value_dependent is invalid. These are checked facts,
not new user-written generic constraints. Public summaries expose prerequisites
without disclosing which hidden field produced them.

| View/type | Named `opaque` | Layout | Contract |
| --- | --- | --- | --- |
| Public closed | true | null | closed, owner construction, hidden layout |
| Public ordinary mixed-private record | false | Visible fields only | ordinary, owner construction, partial layout |
| Public ordinary record, all fields visible | false | Complete layout | ordinary, public construction, complete layout |
| Private nominal exposed by alias/signature | true | null | Underlying semantics, owner construction, hidden layout |
| Authorized own-source local view | As representation visibility permits | Full layout with member access | Exact checked semantics and construction rule |

Every exported record field has `access: "public" | "owner"`; public projections
include only public fields. Closed local layouts may show owner fields. Existing
catalog metadata supplies builtin contracts from the same verified seeds.
Local access to one's source does not open a Standard/dependency private layout.
No private representation member names, hidden-member counts, placeholder types
or private key SymbolKeys are included publicly. Existing opaque nominal identities
reachable through public signatures/aliases remain present under their canonical
SymbolKeys. Filter before collecting the type-table and nested-symbol
closure so otherwise-unused hidden types cannot leak indirectly. Source code
access remains a separate authorization boundary.

The local owner model retains the key identity, association span and substitution
for tooling navigation; the public contract publishes only its comparison
guarantee. Documentation of a private key is not implicitly exported.
Older format requests reject models containing closed types, selective member
privacy or selected comparison instead of dropping facts. Existing unextended
models may still use the old export paths under their exact original contracts.

Retain canonical hashing:

```text
snapshot = SHA256(canonical(Inputs))
source_key = SHA256(canonical({ module, path }))
export_digest = SHA256(canonical(Export))
```

The profile/graph therefore participate in snapshot identity. Whole-export digest
remains outside that document. Preserve existing sorted tables, strict decoding,
original source digests/spans, graph/node/depth bounds and 16 MiB export limit.
No descriptor data is retained in executable output merely to support this export.

## 6. Internal interfaces, lifecycle and execution ownership

Move internal package interface records from version 1 to version 2. Preserve
existing envelope fields, declarations and reachable full private layouts. Add
`concepts`, sorted by canonical SymbolKey, for each reachable source nominal:

```text
{ declaration: SymbolKey, representation: "ordinary" | "closed",
  construction: "public" | "owner",
  members: {kind:"record", fields:[{name,type:InlineType,access}]}
         | {kind:"variant", cases:[{name,payload:InlineType|null}]},
  comparison: {kind:"structural"} | {kind:"none"}
            | {kind:"equality_key"|"ordered_key", function:SymbolKey,
               substitution:[function_generic_ordinal],
               signature:CanonicalSignature},
  safety: {copyable,comparison_safe,transferable} }
```

Member/case order is declaration order. Substitution indexes owning generic
positions and stores the corresponding function ordinal. CanonicalSignature
contains ordered generic parameters, labels, parameter/result InlineTypes, sorted
effects and sorted constraints. Safety expressions use declaration-argument
ordinals and the properties above, rather than document-local TypeIds.
All types/identities use canonical resolved forms. Exclude source spans, prose,
key body bytes and transient FunctionId/TypeId values from the preimage.
Canonical hashes cover these facts and existing reachable layouts. These internal
records are distinct from the filtered public tooling export.

Key-body changes alter source/dependency identity and invalidate executable
results; key-selection/signature/access changes also alter interface identity.
Warm semantic and executable caches must observe both. Documentation-only changes
retain existing interface behavior. Local/Standard lock envelopes keep their
current schema and carry new interface hashes/profile identity; a stale lock is
reported for explicit normal refresh. No lock is silently rewritten.

Native admission consumes these facts through its own exact contracts.
Generation and public descriptors are separate work.
