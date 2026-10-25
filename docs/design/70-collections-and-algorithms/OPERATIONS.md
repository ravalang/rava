# Design 70 — Operation records

**Status:** The operation records of [Design 70](../70-collections-and-algorithms.md). The
`Rava.List` rows are implemented, with the amendments [Design 118](../118-stdlib-after-rc3.md)
records; the other four modules are designed and not implemented. Every public operation of the
five modules is recorded here in the library's fourteen-field operation form. Section 1
states the fields that are the same for every operation; the tables in sections
2–6 supply the remaining fields per operation. A field marked inapplicable says
why. Section 7 is the reference source of `Rava.List`; section 8 lists the bridge entries
in the schema of [Design 75](../75-shared-foundations-of-the-bundled-library.md)
decision 3; section 9 is the runtime representation and the definition of a
tick, the published cost unit of these kernels.

Mathematical `X<A,B>` means source `X of (A, B)`; `Pair<A,B>` means
`Pair of A and B`; `O<T,E>` means `Outcome of T because E`. Cost variables: `n`
and `m` are input sizes, `k` the output size, `w = ⌈capacity / 64⌉` bitset
words, `E` the work to compare two elements structurally, `C` the work to order
two keys (`C ≥ E`), `F` the work of one callback invocation. `E` and `C` are not
constant for arbitrary-precision numbers, Strings or nested values. Work for
`Nat` and `Index` arguments is additional to the stated bound when the value
exceeds native integer size; it is linear in the argument's bit length. Managed
tracing is reported separately, as in Design 53.

## 1. Fields shared by every operation

| Field | Content for all 49 operations |
| --- | --- |
| Identity | Owning module in the section heading; capability IDs VAL-01 (`Rava.List`), VAL-02 (`Rava.Vector`, `Rava.Queue`, `Rava.PriorityQueue`, `Rava.Bitset`) and VAL-03 (`accumulate`, `accumulated states`, `first matching`, `first index`, `search sorted`, priority ordering). Introduced in language version 0.0.1; STANDARD-LIBRARY.md records the release that ships each module. Supported profiles: macOS arm64 and Linux arm64 GNU, reference and native execution. |
| Signature | Per row, in Rava spelling. Every effect set is `[]`. Generic constraints are written in the row and enforced by the public wrapper's `where` clause; a kernel additionally verifies them by role in core. |
| Meaning | Per row. Every operation evaluates its arguments once, in written order, and returns a fully initialized immutable value. Repeated calls with equal arguments return equal results; no operation keeps state between calls or observes anything but its arguments. |
| Origin/configuration | Caller arguments are the only inputs. No defaults, no environment, no manifest field, no host grant, no clock. |
| Absence | Per row. Empty input is a valid value everywhere. |
| Failure | Per row. A row without an Outcome states "no declared failure". Reason families are closed: `ListShapeIssue`, `VectorRangeIssue`, `BitsetIssue`. Malformed input cannot occur: every argument is a typed Rava value. Payloads carry sizes, indexes and capacities, never element values. |
| Execution faults | R011 faults, never typed failures. The 34 carrier kernels have no per-call work maximum (Design 75 decision 5); their ticks, defined in §9, count toward the execution-step budget when a host sets `RAVA_MAX_STEPS`, and every kernel polls task cancellation every 65,536 ticks. Every carrier value holds at most 1,048,576 elements (`collection entries`, host setting `RAVA_MAX_COLLECTION_ENTRIES`). Every allocation is charged to the logical heap budget (`collection temporary bytes` and `managed value bytes`, 64 MiB by default) and counts against the live-value budget (`live managed values`, 262,144 by default). Every operation counts against the execution-step budget. `Rava.List` operations run no kernel, so `collection entries` never applies to them. A forged carrier storage handle is `InvalidKind`, an implementation defect. A failed operation preserves its inputs and releases partial storage through the existing collection transaction. |
| Authority/privacy | Inapplicable: pure value operations need no grant and touch no host resource. Default diagnostic facts are operation identity, sizes, counts, indexes, capacities and case names; element values and keys are protected (Design 55). |
| Ownership/lifecycle | Inputs are immutable and may share storage with results; nothing is opened, closed, consumed or retained beyond ordinary immutable sharing. The four carriers admit no affine element (Design 70 decision 8): a `Stream` inside `Item`, transitively, is `E_RESOURCE` at the wrapper call site. `Rava.List` operations are ordinary generic functions: an affine `Item` is accepted exactly when the specialized body neither duplicates nor discards an owner, which the existing specialization recheck decides. Accepted over an affine `Item`: `prepend`, `reverse`, `separated pairs`, `chunks`, `flatten`, `accumulate`, `accumulated states`. Rejected, because a path discards elements: `first items`, `items after first`, `paired items`, `first matching`, `first index`, `first item`, `last item`. `accumulated states` duplicates its `State`, so an affine `State` is rejected there; `accumulate` threads its `State` once and accepts it. These rows are the contract. A body that the specialization recheck rejects on an accepted row is rewritten until it is accepted; a body the recheck accepts on a rejected row is a defect of the recheck. A rejected instantiation is reported as `E_RESOURCE` at the caller's argument of the public wrapper, with the wrapper's operation identity, exactly as the carriers report it. |
| Cancellation/commit | Inapplicable: no external work, deadline or commitment exists. |
| Cost | Per row: work, then allocation. Eager throughout; no buffering; no native scratch beyond the stated kernel temporaries, all charged to `collection temporary bytes` before growth. |
| Interoperability | `Rava.List` lowers to ordinary core; its two intrinsics lower to the existing core list-cell constructor and the `_reverse` prelude helper. The four carriers are runtime kernels (Rust, `rava-runtime`) shared by native and reference execution; representation in §9. No foreign library, no foreign failure mapping, no serialized form. |
| Compatibility | Names, labels, types, cases, result order, equality laws, the ownership rows above, the bounds in this annex and the tick formulas of §9 are the public API. Adding a case to a reason family or changing a bound is a release boundary under the language-version rules (R076). The counter temporaries of `Rava.List` (the `Nat` stepping of decision 3) are not part of the published bounds. |
| Verification/docs | Executable examples in Design 70 §Examples; tests in Design 70 §Tests, referenced by number in each section; module reference in `docs/spec/v0.1/STANDARD-LIBRARY.md`; the cost campaign records `n = 64, 128, 256, 512` per Design 53 and then each kernel at the 1,048,576-element ceiling. |

## 2. Rava.List

```rava
public type ListSizes has
  left of Nat
  and right of Nat

public type ListShapeIssue is either
  SizeMismatch with ListSizes
  or ZeroChunk
```

`prepend` and `reverse` are bridge intrinsics lowered by the compiler; the other
thirteen are the Rava definitions of §7. Lists keep their existing spine: one
variant and one link record per element (320 bytes of charge and two live
values), placed in front of a shared tail. Tests 1, 2, 3, 9, 10.

