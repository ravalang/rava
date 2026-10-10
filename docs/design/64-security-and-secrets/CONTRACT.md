# Design 64 — Exact domain contract

**Status:** Part of [Design 64](../64-security-and-secrets.md), implemented in Rava
0.0.2. All operations are introduced together in the bundled `security-v1`
library profile and registered through Design 61's host extension. The language
profile is 0.0.2: exactly the eight earlier effects plus `Environment` and
`Secret`. No `Process` effect is introduced. Language 0.0.1 and its eight-effect
callbacks stay unchanged; R053/R076, catalogs, metadata and manifests activate the
new profile together.
Module
ownership uses the Standard bundle identity and domain `Rava.Security` or
`Rava.Random` under Designs 56/62. Existing Core/provider operations retain their
identities and availability.

## 1. Types and common rules

`Rava.Security` owns these types:

| Type | Meaning, representation and equality |
| --- | --- |
| `Digest` | Opaque immutable SHA-256 value: exactly 32 bytes. Structural equality compares those bytes. |
| `Authenticator` | Opaque immutable HMAC-SHA256 result: exactly 32 bytes. Ordinary equality is unavailable; verification uses the dedicated operation. |
| `VerificationKey` | Opaque immutable Ed25519 public key: exactly 32 encoded bytes admitted by the validation below. Equality compares encoded bytes. |
| `Signature` | Opaque immutable Ed25519 signature: exactly 64 bytes. Equality compares encoded bytes; equality is not authentication. |
| `SealedBytes` | Opaque immutable encoded authenticated ciphertext, as defined in section 4. Equality compares the complete encoded bytes. |
| `PasswordRecord` | Opaque immutable encoded password verifier, as defined in section 4. Ordinary equality is unavailable. |
| `Identifier` | Opaque immutable 16 random bytes; equality compares bytes. A random identifier carries no timestamp or access authority. |
| `Secret`, `EncryptionKey`, `AuthenticationKey`, `SigningKey` | Distinct opaque task-local affine resources. No structural equality, reflection, codec, Debug payload or implicit byte/string conversion. Secret holds 0–65,536 bytes; each key contains exactly 32 secret bytes (an Ed25519 seed for SigningKey). |
| `EntropyGrant`, `SecretGrant`, `SecretExportGrant` | Host-created immutable opaque grants, each checked for origin, kind, generation and revocation. No structural equality or source construction. |

`Rava.Random` owns immutable opaque `Generator` and the ordinary public record
`GeneratedBytes {value: Bytes, next: Generator}`. A Generator contains the exact
32-byte seed, the `chacha20-ietf-v1` profile and a byte position in `0..=2^38`.
It has no equality or serialization operation. Copies deliberately reproduce the
same sequence and do not constitute entropy authority. Its seed/state are ordinary
application data, excluded from default diagnostic evidence but without secret
resource or wiping semantics.

The owning bundled catalog registers these value/resource identities and the
listed equality/transfer restrictions, as it already does for opaque Core
carriers. No ordinary same-spelled source record acquires that classification.
Pure value bridges receive/return bounded owned Bytes and checked scalar fields;
the owning module constructs its admitted opaque value only after validation.
External value-v1 adapters gain no access to private layouts, secret handles or
these constructors. The secret/key bridge itself uses Design 61's registered
HostExtension ResourceRef boundary. This is an explicit catalog/verified-core
extension in the new profile, not general source-defined opaque representation
or foreign pointer access.

Every operation evaluates arguments once in written order. All buffers are eager
and finite; zero bytes and embedded NUL are valid content. Bytes are exact octets.
There is no text normalization, case conversion, locale processing or implicit
String/Text conversion. Applications call existing `encode utf8` explicitly.

The limits below count bytes, not scalars. `MESSAGE_MAX = 16,777,216`,
`CONTEXT_MAX = 1,024`, `SECRET_MAX = 65,536`, `PASSWORD_MAX = 1,024`,
`ENTROPY_CALL_MAX = 1,048,576`. Domain limits are typed refusal; exhausted engine
allocation/work or an invariant failure is an R011 execution fault. Ordinary
untrusted input never becomes an implementation fault. No operation silently
truncates input, substitutes a weaker algorithm, retries entropy or contacts a
network service.

## 2. Complete public operation table

Signatures use compact `Outcome<T,E>` notation for Rava's ordinary
`Outcome of T because E`. Empty effects are `[]`. All opaque value constructors
below validate their complete input before publication. The table and sections 3–7 together are each operation's contract record; no
omitted source parameter/default is implied.

### Pure values and verification — `Rava.Security`

