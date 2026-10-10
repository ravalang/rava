# Design 124 — Filesystem operations on the current resource model

Implemented as part of [Design 118](118-stdlib-after-rc3.md)'s fourth group. This implements
[Design 101](101-paths-and-filesystem-operations.md)'s 24 operations using the released Core
file grants, RelativePath, IO resource table and schema-2 bridge. Designs 53, 54, 55, 61, 63, 75
and 112 govern authority, execution cost and settlement.

## Paths and observable entries

Keep Design 101's six path operations and text-only RelativePath. Its root value
has an empty internal spelling and renders as `.`. Child names must also satisfy
Core's existing portable path restrictions (no backslash or colon), the 4,096-byte
path limit and 128 components. Existing Core `path(value:)` keeps its behavior.
Host operations revalidate every path; root removal and moving either root fail.

EntryName is Text(String) or Raw(Bytes), preserving the exact OS name. Directory
listings use ascending unsigned byte order. Raw ancestor names require a correction
to Design 101: WalkEntry, SnapshotEntry and Change use `parent: List of EntryName`,
relative to the requested traversal root. This represents descendants of raw-named
folders without inventing a textual RelativePath. Depth zero visits no children;
depth one visits immediate children; traversal is depth-first in sorted-name order.
Links are listed and never traversed. Metadata describes the entry itself.

Snapshots observe the visited tree during traversal; external mutation may yield
a typed failure or observations from different instants. Comparisons use exact
parent/name byte sequences plus kind, size and optional modification time. They
cannot detect content changes that preserve all of these attributes. Public
DirectorySnapshot values remain ordinary records. `snapshot changes` returns an
Outcome with FilesIssue so invalid names, duplicate identities or excessive
constructed snapshots are refused explicitly with InvalidSnapshot.
The output is sorted by complete byte-segment path. Different valid Text/Raw
representations of identical bytes name the same entry.

## Authority and host boundary

FileRead/FileWrite gain optional maximum_entries, default 65,536; FileWrite gains
optional remove, default false. A Rust Request carries the same policy, participates
in request identity, task-host cloning and attenuation, and cannot attach it to
another kind. Existing requests use the defaults. Narrowing requires an existing
folder and retains byte quotas, entry bounds, removal policy, persistence and parent
revocation. Each streaming resource retains the active flags of its full grant chain.

Unix operations use owned descriptors and component-by-component no-follow access.
Directory enumeration and stat/unlink/mkdir/rename use those descriptors, including
raw child names. Move uses the platform's atomic no-replace rename. Rename/unlink
never use a check-then-replace fallback. Deletion of links removes the link itself.
The memory host retains equivalent explicit directory/name observations for tests.
No syscall accepts unchecked absolute paths or parent traversal from Rava values.

Bound enumeration before retaining another entry and poll cancellation between
entries. Depth is capped by RelativePath's 128-component traversal profile; a
requested larger depth is clamped to that representable tree bound, and an actual
continuation beyond it fails TooManyEntries. Count the same maximum_entries across
the whole walk/snapshot/removal. Exact output reservations and execution ticks are
charged before publication. Host buffers have a separate bound derived from the
entry count and path/name byte limits and must be reserved before acquisition.

## Mutations and persistence

Create-only operations and move preserve existing destinations. Remove requires
remove=true, including temporary creation because its lifecycle includes removal.
Accepted persistence reaches Written for actual filesystem changes; Durable requires
the changed directory and affected parent descriptors to be synchronized. Successful
ChangeReceipt counts entries actually changed. Once mutation starts, interruption
or later failure returns Interrupted(Progress), preserving the exact completed count
and whether the last attempted namespace change is uncertain. A failure before the
first change retains its specific FilesIssue. Tree deletion is children-first;
links are removed as entries. Cancelled operations stop between changes.

## File streams and temporary ownership

Open file reader/writer return the existing IO.Reader/FileReadIssue/CloseIssue and
IO.Writer/FileWriteIssue/WriteReceipt/CloseIssue types. Their adapters use the common
wait/cancel/revocation protocol and exact accepted-prefix accounting. Regular files
are bounded host calls; they poll cancellation before and after each bounded chunk.
Reader acquisition refuses nonregular files and aliases that Core's file grants forbid.
Writers stage beside the destination, use the grant's cumulative byte quota, publish
create-only on the first successful flush, and return the same receipt on repeated
flush. Later writes are Closed. Close without publication discards the stage.
Closing always consumes the IO resource, including failures; flush never closes it.

