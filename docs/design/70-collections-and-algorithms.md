# Design 70 — Collections and algorithms

**Status:** `Rava.List` and its fifteen operations are implemented, as
[Design 118](118-stdlib-after-rc3.md) records, with three amendments there: `prepend` and
`reverse` are compiler-only codes 236 and 237 on the schema-2 bridge, not schema-3 entries;
`chunks` and `accumulated states` require shareable elements; and `flatten` costs `O(m + k)` for
`m` outer lists and `k` inner elements. Decision 3's counter helper is no longer needed:
[Design 117](117-nat-arithmetic-and-nested-patterns.md) added `as integer`. `Rava.Vector`,
`Rava.Queue`, `Rava.PriorityQueue` and `Rava.Bitset` are designed and not implemented.
This note covers capabilities VAL-01, VAL-02 and VAL-03. Governing records: SPECIFICATION R009,
R011, R012–R015, R036–R043, R045, R047–R048 and R065; LIBRARY §1–3; STANDARD-LIBRARY.md (the
`Rava.*` namespace, readable wrappers and the closed bridge);
[Design 53](53-values-and-cost-contracts.md), which fixed the value and hash laws,
the cost vocabulary and the two operations `prepend` and `reverse`;
[Design 55](55-failure-and-evidence-contracts.md) for reason families;
[Design 56](56-bundled-standard-library.md) for delivery and admission;
[Design 75](75-shared-foundations-of-the-bundled-library.md) for every mechanism
the bundled modules share: bridge naming and admission, code allocation, bridge
schema 3, the dependency manifest, execution budgets, module-owned opaque types,
labels, names and catalog dependencies. The fourteen-field record of every operation is in the
[operations annex](70-collections-and-algorithms/OPERATIONS.md), together with
the reference source of `Rava.List`, the bridge entries and the runtime
representation with its tick definition.

## The problem

A Rava program has one ordered carrier, `List`, and it is a cons list: constant
head and tail, linear `size` and `extract item at`, and an `append` that rebuilds
the whole spine, so a loop that appends is quadratic. `Set` and `Dictionary`
compare by equality scans. Queries filter, map, group, sort, deduplicate, take
and aggregate, and quantifiers decide `all`, `any`, `none` and counted truths.
Nothing folds a list into a value, zips two lists, splits one into chunks, finds
the position of an element, builds an integer range, serves a queue, orders work
by priority, reads by position in constant time, or holds a dense set of small
integers. Each of these is written by hand today, and paid for in traversal:

```rava
type Turn has
  waiting of List of Int
  and served of List of Int

def serve next(in state of Turn) ret Turn =
  when state.waiting
    is empty then
      return state
    has first as head and rest as tail then
      return Turn { waiting: tail, served: call append(value: head, to: state.served) }

def third(in values of List of Int) ret Option of Int =
  return extract item at (call index(value: 2)) from values

def main() ret Option of Int =
  let queue be Turn { waiting: [4, 8, 15], served: [] }
  let once be call serve next(in: queue)
  let twice be call serve next(in: once)
  return call third(in: call append(value: 16, to: twice.served))
```

This runs today on both engines and prints `present(16)`. Each `serve next`
copies the whole `served` spine, and `third` walks the list from its head.
Design 53 fixed the two operations that make ordered construction linear,
`prepend` and `reverse`, and left the vector, double-ended queue, priority queue
and bitset families, the public hash question, the traversal contract and the
documented costs to this note. Nothing here changes `List`, `Set`, `Dictionary`,
queries or quantifiers: every family composes with them through `List`.

## Decisions

**1. Five bundled modules, one per carrier: `Rava.List`, `Rava.Vector`,
`Rava.Queue`, `Rava.PriorityQueue` and `Rava.Bitset`.** Each module owns one
principal type and takes its name (Design 75 decision 8). A single
`Rava.Collections` would force every phrase to carry its carrier
(`vector item at`, `queue push front`); with one module per carrier the import
alias carries it, `call Vectors.item at(in: table, at: index)`, and a program
admits only the carriers it uses. `Rava.List` is named after the type it
extends, as `Rava.String` is; `Rava.Sequence` would name a type Rava does not
have. The names are plain words where the plain word is accurate. `Queue` is the
double-ended queue, known as a deque: a queue served at both ends is still a
queue. `PriorityQueue` names what the value promises, the least key first;
"heap" is the established name of its storage, a leftist heap, and says nothing
about that promise. `Bitset` keeps the established name because its storage is
its contract: capacity is part of the value, equality includes it and every cost
is stated in 64-bit words. A plain name such as "set of small naturals" would
suggest a `Set of Nat` with Set's costs and no capacity. No module depends on
another catalog module. Each owns its types, its reason family and its
operations.

