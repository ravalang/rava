# Design 69 — Private test execution protocol

**Status:** Part of [Design 69](../69-e02-application-and-tooling.md). This is the implementation binding for
Design 59's process isolation, unchanged execution deadline and typed result
transport. Public test commands, reports and result shapes remain Design 59 v1.

## Preparation

Before executing any selected test, capture the entire checked source graph,
manifest/lock/profile inputs, Standard closure and compiler configuration.
Retain immutable source bytes and their portable keys/digests; do not reopen
project files to select a different program later. Discover all metadata/test
signatures and check all selected documentation examples. Build required native
artifacts before test execution. A selection-wide source/metadata/compile error
returns invalid with no execution receipts. Per-test missing grants retain blocked
receipts rather than invalidating admissible tests or producing no_tests.

A private input capsule binds export digest, selected test, engine/target,
toolchain/bundle/bridge identities, source hashes, compiler configuration and
prepared artifact identity. Its source bytes use existing package/example bounds
(including the existing 16 MiB project source aggregate), manifest/lock limits
and Standard source limits. It is carried by an inherited read-only descriptor,
not by the bounded result channel. Capture no credential values. Retain original
project-root identity for resolving selected grant requests; a temporary snapshot
directory cannot become the authority root. Runtime acquisition occurs only after
START under those already-selected requests and existing host checks.

The capsule is an internal immutable input provider, not a public serialized-core
format. Reference workers reconstruct and verify the program only from these
captured bytes/configuration. Native workers use the checked selected-test artifact.
The complete source/descriptor/identity validation precedes READY. Inconsistency
with parent preparation faults that test before application execution. Child
diagnostic anchors cross the boundary as portable source key, digest and byte
range; the parent validates/join them to its retained original source map.

## Channels and exact phases

Use one child-to-parent state pipe and one parent-to-child control pipe, separate
from stdout/stderr and the input capsule. A frame is a u32 big-endian length
followed by UTF-8 JSON. Parent-to-child START frames have a 4,096-byte cap.
Child-state frames have a uniform 65,536-byte transport cap, validated before
allocation/read; after bounded decoding, READY additionally has a 4,096-byte
limit. This permits a preparation-error as the first child frame without guessing
its kind from the length. Canonical JSON/digest rules match the shared tooling
contract. Unknown/duplicate fields and phase/version/identity mismatches fail.

Control identity uses one bounded digest rather than repeating arbitrary test
names in a small frame. `prepared_digest` hashes canonical capsule metadata
(source content is included through hashes), its selected test descriptor and
artifact identity. READY and START have exactly:

```text
{schema:"rava.test-control",version:1,phase:"ready"|"start",
 prepared_digest:Digest,export_digest:Digest}
```

Preparation failure has exactly:

```text
{schema:"rava.test-preparation",version:1,prepared_digest:Digest,
 export_digest:Digest,diagnostics:[<sanitized schema-4 Diagnostic>]}
```

The final RESULT is the rava.test-result v1 object in CONTRACTS.md. Its test and
export identity must match the capsule; it records assertion and sanitized
evidence. The parent independently owns final receipt status, duration, engine,
target and settlement. A child cannot certify process settlement by writing a
field. Field clipping and encoded-byte admission follow EVIDENCE-BINDING.md.

Execute selected tests in Design 59's stable order:

1. Spawn one owned worker with the exact capsule/artifact and private channels.
   Close unused ends in both processes. Drain stdout/stderr immediately and
   independently under the existing 64 KiB caps. Preparation performs no host
   resource installation, runtime creation, module initialization or test body.
2. After compilation/core/identity verification, the child emits one READY and
   waits for START. A preparation error emits one preparation-failure frame and
   exits without an assertion result. Control EOF before START exits without
   application work.
3. The parent validates READY, arms its monotonic per-test timer, then sends one
   START. The timer/duration covers scheduling after START, fresh host/runtime
   setup, module initialization, invocation, projection, cleanup and complete
   settlement/reaping. Default 30,000 ms and explicit 1–3,600,000 ms range remain.
4. The child executes exactly once, settles ordinary tasks/resources, emits one
   RESULT, closes its state writer and exits. A normally transported false
   assertion still uses successful internal process exit; public suite exit 1
   is the parent's decision. A later nonzero exit, signal or failed cleanup
   prevents a passed receipt even if RESULT said passed.

Allowed child sequences are preparation-failure then EOF, or READY then RESULT
then EOF after START. A RESULT before START, repeated control/result, extra bytes,
missing result/EOF or oversized frame is a protocol fault. The parent waits for
actual process settlement as well as protocol EOF. Runtime descendants cannot
inherit the trusted result/control descriptors and hold them open. Cancellation
closes control, requests ordinary settlement and terminates/reaps only the owned
process scope under the existing bounded host policy. Preserve uncertain external
commitment and distinguish interrupted, faulted and failed assertions.

Preparation uses existing compiler/resource limits and cancellable process
ownership, outside the per-test execution timer. No new public preparation timeout
is introduced. A qualification harness can retain its separately reported stage
watchdog; it cannot change --timeout-ms semantics or count compilation as execution.

## Required regressions

Hold reference preparation past a deliberately short execution allowance and
prove that allowance starts with START. Verify no grant, initializer or body runs
before START. Mutate/delete original source/manifest/lock paths after capture and
prove the selected graph and authority root remain unchanged. Reject wrong capsule,
READY, bundle and source identities before work. Cover frame fragmentation,
early EOF, phase/duplicate errors, Unicode escaping beyond the encoded cap,
64 KiB and one-byte-over output, parent cancellation, child signal/timeout,
result followed by cleanup failure and descendant settlement. Native/reference
receipts agree on assertion, evidence and settlement, excluding duration/local IDs.
