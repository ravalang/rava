# Design 63 — Implementation acceptance

**Status:** Part of [Design 63](../63-io-and-concurrency.md): the cases its
implementation covers. Each row requires paired reference/native results and
supported-target results where a host boundary is involved.

| ID | Contract and required observations |
| --- | --- |
| IO01 | Admission/profile: exact Rava.IO/Rava.Work identities, complete ten-effect profile, missing/unsupported profile, no import effects or fabricated same-name resources. Old eight-effect APIs reject Environment/Secret callbacks and keep their signatures. |
| IO02 | Reader bounds: max zero/one/limit/limit+one; present is nonempty, EOF absent, temporary emptiness WouldBlock; failing read retains consumed bytes exactly once; repeated EOF, partial-before-EOF and failure after content. |
| IO03 | Writer progress: empty input, short native writes, zero native progress, accepted prefix/uncertain interval/untouched suffix, cancellation before and after publication. Counts never exceed the input; no automatic resend. |
| IO04 | Flush/close: buffered acceptance differs from flush/durability; flush domain receipt, retained partial receipt, explicit Unflushed failure, close consumes both branches, revoked/cancelled close still releases. Connection closes output then input and retains both failures; compatible cross-paired directions retain their independent identities and never close an unowned sibling. |
| IO05 | Ownership: duplicate alias/aggregate extraction, borrow conflict, early return/propagation, loop exit, wrong task/generation/kind, faulted resource. Normal scope exit rejects unconsumed owners; no release while a PendingCall owns storage. |
| IO06 | Immutable bytes: source buffer retained/copied within bound; native callback never enters Rava; stale duplicate completion rejected; continuation revalidates grant; completion allocation fault retains progress rather than fabricating no work. |
| IO07 | Wait: Immediate and For(0), positive relative duration never reset, same/foreign Deadline, exact coarse-timer rounding, overrange rejection, narrower host policy, unavailable monotonic clock and clock revocation after construction. |
| IO08 | Cancellation races: before admission, after partial I/O, concurrent completion, queued write, during flush, explicit close and failed native interruption. Observed receipts survive; no new application effects during cleanup. |
| IO09 | Stalled settlement: deliberately uninterruptible native shim, active borrowed buffer/descriptor, cleanup grace expires, one reserved watchdog/owned-child supervisor stops it; direct-binary, embedded refusal, guard startup failure and nonblocking fault publication; parent execution never resumes with an unjoined worker or reclaimed live buffer. Qualify secret operations with indivisible native sections under the same protocol. |
| IO10 | Plan validation: each PlanIssue and deterministic precedence, first-worker/first-channel failure uses Index 0, empty scope, no-channel workers, zero capacities/maximum, oversized lists rejected without proportional report allocation, host admission refusal before snapshots/callbacks. |
| IO11 | Worker launch: all metadata/resident reservations, maximum=1 and higher, failure during OS thread creation, nested batches/scopes, exhausted resident/depth/transfer quota. Started workers always join; progress is absent before admission and present after actual admission. |
| IO12 | Channels: bounded item and byte quotas independently, oversized message, blocked producer snapshots separately charged, FIFO waiter admission, source-order enqueue, competing sender/receiver schedules, no broadcast/duplicate delivery; injected failure after dequeue disposes its in-delivery slot exactly once and preserves final counts. |
| IO13 | Channel ends: temporary empty versus drained EOF, finish one sender while others remain, idempotent finish, send-after-finish, final receiver closure/discard, foreign/overrange channel Wait is InvalidWait before publication, cancelled waits, TaskAuthority revocation before/after admission, close ports after revoke, bidirectional ports close correctly. |
| IO14 | Message transfer: exact values, alias graphs, nested functions/grants, originating revocation/quota preserved; reject Cell/Stream/Reader/Writer/Connection/Ports/secret resources in captures, messages and T/E, including dynamic graphs. |
| IO15 | Work result: perfect outer scope containing imperfect worker results, typed outer cancellation/deadline/host failure with partial results, every admitted worker accounted, input-order outcomes, channel accepted=delivered+discarded after settlement, bounded recent-event omission. |
| IO16 | Server composition: connection opened/accepted/closed by its worker; bidirectional request/reply values with bounded queues and explicit correlation; no-channel independent workers; blocked I/O releases execution permit without releasing resource ownership. |
| IO17 | Failure/evidence: primary and cleanup failures retained independently, typed R/W/F/C preserved, counters distinct from persistence/service commitment, original source anchors, protected payload/key/address exclusions, color/weight and JSON share the same facts. |
| IO18 | Costs: double message volume and payload size independently; snapshot visits/queue bytes/pending bytes/reader buffers stay within stated bounds; no history growth with message count; callbacks and foreign scratch charged separately. |
| IO19 | Domains: each file/network/console/process/database/logging adapter supplies acquisition/grants and domain receipts before admission. Unsupported half-close cannot manufacture Connection directions; no generic writer close claims transaction commit. |
| IO20 | Compatibility: existing Stream, run tasks, run until imperfect, process sequentially/process until imperfect, sequential fallback for pure queries, entry result rendering, launch authority and whole-file persistence remain unchanged. |

Qualification fixes seeds, bounds, fault points and schedule families before the
candidate runs. The memory adapter drives exact state-machine observations; local
OS fixtures qualify actual syscall behavior. Timing evidence identifies target,
backend, policy and workload. No unit advertises availability from a documentation
or witness-only pass. Run the complete repository gate after implementation,
including editor/WASI, and retain macOS/Linux platform records.
