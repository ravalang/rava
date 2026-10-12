# Runtime resources in Rava

M05 connects source programs to host grants in both native AOT and reference execution. The current implementation includes Cells, Bytes, bounded files, exact time, pinned civil calendars, finite series, affine streams, rounding, explicit Float64 operations and sequential outcome utilities. [Tasks](../spec/v0.1/LIBRARY.md#7-cells-tasks-and-explicit-concurrent-effects) and [provider services](INTELLIGENCE-SERVICES.md) build on these resources.

## Build and launch

Build offline with the pinned toolchain:

```sh
CARGO_BUILD_JOBS=1 CARGO_NET_OFFLINE=true cargo build -p rava-cli -p rava-runtime
```

An entry can receive State, Clock, FileRead and FileWrite parameters. The person running the program grants them at launch, with a launch policy or the short flags `--read` and `--write`; [Grants](GRANTS.md) describes both. Checking and building process source and manifest declarations. Application resources are opened by the explicitly authorized launch.

```sh
target/debug/rava check --manifest examples/runtime/cells.toml
target/debug/rava reference --manifest examples/runtime/cells.toml --grants examples/runtime/cells-policy.toml
target/debug/rava build --manifest examples/runtime/cells.toml -o /tmp/rava-cells
/tmp/rava-cells --grants examples/runtime/cells-policy.toml
```

Both executions return `100000`. Each launch supplies its own capability handles. Relative roots resolve against the policy's folder, including after moving the executable. Zero-argument programs retain their existing launch behavior.

The legacy form keeps working: a project manifest's `[grants]` tables, selected with `--manifest PATH --grant LABEL=NAME`. There a file grant has `kind`, `root` and `maximum_bytes`; a writer request also specifies `persistence = "accepted"`, `"written"` or `"durable"`, and `"written"` is the standard save contract. State uses `maximum_cells`; Clock needs only its kind. One launch uses one form. The same named grant mapped to several parameters shares its authority and allowance. Missing, duplicate, unknown or incompatible mappings return `E_GRANT` with status 1 in both launchers.

`examples/runtime/files.rava` and `files.toml` demonstrate read, create, hash-checked replacement and explicit file-stream close. Create a `data` directory beside the manifest with an `input.txt` file, then run:

```sh
target/debug/rava run --manifest examples/runtime/files.toml --grants examples/runtime/files-policy.toml
```

The example creates `output.txt`, replaces it with `updated`, pulls that content from a retained file descriptor and returns `true`. Use a fresh output path for another create-only run.

## Authority and ownership

An effect declaration describes behavior. A typed grant supplies host authority. Every operation checks the relevant kind, lifetime and task. Grant handles have private representation and remain outside structural equality. Passing a handle through a record, list or closure preserves its authority and lifetime. Ordinary immutable allocation is a pure language operation.

Cells require State for creation, read and write. A Cell has one fixed content type, can be shared within its task and can be captured by an effectful closure. Cell contents may include ordinary aggregates and closures, including cycles. Active arguments, registers, Cell contents and closure environments are traced; overwritten values and unreachable cycles are reclaimed under the runtime heap and traversal bounds. Cells and streams fail the transitive transfer check for future tasks. Cell and reusable SourceAdapter contents cannot contain an affine owner.

Streams have one owner. Moves through bindings, records, pairs, lists, function calls and return values transfer that owner. `next item` borrows it; `close stream` consumes it on both perfect and imperfect outcomes. Every reachable exit closes or transfers each owner. Matching uses residual cases, including guarded arms. Source and verified-core checks reject duplication, use after move, leaked exits and reusable closure capture. A runtime leak check also prevents an unclosed stream from being hidden by reclamation.

`SourceAdapter { items: values }` opens a cursor over already-owned finite immutable data. Opening needs the State effect and no additional State grant. Public `next item(from: Stream<T,E>)` returns `Outcome<Option<T>,E>`; `close stream(stream: Stream<T,E>)` returns `Outcome<Unit,CloseIssue>`. Both use the fixed FileRead+State effect bound. The memory and file adapters instantiate E as StreamIssue. `examples/runtime/stream.rava` handles pull and close outcomes and returns `perfect(40)` in both engines.

## Files and persistence

RelativePath rejects absolute paths, traversal, backslashes, NUL, colon, excessive length and excessive component counts. Dot and repeated separator components normalize before use. The Unix adapter opens each directory component relative to a retained descriptor, checks parent identity and uses nonblocking opens. Its file profile accepts regular single-link files; symbolic links, hard-linked targets and special files receive the corresponding denial outcome. File streams retain their descriptor and enforce a cumulative bound across pulls. A limit overrun is terminal until close.

Reads are bounded by both the grant and execution memory allowance. Interrupted reads carry a PartialRead with bytes and their count. Bytes owns octets in managed storage; UTF-8 decoding is strict and rejects malformed data. Default rendering keeps opaque bytes and grant storage private.

Create stages a sibling file and publishes without replacing an existing destination. Replace checks the expected SHA-256 and identity under a parent-directory lock, verifies staged content, then atomically renames. Busy publication returns Conflict. The lock serializes cooperating Rava writers. Other processes remain able to rename a destination between validation and publication; the expected-hash check and atomic rename operate within that documented concurrency boundary.

WriteReceipt fields are `path`, `byte_count`, `content_hash`, `persistence` and `atomic`. FileWriteIssue has exactly Denied, AlreadyExists, Conflict, TooLarge, UnsupportedGuarantee, Interrupted(WriteState) and Other(SafeDiagnostic). Durable flushes staged data and the publication directory; macOS also requires F_FULLFSYNC. A failed required pre-publication flush returns UnsupportedGuarantee. A failure after publication returns Interrupted(CommitUnknown).

Writer byte allowance is cumulative for the grant lifetime and shared with attenuations. Successful publication and CommitUnknown charge the full attempted content; NoWrite preserves the allowance; PartialWrite charges its confirmed prefix. Replacement charges newly written content. A legacy read bound applies per whole-file read or opened stream. Derived file grants narrow roots, actions and totals; each total a narrowing sets is shared by its own narrowings, and every transfer also spends on its ancestors' totals. A derived grant becomes invalid when an ancestor is revoked or its lifetime ends, and its host entry is reclaimed once no value, stream, file or Cell holds it ([grants](GRANTS.md)).

The Rust host API supplies `Host::memory()` and `Host::real_for_tests()` with explicit seed, fixed clock and fault injection APIs. Production launch uses `Host::real()`, which rejects fault injection. Faults target their read, write, sync or close stage and survive unrelated operations.

## Exact time, calendars and batches

Duration is nonnegative integral nanoseconds; Instant is a signed POSIX epoch offset. Both retain arbitrary precision and exact equality/order. Fixed duration literals accept singular and plural nanoseconds through weeks; a day is 24 hours. `elapsed` rejects negative results. Series<T> stably orders Event<T> by `(at, sequence)`, rejects duplicate keys and uses half-open windows. Recent windows always take an explicit reference instant.

CivilTime accepts `YYYY-MM-DDTHH:MM:SS[.fraction]`, an optional negative year, and up to nine fraction digits, within the pinned engine's civil range. Leap second 60 is rejected. Every CalendarContext supplies version `jiff-tzdb-0.1.8`, Calendar.Gregorian, an IANA zone, gap, overlap and month-end policies. The bundled data identity is IANA 2026c and the engine is Jiff 0.2.35; calendar execution uses the bundled data selected by the context. Months and days use calendar arithmetic, then nanoseconds use elapsed timeline arithmetic. Initial and resulting civil values use the supplied ambiguity policies. Package locks retain format version 1 and record the M05 compiler and timezone identities.

Rounding is exact, including negative values and ties-to-even; round-with-receipt preserves original and rounded Numbers. Float64 conversion and approximate arithmetic are explicit. Approximately-equal uses an explicit finite nonnegative absolute tolerance; NaN yields false.

Collect-perfect returns ordered values only when every input is perfect, otherwise all indexed issues. Partition-outcomes returns both ordered indexed groups. Process-until-imperfect invokes callbacks sequentially, stops on the first imperfect result, and returns completed values, the indexed failure and the untouched suffix following that failed item. Its callback effect bound includes all eight effect labels.

Source diagnostics retain original byte spans: `E_RESOURCE` for ownership, `E_EFFECT` for effects, and `E_TYPE` for incompatible types, unsupported comparisons and private-field access. Native document-body checks enter through the M06 format compilers. Native failures after launch use `E_HOST_RUNTIME` and status 70.

Named helpers that leave a Stream parameter intact borrow it, including generic pull wrappers; callers retain the owner for explicit close. `examples/runtime/stream-owners.rava` closes every element in a two-stream list and handles both close outcomes locally. Pure operations that can discard payloads (`make series`, `window events`, `recent events`, `collect perfect`) reject stream-containing payloads. `partition outcomes` retains both sides.

Memory file streams retain a shared immutable snapshot at open. Pull buffers are bounded before allocation by both the 8192-byte adapter chunk and the runtime's remaining allowance; whole-file reads also apply the runtime bound before copying.

`size` borrows collection contents. Callers can measure a stream list and then close every element; measuring alone leaves the ownership obligation intact. Prefix selection, uniqueness, dictionary construction/lookup and filtering reject stream payloads they could discard. Append and concatenate preserve stream owners, including loop-built lists. Bind a newly created owned result before passing it to a borrowing operation.

## Verification and examples

`cargo xtask verify` includes the routine M05 source suite alongside the Rust host/runtime tests, source diagnostics, package checks and earlier language features. The full qualification campaigns add generated arithmetic and temporal programs, independent file-content checks, resource ownership paths and failure injection. Every platform run records its compiler, runtime and source identities.

The runtime examples are `numbers.rava`, `stream.rava`, `stream-owners.rava`, `cells.toml` and `files.toml` under `examples/runtime`. Use a fresh data directory when repeating the file example because its first write follows the create-only contract. The Cell example performs 100,000 updates through a captured closure; the file example checks the saved bytes after replacement and closes its stream explicitly.
