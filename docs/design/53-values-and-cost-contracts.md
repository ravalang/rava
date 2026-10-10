# Design 53 — Values and cost contracts

**Status:** The shared value and cost contract of the bundled library. Its two List operations,
`prepend` and `reverse`, are implemented in `Rava.List`
([Design 118](118-stdlib-after-rc3.md)); its cost vocabulary governs every bundled module.
Existing behaviour remains governed by
[R009–R015, R039–R049 and R058](../spec/v0.1/SPECIFICATION.md) and the
[library contracts](../spec/v0.1/LIBRARY.md).

## Problem

A library can preserve returned values while making an ordinary program consume
quadratic work, copy large immutable graphs, or exhaust memory in an unaccounted
native buffer. Rava currently has shared list tails and bounded managed storage,
but several keyed operations search by equality and therefore grow quadratically.
Library authors need a common contract for value identity, construction,
traversal, numeric precision and resource costs before adding more facilities.

## Decisions

### 1. Preserve value meaning across representations

Public data stays immutable. Passing an ordinary immutable value retains its
value and may share its representation; source code cannot observe allocation
addresses. A containing value inherits the ownership and equality restrictions
of its fields: a record containing a function lacks structural equality, and a
record containing an exclusive stream retains affine ownership. Task transfer
continues to reject Cells and exclusive streams transitively.

Structural equality remains exact and type-directed. Record/variant identity,
field contents and ordered sequence contents matter. Sets compare unique
members and dictionaries compare key/value associations independently of storage
order. String compares exact scalar sequences; Text includes its structure and
metadata. A plain-text projection does not become Text equality. Equivalent
rationals compare equal after exact normalization. Functions, grants, Cells,
streams and Float64 retain their existing exclusions from structural equality.

Ordering remains the existing ordered-type relation: exact numeric order,
String scalar order, temporal order and enum declaration order. Record sorting
selects an ordered key. Stable sorting evaluates that key once per row and keeps
the input order of ties. Locale collation and approximate comparison are named
operations with their own policies; neither changes collection equality.

Hashing is an implementation mechanism beneath this relation. An internal hash
index must satisfy `equal(a, b) => hash(a) = hash(b)` within its index, compare
colliding keys for equality, and preserve unordered-carrier equality and the
documented result ordering. Hash construction includes the same semantic
components as equality, including nested unordered values. Representation
addresses, sharing shape and original numeric spellings cannot affect identity.
There is no new generic `supports hash` requirement: existing equality-capable
keys remain valid. Internal hashes have no persistent or cross-release identity.
Public noncryptographic hashing will accept an explicit algorithm/profile in its
domain API; stored fingerprints and cryptographic digests cannot use an internal
table hash. This note does not select or introduce a hash-table backend.

### 2. Use explicit collection construction and traversal

Retain the existing carriers: List is finite and ordered; Set and Dictionary
are finite and unordered. Empty collections are valid values with a known
element/key/value type. Lookup absence remains Option. Dictionary literals keep
their last-value duplicate policy; `checked dictionary` reports the first
repeated equal key in source order. No optimization may exchange these policies.

List retains constant-time head/tail decomposition with shared tails. Appending
to its end constructs a new spine; repeated end appends are quadratic. Add two
pure operations to the future explicitly imported collection module:

```text
prepend with any Item(value: Item, to: List<Item>) -> List<Item>
reverse with any Item(in: List<Item>) -> List<Item>
```

Both have empty effect sets and no equality constraint or declared Outcome
failure. When an argument contains affine values, prepend consumes the element
and list, and reverse consumes its list; the returned list becomes their owner.
Ordinary immutable inputs retain their usual sharing behavior. `prepend` places
one element before the input, shares the complete input
tail, and allocates a constant number of spine nodes. `reverse` preserves all
elements in reverse order, constructs at most one new spine node per input
element, and shares element values. Reversing empty input returns an empty list.
Building with prepend then reversing takes linear construction work and preserves
the intended input order. Existing `append` and `concatenate lists` keep their
signatures and behavior. Source module binding follows the standard-module
identity contract of Design 62; these names are not added to the implicit Core prelude.

