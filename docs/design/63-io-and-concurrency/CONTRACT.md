# Design 63 — Exact I/O and scoped-work contract

**Status:** Part of [Design 63](../63-io-and-concurrency.md), implemented in Rava 0.0.2.
An amendment adds a bounded registered-finalizer abort/release exception to
section 4, under the original destination authority and the surviving cleanup
allowance. Type notation below describes the bundled APIs. `O<T,E>` abbreviates the
existing `Outcome of T because E`; `Function` retains labelled parameters.
All arguments evaluate once in written order.

## 1. Profile, ownership, origin and public carriers

The semantic profile is language 0.0.2, whose resource rules this contract owns
and Designs 54, 64 and 65 consume. Its effect set is exactly
`[FileRead, FileWrite, Network, Clock, Random, Console, State, Task, Environment, Secret]`.
It includes the IO/Work resource rules here, Environment's Design 54 rules and
Secret's Design 64 rules. Language 0.0.1 and its eight labels remain supported with their old contracts.
Consumers bind this exact profile identity and
contract digest rather than selecting a convenient effect subset. Unsupported
profiles fail compatibility checking before resource acquisition.

`Rava.IO` owns Reader, Writer, Connection, Wait and Deadline. `Rava.Work` owns
Ports, ChannelPlan, WorkerPlan, WorkReport and their reason/receipt types. The
modules use Design 56 imports and Design 62 nominal identities. Their public
names cannot be forged by a same-spelled project declaration.

```text
Reader<R,C>              opaque, task-local affine
Writer<W,F,C>            opaque, task-local affine
Connection<R,W,F,C>      record {input: Reader<R,C>, output: Writer<W,F,C>}
Deadline                opaque immutable value, checked task-transfer allowed
DeadlineIssue           Denied | Unavailable | OutOfRange
Wait                    Immediate | For(Duration) | Until(Deadline) | Unbounded
IOStop<E>               Domain(E) | WouldBlock | DeadlineExceeded | Cancelled |
                        Denied | Closed | InvalidLimit | UnsupportedWait
ReadFailure<R>          {reason: IOStop<R>, content: Bytes}
WriteProgress           {accepted: Nat, uncertain: Nat}
WriteFailure<W>         {reason: IOStop<W>, progress: WriteProgress}
FlushFailure<W,F>       {reason: IOStop<W>, completed: Option<F>}
CloseFailure<C>         {reason: C}
ConnectionClose<C>      {input: O<Unit,CloseFailure<C>>,
                        output: O<Unit,CloseFailure<C>>}
```

R, W, F and C are adapter-owned types. The adapter operation record must identify
its exact W value/constructor for native no-progress and its exact C
value/constructor for closing with unflushed data; missing mappings prevent
registration. The prose names NoProgress/Unflushed below describe those meanings,
not mandatory case spellings or automatic mutation of an existing reason type. Their values may retain typed causes and
receipts; projections obey Design 55. A file writer can expose FileWriteIssue and
WriteReceipt, while another transport uses its own acknowledgement type. The
common wrapper does not convert one domain's guarantee into another's.

Reader/Writer originate only from checked adapter acquisition or a consuming
adapter composition operation. Acquisition takes the domain's explicit grant,
rolls back partial acquisition and publishes a handle only after success. Every
handle retains originating grant identity, quota, revocation and owner task.
A Connection groups two independently owned directions. Because it is an ordinary
public record, callers may pair compatible Reader and Writer values from different
resources. Each direction retains its own host/resource/grant identity; close
connection closes exactly those two owned directions. An adapter-issued duplex
pair may share one host connection entry with counted directional ownership and
release the transport only after both directions settle. Cross-pairing does not
change either count or close another direction implicitly. Adapters that cannot
safely expose independent directional lifetimes use their own opaque domain
connection API; this record cannot enforce a same-connection relationship.

