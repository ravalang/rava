# Design 63 — I/O and scoped concurrent work

**Status:** Implemented in Rava 0.0.2 as `Rava.IO` (waits, deadlines, readers
and writers) and `Rava.Work` (scoped workers and channels). Readers and writers
are defined; acquiring one needs file, console and network support, which their
own designs add. An amendment adds a bounded registered-finalizer abort/release
exception to the contract's section 4, under the original destination authority
and the surviving cleanup allowance. The [contract](63-io-and-concurrency/CONTRACT.md)
and [test cases](63-io-and-concurrency/ACCEPTANCE.md) form this design.

## Problem and governing decisions

Rava has bounded file pulls and finite concurrent batches. Network connections,
composable byte I/O and services also need explicit ownership, bounded waiting,
communication and settlement. Independently inventing these contracts in HTTP,
databases and processes would produce incompatible lifetimes and failure evidence.

This design follows R011/R049/R052–R058 and Designs 54, 55, 59 and 61. It preserves
existing Stream operations, finite Task results and callback effect bounds. It adds
the bundled modules `Rava.IO` and `Rava.Work` through Design 56's explicit imports
and Design 62's Standard module identities.
No source-level async syntax or effect polymorphism is introduced.

## Decisions

1. **Readers and writers own resources.** `Reader<R,C>` and `Writer<W,F,C>` are
   task-local affine handles. Reads/writes borrow them exclusively for a call;
   close consumes them on either Outcome branch. Immutable Bytes cross the
   boundary. A duplex connection is an ordinary record owning a reader and writer;
   it stays in its accepting/opening task. Each adapter supplies its typed failure
   and flush receipt, grant requirements and exact close semantics.
2. **Progress describes what happened.** A read distinguishes nonempty content,
   clean end and failure with retained content. A write records its accepted
   prefix and any uncertain following range. Acceptance by a writer, transport
   submission, remote acknowledgement and durable storage remain different
   observations. Domain receipts retain their meaning. Cancellation preserves
   completed observations and never initiates retries.
3. **Waiting is explicit.** Operations accept `Wait`: Immediate, For a Duration,
   Until a monotonic Deadline, or Unbounded. Host policy can impose a narrower
   bound. Deadline expiration stops admission and requests cancellation; settlement
   still finishes before returning ownership. Stalled native work produces a
   process-level execution fault. The host installs one process watchdog or an
   owning child supervisor before admitting this profile.
4. **Long-lived work has one lexical owner.** `run workers` starts a finite,
   validated set of worker functions that may serve until their inputs finish or
   cancellation occurs. Each receives task-local `Ports<Item>` for its declared
   named channels. Channels have explicit item and byte capacities. Requests and
   replies are ordinary immutable values; connections, Cells, secret keys and
   ports stay in their owner. All workers settle before the call returns.
5. **Backpressure stays bounded.** A full channel waits according to the caller's
   Wait; no hidden queue grows behind it. Waiting releases execution capacity.
   Channels preserve enqueue order; competing workers may observe different
   schedules. An outer Outcome preserves scope failure and partial reports. Per-worker final
   outcomes and bounded recent events describe the
   run without retaining its whole message history.
6. **Effects remain explicit.** Byte readers use the fixed ceiling
   `[FileRead, Network, Console, State]`; writers use
   `[FileWrite, Network, Console, State]`. New worker callbacks use the existing
   eight effects plus Design 54's Environment and Design 64's Secret, activated
   together by language 0.0.2. Old APIs keep eight effects.
   Process remains a separate domain decision and cannot silently enter either
   ceiling. Importing a module installs no authority.

## Shape and boundaries

```text
Reader<ReadReason,CloseReason>                       task-local affine
Writer<WriteReason,FlushReceipt,CloseReason>          task-local affine
Connection<R,W,F,C> = { input: Reader<R,C>, output: Writer<W,F,C> }
Ports<Item>                                         task-local affine
ChannelPlan = {name: String, maximum_items: Nat, maximum_bytes: Nat}
WorkerPlan<I,T,E> = {sends: List<String>, receives: List<String>,
                    work: Function(ports: Ports<I>) -> Outcome<T,E>}
```

The annex fixes every operation, closed reason family, ownership transition,
capacity rule and host hook. Ordinary adapter authors implement the registered
Design 61 host extension; native completion callbacks publish bounded completion
records and never call Rava from a foreign thread. Source operations remain
synchronous calls with runtime-managed waits.

This design owns the common resource and work contract. Filesystem publication,
HTTP/TCP/UDP/DNS, console behavior, subprocess exit/signal handling, database
transactions and secret operations retain their domain owners. Each supplies
its grant schema, acquisition operations and domain receipts before admission.
In particular, closing a generic writer does not invent a database commit or a
filesystem Durable receipt.

## Consequences

| Implementation owner | Change |
| --- | --- |
| Specification/catalog/profile | Register imported types/operations and the explicit expanded worker ceiling; preserve old callback signatures and sequential query behavior. |
| Compiler/core/resource analysis | Generalize registered affine resources, verify borrow/consume flows and transitive task/message transfer; reject dropped owners and escaping Ports. |
| Host/runtime/reference/native | Implement paired resource tables, cancellable waits, buffer reservations, bounded queues and one owner of close/cancel/release. |
| Domain adapters | Supply acquisition, typed reasons, exact flush/close receipts, grant revalidation and interruptible platform operations. |
| CLI/metadata/docs/tests | Expose profile and explicit host limits, shared safe evidence and original source anchors; retain current main-result and exit behavior. |

The new APIs are additive. There is no automatic migration of Stream, run tasks,
run until imperfect, process until imperfect or in-parallel queries. Existing
programs retain their behavior and diagnostics. New host resources require the
selected extension/profile and qualified target support; unsupported adapters
are rejected before source availability or execution is advertised.

## Deliberately outside this design

Dynamic spawn, detached jobs, futures/async syntax, public locks/atomics and
arbitrary transfer of open resources remain separate language decisions. A fixed
worker set with typed bounded channels supports servers and bidirectional work
without them. Networking protocol details, process operations and database
transactions follow their mapped domain contracts. Automatic restart/retry,
background flushing, implicit decoding and hidden logging are absent from these
operations because their effects and failure policies belong at a caller-visible
boundary.

## Tests

Tests cover exact bytes/EOF/partial work, all ownership exits, grant revocation,
fairness and queue bounds, request/reply server composition, explicit closure,
deadline races and stalled-native escalation on both execution engines and
supported targets. [The test cases](63-io-and-concurrency/ACCEPTANCE.md) name them.