Batch collection operations use private bounded construction buffers, publish a
fully initialized immutable result, and release partial storage on failure.
Builders stay inside their operation. No user-visible mutable builder, State
grant, new resource lifetime or shared mutation is introduced by this contract.
New Vector/deque/heap/bitset APIs require their own domain operations and costs;
the capability map keeps them visible under VAL-02.

Finite List traversal remains eager and ordered. A query stage completes before
the next unless a qualified optimization preserves values, callback evaluation,
effects and termination. Early selection and short-circuit quantifiers keep their
existing rules. Infinite/lazy producers receive a separate API design; they cannot
appear through a silent change to List, `for each`, or query evaluation. Resource
streams retain their distinct close, cancellation and affinity contract in Design 63.

### 3. Publish costs using input size and value size

Each operation records traversal work, element/key comparison cost, result size,
temporary storage and retained input storage. Let `n` and `m` be carrier sizes,
`E` the work to compare a pair of keys structurally, and `C` the work to order a
pair of keys. Neither `E` nor `C` is assumed constant for arbitrary precision
numbers, Strings or nested data. Callback work is stated separately.

| Operation | Current implementation bound / proposed addition |
| --- | --- |
| List head/tail | Constant spine work; the tail can retain the remainder. |
| List `size` and indexed extraction | Linear traversal; indexing is not random access. |
| List append / concatenate | Linear in the left list; new left spine, shared element values and concatenation's right tail. Repeated append is quadratic. |
| Set/Dictionary `size` | Linear traversal; current kernel also allocates a linear temporary vector. |
| Set membership / dictionary lookup | Up to `n` equality comparisons plus linear temporary storage in the current kernel. |
| Unique values, dictionary construction, query grouping/uniqueness | Up to quadratic key comparisons; linear carrier storage plus input/output storage and structural comparison scratch. |
| Set/Dictionary equality | Up to quadratic candidate comparisons; nested equality contributes its own work and bounded scratch. |
| Stable ordering / ordered carrier views | `O(n log n)` key comparisons and linear sort scratch; key extraction once per row. |
| General predicate join | `n × m` predicate evaluations in the reference schedule, plus output construction; output can contain `n × m` rows. |
| Proposed prepend / reverse | Constant / linear spine construction respectively; no deep copying of elements. |

These are operation-level costs. Managed tracing, result rendering and callbacks
are reported separately and included in complete-program measurements. Hash
indexing or cached lengths may improve an operation only after their allocation,
collision, invalid-input and source-semantics evidence is qualified. Documentation
must name expected and worst-case bounds independently; no existing carrier is
advertised as constant-time keyed access.

### 4. Keep arithmetic exactness and precision choices explicit

Int and Nat retain arbitrary precision; Number retains exact reduced rational
meaning. Numeric work depends on operand and intermediate bit lengths, including
normalization, multiplication, division and formatting. A count of arithmetic
operators is insufficient as a cost claim. Checked machine-width arithmetic and
wrapping operations remain separately named facilities.

Division by zero and invalid numeric domains remain typed operation failures;
bit, work and allocation exhaustion remain execution faults under R011.
Rounding preserves its explicit mode and decimal-place policy. Empty sum is zero;
empty average and extrema are absent. Exact aggregates preserve mathematical
meaning across schedules.

Float64 stays opaque with explicitly approximate operations. Preserve the
existing finite-overflow conversion outcome, binary64 addition behavior and
explicit nonnegative finite tolerance; NaN never approximately equals a value.
A new transcendental/statistical operation must declare its domain, nonfinite
behavior and error bound. Cross-target bit identity is promised only when its
algorithm/profile qualifies that property; each operation must otherwise state
the accepted accuracy bound. Approximate reductions fix traversal order unless
the caller selects a separately named reassociation policy.

### 5. Bound managed and native work at its owner

The host owns execution budgets; pure allocation needs no grant. Keep per-task
managed runtimes and their current immutable-transfer accounting. Values live
while reachable through registers, captures, returned values, containers or
Cells. Scope renewal/collection reclaims unreachable graphs, including supported
Cell/closure cycles. Public operations never require callers to free values or
select allocators. Hard real-time pauses and freestanding allocation are outside
this managed application profile.