| Operation/signature | Effects | Meaning, absence and declared failures |
| --- | --- | --- |
| `digest bytes(from: Bytes) -> Outcome<Digest, SecurityIssue>` | `[]` | SHA-256 of exact content, including empty. `TooLarge` above MESSAGE_MAX. |
| `read digest(from: Bytes) -> Outcome<Digest, SecurityIssue>` | `[]` | Exactly 32 bytes or `Malformed`. |
| `digest content(value: Digest) -> Bytes` | `[]` | Exact 32-byte digest; no declared failure. |
| `read verification key(from: Bytes) -> Outcome<VerificationKey, SecurityIssue>` | `[]` | Exactly 32 bytes, backend point decoder succeeds, and `is_weak()` is false; otherwise `Malformed`. |
| `verification key bytes(value: VerificationKey) -> Bytes` | `[]` | Exact original 32-byte encoding; no failure. |
| `read signature(from: Bytes) -> Outcome<Signature, SecurityIssue>` | `[]` | Exactly 64 bytes or `Malformed`; algebraic validity is decided by verification. |
| `signature bytes(value: Signature) -> Bytes` | `[]` | Exact 64 bytes; no failure. |
| `verify signature(value: Signature, for: Bytes, context: Bytes, using: VerificationKey) -> Outcome<Bool, SecurityIssue>` | `[]` | Strict Ed25519 verification of the framed input in section 4. `TooLarge` for content/context; valid but incorrect/malleable signature is `perfect false`. |
| `read authenticator(from: Bytes) -> Outcome<Authenticator, SecurityIssue>` | `[]` | Exactly 32 bytes or `Malformed`. |
| `authenticator bytes(value: Authenticator) -> Bytes` | `[]` | Explicit result representation; no failure. |
| `read sealed bytes(from: Bytes) -> Outcome<SealedBytes, SecurityIssue>` | `[]` | Checks exact envelope grammar and lengths, not authenticity. `Malformed`, `UnsupportedProfile`, `TooLarge`. |
| `sealed bytes(value: SealedBytes) -> Bytes` | `[]` | Complete envelope; no failure. |
| `read password record(from: Bytes) -> Outcome<PasswordRecord, SecurityIssue>` | `[]` | Strict section 4 grammar before any password work. `Malformed`, `UnsupportedProfile`. |
| `password record bytes(value: PasswordRecord) -> Bytes` | `[]` | Explicit export of salt/verifier data, requiring normal application disclosure decisions; no failure. |
| `identifier bytes(value: Identifier) -> Bytes` | `[]` | Exact 16 bytes; no failure. |
| `read identifier(from: Bytes) -> Outcome<Identifier, SecurityIssue>` | `[]` | Exactly 16 bytes or `Malformed`; imported bytes do not certify randomness. |

All table names are exact source spellings. `digest bytes` computes a digest;
`digest content` extracts its representation. Distinct operations have distinct
names.

### Authority and resources — `Rava.Security`