| Signature | Meaning and order | Absence | Failure | Cost (work / allocation) |
| --- | --- | --- | --- | --- |
| `prepend with any Item(value of Item, to items of List of Item) ret List of Item` | `value` followed by every element of `to`, in order; the whole input tail is shared. Fixed in Design 53. | Empty `to` gives `[value]`. | No declared failure. | Constant / one spine node and one link record. |
| `reverse with any Item(in items of List of Item) ret List of Item` | The elements in reverse order; element values shared. Fixed in Design 53. | Empty gives empty. | No declared failure. | `O(n)` / exactly one spine node and one link record per element. |
| `first items with any Item(count of Nat, in items of List of Item) ret List of Item` | The first `count` elements in order; the whole list when `count ≥ n`. Traversal stops after `count` elements. | Empty input or `count = 0` gives empty. | No declared failure. | `O(min(count, n))` / one spine node per output element, twice (accumulate, then reverse), plus constant counter storage per step; the input tail is not retained. |
| `items after first with any Item(count of Nat, in items of List of Item) ret List of Item` | The elements after the first `count`, in order. The result is the input's own tail, shared. | Empty input or `count ≥ n` gives empty. | No declared failure. | `O(min(count, n))` / constant counter storage per step; no new spine. |
| `paired items with any Left, Right(left of List of Left, right of List of Right) ret Outcome of (List of (Pair of Left and Right)) because ListShapeIssue` | Pairs of elements at equal positions, in order, when both lists have the same size. Sizes are compared by traversal; nothing is truncated. | Two empty lists give `perfect with []`. | `SizeMismatch with ListSizes {left, right}` when sizes differ; the payload holds both full sizes, the longer list's counted by continuing the step counter over its remainder. | `O(min(n, m))` on success and `O(max(n, m))` on failure / one pair and one spine node per paired element, twice (accumulate, then reverse), plus one `Pairing` record and constant counter storage per step. |
| `separated pairs with any Left, Right(in pairs of List of (Pair of Left and Right)) ret Pair of (List of Left) and (List of Right)` | The lefts in order and the rights in order. | Empty gives two empty lists. | No declared failure. | `O(n)` / two spine nodes per input pair, twice; pair values shared. |
| `chunks with any Item(in items of List of Item, size of Nat) ret Outcome of (List of (List of Item)) because ListShapeIssue` | Consecutive groups of `size` elements in order; the last group holds the remainder and may be shorter. | Empty input gives `perfect with []`. | `ZeroChunk` when `size = 0`, checked before traversal. | `O(n)` / one spine node per element, twice, plus one per chunk, twice, plus one `Chunking` record and constant counter storage per step. |
| `flatten with any Item(in lists of List of (List of Item)) ret List of Item` | Every inner list's elements in order, one level only. | Empty outer list, or only empty inner lists, gives empty. | No declared failure. | `O(k)` for `k` total elements / one spine node per element, twice. |
| `accumulate with any Item, State(over items of List of Item, initial of State, using step of Function(state of State, item of Item) ret (State) requires []) ret State` | Calls `step` once per element, left to right, threading the state; returns the final state. | Empty input returns `initial` without calling `step`. | No declared failure; a callback can only diverge or exhaust budgets. | `O(n · F)` / one pair record per step, reclaimed by tracing. |
| `accumulated states with any Item, State(over items of List of Item, initial of State, using step of Function(state of State, item of Item) ret (State) requires []) ret List of State` | As `accumulate`, returning every state: `initial` first, then the state after each element; `n + 1` elements. | Empty input gives `[initial]`. | No declared failure. | `O(n · F)` / one spine node per state, twice. |
| `first matching with any Item(in items of List of Item, where predicate of Function(item of Item) ret (Bool) requires []) ret Option of Item` | The first element whose predicate is true, evaluated left to right, stopping at the first true. | No true predicate, or empty input, is `absent`. | No declared failure. | `O(p · F)` for `p` predicates evaluated / the Option only. |
| `first index with any Item(in items of List of Item, where predicate of Function(item of Item) ret (Bool) requires []) ret Option of Index` | The zero-based index of the first element whose predicate is true; same evaluation as `first matching`. | `absent` as above. | No declared failure. | `O(p · F)` / constant counter storage per step. |
| `first item with any Item(in items of List of Item) ret Option of Item` | The first element; the function form of Core's `extract first`. Body: `return extract first from items`. | Empty is `absent`. | No declared failure. | Constant / the Option only. |
| `last item with any Item(in items of List of Item) ret Option of Item` | The last element; the function form of Core's `extract last`. Until `extract last` exists, the body is the loop of §7; afterwards it is `return extract last from items`. | Empty is `absent`. | No declared failure. | `O(n)` / one Option per step, reclaimed by tracing. |
| `integers(starting start of Int, until end of Int) ret List of Int` | The integers from `start` (inclusive) to `end` (exclusive), ascending. | `end ≤ start` gives empty. | No declared failure; a span that exhausts the live-value, heap or step budget is an R011 fault (`live managed values`, `managed value bytes` or `execution step`). Under the default budgets `live managed values` comes first, at most 87,381 elements, because each element holds a spine variant, a link record and an `Int`. The span is not a declared limit: a typed failure would name a bound the default budgets never let a program reach and would make the only range constructor an Outcome; a program that needs a checked span compares the difference of its bounds with its own limit first. | `O(k)` / one spine node and one `Int` per element; built by prepending from `end − 1` down, so no reverse. |

"Twice" means the accumulating pass builds one spine and `reverse` builds the
result spine; the first spine becomes unreachable when the operation returns.
"Constant counter storage per step" is the published bound for `first items`,
`items after first`, `paired items`, `chunks` and `first index`. How the counter
is stored is implementation detail outside that bound: today the five count with
`Nat` through the private helper `next index(after: Index)` of §7, which steps
through `as position` and `index`, three small records (`Position`, `Index`,
`Nat`) per step. When Design 71's Core `as integer(value: Nat) ret Int` lands,
the helper is removed and the five count in `Int` (`let limit be call as
integer(value: count)` once, then ordinary arithmetic), with no public change.

## 3. Rava.Vector

```rava
public type ItemRange has
  start of Index
  and until of Index

public type ReversedItemRange has
  start of Index
  and until of Index

public type OutsideVectorRange has
  start of Index
  and until of Index
  and length of Nat

public type OutsideVectorIndex has
  at of Index
  and length of Nat

public type VectorRangeIssue is either
  ReversedRange with ReversedItemRange
  or OutsideVector with OutsideVectorRange
  or IndexOutsideVector with OutsideVectorIndex
```

`Vector of (Item)` is the opaque type owned by this module: an immutable
contiguous buffer of element handles with constant-time indexing. `Item` may be
any shareable type. `Vector of (Item)` supports equality when `Item` does (same
length and pairwise equal elements, `O(n · E)`) and never supports order.
`ItemRange` is half-open and checked at use: `ReversedRange` takes precedence
over `OutsideVector`. The `length` in each payload is the vector's item count.
Tests 4, 8, 10, 11.