**2. `Rava.List` is ordinary Rava, except the two constructors of Design 53.** The
fifteen operations are `prepend`, `reverse`, `first items`, `items after first`,
`paired items`, `separated pairs`, `chunks`, `flatten`, `accumulate`,
`accumulated states`, `first matching`, `first index`, `first item`, `last item`
and `integers`. `first item` and `last item` are the function forms of Core's
`extract first` and `extract last`, for where a function value is
needed.
Thirteen are readable Rava definitions over `prepend`, `reverse`,
`repeat` and list matching; they are in the annex, §7, and run from the check
package. `prepend` and `reverse` are compiler-lowered bridge entries (Design 75
decision 1): the compiler lowers them to the core list-cell constructor and to
the existing `_reverse` prelude helper, and no runtime kernel is involved. The
reason is Design 53's bound. Source has no way to build one list cell
except `concatenate lists(left: [value], right: items)`, which allocates three
cells per element when it is repeated inside a loop, so a source `reverse` would
allocate three spine nodes per element where Design 53 promises at most one.
The intrinsics are the missing constructor forms and nothing more; their meaning
is the pure definition in the annex. `concatenate lists` and `append` keep their
Core identity and cost. Filter, map, group, sort, unique, take-first and the
aggregates remain query stages; `all`, `any`, `none` and the counted forms
remain quantifiers. `first items(count:, in:)` exists beside `then take first`
because a plain expression or a function value cannot start a query, and because
`items after first` needs its pair. Nothing else duplicates a narrative form.
`paired items` counts the sizes it reports in source, continuing its step counter
over the longer list's remainder, so its typed failure never depends on a kernel
budget.

**3. Counts are `Nat`, and the module steps them with `Index` and `Position`.**
`first items`, `items after first` and `chunks` take a `Nat`, as `then take first n`
does. `Nat` has neither arithmetic nor a conversion to `Int`; it has order. The
module's private helper `next index(after: Index)` steps a counter through
`as position(value:)` and `index(value: position.value)`, both existing Core
operations, and compares `index.value < count`; `paired items` and `first index`
step the same counter. The counter temporaries are representation, outside the
published allocation bounds. With the Core
`as integer(value: Nat) ret Int` of Design 71 and Design 117, the helper
is removed and the operations count in `Int` (`let limit be call as
integer(value: count)` once, then ordinary arithmetic), with no public change.

**4. `Vector` is contiguous and batch-built: constant-time index, linear
replacement, no push.** A `Vector of (Item)` is an immutable contiguous buffer of
element handles. `item at` is constant; `replace item` and `slice items` copy
handles (`O(n)` and `O(k)`) and share every element. There is no per-element
push, because a loop of pushes on a contiguous buffer is quadratic, and Design 53
forbids a linear-looking name over quadratic work. Programs build a `List` with
`prepend` and `reverse`, or a `Queue`, and call `vector(from:)` once. A
persistent trie with `O(log n)` index and update was not chosen: it is a second
family with different constants and a weaker promise, and no planned library unit needs it. A `Vector` is for reading by position; a `Queue` is for growing.

**5. `Queue` is a persistent weight-balanced tree with worst-case `O(log n)`
ends.** `push front`, `push back`, `pop front`, `pop back`, `front` and `back`
are `O(log n)` in work and in new nodes; `item count` is constant. The two-list
queue was rejected: its `O(1)` bound is amortized over one line of use, and Rava
values are shared, so a program that pops the same queue value twice would pay
the linear reversal twice. A balanced tree keeps a bound that holds for every
caller of every version. The tree is a weight-balanced binary tree with a size
at every node; the balance rule is fixed in the annex, §4. `queue(from:)` builds
the tree directly from the list by halving, so it costs exactly one node per
element. The Queue offers no indexing and no slicing; `items(of:)` and
`vector(from:)` are the way to random access.

**6. `PriorityQueue` is keyed, stable and persistent.** Entries are
`Pair of Key and Item` with `Key supports order`. Only ordered scalars, `Index`,
`Position`, instants, durations and enumerations are ordered in this language,
so a record with a priority supplies its key explicitly and no comparison
function is passed. Ties resolve by insertion order: every priority queue value
carries a sequence counter and every entry its sequence number, so `pop least`
is deterministic and `items(of:)` is a stable sort by key. Storage is a leftist
heap, so `push` and `pop least` are `O(log n)` worst case and `least` is
constant. `priority queue(from:)` sorts the entries stably by key and links them
into one chain, which is a valid leftist heap with rank 1 at every node, so it
builds exactly one node per entry. Merging two priority queues is not in this
cut.

**7. `Bitset` has a fixed capacity that is part of the value.** A `Bitset` holds
naturals below `capacity`, in `⌈capacity / 64⌉` words; `has bit` is constant and
the set operations are linear in words. Two bitsets combine only at equal
capacity, and `CapacityMismatch` is a declared failure: mixed capacities are
almost always a mistake, and zero-extension would hide it. The capacity maximum
is a constant of `Rava.Bitset`, 1,048,576, held as `MAX_BITSET_CAPACITY` in the
runtime's `carriers.rs`, reported as `maximum` in every `CapacityTooLarge` and
never derived from a host setting (Design 75 decision 5). It bounds one value to
16,384 words and 131,200 bytes of charge. A capacity above it is the typed
failure `CapacityTooLarge`, checked before any word is allocated. Below it, words
are charged to the heap budget like any value, and listing the members of a
well-filled bitset is bounded by the memory budgets like any List (decision
11).