Opaque Deadline is a host-issued monotonic clock-domain identity plus an instant;
it contains no permission to read a clock. It cannot be serialized, compared,
constructed or projected by source. Clock grant validation happens at construction. DeadlineIssue belongs to
Rava.IO: Denied covers invalid/revoked/foreign Clock authority, Unavailable covers
a missing qualified monotonic clock, and OutOfRange covers an unrepresentable
exact deadline. Validation precedes clock access; the existing Core.ClockIssue
and `now` contract are unchanged.
A copied Deadline retains its original monotonic domain and host identity.
Public byte values remain ordinary immutable Bytes; no borrowed byte slice escapes
an operation. No finalizer makes a dropped affine owner a legal program.

## 2. Byte-operation signatures and exact outcomes

`ReadEffects = [FileRead, Network, Console, State]` and
`WriteEffects = [FileWrite, Network, Console, State]` are fixed maximum signatures.
A generic byte operation uses its complete ceiling, even for an in-memory adapter,
as existing generic Stream operations use their fixed ceiling. State describes
cursor/buffer advancement; handles carry authority. Grant acquisition functions
keep their narrower domain signatures.

| Operation | Parameters → result | Effects / resource use |
| --- | --- | --- |
| deadline after | duration: Duration, using: Clock → O<Deadline,DeadlineIssue> | Clock; validated grant |
| read bytes | from: Reader<R,C>, maximum: Nat, wait: Wait → O<Option<Bytes>,ReadFailure<R>> | ReadEffects; borrow reader |
| write bytes | content: Bytes, to: Writer<W,F,C>, wait: Wait → O<WriteProgress,WriteFailure<W>> | WriteEffects; borrow writer |
| flush writer | writer: Writer<W,F,C>, wait: Wait → O<F,FlushFailure<W,F>> | WriteEffects; borrow writer |
| close reader | reader: Reader<R,C> → O<Unit,CloseFailure<C>> | ReadEffects; consume reader |
| close writer | writer: Writer<W,F,C> → O<Unit,CloseFailure<C>> | WriteEffects; consume writer |
| close connection | connection: Connection<R,W,F,C> → ConnectionClose<C> | union of ReadEffects/WriteEffects; consume both |

Every use validates host/kind/generation/task and live originating authority
before buffer mutation, then request bounds, then cancellation/deadline, then I/O.
A revoked grant returns Denied with empty read content or zero progress. Close is
always admitted for a valid owned resource, including after grant revocation or
cancellation: it releases authority without performing a fresh external write.
A malformed native token is an execution-boundary fault; source can observe Closed
only through an adapter's external closure, not by legally reusing a consumed owner.

Read maximum must be positive and within the adapter's announced per-call bound.
Zero gives InvalidLimit, including at EOF. A perfect present result has 1..maximum
bytes; perfect absent proves clean EOF. Immediate with no available byte is
WouldBlock, never EOF or a successful empty chunk. Failure content contains only
bytes actually obtained in this call, at most maximum, in source order. Their
cursor movement is retained; a subsequent read never repeats them. A read that
obtains bytes before finding EOF returns those bytes; a later call observes EOF.
Once clean EOF is known, later pulls remain absent until close. Interruption does
not become EOF. Adapters must define whether a domain failure leaves a usable
cursor; an unusable one enters faulted state and accepts only close.

An empty write succeeds with `{accepted:0, uncertain:0}` after handle/authority
validation and before waiting, cancellation or external work. Nonempty perfect
writes accept the entire input: accepted equals byte length and uncertain is zero.
An imperfect result specifies a contiguous accepted prefix, followed immediately
by at most uncertain further input bytes whose acceptance cannot be determined;
the remaining suffix is established untouched. Both counts are nonnegative and
their sum is at most input length. Zero progress with uncertain=0 establishes no
acceptance for this call. A failing driver that knows only an accepted prefix and
has lost later observations sets uncertain to the entire remaining suffix.

Acceptance means the bytes entered this writer's documented sink boundary: its
owned buffer, the OS transport, or an adapter-defined unbuffered sink. It does not
mean a peer processed them or storage is durable. Each writer exposes that boundary
in metadata before use. There is no automatic repeat of an accepted or uncertain
range. Calls serialize through the exclusive borrow, retaining source byte order.
A native short successful write is continued within this call until completion,
wait expiration or a typed failure, with progress charged after every accepted
segment. A zero-length native write on nonempty input is a domain no-progress
failure, not an unbounded retry loop.