| Signature | Meaning and order | Absence | Failure | Cost (work / allocation) |
| --- | --- | --- | --- | --- |
| `vector with any Item(from items of List of Item) ret Vector of (Item)` | The list's elements in order. | Empty list gives the empty vector. | No declared failure. | `O(n)` / one buffer of `n` handles (128 + 16n bytes of charge); elements shared. |
| `items with any Item(of table of Vector of (Item)) ret List of Item` | The elements as a List, in order; the way into queries, quantifiers and `for each`. | Empty vector gives empty. | No declared failure. | `O(n)` / one spine node per element. |
| `item count with any Item(of table of Vector of (Item)) ret Nat` | The element count. | Empty is `0`. | No declared failure. | Constant / one Nat. |
| `item at with any Item(in table of Vector of (Item), at index of Index) ret Option of Item` | The element at the zero-based index. | `index ≥ length` is `absent`, including arbitrarily large `Nat` values, compared before any native conversion. | No declared failure. | Constant / the Option. |
| `replace item with any Item(in table of Vector of (Item), at index of Index, with value of Item) ret Outcome of (Vector of (Item)) because VectorRangeIssue` | A new vector equal to the input except at `index`, which holds `value`. | Never absent. | `IndexOutsideVector with OutsideVectorIndex {at, length}` when `index ≥ length`. | `O(n)` / a new buffer of `n` handles; elements shared. Repeated replacement in a loop is quadratic; build a List or a Queue and call `vector` once instead. |
| `slice items with any Item(from table of Vector of (Item), range of ItemRange) ret Outcome of (Vector of (Item)) because VectorRangeIssue` | The elements in `[start, until)`, in order, as a new vector that retains no input buffer. | Equal valid bounds, including `length`, give the empty vector. | `ReversedRange {start, until}` when `until < start`, else `OutsideVector {start, until, length}` when `until > length`. | `O(k)` / a buffer of `k` handles. |
| `concatenate vectors with any Item(left of Vector of (Item), right of Vector of (Item)) ret Vector of (Item)` | Left's elements followed by right's. | Two empty vectors give empty. | No declared failure. | `O(n + m)` / one buffer of `n + m` handles. |
| `search sorted with any Item(in table of Vector of (Item), for value of Item) ret Option of Index where Item supports order` | Binary search: probe the middle of `[low, high)` (`mid = low + (high − low) / 2`), move `low` past elements less than `value` and `high` to elements not less, until `low = high`; if `low < length` and the element at `low` equals `value`, `present with low`. For a vector sorted ascending this is the first occurrence. For any input the probe sequence, and so the result, is fixed by this procedure. | No equal element at the reached position, or an empty vector, is `absent`. | No declared failure. | `O(C · log n)` / the Option. |

## 4. Rava.Queue

```rava
public type Removal with any Item has
  item of Item
  and remaining of Queue of (Item)
```

`Queue of (Item)` is the opaque type owned by this module: an immutable
double-ended queue (a deque) with logarithmic work at both ends, stored as a
persistent weight-balanced binary tree with a size at every node that shares
untouched subtrees between a queue and the queues derived from it. The weight of
a subtree is its size plus one. Invariant at every node: neither child's weight
exceeds three times the other's. After an insertion or removal at either end, a
node that breaks the invariant is rebalanced by a single rotation, unless the
heavier child's inner subtree weighs at least twice its outer subtree, in which
case by a double rotation (weight ratio 3, single-rotation ratio 2). Equality
when `Item` supports equality: same sequence, `O(n · E)`, independent of tree
shape. No order. No indexing: convert to a `Vector` for random access. Every
bound is worst case, not amortized: a program that pops from the same queue
value repeatedly pays `O(log n)` each time. Tests 5, 8, 10, 11.

| Signature | Meaning and order | Absence | Failure | Cost (work / allocation) |
| --- | --- | --- | --- | --- |
| `queue with any Item(from items of List of Item) ret Queue of (Item)` | The list's elements in order, front first. | Empty gives the empty queue. | No declared failure. | `O(n)` / exactly `n` tree nodes (one `Node` variant, one `QueueNode` record and one `Int` each) plus a kernel temporary of `n` handles charged to `collection temporary bytes` and released before return; elements shared. Built by recursive halving of the materialized element vector, not by repeated `push back`, so the result is perfectly balanced. |
| `items with any Item(of queue of Queue of (Item)) ret List of Item` | The elements front to back as a List. | Empty gives empty. | No declared failure. | `O(n)` / one spine node per element. |
| `item count with any Item(of queue of Queue of (Item)) ret Nat` | The element count, held at the root. | Empty is `0`. | No declared failure. | Constant / one Nat. |
| `push front with any Item(value of Item, to queue of Queue of (Item)) ret Queue of (Item)` | `value` before every element of `to`; `to` is unchanged and still usable. | Pushing onto empty gives a one-element queue. | No declared failure. | `O(log n)` / `O(log n)` new nodes on the left spine; the rest shared. |
| `push back with any Item(value of Item, to queue of Queue of (Item)) ret Queue of (Item)` | `value` after every element. | As above. | No declared failure. | `O(log n)` / `O(log n)` nodes on the right spine. |
| `front with any Item(of queue of Queue of (Item)) ret Option of Item` | The first element. | Empty is `absent`. | No declared failure. | `O(log n)` / the Option. |
| `back with any Item(of queue of Queue of (Item)) ret Option of Item` | The last element. | Empty is `absent`. | No declared failure. | `O(log n)` / the Option. |
| `pop front with any Item(from queue of Queue of (Item)) ret Option of (Removal of (Item))` | The first element and the queue of the remaining elements in order; `from` is unchanged. | Empty is `absent`. | No declared failure. | `O(log n)` / `O(log n)` nodes plus the Removal record. |
| `pop back with any Item(from queue of Queue of (Item)) ret Option of (Removal of (Item))` | The last element and the remaining queue. | Empty is `absent`. | No declared failure. | `O(log n)` / as above. |

## 5. Rava.PriorityQueue

```rava
public type Extraction with any Key, Item has
  entry of Pair of Key and Item
  and remaining of PriorityQueue of (Key, Item)
```

`PriorityQueue of (Key, Item)` is the opaque type owned by this module: an
immutable priority queue of entries `Pair of Key and Item` ordered by `Key`
ascending, with ties resolved by insertion order (the earlier entry is the
lesser). Insertion order is part of the value: the priority queue holds a
sequence counter and each entry its sequence number; pushing twice onto the same
priority queue value gives two priority queues whose new entries carry the same
number, so results depend only on the value. `Key supports order` is required
wherever an entry is admitted or removed. Equality when `Key` and `Item` support
equality (every ordered `Key` does): two priority queues are equal when `items`
would return equal lists, that is, when they pop the same sequence of keys and
items; sequence numbers are not compared. No order. Storage is a persistent
leftist heap; all bounds are worst case. Tests 6, 8, 10, 11.