TemporaryDirectory is a registered, closed, task-local affine resource with a
private handle in an ordinary nominal record. It stores the exact issuing grant and anchored parent/child identity.
`temporary path` borrows it; `finish temporary directory` consumes it on every result.
Creation refuses missing removal authority. Finish requires the exact issuing grant,
then removes only the captured directory identity and its contents within the grant's
bounds. A replaced name is refused and never deletes its replacement. Fault/cancel
settlement attempts cleanup under a retained authority restricted to that captured
identity, even after revocation. Cleanup can fail on external rename, replacement,
permissions or limits; explicit finish reports that failure. Static ownership ensures
settlement is attempted, rather than promising that the OS will always remove it.

The extension registration binds the released FileRead/FileWrite grants and this
resource's borrow/consume operations. Driver authority observes the existing grant
active flags, including ancestors, on each use; no second public grant is introduced.
Runtime publication failure releases newly acquired resources immediately. Release
hooks discard unpublished stages and attempt bounded temporary cleanup exactly once.

## Bridge and qualification

Allocate codes 328–351 in Design 101's operation order, retaining every existing
code. Files depends on IO; the common runtime drives both engines.

Focused checks cover empty/root/invalid paths, non-UTF-8 names and ancestors, symlinks
outside the grant, sorted traversal at each depth, grant defaults/attenuation and
revocation, entry limits, create/no-replace/remove behavior, exact partial progress,
durable receipts, stream publication/discard/quota behavior, temporary ownership and
identity replacement, snapshot comparison and invalid constructed snapshots. Public
composition examples run through both engines. No new dependency is needed.

## Review reconciliation

Raw traversal has its own 128-level execution ceiling, independent of textual
RelativePath. A requested shallow walk stops at its requested depth even if deeper
entries exist. An operation that must visit level 129 fails an execution depth
budget. Complete removals preflight that traversal before any deletion. Pure
snapshot comparison uses ordinary execution/collection budgets; TooManyEntries
is reserved for a file grant's entry bound. CreateParents counts only newly made
folders; move counts one namespace change. Internal memory-host work consumes
execution budgets, including renaming descendants in its backing map.

The memory filesystem must preserve directory identities after the last child is
removed and after rename. Shared grant-root handles follow the captured directory
through rename, including task copies, and become inaccessible after deletion;
recreating the same textual path does not rebind an old grant. Core seed/save,
read/stream and Files operations use the same namespace state. A file and directory
cannot occupy the same name. Unix traversal keeps Core's child/parent identity
check. Durable creation synchronizes each newly created directory and its parent.

File writer publication freezes its content immediately, including when a subsequent
durability step fails. Repeated flush retries only unsettled durability and never
publishes again; close never removes a published target. Empty writes succeed under
the common IO contract while the direction remains open. File adapters qualify
blocking calls through the existing process settlement guard; unsupported Immediate
or finite waits return UnsupportedWait before any I/O. Chunk size bounds copying,
not OS scheduling latency.

Temporary ownership adds a shared host lease protecting the owned root and its
ancestry from cooperating Rava namespace mutations, including aliases, wider grants
and task-host copies. Operations on descendants retain normal authority. Explicit
finish establishes the complete cleanup result before returning; release then only
releases resources and never performs a second mutation that changes reported
progress. A wrong grant consumes the token and reports Denied after the one captured
cleanup attempt; a matching revoked grant also uses that captured settlement
allowance, with no new general filesystem authority.

The OS ownership boundary assumes that external processes using the same OS account
and privileged administrators, and every external actor able to mutate the
containing namespace, leave live temporary names unchanged. Protecting a 0700
child alone does not protect its entry in a writable non-sticky parent; no-follow descriptors
and identity checks refuse observed replacement. POSIX has no atomic unlink by
expected identity, so an arbitrary concurrent external namespace writer lies outside
that ownership guarantee. The host lease enforces it for Rava operations. The earlier
replacement promise applies within this stated boundary; it must not be implemented
as an unconditional guarantee based only on a stat/unlink pair.

File acquisition uses one extension table created with the host and shared before
any task fork. File grants cache one internal table grant with their ancestor
active flags; the table checks those flags before every use, including empty writes.
This joins Core grants to IO resources without weakening IO's validation order or
issuing one permanent grant slot per open call. The temporary value uses the same
closed nominal record mechanism as Reader/Writer; no extra kernel role is needed.