| Operation/signature | Effects | Resource use and declared failures |
| --- | --- | --- |
| `secure bytes(count: Nat, using: EntropyGrant) -> Outcome<Bytes, EntropyIssue>` | `[Random]` | Exact count, at most ENTROPY_CALL_MAX. Zero still validates authority and returns empty without an OS call. |
| `new identifier(using: EntropyGrant) -> Outcome<Identifier, EntropyIssue>` | `[Random]` | Exactly 16 fresh OS random bytes. Does not promise global uniqueness. |
| `protect bytes(value: Bytes, using: SecretGrant) -> Outcome<Secret, SecretIssue>` | `[Secret]` | Copies into bounded host storage; requires a `create` record for purpose `secret`; inherits its uses. Empty succeeds. |
| `open secret(named: String, using: SecretGrant) -> Outcome<Secret, SecretIssue>` | `[Secret]` | Copies an authorized named snapshot into a new task-local resource. |
| `open encryption key(named: String, using: SecretGrant) -> Outcome<EncryptionKey, SecretIssue>` | `[Secret]` | Opens a slot declared encryption-key with exactly 32 bytes. |
| `open authentication key(named: String, using: SecretGrant) -> Outcome<AuthenticationKey, SecretIssue>` | `[Secret]` | Opens a slot declared authentication-key with exactly 32 bytes. |
| `open signing key(named: String, using: SecretGrant) -> Outcome<SigningKey, SecretIssue>` | `[Secret]` | Opens a slot declared signing-key with exactly 32-byte seed. |
| `new encryption key(using: SecretGrant, entropy: EntropyGrant) -> Outcome<EncryptionKey, SecurityIssue>` | `[Secret, Random]` | Reserves resource capacity then requests 32 secure bytes. Requires a `create` record for purpose `encryption-key`; inherits its uses. |
| `new authentication key(using: SecretGrant, entropy: EntropyGrant) -> Outcome<AuthenticationKey, SecurityIssue>` | `[Secret, Random]` | Same rule for authentication-key. |
| `new signing key(using: SecretGrant, entropy: EntropyGrant) -> Outcome<SigningKey, SecurityIssue>` | `[Secret, Random]` | Same rule for signing-key, seed retained in host storage. |
| `verification key(for: SigningKey) -> Outcome<VerificationKey, SecurityIssue>` | `[Secret]` | Borrows signing key, checks its origin, returns public key. |
| `authenticate bytes(content: Bytes, context: Bytes, using: AuthenticationKey) -> Outcome<Authenticator, SecurityIssue>` | `[Secret]` | Borrows key; HMAC-SHA256 over framed content. |
| `verify authenticator(value: Authenticator, for: Bytes, context: Bytes, using: AuthenticationKey) -> Outcome<Bool, SecurityIssue>` | `[Secret]` | Borrows key; backend constant-time tag comparison. Wrong tag returns `perfect false`. |
| `sign bytes(content: Bytes, context: Bytes, using: SigningKey) -> Outcome<Signature, SecurityIssue>` | `[Secret]` | Borrows key; deterministic Ed25519 over framed content. |
| `seal bytes(content: Bytes, context: Bytes, using: EncryptionKey, entropy: EntropyGrant) -> Outcome<SealedBytes, SecurityIssue>` | `[Secret, Random]` | Borrows key, reserves output/scratch, draws one 24-byte nonce, seals one message. |
| `open bytes(from: SealedBytes, context: Bytes, using: EncryptionKey) -> Outcome<Bytes, SecurityIssue>` | `[Secret]` | Borrows key; authenticates before publishing any plaintext. Wrong key/context/ciphertext gives `AuthenticationFailed`. |
| `password record(for: Secret, entropy: EntropyGrant) -> Outcome<PasswordRecord, SecurityIssue>` | `[Secret, Random]` | Borrows password secret of at most PASSWORD_MAX, reserves Argon2 work/memory, draws 16-byte salt, computes fixed profile. Empty passwords are representable; application rules decide acceptability. |
| `verify password(value: Secret, against: PasswordRecord) -> Outcome<Bool, SecurityIssue>` | `[Secret]` | Borrows secret, same fixed Argon2 work and constant-time 32-byte result comparison; mismatch gives `perfect false`. |
| `export secret(value: Secret, using: SecretExportGrant) -> Outcome<Bytes, SecretIssue>` | `[Secret]` | Borrows resource and checks BOTH origin and matching export authority. Returns exact ordinary bytes. |
| `export encryption key(value: EncryptionKey, using: SecretExportGrant) -> Outcome<Bytes, SecretIssue>` | `[Secret]` | Explicit 32-byte key export with both authorities. |
| `export authentication key(value: AuthenticationKey, using: SecretExportGrant) -> Outcome<Bytes, SecretIssue>` | `[Secret]` | Same rule, 32 bytes. |
| `export signing key(value: SigningKey, using: SecretExportGrant) -> Outcome<Bytes, SecretIssue>` | `[Secret]` | Same rule, 32-byte seed only; never an implementation-expanded key. |
| `destroy secret(value: Secret) -> Unit` | `[Secret]` | Consumes and wipes. |
| `destroy encryption key(value: EncryptionKey) -> Unit` | `[Secret]` | Consumes and wipes. |
| `destroy authentication key(value: AuthenticationKey) -> Unit` | `[Secret]` | Consumes and wipes. |
| `destroy signing key(value: SigningKey) -> Unit` | `[Secret]` | Consumes and wipes. |

Destruction is always allowed for a valid owned resource, including revoked
origins; it has no declared failure. A native release invariant failure terminates
the runtime as an execution fault. All other Secret operations may return their
authority/resource reasons. Secret failures survive as the `SecretFailure` case
of SecurityIssue, and entropy failures as `EntropyFailure`; causes stay typed.

### Reproducible generation — `Rava.Random`

| Operation/signature | Effects | Meaning and failures |
| --- | --- | --- |
| `seeded generator(from: Bytes) -> Outcome<Generator, RandomIssue>` | `[]` | Exactly 32-byte seed, position zero, fixed chacha20-ietf-v1. Wrong length is `InvalidSeed`. |
| `generate bytes(count: Nat, using: Generator) -> Outcome<GeneratedBytes, RandomIssue>` | `[]` | Count at most ENTROPY_CALL_MAX. Exact stream slice at current position and next position advanced by count; `TooLarge` or `Exhausted` before any output. Zero returns empty and same generator. |

The stream is RFC 8439 ChaCha20 with that key, 12 zero nonce bytes and initial
block counter zero; block byte order is RFC 8439. End position `2^38` admits only
zero count. No reseeding, clock read, hidden global state or automatic wrap occurs.
This public deterministic generator supplies reproducible simulation/test bytes.
Security operations accept only host-issued entropy, never this value.

## 3. Authority, launch schema and absence