**8. The four carriers hold shareable values only.** `vector(from:)`,
`queue(from:)`, `priority queue(from:)`, `push` and every later operation reject
an element type that contains an affine owner (`Stream`, transitively) with
`E_RESOURCE` at the caller's argument. Nearly every carrier operation either
duplicates an element (`item at`, `front`, `least`) or discards one
(`replace item`, `slice items`, `pop front`), so under Core's rule for
loss-capable kernels a carrier of streams could do almost nothing; a clear
refusal is better than a carrier with three usable operations. `List` remains
the carrier of streams, as today. `Rava.List` operations are ordinary generic
functions and inherit the existing rule: the specialized body is accepted when it
neither duplicates nor discards an owner, which the compiler's specialization
recheck already decides. The annex fixes, row by row, which operations accept an
affine `Item`; those rows are the contract, and a rejected instantiation is
reported as `E_RESOURCE` at the caller's argument of the public wrapper, with
the wrapper's operation identity, exactly as the carriers report it.

**9. Equality is by contents; nothing orders; no public hash in this cut; the
existing carriers do not change.** A `Vector` and a `Queue` are equal when their
sequences are; a `PriorityQueue` when the sequences `items(of:)` would return
are; a `Bitset` when capacity and members are. A `PriorityQueue` compares keys
and items, so it supports equality when `Key` and `Item` do (every ordered `Key`
does). Tree shape, buffer sharing and sequence counters are representation and
never affect identity, as Design 53 requires. None of the four supports order.
Because a pure-Rava tree of public records would compare by shape, the four
carriers are runtime kernels with kernel-defined equality (decision 12). A
public noncryptographic hash with a named profile is not offered: a public
profile must be stable across releases, which needs a canonical encoding of
nested unordered values, a codec decision (Design 60) and a digest decision
(Design 64), and no operation in this note needs one. A hash index behind `Set`
and `Dictionary` remains an implementation change that Design 53 admits only
with collision, allocation and source-semantics evidence; their public
signatures and documented equality-scan costs are unchanged by this note, and
their element visits are a regression gate (test 8).

**10. Traversal is eager and explicit.** Every carrier has `items(of:)`, and that
`List` is the way into `from ... as`, the quantifiers and `for each`. No
operation is lazy, no infinite producer exists, and nothing changes the
evaluation of `List`, queries or `for each`. A callback of `accumulate`,
`accumulated states`, `first matching` or `first index` is pure and runs once per
visited element, in list order; the two searches stop at the first true
predicate.

**11. Failures are three closed families; absence is `Option`; budgets are
faults.** `ListShapeIssue` (`SizeMismatch`, `ZeroChunk`), `VectorRangeIssue`
(`ReversedRange`, `OutsideVector`, `IndexOutsideVector`) and `BitsetIssue`
(`CapacityTooLarge`, `OutsideCapacity`, `CapacityMismatch`) carry coordinates,
sizes and capacities, never element values. The Vector coordinates follow `Rava.String`'s
`StringRangeIssue` (Design 75 decision 8): `start` and `until` of `Index`, and
the vector's `length` of `Nat`. An index read past the end is `absent`; an index
write past the end is `IndexOutsideVector`: a read that finds nothing is
expected, a write to nowhere is an error. `paired items` requires equal sizes
and reports both, rather than truncating silently.

Every carrier kernel's work is a stated function of its input and result
sizes: linear, or `n log n` for `priority queue(from:)`, a PriorityQueue's
`items` and `search sorted`. Under Design 75 decision 5, such a kernel has no per-call work maximum. What bounds it is what
bounds its input: the `collection entries` ceiling of 1,048,576 elements per
carrier and the memory budgets, each with a host setting. The annex, §9, defines
the tick for every kernel from the runtime's existing charges (reading one List
element costs three ticks, building one costs five, building a `Nat` four). Those
tick formulas are the published cost of each operation: they count toward the
execution-step budget when a host sets one, and the tests hold every kernel to
its formula. Any List a program can build, a carrier can be built from, and any
carrier can be listed. `Rava.List` operations run no kernel, and the same
budgets bound them. A List of distinct `Int` values holds 450 bytes and three
live values per element, so the default budgets (64 MiB and 262,144 live values)
hold at most 87,381 such elements; a host that raises them can reach the
1,048,576-element ceiling. Exceeding any budget is an R011 fault with the inputs
intact. The one declared
limit is the bitset capacity, because it is a property of the value checked
before allocation. The span of `integers` is not declared: under the default
budgets a List faults on `live managed values` long before any span limit could
matter, so a typed span limit would name a bound the program never reaches and
would make the only range constructor an `Outcome`.

**12. The carrier kernels are Rust in the runtime, shared by both engines, with
no new dependency.** The 34 carrier kernels are implemented in `rava-runtime` in
the pattern of the String kernel and reached through the closed bridge of
Design 75 decisions 1–3, so native and reference execution run the same code.
Their prefixes are `_rava_list_`, `_rava_vector_`, `_rava_queue_`,
`_rava_priorityqueue_` and `_rava_bitset_`, and the 36 entries occupy
`Rava.List`'s and the four carriers' blocks of Design 75 decision 2 in the
annex's table order. No crate is added, so no row joins the bridge dependency
manifest and nothing enters Design 61/58 admission. `Vector`, `Queue`,
`PriorityQueue` and `Bitset` are module-owned opaque types in the `managed`
representation of Design 75 decision 6: `Vector` and `Bitset` hold new managed
value kinds, `Queue` and `PriorityQueue` private records and variants declared
with the type (annex §9).