| Signature | Meaning and order | Absence | Failure | Cost (work / allocation) |
| --- | --- | --- | --- | --- |
| `priority queue with any Key, Item(from entries of List of (Pair of Key and Item)) ret PriorityQueue of (Key, Item) where Key supports order` | A priority queue of the entries, sequence numbers assigned in list order from 0. | Empty gives the empty priority queue. | No declared failure. | `O(n · log n · C)`: the entries are sorted stably by key in kernel temporaries with the query stage's bottom-up merge sort, then linked into one chain whose every node has the next entry as its left child, an empty right child and rank 1 / exactly `n` nodes (one `Node` variant, one `HeapNode` record and two `Int` each); keys and items shared. |
| `push with any Key, Item(key of Key, value of Item, to queue of PriorityQueue of (Key, Item)) ret PriorityQueue of (Key, Item) where Key supports order` | The priority queue with one more entry, given the next sequence number; `to` is unchanged. | Pushing onto empty gives a one-entry priority queue. | No declared failure. | `O(C · log n)` / `O(log n)` nodes on the merge path. |
| `least with any Key, Item(in queue of PriorityQueue of (Key, Item)) ret Option of (Pair of Key and Item)` | The entry with the least key; among equal keys, the earliest inserted. | Empty is `absent`. | No declared failure. | Constant / the Option and pair. |
| `pop least with any Key, Item(from queue of PriorityQueue of (Key, Item)) ret Option of (Extraction of (Key, Item)) where Key supports order` | The least entry and the priority queue without it; `from` is unchanged. | Empty is `absent`. | No declared failure. | `O(C · log n)` / `O(log n)` nodes plus the Extraction record. |
| `item count with any Key, Item(of queue of PriorityQueue of (Key, Item)) ret Nat` | The entry count, held at the root. | Empty is `0`. | No declared failure. | Constant / one Nat. |
| `items with any Key, Item(of queue of PriorityQueue of (Key, Item)) ret List of (Pair of Key and Item) where Key supports order` | Every entry as a List in pop order: key ascending, insertion order within equal keys. This is a stable sort by key. | Empty gives empty. | No declared failure. | `O(n · C · log n)`: the entries are collected in kernel temporaries and sorted by key, then by sequence number / one pair and one spine node per entry plus `O(n)` kernel temporaries released before return. |

PriorityQueue equality costs `O(n · C · log n + n · E)`: both sides are ordered
as `items` orders them, in kernel temporaries, and compared entry by entry.

## 6. Rava.Bitset

```rava
public type CapacityLimit has
  requested of Nat
  and maximum of Nat

public type OutsideBitset has
  value of Nat
  and capacity of Nat

public type CapacityPair has
  left of Nat
  and right of Nat

public type BitsetIssue is either
  CapacityTooLarge with CapacityLimit
  or OutsideCapacity with OutsideBitset
  or CapacityMismatch with CapacityPair
```

`Bitset` is the opaque type owned by this module: a set of naturals below a
fixed `capacity`, stored in `w = ⌈capacity / 64⌉` words. Capacity is part of the
value and at most `MAX_BITSET_CAPACITY`, 1,048,576, a constant of this module
that no work budget changes; capacity 0 is valid and holds nothing. `requested`
and `maximum` in `CapacityLimit` count members. Equality: same capacity and same
members, `O(w)`. No order. `Nat` arguments of any size are compared with the
capacity before any native conversion. Tests 7, 8, 10, 11.

| Signature | Meaning and order | Absence | Failure | Cost (work / allocation) |
| --- | --- | --- | --- | --- |
| `empty bitset(capacity of Nat) ret Outcome of Bitset because BitsetIssue` | The bitset of that capacity with no members. | Capacity 0 is valid. | `CapacityTooLarge with CapacityLimit {requested, maximum: 1048576}` when `capacity > 1,048,576`. | `O(w)` / `w` words (128 + 8w bytes of charge). |
| `bitset(from values of List of Nat, capacity of Nat) ret Outcome of Bitset because BitsetIssue` | The bitset of that capacity holding every listed value; duplicates collapse. | Empty list gives the empty bitset of that capacity. | `CapacityTooLarge` first; then `OutsideCapacity with OutsideBitset {value, capacity}` for the first value `≥ capacity` in list order. | `O(w + n)` / `w` words. |
| `capacity(of bits of Bitset) ret Nat` | The capacity. | Inapplicable: a bitset has no empty form distinct from its value; the empty bitset reports its capacity. | No declared failure. | Constant / none; the stored capacity is returned. |
| `member count(of bits of Bitset) ret Nat` | The number of members. | Empty is `0`. | No declared failure. | `O(w)` by population count / one Nat. |
| `has bit(value of Nat, in bits of Bitset) ret Bool` | Whether `value` is a member. | `value ≥ capacity` is `false`. | No declared failure. | Constant / none. |
| `including bit(value of Nat, in bits of Bitset) ret Outcome of Bitset because BitsetIssue` | The bitset with `value` as a member; `in` is unchanged. | Including a member again gives an equal bitset. | `OutsideCapacity` when `value ≥ capacity`. | `O(w)` / `w` words. |
| `excluding bit(value of Nat, in bits of Bitset) ret Outcome of Bitset because BitsetIssue` | The bitset without `value`. | Excluding a non-member gives an equal bitset. | `OutsideCapacity` when `value ≥ capacity`. | `O(w)` / `w` words. |
| `combined bits(left of Bitset, right of Bitset) ret Outcome of Bitset because BitsetIssue` | Union at the shared capacity. | Two empty bitsets give empty. | `CapacityMismatch with CapacityPair {left, right}` when capacities differ. | `O(w)` / `w` words. |
| `shared bits(left of Bitset, right of Bitset) ret Outcome of Bitset because BitsetIssue` | Intersection. | As above. | `CapacityMismatch` as above. | `O(w)` / `w` words. |
| `excluding bits(from left of Bitset, in right of Bitset) ret Outcome of Bitset because BitsetIssue` | Left minus right, following Core's `excluding values(from:, in:)`. | As above. | `CapacityMismatch` as above. | `O(w)` / `w` words. |
| `members(of bits of Bitset) ret List of Nat` | The members ascending. | Empty gives empty. | No declared failure. | `O(w + k)` / one spine node and one Nat per member. |

## 7. Reference source of Rava.List