Add three host request kinds using Design 54's explicit grant mapping. The exact
new request data is below (schema notation; runtime handles are never TOML data):

```text
EntropyRequest {
  kind: "entropy", maximum_bytes: Nat, maximum_calls: Nat
}
SecretRequest {
  kind: "secret",
  slots: [{name: String, purpose: "secret"|"encryption-key"|"authentication-key"|"signing-key",
           credential_env: String, encoding: "utf8"|"base64", uses: [operation]}],
  create: [{purpose: purpose, uses: [operation]}], maximum_live_handles: Nat,
  maximum_live_bytes: Nat, maximum_operations: Nat,
  maximum_password_operations: Nat, maximum_in_flight: Nat
}
SecretExportRequest {
  kind: "secret-export", from: String,
  purposes: [purpose], maximum_bytes: Nat, maximum_calls: Nat
}
```

All fields are required; unknown/duplicate fields fail. `from` names a selected
SecretRequest in the same launch. Names/references are nonempty ASCII identifiers
`[A-Za-z_][A-Za-z0-9_]{0,127}`; slot names and purpose lists are unique.
The allowed use strings are closed by purpose: secret has `password-record`,
`verify-password`, `export`; encryption-key has `seal`, `open`, `export`;
authentication-key has `authenticate`, `verify-authenticator`, `export`;
signing-key has `sign`, `verification-key`, `export`. A use list is unique and
may be empty. Create records are unique by purpose and apply to generated or
protected resources of that purpose. Named slots retain their own use list.
Open/acquisition and destroy follow the slot/create authorization directly;
every borrowed use additionally requires its listed right. Export requires both
the origin's export right and a matching SecretExportGrant. No right is implicit.
Zero budgets explicitly grant no work. Empty slot/create/export-purpose lists
are valid restrictive requests. Host ceilings: at most 64 secret slots per
request, 256 across the launch; at most 256 live handles and 16 MiB live secret
storage per launch; at most 64 concurrent security calls and two concurrent
password calls; 256 MiB total native security scratch. Requests may narrow these
ceilings. Maximum byte/operation counters fit an unsigned 64-bit value; larger
requested values fail launch validation. Host policy may refuse or narrow a
request before creating any grant; effective limits are inspectable host metadata
without payloads. There is no ambient default grant.

Secret values originate in a selected host snapshot, explicitly supplied Bytes,
or generated OS entropy. Keys have only the named-snapshot and generation paths.
Imported keys therefore require the host to select a matching slot; an ordinary
application cannot reinterpret a Secret as a key or change its allowed purpose.
The launcher validates all mappings first, then resolves only selected slots once
using `credential_env`. UTF-8 encoding retains exact bytes; base64 is RFC 4648
standard alphabet with canonical required padding, no whitespace or alternate
alphabet. A key slot must select base64 and decode to exactly 32 bytes. A missing
environment name retains Missing; present empty Secret is valid; invalid UTF-8,
base64 or key length retains InvalidMaterial. A source open returns that typed
state. Unselected slots read nothing. Resolver inputs and decoded results are
bounded before retention; raw environment bytes have a 131,072-byte per-slot
ceiling. Slot snapshots count in the same retained-byte budget as resource
copies. If snapshot acquisition cannot fit the effective retained-byte allowance,
launch fails before entry and releases already acquired snapshots. A slot's own
invalid material remains its typed state and consumes no retained payload bytes.
This extends the selected-environment resolver pattern of Design 30;
general external secret stores are packages with their own admission.

An embedding/test host can install the same bounded snapshot table directly from
owned buffers before entry. Memory hosts default to no entropy provider and no
secret slots; fixture entropy requires an explicit test-host installation bound
to that test run. Application environment flags cannot activate deterministic
security entropy. The production provider is the operating system through ring's
SystemRandom; failure is `Unavailable`, with no time/seed/PRNG fallback.

Credential environment names selected by either existing provider credentials
or these secret slots are excluded from general EnvironmentGrant selection in
the same launch. Every selected secret slot owns an independent exact-capacity
snapshot allocation, even when two slots/origins explicitly select the same
environment name. Each copy counts toward its origin and host byte ceilings;
there is no cross-slot or cross-origin secret-buffer sharing. A slot containing
a key must never be exposed by a same-launch secret
slot of another purpose or by a provider credential binding: reject that
conflicting declaration before resolving values. Importing Bytes through
`protect bytes` cannot retroactively make its earlier copies confidential.

Grants share revocation and quota state across tasks. Every operation checks the
origin grant when entering, before native use and before publication. Export
also checks the export grant, selected origin and purpose. A foreign/stale handle,
unlisted slot or disallowed purpose gives Denied without revealing slot presence.
An allowed but absent slot gives Missing. Lookup is exact, case-sensitive and
never enumerates the host environment. `from` binds to the installed origin
generation, not a later same-spelled grant.