Flush returns the adapter's exact F receipt and never consumes the writer. On
failure, completed is present only for an established F observation made by this
flush; it never synthesizes a success receipt from absence of an error. A buffered
writer's perfect flush means its staged bytes crossed the documented underlying
boundary. File durability and protocol commit require their specific F contract.
Close never flushes buffered data or initiates a commit. A writer with remaining
buffered bytes returns its adapter's typed Unflushed reason, discards those bytes,
and settles ownership; accepted buffered bytes can therefore be lost by closing
without a successful flush. This is visible in the adapter contract and evidence.

Close consumes on both branches. It waits for existing operations to stop, runs
its domain close hook and releases storage. A returned perfect acknowledgement or
typed CloseFailure both establish that the owned native storage is released. If
safe release cannot be established, the host retains the entry in faulted/quarantined
state and escalates a process execution fault; it returns no normal close Outcome.
The supervisor receives the observed domain close reason and settlement evidence
when that transport is still available. This keeps an ordinary typed close failure
distinct from an unsettled live native resource.
Connection close attempts output then input, retaining both outcomes; a failure
of the first does not skip release of the second. Fault escalation preserves both
observed failures through Design 55 evidence as far as settlement permits.

## 3. Buffering and composition

Adapters must publish read chunk ceiling, write acceptance boundary, buffer
capacity, flush meaning, retained storage and qualified wait behavior. A buffered
wrapper consumes its inner handle; the wrapper becomes its sole owner. Closing
the wrapper closes the inner resource exactly once. A borrowing wrapper may exist
only for a single call and cannot escape through returned data or a closure.
This cut registers the common host protocol; each buffering/codec package supplies
its own constructor and typed transformation failures before admission.

At most one read or write/flush is active per direction. Read buffering reserves
capacity before fetching and returns no more than the requested maximum; read-ahead
is bounded by the declared capacity and charged to both resource and host budgets.
Write buffering reserves before accepting each segment. A transform such as
compression additionally declares expansion/work bounds under Design 60 and its
format domain. It must retain inner partial progress and its own buffered state
without calling either a complete transformed document.

Immutable Bytes retained during native work are copied into, or rooted by, a
bounded host PendingCall. The buffer lives until the native operation has stopped;
a task unwind cannot free it early. A driver callback only submits an operation
ID/generation and bounded completion record to the owner. It never executes Rava
or retains a scoped HostCall/GrantRef. The owner obtains a fresh checked grant and
resource view on each continuation, then translates the completion into Rava.
Completion allocations are reserved before irreversible external work where their
size is known. Failed completion publication is an execution fault with recorded
progress, not a fabricated zero-progress typed error.

## 4. Wait, cancellation and settlement

For(Duration zero) is Immediate. Immediate attempts only work available without
waiting; adapters that cannot establish this return UnsupportedWait before
external work. For(d) captures one monotonic deadline when the operation begins,
after argument evaluation, and never resets it after partial progress. Until
uses its supplied host clock-domain deadline; a foreign-host/domain deadline gives
UnsupportedWait. Unbounded has no caller deadline. The host may cap any requested
wait and records that effective policy; it never lengthens a caller bound.

Exact Duration nanoseconds are rounded upward only when an OS timeout has coarser
resolution. A finite duration above the qualified timer range yields InvalidLimit;
there is no saturation into an unbounded wait. Wait timing belongs to the host
operation's effect, like existing provider deadlines; it does not return a clock
reading and adds no Clock effect to read/write/channel operations. Constructing an
absolute Deadline uses the Clock operation above. Revocation of its original Clock
grant prevents future readings/construction, not enforcement of a captured bound.

Check cancellation/deadline before first external admission and on each resumed
continuation. If completion is recorded first, preserve that completion. If the
stop request is recorded first, stop new work, request driver interruption and
observe remaining progress before constructing the failure. The arbitration
sequence belongs to the owner; timestamps alone do not reorder recorded events.
A successful completed receipt is never replaced by an invented cancellation.