This is `stdlib/Rava/List.rava` as it will ship. The check package's
`rava-list.rava` is the same text except the bodies of `prepend` and `reverse`,
which there are the source witnesses
`call concatenate lists(left: [value], right: items)` and a `repeat` over
`prepend`; the bundled module calls the two intrinsics instead, which have the
same meaning and Design 53's allocation. Checked as written, outside the bundle,
the source is refused at its first intrinsic call:
`` `_rava_list_prepend` does not name a value here. `` The package's harness,
`harness.rava`, calls every operation (`first items` and `items after first`
within and beyond the list, `chunks` with a remainder, with size 0 and with an
exact fit, `flatten`, `accumulated states`, `accumulate`, `first index` present
and absent, `paired items` equal and with each side longer, `separated pairs`,
`integers` over an empty and a negative span, `reverse` twice, `last item` and
`first matching`). `rava run` and `rava reference` with `--entry Harness.main`
both print:

```text
Harness.ListReport { first_two: [0, 1], after_three: [3, 4], first_nine: [0, 1, 2, 3, 4], after_nine: [], chunks_of_two: perfect([[0, 1], [2, 3], [4]]), chunks_of_zero: imperfect(Rava.List.ListShapeIssue.ZeroChunk), exact_chunks: perfect([[1, 2], [3, 4]]), flattened: [1, 2, 3], running_totals: [0, 1, 3, 6, 10], total: 110, first_above_two: present(index(3)), first_never: absent, paired: perfect([(1, "a"), (2, "b")]), longer_left: imperfect(Rava.List.ListShapeIssue.SizeMismatch(Rava.List.ListSizes { left: 3, right: 2 })), longer_right: imperfect(Rava.List.ListShapeIssue.SizeMismatch(Rava.List.ListSizes { left: 1, right: 4 })), separated: ([1, 2], ["a", "b"]), empty_span: [], negative_span: [-2, -1, 0, 1], reversed_twice: [0, 1, 2, 3, 4], last: present(4), first_above_two_item: present(3) }
```

```rava
domain Rava.List

public type ListSizes has
  left of Nat
  and right of Nat

public type ListShapeIssue is either
  SizeMismatch with ListSizes
  or ZeroChunk

type Chunking with any Item has
  remaining of List of Item
  and current of List of Item
  and filled of Index
  and completed of List of (List of Item)

type Pairing with any Left, Right has
  lefts of List of Left
  and rights of List of Right
  and paired of List of (Pair of Left and Right)
  and consumed of Index

def next index(after current of Index) ret Index =
  let following be call as position(value: current)
  return call index(value: following.value)

def remaining count with any Item(after consumed of Index, in items of List of Item) ret Nat =
  let reached be repeat with state be (items, consumed)
    when state.left
      is empty then
        finish with state.right
      has first as head and rest as tail then
        next with (tail, call next index(after: state.right))
  return reached.value

public def prepend with any Item(value of Item, to items of List of Item) ret List of Item =
  return call _rava_list_prepend(value: value, to: items)

public def reverse with any Item(in items of List of Item) ret List of Item =
  return call _rava_list_reverse(in: items)

public def first items with any Item(count of Nat, in items of List of Item) ret List of Item =
  let taken be repeat with state be (items, (call index(value: 0), []))
    when state.right.left.value < count
      is false then
        finish with state.right.right
      is true then
        when state.left
          is empty then
            finish with state.right.right
          has first as head and rest as tail then
            next with (tail, (call next index(after: state.right.left), call prepend(value: head, to: state.right.right)))
  return call reverse(in: taken)

public def items after first with any Item(count of Nat, in items of List of Item) ret List of Item =
  let remaining be repeat with state be (items, call index(value: 0))
    when state.right.value < count
      is false then
        finish with state.left
      is true then
        when state.left
          is empty then
            finish with state.left
          has first as head and rest as tail then
            next with (tail, call next index(after: state.right))
  return remaining

public def paired items with any Left, Right(left of List of Left, right of List of Right) ret Outcome of (List of (Pair of Left and Right)) because ListShapeIssue =
  let outcome be repeat with state be Pairing { lefts: left, rights: right, paired: [], consumed: call index(value: 0) }
    when state.lefts
      is empty then
        when state.rights
          is empty then
            finish with perfect with call reverse(in: state.paired)
          has first as extra and rest as more then
            finish with imperfect with SizeMismatch with ListSizes { left: state.consumed.value, right: call remaining count(after: state.consumed, in: state.rights) }
      has first as head and rest as tail then
        when state.rights
          is empty then
            finish with imperfect with SizeMismatch with ListSizes { left: call remaining count(after: state.consumed, in: state.lefts), right: state.consumed.value }
          has first as partner and rest as others then
            next with Pairing { lefts: tail, rights: others, paired: call prepend(value: (head, partner), to: state.paired), consumed: call next index(after: state.consumed) }
  return outcome

public def separated pairs with any Left, Right(in pairs of List of (Pair of Left and Right)) ret Pair of (List of Left) and (List of Right) =
  let split be repeat with state be (pairs, ([], []))
    when state.left
      is empty then
        finish with (call reverse(in: state.right.left), call reverse(in: state.right.right))
      has first as pair and rest as tail then
        next with (tail, (call prepend(value: pair.left, to: state.right.left), call prepend(value: pair.right, to: state.right.right)))
  return split

public def chunks with any Item(in items of List of Item, size of Nat) ret Outcome of (List of (List of Item)) because ListShapeIssue =
  when size == 0
    is true then
      return imperfect with ZeroChunk
    is false then
      let grouped be repeat with state be Chunking { remaining: items, current: [], filled: call index(value: 0), completed: [] }
        when state.remaining
          is empty then
            when state.filled.value == 0
              is true then
                finish with call reverse(in: state.completed)
              is false then
                finish with call reverse(in: call prepend(value: call reverse(in: state.current), to: state.completed))
          has first as head and rest as tail then
            let current be call prepend(value: head, to: state.current)
            let filled be call next index(after: state.filled)
            when filled.value < size
              is true then
                next with Chunking { remaining: tail, current: current, filled: filled, completed: state.completed }
              is false then
                next with Chunking { remaining: tail, current: [], filled: call index(value: 0), completed: call prepend(value: call reverse(in: current), to: state.completed) }
      return perfect with grouped

public def flatten with any Item(in lists of List of (List of Item)) ret List of Item =
  let flattened be repeat with state be (lists, [])
    when state.left
      is empty then
        finish with call reverse(in: state.right)
      has first as inner and rest as outer then
        let pushed be repeat with run be (inner, state.right)
          when run.left
            is empty then
              finish with run.right
            has first as head and rest as tail then
              next with (tail, call prepend(value: head, to: run.right))
        next with (outer, pushed)
  return flattened

public def accumulate with any Item, State(over items of List of Item, initial of State, using step of Function(state of State, item of Item) ret (State) requires []) ret State =
  let final be repeat with state be (items, initial)
    when state.left
      is empty then
        finish with state.right
      has first as head and rest as tail then
        next with (tail, call step(state: state.right, item: head))
  return final

public def accumulated states with any Item, State(over items of List of Item, initial of State, using step of Function(state of State, item of Item) ret (State) requires []) ret List of State =
  let states be repeat with state be (items, (initial, [initial]))
    when state.left
      is empty then
        finish with call reverse(in: state.right.right)
      has first as head and rest as tail then
        let following be call step(state: state.right.left, item: head)
        next with (tail, (following, call prepend(value: following, to: state.right.right)))
  return states

public def first matching with any Item(in items of List of Item, where predicate of Function(item of Item) ret (Bool) requires []) ret Option of Item =
  let found be repeat with state be items
    when state
      is empty then
        finish with absent
      has first as head and rest as tail then
        when call predicate(item: head)
          is true then
            finish with present with head
          is false then
            next with tail
  return found

public def first index with any Item(in items of List of Item, where predicate of Function(item of Item) ret (Bool) requires []) ret Option of Index =
  let found be repeat with state be (items, call index(value: 0))
    when state.left
      is empty then
        finish with absent
      has first as head and rest as tail then
        when call predicate(item: head)
          is true then
            finish with present with state.right
          is false then
            next with (tail, call next index(after: state.right))
  return found

public def last item with any Item(in items of List of Item) ret Option of Item =
  let last be repeat with state be (items, absent)
    when state.left
      is empty then
        finish with state.right
      has first as head and rest as tail then
        next with (tail, present with head)
  return last

public def integers(starting start of Int, until end of Int) ret List of Int =
  let ascending be repeat with state be (end - 1, [])
    when state.left < start
      is true then
        finish with state.right
      is false then
        next with (state.left - 1, call prepend(value: state.left, to: state.right))
  return ascending
```

