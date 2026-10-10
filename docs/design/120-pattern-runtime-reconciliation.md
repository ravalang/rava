# Design 120 — Bounded patterns on the current runtime

## Authority and retained contract

Implementation decisions for the patterns part of [Design 118](118-stdlib-after-rc3.md)'s third
group. [Design 73](73-bounded-patterns.md) and its [operation annex](73-bounded-patterns/OPERATIONS.md) govern the fourteen public operations, typed
failures, scalar coordinates, simple Unicode folding, template grammar and
non-overlapping progression.

The implementation keeps the two fixed lazy DFAs and an explicitly metered Pike
fallback over the pinned Thompson NFA. It drives positional searches itself, so
`a*` over `baab` retains the four matches `[0,0)`, `[1,3)`, `[3,3)`, `[4,4)`.
Every anchor sees the original String. Compilation occurs only at `compile
pattern`; searches and task transfer reuse the immutable compiled program.

## Bridge and representation

Use the current schema-2 carrier and generic-signature support. Allocate the
thirteen kernel codes 287–299 in Design 73 annex table order. `group count` and
`replace each match` are ordinary Rava definitions; the last kernel, `splice
matches`, remains private. `Rava.Pattern` depends on `Rava.String`. Its opaque
public aliases use kernel carriers `KernelPattern` and `KernelReplacement`,
roles 51 and 52 respectively, with equality and no ordering.

A Pattern carrier retains its exact source String as a private field. A runtime
side table, keyed by its managed handle, owns an `Arc` of the compiled forward
and reverse NFAs, their fixed DFA descriptions and group metadata. Replacement
retains its Pattern and template String privately; its side table owns resolved
literal ranges and group indexes. Ordinary structural equality therefore compares
Pattern source and Replacement source/template, as Design 73 specifies. Neither
side table participates in equality or exposes native state to Rava.

Both side tables follow the existing Bytes snapshot convention: destination task
snapshots share immutable storage and charge its complete measured size to their
own heap. Transfer verifies that the expected attachment exists, remaps managed
fields, and never recompiles. Release and failed transactions remove attachments
and their charges exactly once. This representation supersedes Design 73 annex
section 5's proposed new Program value kind and ReplacementPart layout; its
public meaning and lifecycle remain the same.

The dependency manifest records `rava-pattern-0.1`, module `Rava.Pattern`, Unicode
`16.0.0`, and both engine versions. Rust and Python validate the same closed row.
Include the profiles array in the canonical bridge identity alongside dependency
identities. This activates the already declared manifest field on schema 2;
Design 75's proposed schema-3 prerequisite is superseded for this increment.
Profile, Unicode, dependency or implementation changes invalidate the bridge and
existing locks through the established fingerprint mechanism.

## Memory, work and cancellation

Retain source, syntax, group, class and program limits from Design 73: 65,536 source
bytes, depth 64, 32 explicit groups, 512 class occurrences, 1 MiB per NFA and
262,144 forward-state/group products. Validate and reserve before each compiler
stage. Retain the measured parser/HIR reservations of 192 bytes per source byte,
8,192 bytes per class and 8 MiB per NFA build; account simultaneously live programs
and syntax data until each stage releases them. Program publication charges both
NFA memory usages, DFA descriptions and group storage; source storage is already
a managed String and is charged once there.

Search offsets use `usize` with `usize::MAX` as the absent sentinel. This replaces
the annex's u32 assumption: Design 116 permits the host to raise String limits.
No offset is truncated when a String exceeds the previous one-MiB default.
Reserve both fixed DFA caches and the actual Pike arrays before constructing
them. Each active set has dense/sparse u32 state indexes and `s * 2 * (g+1)`
usize capture slots; there are two sets. Two working slot arrays each contain
`2 * (g+1)` usize entries. The closure stack reserves one frame per possible
pending branch/capture restore, bounded by the NFA's actual branch edges plus
capture states plus one. Calculate its charge with Rust's actual frame size.
All vectors use fallible exact reservations. Span/template-result buffers have
separate admitted capacity. This replaces the older fixed-size scratch formula;
the allocation bound derives from the actual representation on each target.