Cancellation stops admission and ordinary new effects. Explicit close/release and
bounded cleanup observations remain allowed. A cleanup action cannot start a new
write, network request or retry. Requesting cancellation, acknowledging it, resource
release and external commitment are independent facts in the report.

Native adapters must qualify interruption and safe release for every blocking
operation on each supported target. Uninterruptible syscalls/foreign computations
cannot promise bounded in-process settlement. After the host cleanup grace is
exhausted, mark SettlementStalled and escalate an execution fault to the containing
process supervisor; the language call does not return to its parent, release a
live PendingCall, or claim all workers joined. The process is stopped by its
supervisor. Hosts requiring recovery use an isolated process from the beginning.
An adapter's qualifying contract may specify cooperative interruption, bounded
indivisible native work followed by observation, or process-supervisor escalation.
Design 64 secret operations may use the latter two; a finite worker Wait does not
promise to interrupt an indivisible cryptographic call midway. It closes admission,
then waits for that call or escalates. An adapter without any qualifying settlement
path is unavailable for finite-deadline/scoped use; UnsupportedWait occurs before
its operation's effects. Worker planning does not reject the Secret effect as a
whole merely because an individual native call has an indivisible section. The executor
does not close a descriptor behind a blocking operation unless that platform's
specific driver contract proves the ownership and syscall behavior safe.

### Mandatory process settlement guard

Installing `ecosystem-resources-v1` requires a host-owned ProcessGuard before any
of its resources or worker scopes are admitted. It has two permitted modes:

* `local-watchdog`: reserve one dedicated watchdog thread for the entire process,
  outside TaskAuthority execution/resident permits. It observes bounded registered
  scope/operation tickets and cancellation signals independently of driver locks.
  At cleanup-grace exhaustion it attempts one bounded, nonblocking safe diagnostic
  publication and invokes the qualified Unix `_exit(1)` path. It runs no Rust Drop,
  atexit handler, flush or other potentially blocking teardown.
* `owned-child`: the invoking launcher has created and still owns the execution
  child, retains its unreaped process identity and runs the independent timer.
  At exhaustion it sends SIGKILL to that child and reaps it. A PID read from a file,
  an assumed terminal supervisor or an already-reaped child is not this ownership.
  Guard registration must acknowledge the exact child and control channel before
  entry. Failure to establish/maintain this guard stops child admission or triggers
  the launcher's child termination; it never silently drops supervision.

Direct native executables and in-process reference hosts use local-watchdog unless
an owned-child launcher has explicitly installed the other mode. An embedding host
that cannot authorize termination of its containing process must select owned-child
isolation or refuse this profile; it cannot install a guard that only returns an
error to a still-running parent. Guards are runtime host infrastructure, not a
source Process grant/effect or a new application process API.

Each potentially blocking operation/scope reserves and arms its ticket before
external admission. The ticket contains its monotonic deadline if finite, shared
cancellation signal, cleanup grace and observed settlement state. Cancellation or
deadline starts the cleanup interval independently of whether a native callback
returns; explicit fault settlement arms it before invoking any close/cancel hook.
Only established settlement disarms it. Ticket storage is bounded by already
reserved scope/worker/resource slots; no thread is created per call. Driver
completion and guard observation use the owner linearization rule. A race may end
in a process fault once the guard has committed to stopping, but never in resumed
Rava execution after an unsettled resource was discarded.

This is a fail-stop policy under ordinary OS scheduling, not a real-time deadline
guarantee. Forced process termination performs no promised secret-memory wipe;
Design 64 retains its abrupt-death limitations. The parent/supervisor reports an
execution fault, not a successful in-process close or completed WorkReport.

## 5. Fixed scoped workers and communication

