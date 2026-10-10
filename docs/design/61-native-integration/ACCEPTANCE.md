# Design 61 — Implementation acceptance matrix

**Status:** Part of [Design 61](../61-native-integration.md): the cases its
implementation covers.

| ID | Required case and observable result | Governing contract |
| --- | --- | --- |
| N01 origin | Copied wrapper, forged Owner, bridge function value, import alias, metadata annotation and same-spelled ordinary source cannot acquire adapter identity. A verified owner wrapper resolves its exact operation. | §2–3; Design 56 |
| N02 no identity cycle | Hash authored package declaration without own content/instance hash. Resolve package first, derive descriptor second. Rebuilding another target preserves public instance/type, changes native build/admission identity. Changing only Rust implementation bytes preserves generated public role/type names; adapter source contains no own resolved digest. | §2–3; Design 62 |
| N03 missing trust | Absent policy/record, unknown authority, stale review, suspended/retired state, conflicting admission, changed source/recipe/target/toolchain/prerequisite or a missing reviewer name blocks composition before executing code. | §2 |
| N04 trust files | Policy and admission are opened under the explicit pinned host root; symlink, swapped path, nonregular file, writable-by-other file, unknown field, duplicate key, oversize record and digest mismatch are rejected. No package/env search fallback. | §2 |
| N05 release history | A frozen executable retains exact build inventory; explicit policy-aware launcher rejects a newly suspended input. Offline observation date is displayed. Old archive bytes remain unchanged. | §2; Design58 |
| N06 source parity | Check labels, types, effects, owner-visible private layouts and body calls before lowering; core rejects forged adapter index/signature/representation. Diagnostic ranges remain original caller source. | §3–4; R065/R068 |
| N07 value matrix | Unit, Bool, zero/huge/negative Int, Nat, Index, positive Position, exact rational, empty/non-ASCII/NUL String, arbitrary Bytes, empty/nested List, ordered Tuple, records and nullary/payload variants round-trip identically. | §4 |
| N08 conversion refusal | Negative Nat/Index, zero Position, noncanonical limbs/rational, zero denominator, invalid UTF-8, oversized numeric bits/length, wrong tuple arity/element, variant/field/kind and malformed graph cause implementation faults before publication. | §4; R011 |
| N09 protected shape | Private foreign-module record and builtin opaque/Validated layout cannot enter v1 bindings. An owner adapter can use its own private representation without exporting members. | §4; Design49 |
| N10 no implicit carrier policy | Set/Dictionary/Float64/Json/Text use explicit owning conversions or remain unavailable. No hash map equality replacement, duplicate collapse, rounding or String normalization appears through admission. | §4; Designs53/60 |
| N11 callback | Immutable capture, typed Outcome callback return, ordered invocations, nested adapters and source-site fault match both engines. The runtime borrow is released before callback and restored afterward. | §5 |
| N12 callback misuse | Retained/foreign-thread/stale callback, nested callback beyond limit, wrong signature/effects, forbidden capture, bypassed trampoline and calling after terminal fault cannot run a body. Native success after latched callback fault is discarded. | §5 |
| N13 accounting | Input/output/scratch/foreign/callback copies and nested reservations charge the active runtime. Boundary values at every configured maximum pass; maximum+1 fails before growth. Failure rolls back incomplete output. | §2/5; Design53 |
| N14 work/cancellation | Zero budget, debit overflow, native work gap, cancellation before entry/during loop/before publication and callback cancellation retain bounded settlement. Unbounded native blocking cannot qualify. | §5–6 |
| N15 faults | Rust panic, contained foreign exception, native error return and Rava callback fault have distinct mappings. Panic discards runtime; longjmp/uncontained exception behavior disqualifies adapter. Process-fault tests execute in isolated test children and never claim recoverable Outcome. | §6 |
| N16 closure/link | Wrong archive/reference-runner/Standard guard, undeclared native dependency, target mismatch, mutated payload and pre-entry native constructor fail admission/composition. Valid runtime and reference runner carry the identical adapter-set guard. | §3 |
| N17 build authority | Import/check/docs execute no native compile action. Missing build grant refuses scripts/proc macros/generators. Offline build plan uses only declared inputs/environment and preserves old output on failure. | §3; Design 65/16 |
| N18 target prerequisite | Missing/unqualified OS library or version evidence fails before entry; redistributable payload bytes/notices match inventory. Requalified prerequisite obtains a new native identity/admission. | §3 |
| N19 extension registration | Unknown effect/grant/resource role, absent domain contract, forged host method or external package requesting new role fails before code runs. Existing builtins preserve their current contract. | §1/7 |
| N20 resource identity | Wrong-host/kind/generation/task token, revoked grant, double consume, use-after-close and leaked normal-exit affine owner are rejected. Private pointers remain inside host table. | §7; R054/R058 |
| N21 settlement | Partial acquisition rolls back; cancellation/close/fault races produce one serialized release after work stops; close failure keeps typed commitment evidence; faulted does not mean successfully closed. | §7 |
| N22 task resources | Cell/Stream-containing graphs remain nontransferable; shared immutable resource must retain original grant revocation and charged bytes. Missing approved share hook fails. | §7; R058 |
| N23 privacy/docs | Docs expose Rava labels, availability and verified evidence origin. Default failures omit native pointers, credentials, raw foreign strings and payloads while retaining typed safe cause and source. | §8; Designs 55 and 59 |
| N25 bootstrap | A candidate runs only through its exact recorded conformance campaign; qualification guard/cache cannot enter normal build/release selection. Review evidence has no dependency on the later admitted-record digest. | §2 qualification bootstrap |
| N24 release maintenance | Exact native change triggers inventory/admission review; missing maintainer/advisory route/review/qualification prevents new official publication; suspension and replacement retain history. | §8 |

Qualification exercises every supported target with native and reference engines,
including golden value/failure outputs and deterministic injected host failures.
A domain extension adds its operation-specific scenarios to N19–N22 before it is
admitted. Run the repository gate against the integrated implementation and retain
platform/toolchain/source identities. Process-isolated destructive fault tests are
part of qualification tooling, not a promised runtime isolation mechanism.

## Six-question implementation handoff

| Question | Binding answer |
| --- | --- |
| Origin | Authored declaration and source/native inputs from immutable package or bundled source; descriptor from checked resolution; admission and policy from explicitly selected host authority; grants from runtime host. |
| Absence | Missing bounds, descriptor, owner, target, engine, prerequisite, evidence, trust policy or domain extension refuses availability/admission. Empty values and explicitly zero budgets retain their defined meanings. |
| Ownership | Author owns public wrapper and native implementation; compiler owns checked identity; runtime owns frames/conversions; host owns grants/resources; maintainer/reviewer/authority own admission. Source cannot mint native authority. |
| Lifecycle | Resolve source, derive/qualify descriptor, admit, build paired artifacts, check launch policy, call/reserve/settle, monitor/renew/suspend. Each publication retains immutable evidence; failed staging does not replace usable output. |
| Reach | Source/core/ref/native, tooling exports, host resource integration, native build and release inventory. Existing internal ABI remains paired; new source adapters activate under their own profile. |
| Cost | Conversion/copy by logical value occurrences and bytes; numeric normalization by bit complexity; nested callback/native scratch reservations; qualification by supported target/engine/input matrix. Every growth dimension has an explicit limit. |
