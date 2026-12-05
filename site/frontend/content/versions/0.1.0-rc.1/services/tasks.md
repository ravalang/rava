# Structured concurrent tasks

Rava runs bounded concurrent task batches with explicit task authority, ordered results, checked value transfer, cancellation, and task-local resource ownership.

Rava runs finite batches of zero-argument functions through `run tasks` and `run until imperfect`. Each function returns an Outcome. TaskAuthority supplies the scheduling allowance, and each worker has its own runtime, allocation frames and task identity. Native and reference execution share the scheduler and graph-transfer rules.

## A complete batch

The package in `examples/tasks/rava.toml` runs three jobs and checks their results in submission order:

```sh
./target/debug/rava run --manifest examples/tasks/rava.toml --grant using=workers
./target/debug/rava reference --manifest examples/tasks/rava.toml --grant using=workers
```

Both commands print `true`. The grant is explicit:

```toml
[grants.workers]
kind = "task"
maximum_tasks = 4
```

The application receives it as `using workers of TaskAuthority`. Both task operations declare the maximum callback effect set `[FileRead, FileWrite, Network, Clock, Random, Console, State, Task]`; a particular job can use a smaller subset. Immutable lists of pure functions widen to the expected callable effect signature without invoking the functions.

`run tasks(in: jobs, maximum: 3, using: workers)` returns `Outcome<List<Outcome<T,E>>,TaskIssue<T,E>>`. It collects every job outcome. An imperfect job is retained alongside perfect results, and other jobs continue. The list follows submission order even when completion order differs.

`run until imperfect` returns `TaskReport<T,E>`. Its first observed imperfect completion closes admission. Jobs already admitted finish, and jobs not yet started remain indexed in the report. The stop index identifies the completion that closed admission; it can be greater than an imperfect index discovered later among already-running work.

Zero maximum returns InvalidLimit before any job starts. A valid positive empty batch completes with an empty result. Revoked or incompatible task authority, a request above its granted maximum, or insufficient admission resources produces AdmissionDenied. Task grants can be revoked directly through the embedding host's TaskRevoker.

## Reports and interruption

TaskReport contains `state` and `progress`. TaskStop is Completed, Imperfect(Index), InvalidLimit, AdmissionDenied, Cancelled or HostInterruption(SafeDiagnostic). PartialBatch contains `total`, `settled`, `unstarted`, `interrupted` and `events`. Every original index appears exactly once in settled, unstarted or interrupted.

Settled entries are `Indexed<Outcome<T,E>>`, retaining each job's result. TaskInterruption has its index, bounded diagnostic, external commitment state and cancellation acknowledgement. Events carry monotonically increasing sequence numbers with Admitted, Settled, CancellationRequested, CancellationAcknowledged or Interrupted. They describe the order in which the coordinator observes transitions. Indexed result collections remain in submission order.

TaskIssue contains InvalidLimit, AdmissionDenied, Cancelled(PartialBatch) or HostInterruption(InterruptedBatch). InterruptedBatch includes a diagnostic and the retained progress. This preserves completed work when another callback encounters a runtime, allocation or host fault.

Cancellation closes admission and signals active service operations. A cancelled provider call can return its ordinary typed situation, including a validated partial transcript or summary and its acknowledgement. That outcome is preserved as settled work. Control-flow checkpoints also reach loops that perform no allocation or I/O. A configurable cleanup interval allows the callback to handle the cancellation and close local streams. After that interval, the job is recorded as interrupted.

A cancelled stream's next-item operation returns StreamIssue.Interrupted; closing the stream remains available. An interrupted callback that began an external write or request records Unknown commitment. Typed callback outcomes retain the more detailed service receipts and persistence states. External work performed by nested children contributes to the suspended parent's interruption state.

## Values and resource ownership

Immutable records, variants, lists, exact numbers, structured Text, JSON, markup, Audio and closures can cross the boundary. The runtime transfers distinct reachable nodes once, preserves aliases within each transferred graph and shares immutable encoded byte buffers. Returned function values retain their immutable captures and can be called by the parent.

Cells and exclusive streams remain task-local, including when hidden inside aggregates or nested closures. The compiler follows immutable bindings, fields, captures and function calls. Loop analysis reaches a fixed point over loop state and mutable Cell contents. Aliases and helper calls preserve Cell identity; a definite replacement updates the selected Cell, while branch alternatives join their possible contents. Values read before a later write retain their earlier immutable capture information. Runtime preflight checks dynamically selected active graphs before admitting any callback. Source diagnostics retain the original byte spans and line endings.

A worker may create and mutate a private Cell. It may also open a local stream and consume/close that stream before completion. Resource cleanup releases any remaining task-local descriptors and Cell quota after an interrupted callback. A returned closure that captures a worker-local Cell is rejected.

Shared capability handles retain the original host identity, attenuation, quota and revocation state. File writes through one grant use its existing serialized cumulative allowance. After taking that lock, the host rechecks grant activity and task cancellation. A cancelled queued write returns Interrupted(NoWrite), preserving storage, quota and the file authority. Provider handles share their configured host executor and resource limits. Dropping a completed worker releases its references and leaves the parent's provider handles usable.

## Concurrency and nested batches

The requested batch maximum bounds its active callbacks. The authority maximum additionally bounds active callbacks across batches using that authority. Tests use barriers and controlled HTTPS responses to distinguish actual overlap from sequential execution.

A parent callback suspends its execution permit while waiting for a nested batch. It reacquires the permit before resuming. Nested work therefore executes under a one-worker authority. Resident-worker and nesting budgets cover suspended parents and prevent unbounded thread creation. An admission request that cannot fit returns its typed result. Every successfully started thread is joined before the enclosing batch returns.

## Runtime controls

The embedding host uses `TaskLimits`; native launch and CLI reference accept the same positive integer controls:

| Environment control | Default |
| --- | ---: |
| RAVA_MAX_TASK_JOBS | 65,536 |
| RAVA_MAX_TASK_RESIDENT_WORKERS | 64 |
| RAVA_MAX_TASK_DEPTH | 32 |
| RAVA_MAX_TASK_TRANSFER_BYTES | 67,108,864 |
| RAVA_MAX_TASK_STACK_BYTES | 4,194,304 |
| RAVA_MAX_TASK_CLEANUP_STEPS | 4,096 |

The native stack profile requires at least one MiB per worker. It checks the current OS stack bounds and a callee-frame allowance before generated calls, reserving 512 KiB for runtime operations and unwinding. Stack exhaustion is reported as a task resource interruption. The reference executor stores call frames iteratively and retains its instruction/register limits.

Managed values also obey the existing heap, bit, value and frame limits. Admission checks input transfer and report allowances before starting jobs; returned snapshots share a bounded total result allowance. A transfer allowance is applied separately to the captured input snapshot and the combined result snapshots. Shared immutable buffers retain Arc storage, while each runtime accounts for its reachable data. Successful temporary native executables are removed after test cases.

## Implementation and qualification

The host scheduler, checked value transfer and result publication are shared Rust components. Native code invokes generated closure dispatchers through a C-unwind wrapper. Worker-local errors unwind into the batch coordinator; all runtime borrows are released before that boundary. The reference executor invokes the same verified dispatcher with its own worker Machine.
