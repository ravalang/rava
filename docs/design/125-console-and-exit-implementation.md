# Design 125 — Console, terminal presentation and application exit

## Authority and scope

Implemented as part of [Design 118](118-stdlib-after-rc3.md)'s fourth group, after Files.
Core's declared Console authority, Designs 52, 54, 55 and 63, and the existing generic IO resource contracts govern it.
The implementation supplies console streams, explicit terminal presentation and
an application exit result. Existing main return values keep their rendering and
exit behavior.

## Public interface

`Rava.Console` depends on `Rava.IO`. Its Console authority is Core's opaque
capability, selected explicitly by the launcher with a `kind = "console"` grant
and positive `maximum_bytes`. No process environment is read for presentation.

| Operation | Result | Effects |
| --- | --- | --- |
| `standard input(using: Console)` | `Outcome<IO.Reader<ConsoleIssue,ConsoleIssue>,ConsoleIssue>` | Console |
| `standard output(using: Console)` | `Outcome<IO.Writer<ConsoleIssue,ConsoleReceipt,ConsoleIssue>,ConsoleIssue>` | Console |
| `standard error(using: Console)` | Same writer result | Console |
| `terminal info(channel: Channel, using: Console)` | `Outcome<TerminalInfo,ConsoleIssue>` | Console |
| `render line(value: String, style: Style, presentation: Presentation, profile: TerminalProfile)` | `RenderedLine` | Pure |
| `exit status(code: Nat)` | `Outcome<ExitStatus,ConsoleIssue>` | Pure |
| `success()` | `ExitStatus` | Pure |
| `failure()` | `ExitStatus` | Pure |
| `exit code(of: ExitStatus)` | `Nat` | Pure |
| `presentation(for: TerminalInfo, color: ColorPolicy)` | `Presentation` | Pure |

The six kernels occupy 352–357. Four operations are ordinary Rava.
Channel is Input/Output/Error. ConsoleIssue is Denied, Busy, Unavailable,
BrokenPipe, TooLarge, Other(SafeDiagnostic), or InvalidExitCode.
ConsoleReceipt carries `accepted: Nat`; TerminalInfo carries `terminal: Bool`
and `columns: Option<Nat>`. ExitStatus is a closed record with an internal Nat,
constructed only for 0–255. Success uses 0 and failure uses 1.

## Authority, ownership and I/O

Acquisition leases the selected process channel exclusively until its IO owner
is settled. Task copies and separate grants cannot acquire the same channel
concurrently. The memory host has its own channel set. A process descriptor is
duplicated with close-on-exec; settling releases the duplicate and lease while
preserving the launcher's original descriptor. Shared resource-table admission,
direction limits, guard tickets and runtime allocation charges apply before
acquisition effects. The same grant's byte allowance is shared across all three
channels, acquisitions and task copies, and counts bytes actually transferred.

Readers return exact bytes, including invalid UTF-8, and distinguish EOF from an
empty request. Writers send directly to the host and preserve accepted prefixes
on failure. Broken pipes are typed failures, including native executables;
SIGPIPE must not terminate a program before that failure is returned. Flush
reports bytes accepted by the host; console output has no durable-storage
promise. Close consumes on success and failure and performs no implicit flush.

This first real-console profile accepts Unbounded IO waits. Immediate and finite
waits return UnsupportedWait before touching a descriptor. Cancellation and
revocation are checked before each bounded chunk; process-guard settlement covers
a host call that stops responding. The implementation does not change shared
file-description flags to introduce nonblocking behavior. Memory-host fixtures
exercise the same contract. Zero-length writes keep IO's established behavior.

## Terminal presentation

Presentation is Plain or Ansi; ColorPolicy is Never, WhenTerminal or Always.
The pure presentation selector maps Never to Plain, Always to Ansi, and
WhenTerminal according to the supplied observation. Applications select the
policy explicitly. Style is Plain, Emphasis, Success, Warning or Failure;
meaning remains in the supplied text in every presentation.