A fresh `Pattern work` counter applies to every kernel call, with default
16,777,216 and host setting `RAVA_MAX_PATTERN_WORK`. Charge DFA bytes, Pike
positions/current-list entries, copied output bytes and existing Runtime::tick
constructor work. Charge compilation source bytes and one tick per 16 bytes of
finished programs. Budget refusal retains the precise resource identity and
releases every partial result through the existing collection transaction.
Checks never expose input text. Task checkpoints run before positional searches;
long metered loops also poll the current cancellation token without extra work
ticks, matching the numeric and codec kernel cancellation convention.

## Qualification

Exercise all fourteen operations through reference and native execution, including
named/optional/empty captures, Unicode scalar ranges, CR/LF/CRLF, simple folding,
whole-input anchors, every typed parser/template failure, replacement callback
order, preserved empty matches and output preflight. Compare the metered Pike
loop against the pinned crate's independent PikeVM on a deterministic matrix;
force both lazy-DFA success and fallback. Check exact/one-over work, String and
heap budgets, cancellation, rollback, forged carrier/schema rejection, source
identity equality and immutable task transfer. Preserve the profile's Unicode
identity and checked public examples.

### Cache reservation correction

The crate's configured cache capacity and `memory_usage()` describe logical
storage. Retained vector capacities and HashMap buckets can exceed that count.
Reserve `8*C + 64*s + 65,536` bytes per cache, where C is the fixed 1,048,576-byte
logical ceiling and s is that cache's NFA state count. The multiplier covers
independently retained transition/state-vector capacities, map bucket slack,
shared-state allocation headers and simultaneous old/new buffers during growth.
The state term covers sparse sets, closure and state-builder storage, with fixed
initial/sentinel overhead separately reserved. The complete two-cache and Pike
reservation is checked before constructing any of those buffers.

The qualification allocator wraps System in a separate measurement executable;
it counts actual live requested allocations and counts old/new realloc buffers
simultaneously. Its ABI boundary is confined to qualification. The expanded
55-case campaign covers repeated one-MiB forward/reverse scans, cache clearing,
give-up and Unicode quit, and preserves every allocation receipt. This bound is
qualified against the pinned crate and Rust 1.96 allocator/container implementation.
Changing either requires this acceptance again. Engine loops report search
progress through Cache::search_start/search_update so the configured minimum
bytes-per-state fallback policy receives the actual traversed positions.

### Capture metadata, template work and result publication

Capture names and slot count come from the source AST. NFA optimization may
remove a group repeated zero times; that group remains in public names and
Match.groups, with an absent value. Pad eliminated trailing capture slots after
searching. Lower nested carrier fields through the existing descriptor-to-type
resolver so Replacement retains the same private Pattern identity.

Validate a replacement template in one allocation-free scan, count its parts,
then reserve one exact part vector and populate it in a second scan. Both scans
charge every inspected byte and poll cancellation. This accounts for transient
allocation and permits cancellation within long literal or hole scans.

Replacement size admission and emission charge one Pattern-work tick for each
template part visited, in addition to output bytes. This adds the previously
omitted O(matches × template parts) work: repeated absent groups can produce no
output while still requiring substantial work. The same counter bounds both
passes; crossing it settles the existing transaction.

Match scalar-coordinate conversion charges the bytes traversed. Public all-matches
and split operations publish managed result elements incrementally, so dense
matches reach the managed-value budget without first collecting an unbounded
span list. Replacements retain admitted spans for exact output-size admission.
The cache campaign includes terminal EOI transitions, reverse cache pressure,
give-up and Unicode-quit counters, and complete release to its original allocator
baseline after each of its 55 rows.