**13. No new syntax.** Every operation is a labelled call; every type is a
record, a variant or a module-owned opaque type; every example below uses the
current grammar.

## Shape

| Module | Types | Operations |
| --- | --- | --- |
| `Rava.List` | `ListSizes`, `ListShapeIssue` | `prepend(value:, to:)`, `reverse(in:)`, `first items(count:, in:)`, `items after first(count:, in:)`, `paired items(left:, right:)`, `separated pairs(in:)`, `chunks(in:, size:)`, `flatten(in:)`, `accumulate(over:, initial:, using:)`, `accumulated states(over:, initial:, using:)`, `first matching(in:, where:)`, `first index(in:, where:)`, `first item(in:)`, `last item(in:)`, `integers(starting:, until:)` |
| `Rava.Vector` | `Vector of (Item)`, `ItemRange`, `ReversedItemRange`, `OutsideVectorRange`, `OutsideVectorIndex`, `VectorRangeIssue` | `vector(from:)`, `items(of:)`, `item count(of:)`, `item at(in:, at:)`, `replace item(in:, at:, with:)`, `slice items(from:, range:)`, `concatenate vectors(left:, right:)`, `search sorted(in:, for:)` |
| `Rava.Queue` | `Queue of (Item)`, `Removal of (Item)` | `queue(from:)`, `items(of:)`, `item count(of:)`, `push front(value:, to:)`, `push back(value:, to:)`, `front(of:)`, `back(of:)`, `pop front(from:)`, `pop back(from:)` |
| `Rava.PriorityQueue` | `PriorityQueue of (Key, Item)`, `Extraction of (Key, Item)` | `priority queue(from:)`, `push(key:, value:, to:)`, `least(in:)`, `pop least(from:)`, `item count(of:)`, `items(of:)` |
| `Rava.Bitset` | `Bitset`, `CapacityLimit`, `OutsideBitset`, `CapacityPair`, `BitsetIssue` | `empty bitset(capacity:)`, `bitset(from:, capacity:)`, `capacity(of:)`, `member count(of:)`, `has bit(value:, in:)`, `including bit(value:, in:)`, `excluding bit(value:, in:)`, `combined bits(left:, right:)`, `shared bits(left:, right:)`, `excluding bits(from:, in:)`, `members(of:)` |

Forty-nine operations: fifteen in `Rava.List`, eight in `Rava.Vector`, nine in
`Rava.Queue`, six in `Rava.PriorityQueue`, eleven in `Rava.Bitset`. Labels follow
Design 75 decision 7: the carrier constructors take their list with `from:`,
`integers` takes its start with `starting:`, and the folds take their initial
state with `initial:`. `item count` is one name in three modules and `items` in
four, because the alias qualifies each and no Core name collides; Core `size`
keeps its enumerated carriers (LIBRARY §2).

The records and variants, in Rava declaration syntax:

```rava
public type ListSizes has
  left of Nat
  and right of Nat

public type ListShapeIssue is either
  SizeMismatch with ListSizes
  or ZeroChunk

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

public type Removal with any Item has
  item of Item
  and remaining of Queue of (Item)

public type Extraction with any Key, Item has
  entry of Pair of Key and Item
  and remaining of PriorityQueue of (Key, Item)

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

`Vector of (Item)`, `Queue of (Item)`, `PriorityQueue of (Key, Item)` and
`Bitset` have no source declaration. They are module-owned opaque types, named
through the alias (`Vectors.Vector of (Int)`); their private fields and storage
are in the annex, §9. `ItemRange` is a half-open, reusable coordinate with no
retained source, as Design 52's ranges are; `ReversedRange` is checked before
`OutsideVector`. `Vector`, `Queue` and `PriorityQueue` support equality when
their element types do; `Bitset` always does; none supports order.

Limits, all concrete. A carrier kernel has no per-call work maximum (decision
11); its cost is the formula of annex §9. A carrier value holds at most
1,048,576 elements (`collection entries`, host setting
`RAVA_MAX_COLLECTION_ENTRIES`). Bitset capacity is at most `MAX_BITSET_CAPACITY`,
1,048,576 (a typed failure beyond it). Every allocation is charged to the
existing logical heap budget, 64 MiB by default, and counts one live value
against the existing live-value budget, 262,144 by default. The charges are a
List spine node 320 bytes (one variant and one link record), a Vector buffer 128
bytes plus 16 per element, a Queue node 160 bytes (variant) plus 192 (four-field
record) plus one `Int`, a PriorityQueue node 160 plus 224 (six-field record)
plus two `Int` values, the Queue root one `Int` and the PriorityQueue root two,
and a Bitset 128 bytes plus 8 per word. The execution-step budget, opt-in
through `RAVA_MAX_STEPS`, covers every traversal, callback and kernel tick. Every
kernel polls task cancellation every 65,536 ticks (Design 75 decision 5). Every kernel reserves result and temporary
storage before growth and releases partial storage on failure through the
existing collection transaction.

Costs, in one line per family; the annex gives work and allocation per
operation. `Rava.List` operations are linear in the elements they visit and
allocate one spine node per output element; `items after first` allocates no
spine and returns the shared tail. Vector reads are constant; writes and slices
are linear in copied handles. Queue and PriorityQueue operations are `O(log n)`
worst case with `O(log n)` new nodes; `priority queue(from:)` is
`O(n · log n · C)`. Bitset operations are `O(⌈capacity / 64⌉)` except constant
`has bit`. Every `items(of:)` is linear, except the PriorityQueue's, which sorts.
Equality is linear in elements for `Vector`, `Queue` and `Bitset` and
`O(n · C · log n)` for `PriorityQueue`. `C` and `E` are Design 53's key ordering
and equality costs and are not constant.

## Examples

The first three programs use the five modules; programs using only `Rava.List` run as bundled
imports. They were first checked and run from a check package.
Its `[modules]` table maps each of the five domains to a project module standing
in for it: `rava-list.rava` is the annex §7 source with the bodies of `prepend`
and `reverse` replaced by source witnesses, and the other four declare the public
types and every operation with exactly the annex signatures, over Lists. The
stand-ins model the opaque carriers as public records, so they do not enforce
opacity. Design 56 keeps a project domain spelled `Rava.X` a project module while
the standard one is not admitted. `rava check --manifest rava.toml` passes, and
`rava run` and `rava reference` with `--entry Reports.main`, `Dispatch.main` and
`Rota.main` print the outputs stated below. The fourth program is the problem's
program; `problem.rava` in the package runs today as a standalone file.

**Success.** Build a range, accumulate it, index it:

```rava
domain Reports
import Rava.List as Lists
import Rava.Vector as Vectors

