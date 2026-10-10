# Design 64 — Security, entropy and secrets

**Status:** Implemented in Rava 0.0.2 as `Rava.Security` and `Rava.Random`
(Design 112), with the Secret effect of language 0.0.2. The
[contract](64-security-and-secrets/CONTRACT.md) fixes signatures,
representations, authority, limits and lifecycle; the
[test matrix](64-security-and-secrets/ACCEPTANCE.md) defines the implementation's
cases.

## Problem

Rava already protects provider credentials inside the host and ships SHA-256,
TLS and zeroizing storage as implementation mechanisms. Applications have no
general contract for generating secure bytes, holding a key, authenticating a
message, encrypting a value or storing a password verifier. Exposing a native
cryptography library directly would leave key lifetime, nonce selection, evidence,
authority and native/reference behavior to each caller.

The governing contracts are Designs 54, 55 and 61: explicit host authority;
protected evidence; reviewed native inputs; and the paired host-resource protocol.
Designs 56 and 62 own bundled module/type identity. Design 30 continues to govern
existing provider credentials. No provider token
becomes a general-purpose secret-export handle.

## Decisions

1. **Ship purpose-oriented operations in `Rava.Security`, with reproducible
   generation in `Rava.Random`.** Digesting, message authentication, signatures,
   authenticated encryption, password verification and secure entropy each have
   a fixed first profile. Callers use labelled operations such as
   `seal bytes(content: ..., context: ..., using: ..., entropy: ...)`; they do
   not choose a block-cipher mode, padding or nonce. Algorithms and encoded
   formats have immutable profile identities.

2. **Keep deterministic values, entropy and secret authority distinct.** Public
   digesting and signature verification are pure. Secure bytes require an
   `EntropyGrant` and the existing `Random` effect. Host-held secret/key operations
   require a `SecretGrant` origin and the `Secret` effect. This extends R053 in
   language 0.0.2, which contains the existing eight effects plus Environment and
   Secret.
   Existing eight-effect
   callback APIs retain their bounds; Design 63's new callback contracts name
   `Secret` explicitly. A seeded `Generator` can never satisfy an entropy grant.

3. **Use task-local affine secrets and keys.** `Secret`, `EncryptionKey`,
   `AuthenticationKey` and `SigningKey` are opaque resources with distinct nominal
   identities. Grants may be captured by a child task; these resources cannot.
   Each child opens its own handle. Operations borrow the handle for their call;
   an explicit purpose-specific `destroy` consumes it, including after failure.
   Host cancellation/fault cleanup releases storage after work settles. Importing
   ordinary Bytes copies their contents and cannot erase earlier copies.

4. **Select a bounded initial algorithm set.** SHA-256 for digests, HMAC-SHA256
   for authentication, strict Ed25519 verification/signing, XChaCha20-Poly1305 for
   authenticated encryption and Argon2id for password records. The latter uses
   64 MiB, three passes, four lanes, a fresh 16-byte salt and a 32-byte result.
   Password input is exact bytes; text callers explicitly encode UTF-8. Encryption
   uses an internally generated 24-byte nonce. All operations require explicit
   context bytes where protocol separation matters. The annex fixes the framing
   and interoperable representations. XChaCha's construction is documented by an
   expired IETF draft and deployed implementations; this profile does not claim
   a finalized RFC or FIPS validation.

5. **Reuse maintained native implementations under admission.** Candidate pins
   are existing `ring 0.17.14` and `zeroize 1.9.0`, plus RustCrypto
   `chacha20poly1305 0.11.0`, `ed25519-dalek 3.0.0`, `argon2 0.6.0` and
   `chacha20 0.10.2` for deterministic generation. Their exact input
   closure, features, target and engines are recorded in the standard library's
   backend records before shipping. Advisory response and renewal are explicit
   release duties. Both qualified Unix targets and both execution engines use
   the same admitted bridge and vectors.