Quota reservations are atomic at the host. Before work, reserve calls/operations,
output and native memory. A refused reservation performs no entropy/native work.
For a call using both Secret and Entropy authority, validate both handles in
signature order before any reservation, and reserve their counters together.
An admission failure spends neither counter. A seal's per-origin lifetime counter
is part of this same reservation and is never refunded after admission.
Once admitted, an operation/call quota is spent even if it later fails or is
cancelled. Byte entropy quota is spent by the full requested count before the OS
request, including failure; there is no partial entropy result. Live-handle/live-
byte reservations roll back on failed acquisition and release at destruction.
Export bytes count the full released value; caller allocation is reserved first.
The zero-length secure-byte operation still spends one admitted call quota.
Password work reserves one operation, one password operation and 64 MiB work
memory before deriving; concurrent-capacity refusal is Busy rather than an
unbounded queue. Other operations reserve one operation, including public-key
extraction and exports; destroy consumes no quota.
Pure public operations (hashing, parsing, representation access and signature
verification) use only execution work/allocation budgets and require no secret
quota. Entropy generated inside a key/password/seal call spends both that call's
origin Secret quota and the separately supplied Entropy quota.

Rotation is a host operation: install new snapshot/generation, then revoke the
old generation. Existing handles never begin observing replacement bytes. To
retain historical decryption while stopping new encryption, explicitly install
the old key in a separate slot/grant with only `open` and the new key with `seal`
and `open`; revoke any old write-capable grant. Authentication/signature rotation
similarly narrows retained keys to verification uses; public VerificationKey
values remain ordinary data selected by application trust policy. The encrypted
envelope carries no implicit key identifier; an application's outer format and
explicit key selection own that routing. Revoking a secret does not invalidate
already released signatures, plaintext, public keys or exported byte copies.

## 4. Algorithms, separation and wire representations

Profiles are immutable names: `sha256-v1`, `hmac-sha256-v1`,
`ed25519-strict-v1`, `xchacha20-poly1305-v1`, `argon2id-64m-v1`,
`os-entropy-v1`, `random-id128-v1`, `chacha20-ietf-v1`.
An encoded value identifies its profile by the concrete owning type or explicit
format tag; future algorithms receive new types/profiles and reviewed constructors.
No untrusted input chooses an algorithm implementation dynamically.

For HMAC and signatures define a byte frame, with no text encoding ambiguity:

```text
frame(tag, context, content) =
  ASCII("RAVA-SECURITY") || 0x00 || tag:u8 ||
  len(context):u32be || context || len(content):u64be || content
tag = 0x01 for hmac-sha256-v1; 0x02 for ed25519-strict-v1
```

Empty context/content are valid but remain length-delimited. Applications select
a nonempty stable protocol context where signatures/tags cross domains. The
signing profile applies ordinary deterministic Ed25519 to the complete frame;
it is neither Ed25519ph nor Ed25519ctx. Verification is precisely the chosen
backend's `verify_strict`, with its documented small-order/malleability rejection;
it is named strict to preserve that acceptance language across backend changes.
The public-key decoder additionally rejects `is_weak`. It does not claim the
different RFC/NIST point-validation policy. Raw external-protocol Ed25519 and
HMAC are separate package protocols; callers cannot bypass the frame here.

Sealed representation, exact octet grammar:

```text
ASCII("RVSB") || 0x01 || nonce[24] || length:u64be || ciphertext[length] || tag[16]
length in 0..=MESSAGE_MAX; total length exactly 53 + length
AEAD key: 32 bytes; nonce: those 24 bytes; payload: exact content
AEAD associated data = ASCII("RVSB") || 0x01 || nonce[24] || length:u64be ||
                       len(context):u32be || context
```

`seal bytes` owns nonce generation; there is no caller nonce parameter, reset or
retry under the same nonce. It draws 24 bytes once from an authorized OS provider.
With independent uniform 192-bit nonces, collision probability after q uses of
one key is at most q(q-1)/2^193. The profile's documented lifetime envelope is
q ≤ 2^32 encryptions per key (across imports, copies and deployments), giving a
collision bound below 2^-129. Each installed key origin additionally refuses
after 2^32 seals and ordinary operation quota may be much lower. An installed
key origin is the tuple of host identity, origin grant generation and slot
identity, or a unique generated-key identity. All handles opened from one slot
share its seal count. Global key reuse
across deployments is an application rotation responsibility; the runtime cannot
count unknown copies. CSPRNG compromise/repeated fixture entropy invalidates this
bound. Host conformance verifies request sizing, no fallback/reuse and failure
settlement; finite output sampling does not certify randomness.