An operation reserves/checks result and temporary capacity before growth. A
failed construction preserves input values and discards incomplete results.
Shared managed nodes count once where stored; traversal/rendering budgets count
logical occurrences when those occurrences require repeated work. Retaining a
view must document which original storage stays reachable. Cross-task transfer
must include traversal and copied/retained storage in its cost record.

Current configurable budgets include values, frames, numeric bits, execution
steps and logical managed heap bytes; adapter and compiler limits remain
separate. The logical heap budget is not an OS resident-memory ceiling. This
proposal adds no new default values or environment variables. Native adapters
must state bounded input, output and scratch storage; unaccounted foreign
allocations need an explicit adapter ceiling and qualification before admission.
Design 61 defines its enforcement boundary. Lowering a declared input limit may return
a typed TooLarge-style failure; exhausting execution capacity is an execution
fault. Design 55 supplies the common evidence presentation.

## Dependency interfaces and scope

| Design | Contract supplied or required |
| --- | --- |
| Text and Unicode (Design 52) | Preserve scalar equality/order; name bytes, scalar units and expanded output separately in costs. Segmentation/normalization owns its pinned data and bounds. |
| I/O and concurrency (Design 63) | Finite immutable buffers, explicit retention and copy accounting, bounded admission; no implicit sharing of Cells or exclusive streams. Producer backpressure and close remain Design 63's. |
| Native integration (Design 61) | Exact conversion and ownership boundary, checked foreign lengths, native scratch ceilings, task transfer rules and numeric accuracy profiles. |
| Tooling (Design 59) | Operation records expose complexity, limits, profile identity and qualified evidence; diagnostics retain original source locations. |
| Packages (Design 62) | Bind the future collection module without shadowing existing project modules or changing Core identities. |

This cut establishes shared contracts and the two minimal List-building
operations. It does not add a public mutable builder, generic hashing constraint,
collection hierarchy, lazy evaluation, SIMD types, allocator API or numerical
backend. Their mapped domains retain their separate implementation designs.

## Consequences and acceptance

| Area affected during implementation | Required change |
| --- | --- |
| Library reference / public operation metadata | Publish per-operation cost, equality, absence and allocation contracts; introduce the two operations through the standard-module binding. |
| Compiler and core | Register/verify their generic signatures and preserve affine restrictions, transfer checks, written evaluation and existing Core resolution. |
| Runtime/reference/native | Implement bounded list construction and common cost evidence; verify allocation rollback, graph retention and numeric/collection parity. |
| Collection and functional qualification | Extend semantic, limit and asymptotic cases while retaining historical measurements. |
| Capability map / release records | Mark each implementation and qualification separately; retain current equality-scan costs until changed. |

Acceptance requires: prepend/reverse identity and order for empty/nonempty/nested
lists; linear spine allocation with shared elements; unchanged input after
allocation failure; transitive rejection of invalid resource duplication and
task transfer; duplicate-key policy and stable-sort preservation; equality under
different sharing/storage order; exact rational normalization and numeric boundary
faults; String/Text equality distinctions; low-budget failure followed by bounded
cleanup. Any later hash index additionally runs forced-collision tests against
the existing equality implementation and checks every eligible key family.

Performance evidence fixes input families and work envelopes before running the
candidate. Measure `n = 64, 128, 256, 512` for ordinary, duplicate and deeply nested
keys, then independent numeric bit-length and output-expansion families. Record
element/key visits, result/spine allocations, temporary and peak managed bytes,
runtime collection work, elapsed time, backend, target, commit and limits.
Prepend's new spine allocation is constant; reverse's is at most one nonempty
node per input element. A one-pass public operation may not hide repeated append
behind a linear label. Deterministic work/allocation bounds form regression
gates; target-specific timing ceilings are fixed in the implementation campaign
before measurements. Run native/reference parity and the repository gate before
availability changes.

Source assessment used the
[collection kernels](../../crates/rava-runtime/src/collections.rs),
[structural equality](../../crates/rava-runtime/src/equality.rs),
[list lowering](../../crates/rava-compiler/src/elaboration/normalize/prelude.rs),
[managed runtime](../../crates/rava-runtime/src/lib.rs), and
[functional guide](../guides/FUNCTIONAL-CORE.md).