```text
Ports<I>                      opaque, task-local affine
ChannelPlan                   {name: String, maximum_items: Nat, maximum_bytes: Nat}
WorkerPlan<I,T,E>              {sends: List<String>, receives: List<String>,
                               work: Function(ports: Ports<I>) -> O<T,E>}
ChannelIssue                  InvalidPort | WrongDirection | Finished | NoReceivers |
                              TooLarge | InvalidWait | WouldBlock | DeadlineExceeded | Cancelled
SendReceipt                   {sequence: Nat}
PortCloseReceipt              {finished_senders: Nat, closed_receivers: Nat}
WorkerState<T,E>               Unstarted | Settled(O<T,E>) | Interrupted(SafeDiagnostic)
WorkStop                      InvalidPlan(PlanIssue) | InvalidWait | AdmissionDenied | Cancelled |
                              DeadlineExceeded | HostInterruption(SafeDiagnostic)
PlanIssue                     InvalidMaximum | TooManyWorkers | TooManyChannels |
                              TooManyBindings | InvalidName(Index) |
                              DuplicateName(Index,Index) | InvalidCapacity(Index) |
                              UnknownPort(Index,String) | DuplicatePort(Index,String) |
                              UnconnectedChannel(Index)
ChannelProgress               {name: String, accepted: Nat, delivered: Nat,
                               discarded: Nat}
WorkEventKind                 Admitted | Settled | CancellationRequested |
                              CancellationAcknowledged | Interrupted
WorkEvent                     {sequence: Nat, worker: Index, kind: WorkEventKind}
WorkReport<T,E>                {workers: List<WorkerState<T,E>>,
                               channels: List<ChannelProgress>,
                               recent_events: List<WorkEvent>, omitted_events: Nat}
WorkFailure<T,E>               {reason: WorkStop, progress: Option<WorkReport<T,E>>}
```

Work callback effects are exactly
`[FileRead, FileWrite, Network, Clock, Random, Console, State, Task, Environment, Secret]`.
The two new labels require the explicit coordinated revision of R053 under Designs
54/64. The profile is the canonical `ecosystem-resources-v1` defined in section 1; the
coordinated language version is assigned before implementation. A callback may have any subset and
uses the existing checked callable effect-widening conversion. Process is outside
this ceiling; introducing Process-enabled work requires a separately named/profiled
API. Existing four all-effects callback APIs retain their current eight labels.

| Operation in Rava.Work | Parameters → result | Effects / resource use |
| --- | --- | --- |
| run workers | in: List<WorkerPlan<I,T,E>>, channels: List<ChannelPlan>, maximum: Nat, wait: Wait, using: TaskAuthority → O<WorkReport<T,E>,WorkFailure<T,E>> | new callback ceiling; validates grant; owns entire scope |
| send item | value: I, to: String, using: Ports<I>, wait: Wait → O<SendReceipt,ChannelIssue> | Task; borrow ports |
| receive item | from: String, using: Ports<I>, wait: Wait → O<Option<I>,ChannelIssue> | Task; borrow ports |
| finish sending | on: String, using: Ports<I> → O<Unit,ChannelIssue> | Task; borrow ports, finish one send direction |
| close ports | ports: Ports<I> → PortCloseReceipt | Task; consume ports |

Channel names are 1–64 ASCII characters matching `[A-Za-z][A-Za-z0-9_]*`.
Channels have unique names; each worker's sends and receives each contain unique
names and may name the same channel in both lists. Every named port resolves to
one declared channel. Every channel has at least one declared sender and receiver.
Plan validation is complete before grant acquisition, snapshots or callbacks.
Validate maximum and worker/channel/binding counts first, channels in input order
(name, duplicate name, capacity), each worker in order (sends then receives,
unknown then duplicate binding), then channel connectivity in channel order.
PlanIssue and WorkEvent worker indexes are zero-origin Index values; unknown/duplicate port payloads
name author-supplied plan labels, omitted from default diagnostic disclosure.
Both capacities and maximum are positive; at most 256 workers, 256 channels and
4,096 total worker-direction bindings. A valid empty worker list requires an empty
channel list. After plan, authority and Wait-domain validation, it returns perfect
with an empty WorkReport without reading a deadline or starting workers. A nonempty worker list can
have no channels, supporting independently serving workers. InvalidPlan executes
nothing and carries absent progress. Every other pre-admission rejection also
carries absent progress; no report allocates entries for an oversized input plan.
Count-limit checks stop at the first element beyond the bound, without traversing
or allocating proportional to the entire rejected list. Metadata diagnostics
retain the offending source argument.