`read sealed bytes` checks magic/version/length without opening. Bad magic,
truncation, trailing bytes or invalid length encoding is Malformed; known magic
with an unknown version is UnsupportedProfile; supported version over the payload
bound is TooLarge. Authentication failure erases scratch and returns no bytes.
Empty plaintext still has a tag and authenticates its context. A successful
plaintext return is ordinary Bytes, explicitly released to the caller; an
application needing protected plaintext must choose a later named protected-
output contract rather than assume automatic information-flow tracking.

Password records use this fixed binary form, avoiding attacker-selected Argon2
resource parameters:

```text
ASCII("RVPW") || 0x01 || salt[16] || verifier[32]       // exactly 53 bytes
Argon2id v=0x13, m=65536 KiB, t=3, p=4, output=32
password = exact Secret bytes; secret parameter K empty; associated data X empty
```

The choice uses RFC 9106's memory-constrained recommendation. Lanes are algorithm
parameters; implementation runs inside the owning call without spawning hidden
tasks. Parsing rejects trailing bytes, malformed magic/size and unknown versions
before allocating work memory. Verify accepts exactly profile 1; a future profile
must add an explicit upgrade/verification contract and bounded admission. It does
not silently rehash or alter a stored record. Successful verification reveals
only Bool. Records are offline-guessing targets and are Protected in default
evidence even though the explicit byte accessor is available.

Digests are raw SHA-256, without an implicit frame, so tools can retain their
existing content identity definitions. Package identities apply their own domain separation before this primitive. Identifiers are all 128 random
bits; their wire form is 16 bytes, with no UUID version bits or inferred syntax.

## 5. Closed failures and evidence

```text
EntropyIssue = Denied | TooLarge | QuotaExceeded | Unavailable | Cancelled
SecretIssue = Denied | Missing | InvalidMaterial | TooLarge |
              QuotaExceeded | Busy | Cancelled
SecurityIssue = Malformed | UnsupportedProfile | TooLarge |
                AuthenticationFailed | SecretFailure(SecretIssue) |
                EntropyFailure(EntropyIssue) | Cancelled
RandomIssue = InvalidSeed | TooLarge | Exhausted
```

These are distinct typed situations in their owning module (`RandomIssue` belongs
to Rava.Random; the other three belong to Rava.Security). Security operations
with handles validate all origins/owners in signature order first, then visible input bounds/format,
then quota/native reservation, then entropy if any, then primitive computation,
then revocation/cancellation before result publication. Pure operations validate
format/bounds before computing. Encoded `PasswordRecord` and `SealedBytes` have
already passed structural admission; authentication remains a later operation.

Malformed signature byte length fails `read signature`. Any algebraically invalid
or incorrect 64-byte signature produces `perfect false` at verification. MAC and
password mismatch also produce `perfect false`; transport, authority or execution
failure is never converted into mismatch. Decryption has one AuthenticationFailed
case for all valid-structure authentication failures. There is no padding oracle,
backend diagnostic string or partial plaintext in the result.

Design 55 reason projectors expose the operation identity, profile and reason.
Input bytes/lengths, slot names, password records, key identities, context and
native messages are Protected. Context labels authored in source may appear in
source excerpts under the ordinary source policy; this is not permission to dump
runtime context values. Secret-related protected source uses coordinates-only
presentation. CLI, JSON, LSP, test assertions, logging and tooling metadata use
the same sanitized projection. A safe explanation can say “The message could
not be authenticated with this key and context” without diagnosing which
authentication input differed.

## 6. Resource settlement, cancellation and costs

The extension registers each grant with `revocation: each-use` and each secret/
key as `task-local-exclusive`, `transfer: reject`, with its named destroy operation.
Every operation has no external durable commit; the only published effect is a
returned value/resource and spent host quota. Its internal settlement record is
`SecretSettlement {published: Bool, native_work_stopped: Bool, storage_released: Bool}`.
Acquisition uses opening→open only after success. Borrow enters in-use and returns
to open. Destroy consumes ownership and enters settling→closed after wipe/release.
Cancelled/faulted calls finish native use before releasing any backing buffer.
The host serializes use, revocation, destroy and release hooks. Stale tokens cannot
refer to recycled slots. Generation and owner-task checks are enforced in source,
verified core and native dispatch. A released generation remains invalid forever.
Result publication and revocation/cancellation use one host linearization gate:
if publication wins, the caller receives its completed value; later revocation
does not retract it. If revocation wins, no result/handle is published, scratch is
settled and the call returns Denied (origin revocation) or Cancelled (task
cancellation). Spent operation/entropy quotas remain spent in either ordering.
Revocation wipes that origin's independently owned snapshots and opened resource
payloads after their active borrowers settle. It never wipes another origin's
copy. A wiped resource retains a payload-free revoked ownership entry until
explicit destroy (or task fault/cancellation cleanup) consumes it; destroy can
therefore validate ownership and finish without reading a released key. The
resource slot generation changes only when that ownership entry is released.
Wiping frees the retained-byte charge; the live-handle charge lasts until consume.