6. **Make failure useful without exposing payloads.** A malformed envelope is
   a format failure; a well-formed message with an incorrect signature/tag is a
   negative verification result. Decryption returns one authentication failure
   for wrong key, nonce, context or ciphertext. It releases no unauthenticated
   plaintext. Password mismatch is `perfect false`, while unsupported record
   profile and resource refusal are typed failures. Diagnostic evidence records
   operation/profile/reason; secret references, key bytes, passwords, messages
   and raw backend errors remain protected.

7. **Keep trust policy above cryptographic success.** A valid signature proves
   the relation between particular bytes and a supplied key. Native admission
   (Design 61) and publisher authority are separate; Design 65 verifies immutable
   local inputs; a registry design supplies authenticated registry records,
   trust-root distribution and rotation. SHA-256 package identities remain unchanged. None of these
   mechanisms supplies an application grant through import or publication.

## Shape and lifecycle

```text
digest bytes(from: Bytes) -> Outcome<Digest, SecurityIssue>                 []
secure bytes(count: Nat, using: EntropyGrant) -> Outcome<Bytes, EntropyIssue> [Random]
open encryption key(named: String, using: SecretGrant)
  -> Outcome<EncryptionKey, SecretIssue>                                  [Secret]
seal bytes(content: Bytes, context: Bytes, using: EncryptionKey,
           entropy: EntropyGrant) -> Outcome<SealedBytes, SecurityIssue>   [Secret, Random]
open bytes(from: SealedBytes, context: Bytes, using: EncryptionKey)
  -> Outcome<Bytes, SecurityIssue>                                        [Secret]
destroy encryption key(value: EncryptionKey) -> Unit                     [Secret]
```

The full operation table fixes every label and result. Input evaluation follows
written Rava order. Grant admission precedes secret lookup or work. Acquisition
publishes a handle only after success. Revocation prevents new use, cancels active
work and clears retained host copies after settlement. Rotation installs a new
host snapshot/generation; old handles remain revoked. Export requires its own
explicit `SecretExportGrant`; export returns ordinary Bytes with their ordinary
sharing and disclosure behavior.

One call handles at most 16 MiB of ordinary message data. Secure-byte requests
are at most 1 MiB. Native scratch, live handles, entropy use and password work
have explicit host ceilings and preserve the existing per-runtime heap budget.
The password profile needs an explicitly larger runtime allowance than today's
64 MiB default; 128 MiB is the documented starting setting, with other live values
still counted. Insufficient capacity fails before computation. Host-owned
key/secret buffers are wiped on release;
the contract states the remaining limits around backend temporaries, register
copies, swap, core dumps and abrupt process death.

## Deliberately outside this cut

TLS and existing service credential contracts stay with their current owners.
Key exchange, certificates, arbitrary algorithm selection, streaming encryption,
hardware-backed key providers, platform keychains and external secret stores
need their protocol/driver contracts; the map assigns those integrations to
packages. Password-to-encryption-key derivation, generic constant-time source
arithmetic and post-quantum algorithms require separately named profiles.
The current design defines local secret snapshot rotation and cryptographic
verification inputs; registry transport and trust-root ceremonies belong to a
registry design.

## Consequences

| Area | Change |
| --- | --- |
| Specification/catalog/compiler/core | Explicit `Secret` profile revision; registered grants and affine resource kinds; exact operations and effect bounds; original source locations. |
| Bundled modules and metadata | `Rava.Security` and `Rava.Random`, profile names, costs, immutable encodings, explanation schemas and public examples. |
| Host/runtime/reference/native | Secret snapshot resolver, entropy boundary, quotas, wiping/settlement, checked resource dispatch and native adapter admission. |
| Launch/manifest/tooling | Explicit requests and mappings, credential/environment exclusion, protected diagnostics and host test injection. |
| Package/build/release | Locked native closure and license notices, target/vector results, advisory maintenance and admission renewal. |

Tests include independent known-answer vectors, malformed and adversarial
inputs, quota reservation and rollback, entropy failure with no fallback,
revocation at every boundary, dropped/duplicated/cross-task resource rejection,
explicit cleanup on imperfect paths, protected evidence in all consumers,
version/target mismatch and both-engine parity.