The other four module sources are wrappers of the form `Rava.String` uses, one `public
def` per row above whose body is a single call to the intrinsic of §8, plus the
public type declarations of §3–§6.

## 8. Bridge entries

The entries follow Design 75: the intrinsic name is the module prefix followed
by the operation name with underscores (decision 1), the codes are provisional
members of the blocks of decision 2 in the order below, and the fields are those
of schema 3 (decision 3). Every `effects` list is `[]` and every entry is
`public`, because each backs a public wrapper. `lowering` is `compiler` for the
two `Rava.List` entries, which the compiler replaces by the named core forms, and
`kernel` for the 34 carrier entries, which both engines dispatch to `carriers.rs`
and which join `discards_affine`, so core and runtime reject an affine argument
kind exactly as they reject one for `unique values` today. The compiler reports
the same fact at the caller's argument of the public wrapper. The two compiler
entries reach neither the runtime dispatch table nor `discards_affine`; their
ownership behaviour is that of the core forms they lower to.

Operation entries, one table per module:

**`Rava.List`**, prefix `_rava_list_`:

| Code | Name | Parameters | Result | Generics | Constraints | Lowering | Visibility |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 175 | `prepend` | `value: Item`, `to: List<Item>` | `List<Item>` | `Item` | — | `compiler`: one core list cell | `public` |
| 176 | `reverse` | `in: List<Item>` | `List<Item>` | `Item` | — | `compiler`: the `_reverse` prelude helper onto the empty list | `public` |

**`Rava.Vector`**, prefix `_rava_vector_`:

| Code | Name | Parameters | Result | Generics | Constraints | Lowering | Visibility |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 177 | `vector` | `from: List<Item>` | `Rava.Vector.Vector<Item>` | `Item` | — | `kernel` | `public` |
| 178 | `items` | `of: Rava.Vector.Vector<Item>` | `List<Item>` | `Item` | — | `kernel` | `public` |
| 179 | `item count` | `of: Rava.Vector.Vector<Item>` | `Nat` | `Item` | — | `kernel` | `public` |
| 180 | `item at` | `in: Rava.Vector.Vector<Item>`, `at: Index` | `Option<Item>` | `Item` | — | `kernel` | `public` |
| 181 | `replace item` | `in: Rava.Vector.Vector<Item>`, `at: Index`, `with: Item` | `Outcome<Rava.Vector.Vector<Item>,Rava.Vector.VectorRangeIssue>` | `Item` | — | `kernel` | `public` |
| 182 | `slice items` | `from: Rava.Vector.Vector<Item>`, `range: Rava.Vector.ItemRange` | `Outcome<Rava.Vector.Vector<Item>,Rava.Vector.VectorRangeIssue>` | `Item` | — | `kernel` | `public` |
| 183 | `concatenate vectors` | `left: Rava.Vector.Vector<Item>`, `right: Rava.Vector.Vector<Item>` | `Rava.Vector.Vector<Item>` | `Item` | — | `kernel` | `public` |
| 184 | `search sorted` | `in: Rava.Vector.Vector<Item>`, `for: Item` | `Option<Index>` | `Item` | `Item`: `order` | `kernel` | `public` |

**`Rava.Queue`**, prefix `_rava_queue_`:

| Code | Name | Parameters | Result | Generics | Constraints | Lowering | Visibility |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 185 | `queue` | `from: List<Item>` | `Rava.Queue.Queue<Item>` | `Item` | — | `kernel` | `public` |
| 186 | `items` | `of: Rava.Queue.Queue<Item>` | `List<Item>` | `Item` | — | `kernel` | `public` |
| 187 | `item count` | `of: Rava.Queue.Queue<Item>` | `Nat` | `Item` | — | `kernel` | `public` |
| 188 | `push front` | `value: Item`, `to: Rava.Queue.Queue<Item>` | `Rava.Queue.Queue<Item>` | `Item` | — | `kernel` | `public` |
| 189 | `push back` | `value: Item`, `to: Rava.Queue.Queue<Item>` | `Rava.Queue.Queue<Item>` | `Item` | — | `kernel` | `public` |
| 190 | `front` | `of: Rava.Queue.Queue<Item>` | `Option<Item>` | `Item` | — | `kernel` | `public` |
| 191 | `back` | `of: Rava.Queue.Queue<Item>` | `Option<Item>` | `Item` | — | `kernel` | `public` |
| 192 | `pop front` | `from: Rava.Queue.Queue<Item>` | `Option<Rava.Queue.Removal<Item>>` | `Item` | — | `kernel` | `public` |
| 193 | `pop back` | `from: Rava.Queue.Queue<Item>` | `Option<Rava.Queue.Removal<Item>>` | `Item` | — | `kernel` | `public` |

**`Rava.PriorityQueue`**, prefix `_rava_priorityqueue_`:

| Code | Name | Parameters | Result | Generics | Constraints | Lowering | Visibility |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 194 | `priority queue` | `from: List<Pair<Key,Item>>` | `Rava.PriorityQueue.PriorityQueue<Key,Item>` | `Key`, `Item` | `Key`: `order` | `kernel` | `public` |
| 195 | `push` | `key: Key`, `value: Item`, `to: Rava.PriorityQueue.PriorityQueue<Key,Item>` | `Rava.PriorityQueue.PriorityQueue<Key,Item>` | `Key`, `Item` | `Key`: `order` | `kernel` | `public` |
| 196 | `least` | `in: Rava.PriorityQueue.PriorityQueue<Key,Item>` | `Option<Pair<Key,Item>>` | `Key`, `Item` | — | `kernel` | `public` |
| 197 | `pop least` | `from: Rava.PriorityQueue.PriorityQueue<Key,Item>` | `Option<Rava.PriorityQueue.Extraction<Key,Item>>` | `Key`, `Item` | `Key`: `order` | `kernel` | `public` |
| 198 | `item count` | `of: Rava.PriorityQueue.PriorityQueue<Key,Item>` | `Nat` | `Key`, `Item` | — | `kernel` | `public` |
| 199 | `items` | `of: Rava.PriorityQueue.PriorityQueue<Key,Item>` | `List<Pair<Key,Item>>` | `Key`, `Item` | `Key`: `order` | `kernel` | `public` |

**`Rava.Bitset`**, prefix `_rava_bitset_`:

| Code | Name | Parameters | Result | Generics | Constraints | Lowering | Visibility |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 200 | `empty bitset` | `capacity: Nat` | `Outcome<Rava.Bitset.Bitset,Rava.Bitset.BitsetIssue>` | — | — | `kernel` | `public` |
| 201 | `bitset` | `from: List<Nat>`, `capacity: Nat` | `Outcome<Rava.Bitset.Bitset,Rava.Bitset.BitsetIssue>` | — | — | `kernel` | `public` |
| 202 | `capacity` | `of: Rava.Bitset.Bitset` | `Nat` | — | — | `kernel` | `public` |
| 203 | `member count` | `of: Rava.Bitset.Bitset` | `Nat` | — | — | `kernel` | `public` |
| 204 | `has bit` | `value: Nat`, `in: Rava.Bitset.Bitset` | `Bool` | — | — | `kernel` | `public` |
| 205 | `including bit` | `value: Nat`, `in: Rava.Bitset.Bitset` | `Outcome<Rava.Bitset.Bitset,Rava.Bitset.BitsetIssue>` | — | — | `kernel` | `public` |
| 206 | `excluding bit` | `value: Nat`, `in: Rava.Bitset.Bitset` | `Outcome<Rava.Bitset.Bitset,Rava.Bitset.BitsetIssue>` | — | — | `kernel` | `public` |
| 207 | `combined bits` | `left: Rava.Bitset.Bitset`, `right: Rava.Bitset.Bitset` | `Outcome<Rava.Bitset.Bitset,Rava.Bitset.BitsetIssue>` | — | — | `kernel` | `public` |
| 208 | `shared bits` | `left: Rava.Bitset.Bitset`, `right: Rava.Bitset.Bitset` | `Outcome<Rava.Bitset.Bitset,Rava.Bitset.BitsetIssue>` | — | — | `kernel` | `public` |
| 209 | `excluding bits` | `from: Rava.Bitset.Bitset`, `in: Rava.Bitset.Bitset` | `Outcome<Rava.Bitset.Bitset,Rava.Bitset.BitsetIssue>` | — | — | `kernel` | `public` |
| 210 | `members` | `of: Rava.Bitset.Bitset` | `List<Nat>` | — | — | `kernel` | `public` |

Type entries. `Rava.List`'s entries name no module type, so its `types` list is
empty. Field and case types use the schema's spelling; an opaque type's
representation is `managed` (Design 75 decision 6).

| Module | Name | Kind | Generics | Visibility | Fields or cases |
| --- | --- | --- | --- | --- | --- |
| `Rava.Vector` | `Rava.Vector.Vector` | `opaque`, `managed` | `Item` | `public` | `_storage: Handles<Item>` |
| `Rava.Vector` | `Rava.Vector.ItemRange` | `record` | — | `public` | `start: Index`, `until: Index` |
| `Rava.Vector` | `Rava.Vector.ReversedItemRange` | `record` | — | `public` | `start: Index`, `until: Index` |
| `Rava.Vector` | `Rava.Vector.OutsideVectorRange` | `record` | — | `public` | `start: Index`, `until: Index`, `length: Nat` |
| `Rava.Vector` | `Rava.Vector.OutsideVectorIndex` | `record` | — | `public` | `at: Index`, `length: Nat` |
| `Rava.Vector` | `Rava.Vector.VectorRangeIssue` | `variant` | — | `public` | `ReversedRange: Rava.Vector.ReversedItemRange`, `OutsideVector: Rava.Vector.OutsideVectorRange`, `IndexOutsideVector: Rava.Vector.OutsideVectorIndex` |
| `Rava.Queue` | `Rava.Queue.Queue` | `opaque`, `managed` | `Item` | `public` | `_size: Int`, `_root: Rava.Queue.QueueTree<Item>` |
| `Rava.Queue` | `Rava.Queue.QueueTree` | `variant` | `Item` | `private` | `Leaf: null`, `Node: Rava.Queue.QueueNode<Item>` |
| `Rava.Queue` | `Rava.Queue.QueueNode` | `record` | `Item` | `private` | `_size: Int`, `_item: Item`, `_left: Rava.Queue.QueueTree<Item>`, `_right: Rava.Queue.QueueTree<Item>` |
| `Rava.Queue` | `Rava.Queue.Removal` | `record` | `Item` | `public` | `item: Item`, `remaining: Rava.Queue.Queue<Item>` |
| `Rava.PriorityQueue` | `Rava.PriorityQueue.PriorityQueue` | `opaque`, `managed` | `Key`, `Item` | `public` | `_size: Int`, `_next: Int`, `_root: Rava.PriorityQueue.HeapTree<Key,Item>` |
| `Rava.PriorityQueue` | `Rava.PriorityQueue.HeapTree` | `variant` | `Key`, `Item` | `private` | `Leaf: null`, `Node: Rava.PriorityQueue.HeapNode<Key,Item>` |
| `Rava.PriorityQueue` | `Rava.PriorityQueue.HeapNode` | `record` | `Key`, `Item` | `private` | `_rank: Int`, `_key: Key`, `_sequence: Int`, `_item: Item`, `_left: Rava.PriorityQueue.HeapTree<Key,Item>`, `_right: Rava.PriorityQueue.HeapTree<Key,Item>` |
| `Rava.PriorityQueue` | `Rava.PriorityQueue.Extraction` | `record` | `Key`, `Item` | `public` | `entry: Pair<Key,Item>`, `remaining: Rava.PriorityQueue.PriorityQueue<Key,Item>` |
| `Rava.Bitset` | `Rava.Bitset.Bitset` | `opaque`, `managed` | — | `public` | `_capacity: Nat`, `_words: Words` |
| `Rava.Bitset` | `Rava.Bitset.CapacityLimit` | `record` | — | `public` | `requested: Nat`, `maximum: Nat` |
| `Rava.Bitset` | `Rava.Bitset.OutsideBitset` | `record` | — | `public` | `value: Nat`, `capacity: Nat` |
| `Rava.Bitset` | `Rava.Bitset.CapacityPair` | `record` | — | `public` | `left: Nat`, `right: Nat` |
| `Rava.Bitset` | `Rava.Bitset.BitsetIssue` | `variant` | — | `public` | `CapacityTooLarge: Rava.Bitset.CapacityLimit`, `OutsideCapacity: Rava.Bitset.OutsideBitset`, `CapacityMismatch: Rava.Bitset.CapacityPair` |