For a nonempty plan, Immediate/For(0) returns DeadlineExceeded with absent
progress before admission. Until with a foreign clock domain or a duration beyond
the qualified timer range gives InvalidWait. A preexpired Until returns
DeadlineExceeded. For starts its one scope deadline after plan/authority validation;
capacity admission and worker creation count against it. Cancellation already
observed before admission returns Cancelled with absent progress. At each stage,
a known plan/authority error precedes the wait/cancellation check; cancellation
precedes deadline when both are newly observed together.

A TaskAuthority revoked before admission gives AdmissionDenied with absent
progress. Revocation after any worker admission closes further admission, requests
scope cancellation, wakes channel/I/O waiters and settles workers; the outer
failure is Cancelled with present progress. It never revokes independently held
file/network/secret grants. Child close/release remains available. Parent task
cancellation propagates through the same scope cancellation state.

The host additionally bounds resident workers, transfer bytes and queue bytes. It
reserves all scope metadata and resident worker slots before admission. A plan that
cannot fit returns imperfect AdmissionDenied with absent progress; it never starts a
producer while silently omitting its consumers. OS worker-creation failure after
some launches closes admission, cancels/joins started workers and returns
imperfect HostInterruption with present progress retaining actual states. Existing runtime task limits are shared
with nested batches. Maximum bounds simultaneously executing callbacks; a wait on
channel/I/O/nested work releases its execution permit and reacquires it before
resuming Rava. Waiting stacks continue to count against resident-worker limits.

Each worker receives freshly created Ports in its own runtime. Ports authorizes
only its declared send/receive directions, not channel creation or arbitrary host
access. Its source/core kind is affine, task-local-exclusive, unconstructible and
excluded from equality/serialization. It cannot be returned in T/E, stored in a
transferable message or captured by another worker. Source ownership requires
close ports on every ordinary exit; fault/cancel unwinding invokes the host's
finalization protocol. Worker callbacks may capture ordinary transferable grants,
and open/read/close a connection or secret locally. Transfer validation follows
R058 and Design 61 for actual graphs: immutable grants retain identity/revocation,
Cells and exclusive resources are rejected transitively. T, E and I use that same
checked transfer predicate; generic typing never blesses an opaque runtime graph.

All workers are admitted in input order as capacity permits. Their execution and
message interleavings may differ. An imperfect worker outcome is an ordinary settled
result and does not automatically stop peers. Faults, scope cancellation and scope
deadline close admission and cancel active workers. Applications that need an
application-level stop send an explicit message and finish the relevant send ports;
there is no hidden restart/retry or error-supervision policy.

## 6. Queue behavior, ending and reports

Send/receive validate the Ports identity/task, named port and direction first.
Sending on an already-finished direction gives Finished. Send then validates its
transfer graph and size; TooLarge precedes wait handling. Both operations validate
Wait representation/domain/range next: foreign Until or unrepresentable finite
Duration gives InvalidWait before queue changes. They then observe cancellation
(including active TaskAuthority revocation), which gives Cancelled, followed by
deadline and queue readiness. Immediate/For(0) uses readiness without waiting;
other expired waits give DeadlineExceeded. A valid finish sending or close ports
remains admitted during cancellation/revocation; finish is idempotent. Native-token
identity violations are boundary faults rather than a fabricated ChannelIssue.

A channel is one bounded FIFO shared by its declared ports. Send atomically assigns
an increasing sequence starting at one and enqueues exactly once. Receiver returns
the earliest queued message to one waiting receiver. Values are never broadcast.
One worker's send order follows source order; competing senders' order is the order
of recorded admission. Waiters on one channel use FIFO registration order; the
first sender may wait for sufficient byte capacity even if a later smaller item
would fit. This deliberate head-of-line behavior is bounded by the requested wait.
The runtime makes no wall-clock CPU scheduling guarantee. A cyclic application
protocol can deadlock under Unbounded; the runtime does not invent messages or
claim a semantic deadlock proof. A caller-selected deadline/cancellation ends that
wait through the stated settlement protocol.

