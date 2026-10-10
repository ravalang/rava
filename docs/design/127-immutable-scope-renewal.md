# Design 127 — Incremental renewal of immutable scope state

Implemented. An internal, behaviour-preserving collector refactor under
[Design 53](53-values-and-cost-contracts.md) and [Design 118](118-stdlib-after-rc3.md)
decision 5, which left large-list traversal cost open. The public language, operation contracts,
logical charges, configured limits and collection boundaries remain unchanged.
The 10,000-element program that constructs a list, reverses it and checks its size
runs in about 2.3 seconds natively, where before it was stopped after minutes.

## Problem

Each `renew` currently traces the complete result graph and scans every handle
owned by the loop frame. Prepending one new element consequently revisits every
earlier element. Repeating this operation is quadratic even though the operation
itself allocates one link and one variant and shares its tail. Changing the mark
set alone would leave the full survivor scan in place.

## Decisions and representation

1. Incremental renewal applies to immutable programs with the default traversal
   allowance, no explicit execution-step maximum and no active bounded kernel.
   Programs with Cell or Stream schemas, explicit traversal or step limits, or
   active kernel accounting retain the existing collector. This preserves their
   exact rejection and cleanup paths. Schema sealing already determines whether
   a program is mutable; the decision is shared by native and reference execution.

2. For each frame, retain its previous managed result root and the boundary
   between previously retained handles and fresh allocations. Each slot stores
   its position in the frame's owned vector and the number of incoming references
   from reachable nodes owned by that same frame, including its result root.
   Ancestor-owned nodes are omitted exactly as in the existing immutable trace.
   New slots begin with zero references. Immediate results have no managed root.

3. Preflight only the previously untracked nodes reachable from the next result.
   Validate their handles, sealed values, field kinds and child references before
   committing changes. A temporary sentinel marks each discovered slot once;
   restore all sentinels on failure. An intrusive work chain uses one link in each admitted slot, with
   its first and last indices held on the host stack. Count actual aggregate
   visits as runtime work. No retained descendant is visited again merely because
   a new node points to it.

4. Activate the new root and the outgoing edges of newly discovered nodes before
   removing the previous root. When a reference count becomes zero, subtract its
   outgoing references and visit any newly unreachable children. Repeated child
   references count separately. This handles shared subgraphs, shrinking tails
   and replacement with disjoint state. Immutable construction accepts sealed
   children, so these graphs are acyclic; mutable cycles stay on the full tracer.

5. Scan only fresh allocations for unreachable temporaries. Remove discarded
   slots from the owned vector in constant time using their recorded positions,
   updating the moved slot's position. Reclaim them at this renewal, using the
   existing release function. Retained slots are left in place. Internal slot/free
   ordering may change; mutable resource cleanup continues on its existing path.

6. Function/scope exit and tail transfer continue using the existing full trace.
   Clear incremental counts when ownership changes. A full-trace renewal clears
   its frame's incremental state, so later eligible renewal reconstructs it from
   the current graph. Collection-transaction rollback still removes its fresh
   allocation suffix. Snapshot imports become fresh allocations in their frame.

7. Keep existing logical managed-value charges. Fixed per-slot metadata, including its work-chain link and owned handle,
   must fit the existing 128-byte base allowance; enforce that representation
   bound in a test. Renewal allocates no separate scratch buffer, so growth has
   no scratch reallocation overlap and shrinkage retains only the existing slot
   arena. Slot capacity retains the existing arena lifetime and admission bound. Under the default
   traversal limit, each child field already carries a 16-byte charge and each
   managed node at least 128 bytes. Thus the admitted graph's edges plus its root
   fit the existing heap-derived traversal allowance. Explicit edge limits retain
   their original full-trace checks. Runtime ticks decrease with avoided work;
   public reference instruction counts are unchanged.

## Scope and cost

Growing a retained immutable list performs work proportional to new nodes and
discarded state per renewal. Shrinking a list visits the removed prefix. Replacing
state can visit the complete discarded graph, once. The initial trace and final
scope exit make linear node/edge visits; the full tracer retains its logarithmic
set overhead. Ownership and work-chain metadata are bounded by admitted slots. Public List algorithms, native ABI, mutable tracing, tail-call
optimization and explicit-budget collector performance are outside this cut.

## Consequences

| Area | Change |
| --- | --- |
| Runtime frame/slot bookkeeping | Track current-frame references, fresh allocations and owned positions. |
| Runtime renewal | Add immutable incremental path with preflight and existing full-trace fallback. |
| Scope ownership and rollback | Initialize/reset tracking as allocations enter, leave or transfer. |
| Runtime tests | Compare collected graphs and charges with the existing tracer. |
| Compiler and CLI integration tests | Exercise large public List programs in both engines. |

## Acceptance

- Growing, shrinking, branching/shared, repeated-edge and disjoint replacement
  graphs match the full collector's live values and charged bytes after every
  boundary; stale handles expire and reused generations remain distinct.
- Nested scopes, ancestor-owned values, fresh garbage, rollback and task import
  preserve their ownership and input behavior.
- Existing mutable Cell cycles, stream mutation/close and exact configured
  traversal/step/heap/value boundary tests pass through the unchanged collector.
- Failed preflight preserves ownership and prior retained state; a corrected
  retry succeeds. Fixed bookkeeping fits the existing logical base charge.
- Deterministic visit/scan counts scale linearly for prepend and reverse at
  64, 128, 256, 512, 1,024 and 10,000 elements. Record native/reference timings
  separately from compilation; avoid machine-dependent timing assertions.
- Affected tests and the macOS gate pass.