Keys cannot appear in a transferable record, callback capture, Cell, List or
Outcome sent to another task. Containing affine values follows the existing
source rules locally; constructors/matches must move one owner. Capturing a
SecretGrant is permitted and authorizes a child to open its own key, within the
same shared quotas/revocation. General pure/native value-v1 callbacks cannot
capture a grant or secret. This extension exposes no native callback or detached
worker.

Explicit destroy is required on every reachable ordinary exit that owns a key,
including an imperfect return path. It remains valid after revocation. Automatic
release on fault/cancellation settles host storage and does not legalize dropping
an affine value. Source examples retain the operation Outcome, destroy the key,
then return/inspect that outcome. A borrowed operation's failure retains the
caller's key ownership. Destruction does not require a live authority check.

OS entropy may block during initialization. Fixed-size Ed25519 and Argon2 backend
calls are indivisible native regions. Cancellation is checked before entry and
before publication, waits for the bounded backend call to finish, wipes scratch
and discards unpublished output. No hard wall-clock cancellation guarantee or
forced native thread reclamation is promised. Parent task/scoped-work settlement
waits for this call. Design 63 section 4's mandatory ProcessGuard owns escalation:
the launch host supplies its explicit cleanup grace and either the reserved local
watchdog or an acknowledged owned-child supervisor before installing this profile.
Every entropy/indivisible-native call reserves and arms a bounded settlement ticket
before entering native work; cancellation starts the independent cleanup timer.
Only observed settlement disarms it. At exhaustion, the guard stops the containing
process through its defined fail-stop path; no Rava continuation resumes and no
live key buffer is reclaimed underneath the backend. A host unable to authorize
that process stop selects owned-child isolation or refuses the profile. The guard
adds no source Process effect. Forced termination retains the abrupt-death wipe
limitation below, and is reported as an execution fault rather than Cancelled.
Digest/HMAC input traversal checks at intervals of at most 64 KiB, while AEAD's
single 16 MiB bound governs its indivisible region. Execution budgets reserve the
entire worst-case declared native work before any indivisible call.

Host secret allocations use exact-capacity owned zeroizing buffers without
growth/reallocation. Close wipes their complete capacity and releases backend
key objects, using their zeroize features where supported. Plaintext/password
work buffers, derived-key temporaries and Argon2 workspace are similarly wiped
before reuse/release; the bridge must use caller-owned Argon2 work memory or a
qualified backend path that wipes it. Acquisition failure unwinds the same guards.
This protects buffers under the host's control. It cannot erase prior ordinary
Bytes/String copies, all compiler/register/backend-internal temporaries, OS swap,
core dumps, external stores or memory left by SIGKILL/abort. There is no implicit
mlock or process dump policy; a hardened deployment chooses that host policy.
Privileged/native code in the admitted process remains trusted under Design 61.

| Operation family | Work / storage (excluding pre-existing input values) |
| --- | --- |
| Digest, HMAC | O(n+c), bounded hash state plus output; framing can stream. |
| Ed25519 sign/verify | O(n+c) hashing plus fixed curve work; bounded copied framed input at most MESSAGE_MAX + CONTEXT_MAX + 27. |
| AEAD seal/open | O(n+c); at most two n-byte owned buffers plus fixed state and envelope/context, all reserved before computation. |
| Password | Fixed 65,536 KiB workspace, three passes/four lanes plus at most 64 KiB auxiliary scratch and bounded password/output buffers. At most two calls per host. |
| Secret open/protect/export/destroy | O(k) copied or wiped bytes; exact retained size counted until release. |
| Secure bytes / identifier | O(n) OS fill and output copy; output capacity reserved first. |
| Seeded generation | O(n+64), at most one boundary block plus result, next Generator; O(1) seed/state copy. |
| Encoded constructors/accessors | O(n) validation/copy in worst case; immutable sharing permitted when identity/policy permits. |

Call-local output, scratch, foreign allocations and charged copies also reserve
against the owning runtime's remaining logical heap under Design 61. The 256 MiB
host security ceiling is an additional aggregate bound, not a replacement for
that per-runtime allowance. In particular, the 64 MiB Argon2 workspace plus
auxiliary/input/output storage exceeds the current 64 MiB default logical heap.
A host choosing password operations must explicitly configure a sufficient
execution allowance (at least 128 MiB is the documented starting setting for
one call, with other live values still counted). This design changes no default;
insufficient execution capacity faults before entropy or password work.
Long-lived host snapshots/resources retain their separately charged host budget;
each call's copies/scratch still follows the runtime rule.