A value's charged size is the existing bounded transfer snapshot's retained/copied
logical bytes, including metadata and one accounting charge per distinct reachable
node in that message. Sharing between separately enqueued messages earns no queue
quota discount. Each message must fit maximum_bytes alone or send gives TooLarge
without enqueueing. Queued message count and sum of message charges may never exceed
the two capacities. Snapshot validation/reservation precedes queue publication.
Each worker may own at most one pending call and pending message snapshot. Pending
snapshots count against a separately reserved host transfer allowance, so blocked
senders cannot hide memory outside the queue ceiling. Export work is charged even
when a later capacity check waits. Cancellation discards unpublished snapshots.

send perfect means enqueued; it does not mean received or processed. Cancellation
or expiration before publication returns its typed reason and enqueues nothing.
After enqueueing, the success receipt is fixed even if cancellation races with its
return. receive reserves destination capacity before removing a message. A failed
reservation leaves it queued and raises the engine allocation fault. Removal puts
the snapshot in one scope-owned in-delivery slot charged to the receiver's reserved
pending-transfer allowance. Successful publication atomically clears that slot and
increments delivered. A fault/cancellation that prevents publication disposes that
slot exactly once and increments discarded before worker settlement. Thus a removed
message is never absent from both counters at final settlement. Failure of the
consuming application after publication does not requeue or retry the message.

finish sending marks just that worker's named send direction finished. It is
idempotent for an already-finished valid send direction and grants no later sends.
Close ports finishes every remaining send direction and closes every receive
direction; its receipt counts transitions performed by that call. At EOF,
receivers remain owned until close ports. A receiver returns perfect absent only
when the queue is empty and every declared sender has finished or its worker has
settled/unwound. A temporarily empty queue with an open sender waits or returns
WouldBlock. Closing the final receiver discards queued values, increments discarded
and causes future sends to return NoReceivers. Source misuse gives InvalidPort or
WrongDirection without changing a queue. A closed/finished send gives Finished.

Close ports remains available during cancellation and cannot fail solely because
TaskAuthority was revoked. Host identity/ownership violation is an engine fault;
close returns PortCloseReceipt and acknowledges that every owned port has settled. There is
no domain/native close hook for these in-memory queue directions; inability to
settle a queue is an engine fault.
No successful result containing Ports escapes the run. Leaking a Ports through a
forged native result is caught before publication and faults that worker.

The scope returns only after every admitted worker is joined and every queue is
released. Each worker has exactly one position in the returned list, in input order.
On normal completion, the outer result is perfect and all positions are Settled,
even if some contained Outcomes are imperfect. An interrupted run returns
imperfect WorkFailure with present progress; worker positions are Unstarted,
Interrupted or Settled as observed. No report uses Interrupted to imply rollback;
its diagnostic retains domain commitment facts from the interrupted operation.

Remaining queued values are discarded during final settlement. Per-channel counts
then satisfy accepted = delivered + discarded. Delivered means handed to a worker,
not application success. Reports expose counts and names, never queued payloads.
Recent events retain the last 256 events in sequence order, plus the number omitted;
per-worker admission/settlement states remain complete. Only worker lifecycle events
are retained, not an event per message. Counters use Nat and the runtime numeric
budget; overflow of an implementation counter must become a checked budget fault,
never wrap. Domain issue values and completed worker results follow Design 55
projection and its normal payload limits.

## 7. Shared host protocol, budgets and domain handoffs

Register `rava.io/v1` and `rava.work/v1` through Design 61 HostExtension tables under
the coordinated language profile. Reader/Writer/Ports resource kinds have
`task-local-exclusive`, transfer=`reject`, and close/cancel/release hooks. Each
instantiated adapter signature and generic type substitution is verified by the
core before execution; no arbitrary source class implementation installs a native
resource. Deadline uses a checked immutable representation and no native pointer.