def add(state of Int, item of Int) ret Int =
  return state + item

def main() ret Int =
  let scores be call Lists.integers(starting: 10, until: 16)
  let total be call Lists.accumulate(over: scores, initial: 0, using: function add)
  let table be call Vectors.vector(from: scores)
  let third be when call Vectors.item at(in: table, at: call index(value: 2))
    is present with value then
      yield value
    is absent then
      yield 0
  return total + third
```

`scores` is `[10, 11, 12, 13, 14, 15]`, `total` is `75`, `third` is `12`; the
program prints `87`. The package admits both modules:

```toml
[standard]
modules = ["Rava.List", "Rava.Vector"]
```

**Absence.** A queue and a priority order; the empty queue serves nobody:

```rava
domain Dispatch
import Rava.Queue as Queues
import Rava.PriorityQueue as Priorities

def serve(from queue of Queues.Queue of (String)) ret String =
  when call Queues.pop front(from: queue)
    is present with removal then
      return removal.item
    is absent then
      return "nobody waiting"

def main() ret String =
  let waiting be call Queues.queue(from: ["Ana", "Rui"])
  let served be call serve(from: waiting)
  let later be call Queues.push back(value: "Iva", to: waiting)
  let urgent be call Priorities.priority queue(from: [(3, "audit"), (1, "outage"), (3, "backup")])
  let soonest be when call Priorities.least(in: urgent)
    is present with entry then
      yield entry.right
    is absent then
      yield "idle"
  let nobody as List of String be []
  let idle be call serve(from: call Queues.queue(from: nobody))
  let line be call concatenate(left: served, right: call concatenate(left: ", ", right: soonest))
  return call concatenate(left: line, right: call concatenate(left: ", ", right: idle))
```

`served` is `"Ana"`; `waiting` is unchanged, so `later` holds Ana, Rui, Iva;
`soonest` is `"outage"`; the empty queue gives `"nobody waiting"`. The program
prints `Ana, outage, nobody waiting`.

**Declared failure.** A rota pairs names with days and counts the covered days
of a week; `?` propagates the shared reason family:

```rava
domain Rota
import Rava.List as Lists
import Rava.Bitset as Bitsets

type RotaIssue is either
  Shape with Lists.ListShapeIssue
  or Bits with Bitsets.BitsetIssue

def paired days(names of List of String, days of List of Nat) ret Outcome of (List of (Pair of String and Nat)) because RotaIssue =
  when call Lists.paired items(left: names, right: days)
    is perfect with pairs then
      return perfect with pairs
    is imperfect with issue then
      return imperfect with Shape with issue

def covered(days of List of Nat) ret Outcome of Nat because RotaIssue =
  when call Bitsets.bitset(from: days, capacity: 7)
    is perfect with week then
      return perfect with call Bitsets.member count(of: week)
    is imperfect with issue then
      return imperfect with Bits with issue

def weekly plan(names of List of String, days of List of Nat) ret Outcome of (Pair of (List of (Pair of String and Nat)) and Nat) because RotaIssue =
  let pairs be call paired days(names: names, days: days)?
  let count be call covered(days: days)?
  return perfect with (pairs, count)