Potentially blocking file operations bind cancellation to an admitted process-guard
ticket. The watchdog observes linked cancellation while such tickets exist, starts
the configured cleanup grace, and retains the existing fail-stop settlement rule.
Ticket exhaustion is refused before external effects. Read, write, flush, close and
acquisition must all use this boundary; empty writes retain their existing early
success after token and grant validation. Immediate/finite waits remain unsupported
by the regular-file adapter in this cut, before driver effects.

Stream writes spend the shared FileWrite quota for the exact prefix accepted into
the stage. Discarding an unpublished stage does not refund that work; a repeated
flush spends no additional byte quota. Each adapter retains at most the configured
call buffer plus its bounded state; the memory test adapter admits its staged
buffer separately. Stage names and their ancestor identities join the temporary
ownership lease, so cooperating Core saves and Files mutations cannot replace a
live stage or move its containing directories before settlement.

The adapter maps a native zero-byte write to FileWriteIssue.Interrupted(NoWrite),
with the accepted prefix in IO.WriteFailure. Closing accepted unpublished bytes
first discards the stage, then returns CloseIssue.Failed; closing an empty stage
succeeds. Acquisition reserves the task's IO direction allowance before effects,
counting existing readers/writers and concurrent acquisitions. Reservations are
returned on failure and become live resource slots on publication. Lease searches
charge their path storage and identity comparisons; Core saves use this same
metered boundary so the protection applies through both APIs.

Pending direction bookkeeping uses an explicit growing vector and atomic counters;
admission includes old/new vector capacity and Arc storage before allocation.
The explicit test adapters share these reservations with file adapters and bound
per-call bookkeeping to 1 MiB independently of the configured byte chunk size.
A partially acquired test pipe releases its first direction if the second is refused.
Memory lease comparisons use Path component equality, matching the namespace map,
with both path lengths charged before comparison; redundant separators and `.` in
configured roots preserve the same protected identity.

## Temporary cleanup admission

TemporaryDirectory implementation work remains next. Runtime publication will retain
its host storage charge until close/settlement, using the shared IO handle identity.
The host creates a bounded temporary name under an already captured parent. It
reserves the resource's cleanup ticket, path buffers, root-handle registry entry and
lease-table slot before mkdir. Once created, the owned child identity is captured
under the namespace lock, its lease is registered, and any later acquisition failure
runs one bounded cleanup. Explicit finish checks the exact issuing grant, consumes
the token even after revocation, and performs one cleanup under the captured authority.
Its execution budgets limit preflight/removal; budget exhaustion remains an execution
fault with completed-change evidence. Release after explicit finish performs no second
mutation. Other live leases (for example an unclosed writer inside the directory)
can deny cleanup. Path lookup borrows the resource; table ownership/stale checks apply.

Each temporary owner retains a 1 MiB cleanup allocation reservation and a
1,000,000-step settlement ceiling for fault/scope cleanup. Explicit finish also
uses these fixed cleanup bounds, so its behavior is independent of how much
ordinary execution budget the caller has spent. The reservation is part of the
resource charge. Cleanup still observes the issuing grant's maximum_entries.
A larger tree can therefore produce an explicit execution-limit failure while
consuming the owner; its completed changes remain in the failure evidence.
Acquisition and use are charged normally. Cleanup does not reuse a cancelled
request token: its reserved process-guard ticket enforces the cleanup grace.

## Runtime retention

Filesystem kernel calls retain their admitted host scratch charge while publishing
Rava values. Reader, writer and temporary acquisition transfer that allowance to
persistent resource accounting, returned at consuming settlement. A reusable vector
reserves 1 KiB per handle slot for its ledger, IO-handle map and host metadata,
admitting old/new capacity during growth. Narrowed grants retain their admitted
registry/storage charge for the runtime lifetime. Publication failure immediately
settles a newly acquired resource through its existing cleanup ticket.


### Shared resource admission and mutation-result faults

Files reserves an exclusive Opening slot in the shared extension table before
opening a descriptor or changing the namespace. Admission measures both slot
and generation arrays at their actual mixed-domain occupancy and admits their
old/new growth peak. Abandoned openings release their reservation; publication
rechecks generation, task and grant. The runtime retains admitted table capacity
after settlement, separately from each live owner's storage.

A namespace change whose result cannot be published because steps, live values
or heap are exhausted reports the completed-change count and uncertainty with
the execution fault. Temporary finish first consumes its owner and performs its
reserved cleanup; result-publication faults preserve the same progress evidence.
Core validates Files effect requirements at the instruction span and treats
`temporary path` as a borrow, including programs with Stream ownership analysis.