Read/write operations borrow; close consumes; acquisition returns fresh owners.
Grant uses name the exact domain grant acquisition and per-continuation checks.
Commit evidence is the typed read content/write progress/domain receipt described
above. Settlement evidence is each close result and WorkReport; its schema and
cancellation contract digest are pinned into the extension descriptor. Byte
acceptance is registered as its own safe diagnostic fact with requested/accepted/
uncertain counts; it never reuses PersistenceProgress or ServiceProgress. Worker
progress registers counts and lifecycle facts. Payloads, addresses and keys stay
protected. Every adapter receives independent admission and both-engine/target
qualification under Design 61.

No new default environment variable is introduced here. Embedding/launch host
policy explicitly supplies worker/resource/queue limits alongside the existing
runtime budget owner. Until supplied, new work uses existing TaskLimits and adds
these release defaults: total queue storage 16 MiB per scope, at most 256 channels,
per-call byte buffer 1 MiB, at most 256 live IO directions per task. Requests above
a release limit are typed InvalidLimit/AdmissionDenied before work. Host memory,
work and allocation exhaustion after admission remain R011 faults. Release limits
can be lowered by an explicit host; changing defaults is a versioned release
configuration recorded with qualification. Per-resource aggregate reads/writes
remain limited by the grant and adapter, independently of these per-call bounds.
The host supplies a typed `IOWorkPolicy {queue_bytes_per_scope: Nat,
io_directions_per_task: Nat, call_buffer_bytes: Nat, cleanup_grace: Duration, process_guard: ProcessGuard}`.
The four numeric/duration values are positive; the first three have the release defaults above,
while cleanup_grace and a live process_guard are required explicitly. A launcher that has not supplied it
cannot install this extension. Policy is captured at launch, inherited by tasks,
and may be narrowed by an embedding host. The existing cleanup-step allowance
also applies. Changing host policy never silently changes a source Wait.

Operation cost is byte-linear plus driver work; snapshot cost follows distinct
reachable nodes per message; queued storage is the declared aggregate bytes plus
O(channels + bindings + workers) metadata; result storage follows worker count and
final result graphs. Each callback's own work is separate. Logical byte ceilings
are not an RSS promise. Neither runtime keeps per-message historical payloads.
Read-ahead, pending writes, decompressor scratch, queued snapshots, completion
records and suspended stacks must all appear in their respective owner budget.

| Domain owner | This design supplies | Owner must supply before API admission |
| --- | --- | --- |
| Files | Reader/Writer lifecycle and progress | roots, identity/path rules, write publication/durability, flush receipt, platform close |
| Console | bounded Bytes and broken-wait machinery | host stream grants, broken-pipe/terminal behavior, explicit stdout/exit policy; existing main rendering unchanged |
| Processes | scoped cancellation/settlement and pipe composition | Process effect/grant schema, argument/environment handling, exit/signal/kill/reap protocol; no shell interpolation |
| Networking | owned directions, waits, worker/queue model | destination/listen grants, DNS/TLS/protocol policy, accept/connect/half-close, exact remote commitment |
| Streaming formats and compression | bounded reader/writer composition | decode/encode profiles, expansion/work ceilings, typed partial format evidence |
| Databases | explicit flush/close vs commitment and scoped ownership | transaction/rollback/commit ambiguity, connection pool ownership, row codecs, driver effects |
| Security (Design 64) | local affine resources and bounded retained buffers | key use/destroy/export, zeroization limits, Secret/Random grants and protected evidence |
| Logging | bounded sinks and explicit failure | event schema, overflow/backpressure policy and disclosures; no implicit worker/thread |
| Builds (Design 65) | paired extension/target/profile identity | exact input digests and qualification profile; build authority remains separate |

Two real server shapes fit without a framework: independent workers share a
listener grant and each accepts/owns/responds/closes its connections; or a connection
owner exchanges immutable request/reply values with compute workers through named
bounded channels. Source keeps the connection local in both cases. Protocol and
listener APIs remain the networking design's responsibility.