def describe(issue of RotaIssue) ret String =
  when issue
    is Shape with shape then
      when shape
        is Lists.ListShapeIssue.SizeMismatch with sizes then
          when sizes.left < sizes.right
            is true then
              return "more days than names"
            is false then
              return "every name needs one day"
        is Lists.ListShapeIssue.ZeroChunk then
          return "chunks need a size"
    is Bits with bits then
      when bits
        is Bitsets.BitsetIssue.OutsideCapacity with outside then
          return "a day is outside the week"
        is Bitsets.BitsetIssue.CapacityTooLarge with limit then
          return "the week is too large"
        is Bitsets.BitsetIssue.CapacityMismatch with capacities then
          return "the weeks differ"

def report(names of List of String, days of List of Nat) ret String =
  when call weekly plan(names: names, days: days)
    is perfect with plan then
      when call Lists.last item(in: plan.left)
        is present with pair then
          return call concatenate(left: "planned through ", right: pair.left)
        is absent then
          return "planned nothing"
    is imperfect with issue then
      return call describe(issue: issue)

def main() ret String =
  let short be call report(names: ["Ana", "Rui", "Iva"], days: [1, 3])
  let outside be call report(names: ["Ana", "Rui"], days: [1, 9])
  let planned be call report(names: ["Ana", "Rui"], days: [1, 3])
  let line be call concatenate(left: short, right: call concatenate(left: "; ", right: outside))
  return call concatenate(left: line, right: call concatenate(left: "; ", right: planned))