For descriptors, fix an operation-specific native work charge using
`b(x) = ceil(x/64)`, content bytes n and context bytes c. These units are admission
and execution-step charges; elapsed time is measured separately in qualification.
The exact charge is: digest `1+b(n)`; HMAC `64+b(n+c+27)`;
Ed25519 sign `4096+2*b(n+c+27)`, verify `8192+b(n+c+27)`;
AEAD `256+4*b(n)+b(c)`; password derive/verify `4096+3*65536`;
secure bytes `1+b(n)`; seeded generation `2+b(n)`;
constructors/accessors/secret copy/export/destroy `1+b(n)`.
Key generation uses the 32-byte entropy/copy charge plus 4096 for SigningKey
public-key derivation (zero extra for the other keys). VerificationKey extraction
uses 4096. Identifier generation uses the 16-byte entropy charge. A composite
call sums its entropy/conversion/primitive charges once; the primitive formula
does not include a second entropy call. Saturating arithmetic is forbidden;
all admitted input bounds make these calculations finite.

Descriptors set work_units to the maximum of their formula over admitted bounds,
callback_calls/callback_depth to zero and value_depth to their fixed carrier
layout. Before an indivisible region, debit its full charge; its checkpoint gap
is that charge, then poll again at completion. Digest/HMAC loops debit the actual
incremental block charge with at most 64 KiB between checkpoints. Ordinary
conversion loops retain Design 61's existing checks/charges. The implementation
matrix measures actual peak scratch/foreign bytes and records the descriptor's
finite envelope; a backend exceeding the specified memory ceiling fails admission
instead of receiving an unrecorded larger budget.

There is no generic constant-time Rava execution promise. Tag/password comparisons
use backend constant-time verification for equal public lengths. Key primitives
use admitted constant-time backend paths on qualified targets. Allocation, input
length, public format rejection, grant lookup and runtime scheduling remain
observable. The operation profile never labels arbitrary String/Bytes equality
safe for secret comparison.

## 7. Backends, compatibility and activation

| Mechanism | Candidate exact source | Adapter requirement |
| --- | --- | --- |
| SHA-256, HMAC-SHA256, OS entropy | Existing `ring = 0.17.14` | `digest`, `hmac::verify`, `rand::SystemRandom`; no alternate RNG or raw backend errors. |
| Extended-nonce AEAD | `chacha20poly1305 = 0.11.0` | Default features disabled, zeroize enabled; XChaCha20Poly1305 in-place only, full rounds, explicit nonce; no reduced-round features. |
| Ed25519 | `ed25519-dalek = 3.0.0` | Default features disabled; fast, signature and zeroize enabled. Seed construction, ordinary signing, `is_weak` and `verify_strict`; no batch, hazmat, legacy-compatibility or serde/PEM public escape. |
| Password derivation | `argon2 = 0.6.0` | Default features disabled, zeroize enabled; exact parameters and `hash_password_into_with_memory` with owned wiped workspace; no library RNG, parallel feature or PHC parser. |
| Deterministic stream | `chacha20 = 0.10.2`, also pinned in the above AEAD closure | IETF 20-round variant, explicit seed/nonce/counter; default features disabled, cipher and zeroize enabled for checked StreamCipherSeek. |
| Host buffer cleanup | Existing `zeroize = 1.9.0` | Complete capacity, no post-secret growth; explicit workspace coverage. |

These are the selected sources.
Implementation resolves and records the full locked feature graph once;
disagreement with the required APIs, memory ceiling or
wipe boundary requires a reviewed design correction before shipping. It cannot
silently choose another backend/profile. Required engines are reference and
native; initial targets are the already qualified macOS arm64 and Linux arm64.
Unsupported targets fail availability before entry. This contract makes no FIPS,
post-quantum, HSM or universal microarchitectural side-channel claim.

The project maintains these sources: it monitors upstream security
advisories/releases and RustSec for ring, RustCrypto and transitive inputs,
triages credible issues immediately, and renews each backend record within 90
days and before every release. A lapsed record suspends release inclusion. Update candidates run all
vectors, malformed acceptance-language tests, wipe/lifetime/effect checks and
both-engine/target qualification against the old profile. A primitive behavior
change needs a new profile or explicit compatibility decision. If maintenance
ends, suspend new admission, qualify a compatible maintained backend or retire
creation operations with a separately decided data-read/migration policy.

Design 65 retains SHA-256 content identities and verified immutable bytes. Signature
verification takes an explicitly selected VerificationKey plus exact context/
message bytes; valid cryptography alone never sets publisher/native admission.
the registry design owns serialized signed-registry records, threshold/expiry/revocation policy,
key distribution and trust-root ceremonies. Build secrets are excluded from
ordinary persisted inputs/cache keys, including guessable secret hashes; an
authorized future secret-bearing build action needs an explicit ephemeral
uncacheable contract. Existing TLS/provider transport uses its own reviewed
credential contract and is not migrated by adding these modules.