## 9. Runtime representation and work

**Managed kinds.** The runtime gains two managed value kinds beside `Int`,
`Number`, `String`, `Record` and `Variant`:

- `Handles<Item>`: an immutable boxed slice of element handles, parameterized by
  its element kind, traced like record fields, charged 128 bytes plus 16 per
  handle, transferred across a task boundary as part of an immutable graph
  snapshot.
- `Words`: an immutable boxed slice of 64-bit words, traced as a leaf, charged
  128 bytes plus 8 per word.

Each is one live value. A kernel assembles a buffer in kernel temporaries,
charged to `collection temporary bytes`, before it allocates the managed value.
`Handles<Item>` records its element kind in the owning type's schema exactly as
`List<T>` does for `Stream`; the runtime derives the element kind from the
schema (`vector_shape(kind) -> element kind`, in the pattern of `list_shape`) and
never from a call site, so equality, ordering in `search sorted`, forged-handle
validation and snapshot transfer of a nested `Vector` need no external kind. The
`_item` and `_key` fields of `QueueNode` and `HeapNode` carry `Item` and `Key` in
the schema the same way.

**Opaque types.** The four types of §8 hold:

| Type | Storage |
| --- | --- |
| `Rava.Vector.Vector<Item>` | one `Handles<Item>` of the elements in order |
| `Rava.Queue.Queue<Item>` | the element count and a `QueueTree`; each `QueueNode` holds the size of its subtree |
| `Rava.PriorityQueue.PriorityQueue<Key,Item>` | the entry count, the next sequence number and a `HeapTree`; each `HeapNode` holds its rank (the length of its right spine), its key, its sequence number and its item |
| `Rava.Bitset.Bitset` | the capacity and `w` words; bits at or beyond `capacity` are zero |

Charges follow the existing formulas: a `Node` variant 160 bytes, a `QueueNode`
192 (four fields) plus its `_size` `Int`, a `HeapNode` 224 (six fields) plus its
`_rank` and `_sequence` `Int` values, the Queue root its `_size` and the
PriorityQueue root its `_size` and `_next`. Tree nodes are ordinary private
records and variants, so the existing tracer, scope renewal, task transfer and
forged-handle validation apply to them without new code paths; `Handles<Item>`
and `Words` need the tracer, the charge formula, the snapshot and `InvalidKind`
validation extended. `MAX_BITSET_CAPACITY` = 1,048,576 is a constant of
`carriers.rs`, independent of every host setting.

**Ticks.** Every kernel runs inside the existing collection transaction. Its
ticks are its published cost: they count toward the execution-step budget, they
have no per-call maximum (Design 75 decision 5), and the tests hold each kernel
to its formula. A kernel charges exactly the following, the first seven being
the runtime's existing charges:

| Step | Ticks |
| --- | --- |
| Reading a List of `n` elements (`list_values`: one per node, one per projection of each link's two fields) | `3n + 1` |
| Building a List of `n` elements (`build_list`: per element a link record and a variant, plus the empty list) | `5n + 1` |
| Building a record of `f` fields (allocation, one per field, sealing) | `f + 2` |
| Building a variant, or allocating an `Int`, a `String` or a `Bytes` value (`allocate_value`) | 1 |
| Building a `Nat`, `Index` or `Position` (`natural`: an `Int` plus a one-field record) | 4 |
| Projecting a record field (`project_record`), including `Index` to its `Nat` and a `Pair` to its sides | 1 |
| Comparing two keys or items for order (`ordered_compare`) | 1 for `Int`, `Nat`, `Number`, `String`, `Instant`, `Duration` and enumerations; 3 for `Index` and `Position` |
| Allocating a `Handles` or `Words` value | 1 |
| Reading or writing one handle of a `Handles` buffer, or one word | 1 |
| Reading one tree node, `Node` or `Leaf`, with its fields | 1 |
| Deciding a tie between equal keys by sequence number | 1 |

A kernel shares handles it already holds instead of allocating: a Bitset result
reuses its input's `_capacity`, and `capacity` returns it. One `Leaf` value is
built per call and shared.

The kernels whose cost grows with their input charge the following, where `c` is the tick cost of one key
comparison and `K ≤ n·⌈log₂ n⌉` is the number of comparisons the bottom-up merge
sort makes. Every kernel accepts any input within the `collection entries`
ceiling and the memory budgets.

| Kernel | Ticks |
| --- | --- |
| `vector(from:)` | `4n + 5` |
| Vector `items(of:)` | `6n + 1` |
| `replace item` | `2n + 6` |
| `slice items` | `2k + 9` |
| `concatenate vectors` | `2(n + m) + 4` |
| `queue(from:)` | `11n + 7` |
| Queue `items(of:)` | `7n + 2` |
| `priority queue(from:)` | `16n + 9 + c·K` |
| PriorityQueue `items(of:)` | `11n + 2` plus `c` per comparison and 1 per tie decided |
| `empty bitset` | `w + 6` |
| `bitset(from:, capacity:)` | `4n + w + 7` |
| `member count` | `w + 4` |
| `including bit`, `excluding bit` | `2w + 6` |
| `combined bits`, `shared bits`, `excluding bits` | `3w + 6` |
| `members(of:)` | `w + 9k + 1` |

The remaining kernels are constant or logarithmic: they charge the steps above
for each node or handle they read and each value they build, and stay below
2,000 ticks for any carrier within the element ceiling (a Queue tree has at most
49 levels and a PriorityQueue right spine at most 21 nodes). A failure result
charges its payload records and variants by the same table. Equality of two
carriers charges one tick per handle, node or word read, plus the ticks of
`equal_iterative` for each pair of elements; it is linear in the carriers' sizes
(`n log n` for PriorityQueue), and only elements that are Sets or Dictionaries
bring Core's pairwise-scan guard with them (Design 75 decision 5).

**Equality dispatch** adds four cases: `Vector` compares lengths, then elements
pairwise; `Queue` linearizes both trees in order into kernel temporaries and
compares pairwise; `PriorityQueue` orders both sides as `items` does, in kernel
temporaries, and compares entries pairwise, ignoring sequence numbers; `Bitset`
compares capacity, then words.

**Transactions.** Temporaries are charged before growth, and a fault releases
every handle allocated since the call began, leaving the inputs untouched. Both
engines dispatch the 34 kernel codes to the same `carriers.rs`.