```

The first plan fails in `paired items` with `SizeMismatch` carrying `left: 3,
right: 2`; the second passes `paired items` and fails in `bitset` with
`OutsideCapacity` carrying `value: 9, capacity: 7`; the third returns the two
pairs and the count `2`, and `last item` names the last person planned. The
program prints `every name needs one day; a day is outside the week; planned
through Rui`.

**Executable today.** The problem's program prints `present(16)` with
`rava check`, `rava run` and `rava reference`. The annex's `Rava.List` harness,
`--entry Harness.main` in the same package, prints the record quoted in annex §7
on both engines.

## Deliberately not in this cut

- **A public hash operation and a hash-indexed `Set` or `Dictionary`**
  (decision 9): the profile belongs with canonical encoding and digests; the
  index is an implementation change with its own evidence gate in Design 53.
- **A persistent vector, a sorted map and a sorted set.** Each is a new family
  with its own costs; no planned library unit needs one. An ordered view of a
  `Dictionary` is `ordered entries` today.
- **Priority queue merge and update.** Merging needs a rule for interleaving two
  insertion orders; updating needs entry identity. Both are additive later.
- **Queue indexing and slicing.** `vector(from: items(of: queue))` gives random
  access at its documented cost.
- **A larger per-call budget for whole-carrier reads.** Design 75 decision 5
  keeps the carrier kernels in the Collection family, so one call reads at most
  the elements decision 11 states. A program that needs more reads a Vector in
  pieces with `slice items`, or drains a Queue or a PriorityQueue by popping.
- **Lazy sequences, generators and infinite producers.** Design 53 requires a
  separate API; nothing here is lazy.
- **Sorting and searching over `List`.** Sorting is a query stage with a key;
  `search sorted` is a Vector operation because binary search needs constant
  indexing.
- **A mutable builder or a State-backed collection.** Design 53 keeps builders
  inside operations; a `Cell` already holds a whole immutable carrier.
- **`for each` or queries directly over the new carriers.** `items(of:)` is
  explicit and linear; avoiding it would need a language change.
- **`Nat` arithmetic or a `Nat` to `Int` conversion.** Mathematics owns them
  (Design 71: Core `as integer(value: Nat) ret Int`, `natural sum` in
  `Rava.Mathematics`); decision 3 steps counters with existing operations until
  `as integer` lands, then counts in `Int` with no public change.

## Changes to earlier records

Design 70 changes no earlier record on its own. Its module sections in STANDARD-LIBRARY.md, its
conformance fixtures and its catalog entries are new text. It depends on three changes that
other notes make:

1. **[Design 56](56-bundled-standard-library.md) §4, through Design 75 change 1.**
   The `_rava_list_` prefix, admission of compiler-lowered entries (the
   intrinsic bodies of `prepend` and `reverse`, decision 2), global codes and
   bridge schema 3 with the module-owned opaque types of annex §8. For List,
   Design 118 uses the schema-2 bridge instead.
2. **LIBRARY.md, through Design 75 change 5.** The "Bundled libraries" section
   lists the modules of this note.
3. **LIBRARY §2 and SPECIFICATION R009, through Design 71 change 2.** The Core
   `as integer(value: Nat) ret Int`, which decision 3 waits for before it counts
   in `Int`; Design 117 added it.

## Consequences

| Location | Change |
| --- | --- |
| `docs/spec/v0.1/STANDARD-LIBRARY.md` | Five module sections in the form of the String section: types, operation tables, laws, limits (including `MAX_BITSET_CAPACITY` and the per-call maxima of decision 11) and costs; the `[standard]` example gains the new names. |
| `docs/spec/v0.1/LIBRARY.md` | No change of its own. The "Bundled libraries" section is Design 75's change (its Changes to earlier records, item 5) and lists these five modules. No Core primitive changes. |
| `docs/spec/v0.1/CONFORMANCE.md` and fixtures | Positive fixtures per module; negative fixtures for affine elements, a missing order constraint and a forged carrier. |
| `stdlib/modules.json`, `stdlib/Rava/{List,Vector,Queue,PriorityQueue,Bitset}.rava` | Five catalog entries with empty dependencies; wrapper sources (`List` per annex §7, with the two intrinsic bodies). |
| `stdlib/bridge-signatures.json`, `stdlib/bridge-sources.json` | The 36 schema-3 entries and the type entries of annex §8; the runtime kernel source `carriers.rs` joins the bridge sources. No row in `stdlib/bridge-dependencies.json`. |
| Design 75 | Its module lists (decisions 1, 2, 5 and 9) and its opaque-type examples (decision 6) name `Rava.Queue` and `Rava.PriorityQueue` in place of `Rava.Deque` and `Rava.Heap`, with the prefixes `_rava_queue_` and `_rava_priorityqueue_`. |
| `crates/rava-core/src/collections.rs`, new `carriers.rs`, `metadata.rs` | `CollectionOp` variants for the 34 kernels with their descriptor table and role-aware signature checks (`ordered`, `equatable`, element-kind agreement); the kernel codes join `discards_affine`; the four opaque types with their assigned `TypeRole` values. |
| `crates/rava-runtime/src/` new `carriers.rs`; `lib.rs`, `equality.rs`, `task_transfer.rs`, `records.rs` | Two managed value kinds, `Handles<Item>` and `Words`, traced and charged as annex §9 states; `MAX_BITSET_CAPACITY`; the kernels, counting execution steps by the §9 tick table with no per-call work maximum and polling cancellation every 65,536 ticks; sequence equality for the four types; snapshot transfer of the new kinds; `InvalidKind` on forged storage. |
| `crates/rava-compiler/src/standard_intrinsics.rs`, `standard.rs`, `package/resolve.rs`, `elaboration/types.rs` | Lowering of `_rava_list_prepend` and `_rava_list_reverse` to the core cell constructor and `_reverse`; equality support for the carriers by element type; affine elements reported at the caller's argument with the wrapper's operation identity. |
| `crates/rava-compiler/src/elaboration/ownership.rs` | No rule change; the specialization recheck decides the `Rava.List` cases against the annex's rows, and a rejection is reported at the caller's argument of the public wrapper. |
| `crates/rava-codegen`, `crates/rava-reference` | Dispatch of the new codes through the shared runtime kernel; no separate implementation. |
| The diagnostic catalog | Only if the call-site affine report is a new builder. |
| A collections guide (new) and the capability map | Guide with the four programs and the cost tables; VAL-01/02/03 rows updated after qualification, not before. |
| `examples/packages/collections/` | The check package with the stand-in modules removed: the three programs as a package with `[standard] modules` listing the five modules, and its lock. |
| `tools/check_stdlib.py`, `tools/verification/fixtures/collections-*.json` | Operation matrix rows for the 49 operations through both engines; the cost campaign's input families and envelopes, and the §9 tick formulas. |
| Compiler tests `standard_library.rs`, `standard_intrinsics.rs`, `ownership_diagnostics.rs`; runtime tests `standard_collections.rs` (new) | Per the tests below. |

## Tests

Each test names the decision it checks; every runtime case runs on both engines
and compares results (decision 12). Ceiling cases run with `RAVA_MAX_HEAP_BYTES`
set to 2 GiB and `RAVA_MAX_VALUES` set to 16,777,216; the default-budget cases
record the fault resource and the size at which each operation stops.

1. **Prepend and reverse laws (2).** For empty, one-element, nested and
   1,048,576-element lists (the last under the ceiling budgets):
   `reverse(reverse(xs)) = xs`; `prepend` shares the whole tail (the tail handle
   is identical); `reverse` allocates exactly one spine node per element and
   `prepend` a constant number, measured with the allocation counters; neither
   charges kernel ticks; the intrinsic lowering and the annex definitions
   give equal results; under the default budgets a `reverse` whose input and
   result need more than 262,144 live values faults on `live managed values`
   with the input intact.
2. **List family (2, 3, 11).** `first items` and `items after first` at `count`
   0, `n`, `n + 1` and 2⁶⁴, with `items after first` returning the shared tail;
   `paired items` of equal and unequal sizes with the payload sizes checked,
   including a mismatch between lists of 400,000 and 400,001 elements under the
   ceiling budgets, which returns `SizeMismatch` rather than a fault;
   `separated pairs(paired items(a, b))` round trip; `chunks` with sizes 1, `n`,
   `n + 1` and 0; `flatten` of empty inner lists; `accumulate` and
   `accumulated states` order and `n + 1` states; `first matching` and
   `first index` short-circuit, counted by callback invocations; `first item`
   and `last item` agree with `extract first` and `extract last`;
   `integers` with `until ≤ starting` and negative bounds, and `integers` over a
   span that exhausts the default budgets is a `live managed values` fault.
3. **Affine elements (8).** A `Vector`, `Queue` or `PriorityQueue` of `Stream` is
   `E_RESOURCE` at the caller's argument; each of the fourteen `Rava.List` rows
   with an `Item` is instantiated over a list of streams and asserted
   individually against the annex's ownership row: `prepend`, `reverse`,
   `separated pairs`, `chunks`, `flatten`, `accumulate` and `accumulated states`
   are accepted and the streams are closed afterwards; `first items`,
   `items after first`, `paired items`, `first matching`, `first index`,
   `first item` and `last item` are rejected, with the diagnostic at the caller's argument of the
   public wrapper carrying the wrapper's operation identity;
   `accumulated states` over an affine `State` is rejected the same way; core
   and runtime reject a forged call with the same codes.
4. **Vector (4, 11).** `item at` at 0, `n − 1`, `n` and 2⁶⁴ (absent beyond);
   `replace item` at `n` is `IndexOutsideVector` carrying `at: n, length: n`;
   `slice items` with reversed, outside and equal bounds in that precedence,
   `OutsideVector` carrying `start`, `until` and `length`; `concatenate vectors`
   with empties; `search sorted` on sorted input finds the first of equal keys
   and on unsorted input follows the documented probes; equality across vectors
   built by `vector`, `slice items` and `concatenate vectors`.
5. **Queue (5).** Every interleaving of eight pushes and pops at both ends,
   compared with a List model; the source queue is unchanged after each
   operation; repeated `pop front` on the same value costs `O(log n)` node reads
   each time (no hidden reversal); `item count` is constant; the weight
   invariant of annex §4 holds at every node after every operation;
   `queue(from:)` allocates exactly `n` nodes for `n = 64 … 512`, measured with
   the allocation counters.
6. **PriorityQueue (6).** Equal keys pop in insertion order; `items` equals a
   stable sort by key of the input; `push` then `pop least` on a shared priority
   queue; the empty one is `absent`; priority queues built differently with
   equal pop sequences are equal; those whose insertion order differs among
   equal keys with distinct items are not equal, and are equal when the tied
   items are equal; `priority queue(from:)` allocates exactly `n` nodes; keys of
   every ordered type (Int, Nat, Number, String, Instant, Duration, Index,
   Position, enumeration).
7. **Bitset (7, 11).** Capacity 0, 1, 64, 65, 1,048,576 and 1,048,577 (typed
   failure reporting `maximum: 1048576`); `bitset(from:)` with duplicates and
   with the first outside value reported in list order; `has bit` beyond
   capacity is false; set operations against a model on `Set of Nat`;
   `CapacityMismatch`; `members` ascending, and at capacity 1,048,576 under the
   ceiling budgets a full bitset lists all 1,048,576 members; equality includes
   capacity; a run with `RAVA_MAX_COLLECTION_ENTRIES` lowered still reports
   `maximum: 1048576`, because the capacity is a typed constant.
8. **Equality and hash law (9).** `Vector`, `Queue`, `PriorityQueue` and
   `Bitset` inside `Set` and as `Dictionary` keys: equal values collapse,
   unequal values do not; Design 53's forced-collision tests extend to keys
   containing the new carriers; no `Set` or `Dictionary` kernel changes its
   element visits (regression counters).
9. **Traversal (10).** `items(of:)` feeds a query, a quantifier and `for each`
   with the construction order; no operation evaluates a callback more than once
   per element.
10. **Adversarial cost (4–7, 11).** For `n = 64, 128, 256, 512`: element visits,
    spine and node allocations, temporary and peak managed bytes and the
    ticks of every operation, with keys that are equal,
    distinct, deeply nested and 4,096-bit integers, and with `Nat` and `Index`
    arguments of 4,096 bits; the ticks of every linear kernel equal its annex §9
    formula; `replace item` in a loop is measured and documented as quadratic;
    Queue and PriorityQueue allocations grow as `O(log n)`. Under the ceiling
    budgets, every kernel of annex §9 succeeds on a 1,048,576-element input and
    never reports a work fault; a push onto a Queue and onto a PriorityQueue of
    1,048,576 elements is a `collection entries` fault with the input intact,
    and with `RAVA_MAX_COLLECTION_ENTRIES` raised it succeeds. With
    `RAVA_MAX_STEPS` set below a kernel's formula, the call faults on
    `execution step`; a task cancelled during `vector(from:)` of 1,048,576
    elements observes the cancellation within 65,536 ticks. Under the default budgets
    the size at which each carrier stops and its fault resource are recorded; a
    bitset of capacity 1,048,576 under a 64 KiB heap budget is a
    `collection temporary bytes` fault with the inputs intact.
11. **Storage and tracing (12).** Elements reachable only through a carrier
    survive scope renewal; a released carrier releases its buffer; a forged
    `_storage`, `_root` or `_words` field is `InvalidKind`; a carrier crosses a
    task boundary as an immutable graph and keeps its equality; both engines
    share the kernel.
12. **Delivery (1, 12).** `[standard]` admission of each module alone and of all
    five; go-to-definition opens the wrappers; lock schema 2 locks refresh with
    `rava lock`; the extracted release runs the three programs without the stdlib
    directory; the check package's three programs give the same output against
    the bundled modules.
