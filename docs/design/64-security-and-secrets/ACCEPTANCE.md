# Design 64 — Qualification obligations

**Status:** Part of [Design 64](../64-security-and-secrets.md): the cases its
implementation covers.

Every row runs through the relevant source/core/host boundary, and both native
and reference engines on macOS arm64 and Linux arm64 where applicable. Retain
exact source, backend closure, toolchain, target, admission and outcome identity.

| ID | Required evidence |
| --- | --- |
| S01 | Language 0.0.1 remains unchanged; language 0.0.2 has exactly the ten effects. New Secret calls rejected in old profiles, pure/rule callbacks and the existing eight-effect batch APIs. |
| S02 | Imports and public calls use the bundle/ModuleId/NominalId. Copied/private bridge names, ordinary records and same-spelled external types cannot forge grants or keys. |
| S03 | SHA-256 standard empty/short/multiblock known-answer vectors; no text normalization. MESSAGE_MAX passes, plus one is TooLarge before native work. |
| S04 | HMAC-SHA256 backend RFC vectors and independent framed-message vectors; changed tag/content/context fails verification. Constant-time backend comparison is invoked, with no source equality substitution. |
| S05 | Ed25519 RFC known-answer backend vectors; independent frame/signature interoperability; malformed key/length, weak keys, noncanonical scalar, small-order and malleability cases fixed in a retained acceptance corpus. Future backend upgrades preserve this corpus's exact results. |
| S06 | XChaCha published vectors plus independent implementation interoperability for the exact RVSB envelope/AAD. Empty/max plaintext, wrong key/context/nonce/ciphertext/tag and every truncated/trailing-byte form. No failed-open plaintext survives output or diagnostics. |
| S07 | Password RFC Argon2 vectors plus exact RVPW profile vectors, empty/NUL/non-ASCII bytes, 1,024-byte boundary, canonically equivalent Unicode strings remaining distinct after explicit encoding. Mismatch is perfect false. |
| S08 | Reject malformed/unknown password record before calling or allocating Argon2. Record bytes cannot select memory, iterations, lanes or another algorithm. Instrument actual native high-water memory to verify 64 MiB workspace plus the stated auxiliary ceiling on both targets. |
| S09 | Caller-owned Argon2 workspace is wiped on success, mismatch, cancellation and fault-unwind; default RNG/PHC parsing/parallel backend features stay disabled. Out-of-memory stays an execution fault after reservation cleanup. |
| S10 | Entropy zero validates grant and spends one call with zero OS requests. At/beyond per-call/count/total quotas; atomic reservations across child tasks. Injected OS failures return Unavailable with no partial bytes or fallback. |
| S11 | Test entropy exists only through an explicit test-host injection. Application source/environment cannot select it; production entropy comes from the OS. Both engines with identical injected bytes produce identical vectors; independent real-entropy results need not equal. |
| S12 | Each seal asks once for 24 nonce bytes; every key generation for 32; every password record for 16. Cancellation/OS failure never retries a nonce or refunds spent byte/call counters. Shared slot seal counter refuses at 2^32 with typed QuotaExceeded. |
| S13 | Seeded generator RFC stream vectors, seed-size refusal, empty request, repeated immutable copies, split-call equality, final byte and exhausted counter; no counter wrap or hidden reseed. It cannot satisfy EntropyGrant. |
| S14 | Exact launch schema, unknown/duplicate fields, missing/empty slots, UTF-8/base64 validity and key sizes, unselected credential variables untouched, snapshot-size admission rollback and conflicting provider/environment exposure. |
| S15 | Slot/create use lists enforced independently; foreign, stale, revoked and wrong-purpose handles fail before lookup/native call. Export requires both matching origin export right and export grant. Imported ordinary Bytes remain unchanged after secret destruction. |
| S16 | No direct key construction/serialization/reflection, no structural equality on secrets/MACs/password records; ordinary public signature/key/digest serialization is exact. Literal/caller context is never confused with runtime protected evidence. |
| S17 | Every owning source exit destroys/consumes the key, including imperfect paths. Reuse, duplication, dropped branches, double-destroy and transitive capture/transfer through records/variants/lists/Cells are rejected. Borrow failure retains owner. |
| S18 | Grant captures into child tasks share revocation and quotas; local child acquisition succeeds, transferring a pre-opened key fails. Both compiled and forged core cases enforce the rule. |
| S19 | Hooks serialize use/destroy/revoke; cancellation never frees live backend buffers. Revocation/publication races exercise both defined orderings and quota accounting. Destroy succeeds with a revoked origin without additional quota. |
| S20 | Partial acquisition, native panic, runtime fault and task cancellation release exact-capacity host buffers once after settlement. Test allocator observes wipes of owned buffers and scratch; document limits for registers, swap and fatal signals. |
| S21 | Host-wide concurrent limits, two password calls and aggregate 256 MiB native budget hold across all grants/tasks. Busy has no queued work. Faulting allocation leaves prior live handles usable where runtime continuation remains legal. |
| S22 | Independent snapshot copies count against their own origin and host retained-byte limits; revoking one of two origins selecting the same credential wipes only its copy and leaves the other authorized origin usable. Revoked payload-free ownership entries still admit explicit destroy. Revocation releases snapshots after outstanding borrowers settle and does not retroactively erase intentionally released ordinary bytes. |
| S23 | Rotation gives new generation; old tokens remain revoked. Retained decrypt-only slot opens old ciphertext and cannot seal. Public verification keys continue to work only when explicitly selected by application trust policy. |
| S24 | Sentinel credentials/passwords/plaintexts/record bytes/slot references/raw backend messages remain absent from terminal, JSON, LSP, logs, assertions, metadata and protected-source excerpts. Safe cause families remain actionable. |
| S25 | Pure public hash/verify calls consume only execution budgets; keyed operations consume origin quotas; entropy adds its own quotas. Check exact native work formulas, checkpoint gaps and both host/runtime allocation reservations. The current 64 MiB runtime allowance refuses the 64 MiB-plus-scratch password call before entropy/native work; explicitly sufficient capacity admits it. Exhaustion distinguishes typed domain refusal from R011 execution failure. |
| S26 | Fixed native call cancellation waits for completion and settlement; no callback or work is detached. Parent TaskScope and Design 63 scoped work join the work. The prearmed ProcessGuard ticket remains observable without driver locks; stall exercises local-watchdog and owned-child fail-stop, guard startup refusal and nonblocking diagnostics. Forced process stop reports an execution fault without claiming in-process cleanup/wiping. |
| S27 | Signature success never grants publisher/native admission; changed context, payload identity, trusted key or policy independently changes the trust decision. Existing package content identity vectors stay unchanged. |
| S28 | Upgrade campaign binds full locked features/native inputs and paired engines/target. Missing/expired admission, owner, license inventory or qualified target blocks inclusion. Review advisory simulation reaches named maintainers, affected releases and replacement/retirement plan. |
| S29 | Known-answer primitive fixtures come from independent published vectors or a second implementation; round-trip-only tests are insufficient. Fuzz bounded decoders and grant/resource misuse separately; retain every regression. |
| S30 | Shared API review reads successful, absent, denied, malformed, mismatch and cleanup Rava examples together with Design 60 codecs, Design 63 tasks/I/O and Design 65 verified input use. No implicit authority, value-taint promise or competing shared carrier is introduced. |

The operations become available only after the repository gate, the domain
vectors and both platform and engine campaigns pass.