TerminalProfile.Unicode17Narrow uses the already cached unicode-width 0.2.2
Unicode 17 tables, narrow ambiguous characters and that version's emoji-sequence
rules. Design 52 assigns terminal columns a separate declared profile; String's
Unicode 16 semantics remain its existing contract. RenderedLine returns the
escaped text (optionally surrounded by a fixed SGR style/reset) and the column
count of that exact escaped representation before SGR. Tabs and newlines render
as visible escapes; C0/C1 controls, ESC, bidi overrides/isolates and directional
marks render as visible hexadecimal escapes. User text cannot inject SGR or
terminal commands. ZWJ/variation selectors follow the pinned width rules.

One rendering call produces one line and never appends a newline. Width is the
profile's terminal-cell model; terminal fonts can display differently. Columns
are queried with the platform terminal-size interface; non-TTY and unknown or
zero width report absent. Querying terminal information acquires no stream.

## Application completion

A main returning the exact bundled Console.ExitStatus nominal identity publishes
no implicit stdout text and yields its 0–255 process status after normal resource
settlement. The reference execution report exposes this status, and the reference
CLI returns it. Native execution returns it through the existing rava_finish ABI.
Int, Bool, String, Unit and other legacy main results keep their current behavior.
A user-defined lookalike record retains ordinary value rendering. Unsettled
owners and execution faults retain the existing failure exit path.

## Verification

Exercise memory and real pipes, a pseudo-terminal, EOF, invalid UTF-8, broken
pipes, exact quota prefixes, exclusive acquisition, cancellation, revocation,
flush and consuming close. Compare public operations in reference and native
programs, including direct stdout/stderr bytes, explicit exit values and legacy
integer main output. Pin line output and column counts for combining text, wide
characters, emoji sequences, ambiguous characters, controls and bidi escapes.
Check exact allocation/step boundaries and closed-type/effect validation. Use
only cached dependencies; record the backend lock/checksum.


## Decisions before bridge implementation

`reference --json` refuses an entry accepting Console before executing any
application code. Its existing JSON report channel remains one parseable JSON
value. Plain reference and native execution deliver raw console bytes and the
explicit exit status. Native diagnostics retain their existing separate sink.

A nonempty native write returning zero yields Other with safe code `write-zero`.
ConsoleReceipt.accepted is cumulative for that writer; repeated flushes without a
write return the same count. A write larger than the remaining grant allowance
transfers that prefix and then returns TooLarge. A read at exhausted allowance
returns TooLarge unless EOF was already observed; known EOF stays sticky. A zero
read maximum remains IO.InvalidLimit. Concurrent transfers reserve allowance
atomically before host calls and return unused reservations on every exit; no
quota lock spans a potentially blocking input or output call.

At shared IO read/write publication boundaries, an execution fault retains the
exact consumed/read or accepted/write byte count and uncertain write interval.
Read bytes consumed before a publication fault cannot be returned to the input;
the fault records that loss of access. Receipt allocation never reports a
zero-progress failure after a successful external transfer.

Escapes are ASCII `\\t`, `\\n`, `\\r` for tab/LF/CR; other escaped scalars are
`\\u{h}` with lowercase shortest hexadecimal digits. Escape U+0000–001F,
U+007F–009F, U+061C, U+200E–200F, U+2028–202E and U+2066–2069. Backslashes
are doubled so literal escape-like text remains distinct. Plain adds no SGR.
Ansi Plain adds none; Emphasis is ESC[1m, Success ESC[32m, Warning ESC[33m,
Failure ESC[31m, each followed by ESC[0m. The whole escaped String is measured
before SGR, using unicode-width's string algorithm. Input and final output obey
the existing one-MiB String limit. A checked sizing pass admits expanded output
and scratch before allocation, charges scalar visits and polls cancellation;
width measurement is one admitted linear backend call between cancellation
checks. No per-call work maximum replaces the execution step budget.

macOS uses the descriptor-local F_SETNOSIGPIPE flag from the Darwin SDK (73),
which the pinned libc crate omits. Other targets currently return Unavailable
for real console writer acquisition; their memory host remains usable. This
module is qualified on macOS.
