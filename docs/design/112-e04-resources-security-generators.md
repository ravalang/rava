# Design 112 — Resources, security and deterministic generators

## Status

Implemented in Rava 0.0.2 as `Rava.Random`, `Rava.Environment`, `Rava.IO`, `Rava.Work` and
`Rava.Security`, qualified on macOS arm64. It implements
[Design 54](54-configuration-and-authority.md), [Design 63](63-io-and-concurrency.md) and
[Design 64](64-security-and-secrets.md) and changes none of them. It depends on
[Design 110](110-authorized-native-builds.md) and [Design 111](111-native-adapter-admission.md).
The work has three parts: WP06 (I/O, scoped workers and the coordinated resource profile), WP07
(security, secrets and secure entropy) and WP08 (pure deterministic generators).

## The problem

Designs 63 and 64 fix the operations, ownership rules, limits and failures, and Design 54 fixes
Environment. Three things were left for the time of implementation: the language version and
manifest selector of the new profile, the module that owns `EnvironmentGrant`, and the backend
pins with their evidence. Environment, Secret and the ten-effect worker callbacks also had to
become public together, in one language version.

## Decisions

1. **The new profile is language 0.0.2.** A project selects it with `language = "0.0.2"` in
   `[project]`. It is language 0.0.1 plus Design 63's `ecosystem-resources-v1`: the ten effects
   `[FileRead, FileWrite, Network, Clock, Random, Console, State, Task, Environment, Secret]` and the
   I/O, Work, Environment and Secret rules. The specification defines 0.0.2, with R053 extended to
   ten labels. Projects on 0.0.1 keep exactly eight effects and every earlier contract; the four
   earlier callback APIs keep their eight-effect bounds.

   Why: Design 54 requires an explicitly incremented language version for a new effect, and an
   effect changes which programs type-check. Drawback: the compiler, editor and tools support two
   language versions. Alternative: keep 0.0.1 and add a profile key; rejected, because 0.0.1 would
   then have two meanings and Design 54's rule would be broken.

2. **Modules.** `Rava.IO` and `Rava.Work` as Design 63 assigns; `Rava.Security` and `Rava.Random`
   as Design 64 assigns. A new `Rava.Environment` owns `EnvironmentGrant`, `EnvironmentIssue` and
   `environment value(named:using:)`, next to the existing `Rava.Arguments`. They stay separate
   because Arguments carries no authority and Environment does. `Process` stays out, as Designs 54
   and 63 require.

3. **What each part ships.**
   - **WP08:** `Rava.Random` with `seeded generator(from:)` and `generate bytes(count:using:)`,
     RFC 8439 ChaCha20 as Design 64 section 2 fixes it. It needs no new effect, so it is available
     in 0.0.1 and 0.0.2. Its tools label it non-secure.
   - **WP06:** the `rava.io/v1` and `rava.work/v1` host extensions through Design 111's registration
     hooks; `Wait` and `Deadline`; `Ports`, channel plans and `run workers`; `Rava.Environment` with
     its launch mapping. The launchers (`rava run`, `rava reference`, native executables) supply
     `IOWorkPolicy` with Design 63's release defaults (16 MiB queued per scope, 256 channels, 1 MiB
     per call, 256 I/O directions per task), `cleanup_grace` of 2 seconds and the runtime's process
     watchdog as the process guard. Public reader and writer acquisition belongs to the file,
     console and network domains, which build on WP06; until then readers and writers are tested
     through test-only adapters.
   - **WP07:** every `Rava.Security` operation in Design 64 section 2, the Security host extension
     (grants and affine keys) and the entropy, secret and secret-export launch requests of Design 64
     section 3.

4. **Order: WP08 first, then WP06 and WP07.** WP08 depends only on Design 111's admission records.
   WP06 and WP07 are built against internal interfaces; until the language version is activated,
   tests reach 0.0.2 through the compiler's internal profile parameter, and the CLI and manifest
   refuse it.

5. **Backends are bundled and admitted.** They enter the paired runtime through Rava's own locked
   Cargo build, as `ring` and `zeroize` already enter rava-host, with exactly the features Design 64
   section 7 lists. Each has a Design 61 admission record naming its exact version, features and
   evidence: the known-answer vectors on both engines, the locked feature graph and the license
   notices. The backends are `ring 0.17.14`, `zeroize 1.9.0`, `chacha20 0.10.2`,
   `chacha20poly1305 0.11.0`, `ed25519-dalek 3.0.0` and `argon2 0.6.0`.

6. **macOS arm64 first.** The qualification of all three parts runs on macOS arm64; Linux is
   remaining work.

7. **Security roles.** Design 64 requires a named security-library maintainer and backup, an
   independent reviewer and a release custodian before release inclusion. The project holds every
   role under its one identity, `ravalang`.

## The shape

```toml
[project]
name = "service"
language = "0.0.2"      # ten effects, Rava.IO, Rava.Work, Rava.Environment, Rava.Security
unicode = "16.0.0"
markdown = "commonmark-0.31.2-safe"
```

```text
stdlib/Rava/Random.rava        WP08   languages 0.0.1, 0.0.2
stdlib/Rava/IO.rava            WP06   language 0.0.2
stdlib/Rava/Work.rava          WP06   language 0.0.2
stdlib/Rava/Environment.rava   WP06   language 0.0.2
stdlib/Rava/Security.rava      WP07   language 0.0.2
```

## Implementation notes: WP08

Design 64 fixes the operations, the stream and the backend; these are the choices it leaves to
implementation:

- **Bundled carriers are one table.** `Rava.Arguments.Arguments` was the only bundled opaque
  carrier, and the compiler, core and runtime special-cased its kernel `KernelArguments` in about a
  dozen places: name resolution, row headers, identity, type forms, evidence, equality and role
  validation. WP08 replaces those cases with one table of carriers, each a domain, a public alias,
  a private builtin kernel name and a runtime role: `Rava.Arguments` `Arguments` →
  `KernelArguments`, role 37, and `Rava.Random` `Generator` → `KernelGenerator`, role 38. Every
  place that recognises a carrier reads the table, so WP06 and WP07 add rows, not cases.
- **Generator.** At run time a Generator is a record of role 38 with `seed: Bytes` (exactly 32
  bytes) and `position: Nat` (`0..=2^38`). It has no equality, ordering, hashing, codec or
  display: the compiler refuses them, and the runtime counts role 38 among the unequal types.
  Default diagnostic evidence shows neither field. It is ordinary immutable data, so tasks may
  transfer it.
- **Operations.** Codes 140 and 141, with bridges `_rava_random_seeded_generator` and
  `_rava_random_generate_bytes`:
  `seeded generator(from: Bytes) -> Outcome<Rava.Random.Generator, Rava.Random.RandomIssue>` and
  `generate bytes(count: Nat, using: Rava.Random.Generator) ->
  Outcome<Rava.Random.GeneratedBytes, Rava.Random.RandomIssue>`. `GeneratedBytes` is the public
  record `{value: Bytes, next: Generator}`; `RandomIssue` is `InvalidSeed`, `TooLarge` and
  `Exhausted`, in that order.
- **The stream.** RFC 8439 ChaCha20 (20 rounds) with the seed as key, twelve zero nonce bytes and
  block counter zero at position zero; byte `p` of the stream is byte `p mod 64` of block
  `p div 64`. A seed of any length but 32 is `InvalidSeed`. A count above 1,048,576 is `TooLarge`;
  otherwise `position + count > 2^38` is `Exhausted`; both are decided before any output. A zero
  count returns empty Bytes and the same Generator.
- **The stream's last block.** RFC 8439 defines block counter `2^32 - 1`, and Design 64's contract
  admits the final byte, but `chacha20` 0.10.2's checked stream wrapper counts only
  `u32::MAX - counter` remaining blocks, so it refuses that block. The runtime writes the last
  block through the same crate's core (`ChaChaCore::set_block_pos`, `write_keystream_block`) on a
  core it then discards; every other byte comes from the checked wrapper.
- **Cost.** Generation charges one work step per started 64-byte block, as argument admission
  charges its byte traversal, and allocates its result through the managed Bytes path, so heap
  limits apply before the keystream is written.
- **Backend admission record.** Bundled backends do not pass through a host trust root, so their
  Design 61 admission is a repository record, `stdlib/backends.json` (schema
  `rava.bundled-backends`, version 1): per crate, its exact version and Cargo.lock checksum,
  whether default features are on, the enabled features, the depending crate, the license and the
  evidence (the known-answer tests). A test compares the record with Cargo.lock and the depending
  crate's manifest, so a changed version, checksum or feature set fails until the record is
  renewed. `chacha20` enters `rava-runtime` as
  `{ version = "=0.10.2", default-features = false, features = ["cipher", "zeroize"] }`, as
  Design 64 section 7 lists, with its closure `cipher` 0.5.2, `inout` 0.2.2 and `crypto-common`
  0.2.2.
- **Comparison of carriers.** A carrier whose row has `equality: false` is not comparison-safe in
  the safety derivation that the compiler and the verifier share, and the compiler's comparison
  rules and plan projection read the same row. So `GeneratedBytes`, which holds a Generator, has
  no equality either.

## Implementation notes: WP06 and WP07

Designs 54, 63 and 64 fix the operations, limits, failures and wire formats; these are the
choices they leave to implementation. The work ran in eight increments: (1) the profile and the
two effects; (2) profile-filtered modules and Environment; (3) Wait, Deadline and the process
guard; (4) registry affinity, workers and channels; (5) readers and writers with test adapters;
(6) the pure Security values; (7) grants, secrets, keys, entropy and the keyed operations;
(8) an acceptance map from Designs 63 and 64's rows to tests.

### The profile

- **The profile is a value the whole toolchain carries.** `rava_core::LanguageProfile` names
  0.0.1 and 0.0.2. `EFFECT_NAMES` gains `Environment` (bit 8) and `Secret` (bit 9) at the end, so
  every 0.0.1 encoding is unchanged. A verified program records its profile, and the core accepts
  effect bits within `0xff` for 0.0.1 and `0x3ff` for 0.0.2. The identity type form and the
  metadata reader accept the ten names; the compiler and the core still check a program's profile.
- **Selecting the language.** A manifest's `[project] language` is `"0.0.2"` or `"0.0.1"`;
  `"0.1"`, the earlier spelling of 0.0.1, stays accepted so that historical records and retained
  fixtures stay byte-identical and runnable. Any other value is refused, listing 0.0.1 and 0.0.2.
  A package is checked under the language its manifest selects; a source compiled without a
  manifest is 0.0.1 unless its embedding selects another. `rava init` writes 0.0.2, locks record
  the semantic version, and the standard library's `@since` and `@profiles` name semantic
  versions (`rava-0.0.1`, `rava-0.0.2`). Local package content accepts what `LanguageProfile`
  admits.
- **Module profiles.** Existing modules already use `@profiles` for library conformance profiles
  such as `Rava.Codec/1`, so it cannot be the language gate. One table beside the carriers,
  `rava_core::standard::MODULE_PROFILES`, says which standard modules need 0.0.2 (`Rava.IO`,
  `Rava.Work`, `Rava.Environment` and `Rava.Security`), and the compiler reads it when it admits a
  standard module: a 0.0.1 import of `Rava.Environment` fails with `E_MODULE_PATH`,
  "`Rava.Environment` needs language 0.0.2."
- **Task callers.** The four existing task operations keep callbacks of the eight 0.0.1 effects.
  Their callers must hold all eight; a 0.0.2 caller may also hold Environment or Secret, so the
  core, compiler and runtime checks compare the eight bits rather than the whole mask.

### Carriers and resources

- **Carriers.** `Rava.Environment.EnvironmentGrant` (role 39) and `Rava.IO.Deadline` (role 40)
  join the carrier table, both without equality. The Security values `Digest` (41),
  `Authenticator` (42), `VerificationKey` (43), `Signature` (44), `SealedBytes` (45),
  `PasswordRecord` (46) and `Identifier` (47) are carriers holding one field, `bytes of Bytes`,
  with equality exactly as Design 64 section 1 lists (Authenticator and PasswordRecord have none).
  `EntropyGrant` (48), `SecretGrant` (49) and `SecretExportGrant` (50) hold the index of a launch
  grant, without equality, as `EnvironmentGrant` does.
- **Carriers are read from the table everywhere.** Type registration accepts every core role;
  source code can neither build nor project a carrier record; a carrier without equality is never
  compared and joins the structural-equality refusals of the core and the runtime; a carrier
  compares natively exactly when its row offers equality, and none is ordered; an opaque carrier
  renders as its alias (`Generator`, `EnvironmentGrant`); and the metadata reader recognises every
  carrier as builtin. Primitive carrier fields such as `_storage of Int` build as primitives.
- **Resources are closed types holding a handle.** `Rava.Work.Ports` is
  `public closed type Ports with any Item has handle of Int`: its representation belongs to the
  module, so programs can neither build nor read it, and as a closed type it has no equality.
  `Reader`, `Writer`, `Secret`, `EncryptionKey`, `AuthenticationKey` and `SigningKey` take the same
  form. Every use checks the handle against the host's resource table (host, kind, slot,
  generation, owner task), so a handle alone is never authority; a forged or consumed handle is an
  execution fault.
- **Affine resources come from the extension registry.** A type is affine when it is `Stream` or
  a registered task-local exclusive resource kind, matched by its standard nominal identity, never
  by spelling alone; containment is the existing transitive rule, so `Connection`, a record of a
  reader and a writer, is affine. The compiler's ownership and transfer rules and the core's
  verifier read the same registry rows. Ownership diagnostics name the registered kind (`Ports`)
  and keep "stream" for streams.
- **Three registered extensions.** `rava.io/v1` (Reader, Writer, Wait, Deadline, the
  EnvironmentGrant grant kind), `rava.work/v1` (Ports and run workers) and `rava.security/v1`
  (grants, secrets, keys). Their operations are available only to 0.0.2 programs. A bundled call
  borrows exactly the resource arguments its registered operation borrows; every other affine
  argument moves. So `rava.security` registers all twelve borrowing operations and the four
  destroys, and `rava.work` registers `send item`, `receive item` and `finish sending` as
  borrowing and `close ports` as consuming.
- **A function value consumes its affine parameters.** A call through a function value moves its
  arguments, so a named function used as a function value must consume each affine parameter
  rather than borrow it; the compiler refuses one that borrows (`E_INTERFACE`). The rule covers
  streams too, which could otherwise be dropped through a callback.
- **Generic bridge entries.** A bundled operation's descriptor may name type variables (one
  capital letter, as core resource descriptors do); the compiler gives each call fresh variables
  and the core binds them consistently. The bridge table declares a generic type once, with
  distinct single-letter parameters, and a reference instantiates it by position:
  `Rava.IO.IOStop<E>` describes the stop inside `ReadFailure<R>` and `WriteFailure<W>`. An
  instantiated generic type renders with its arguments, as `Rava.IO.IOStop of (String).Closed`.
  The standard validator checks every opaque Core value (Bytes, Duration, Clock) and Core record
  and variant shapes by their shape.

### Environment and launch

- **Environment grants.** `[grants.<name>] kind = "environment"` with `names` and
  `maximum_bytes`, as Design 54's contract states. The launcher captures the named values once,
  keeps invalid UTF-8 as a per-name state, and refuses overlap with any provider `credential_env`
  or secret slot variable before resolving anything; the host checks again when it installs the
  grant. `environment value` reads a host snapshot and opens no resource, so it is a standard
  bridge operation (code 142).
- **Launch selections.** `rava_host::launch_selections` returns `LaunchSelections`: the requests
  in parameter order and each environment request's names and allowance.
  `Host::install_selections` installs them in order: every other grant, then secret grants, then
  export grants. A request mapped twice shares the first snapshot. The native launch, both
  reference entry points and both test runners install selections.
- **Policy at launch.** A 0.0.2 executable declares its profile to the runtime
  (`rava_language_profile_v1`); 0.0.1 executables are emitted unchanged. Every 0.0.2 launch gets
  its host from `rava_runtime::launch_host`, which installs the release policy and so starts the
  watchdog; a watchdog that cannot start refuses the launch.

### Waits, the process guard and workers

- **Deadline.** Its two fields are the issuing host's clock domain, which task hosts share, and
  an instant in nanoseconds from the process's monotonic origin. `deadline after` checks the
  Clock grant, then the monotonic clock, then the range; a Duration beyond 64 bits is OutOfRange
  only after the first two checks. A launch refuses a revoked or foreign Clock grant before entry,
  so Denied appears only when a grant becomes invalid during execution.
- **The process guard.** One dedicated watchdog thread per process with a table of at most 16,384
  tickets. When a ticket's grace runs out, the watchdog writes one fixed line to standard error,
  only when `poll` reports it can take it at once, and calls `_exit(1)`, a documented OS boundary
  that runs no Rust teardown. A ticket dropped after its cleanup interval started stays armed,
  since only `settle` establishes settlement.
- **Workers.** `run workers` lowers to a core operation `Workers { function, arguments }`, whose
  function is a generated dispatcher that calls a plan's `work` closure with fresh Ports. The core
  verifies it by its own rule, as it verifies `Tasks`, and both engines run each admitted worker on
  its own thread and runtime, with a semaphore for `maximum` executing callbacks. A run's plans
  capture nothing task-local, a worker's result never holds its Ports, and a sent value is checked
  as a task capture. Plan validation, report construction and the 256-event ring follow Design 63
  section 5 exactly. The 256-channel limit is a plan limit, since Design 63's typed policy has no
  channel field.
- **Channels.** A scope's channels are host FIFOs behind one mutex and condition variable, charged
  by each message's transfer snapshot against the policy's queue allowance. Channel operations
  check cancellation, then an expired deadline, before readiness; Immediate reads readiness once.
  A wait re-examines cancellation every 20 ms, because `Cancellation` has no wake-up hook, and
  holds a guard ticket armed with the policy's cleanup grace. When the scope is cancelled, every
  worker still running gets a CancellationRequested event.

### Readers and writers

- **Types.** `Rava.IO` adds `Reader` and `Writer`, and `Connection`, `IOStop`, `ReadFailure`,
  `WriteProgress`, `WriteFailure`, `FlushFailure`, `CloseFailure` and `ConnectionClose` as
  ordinary generic records and variants, exactly as Design 63 section 1 writes them. `read bytes`,
  `write bytes` and `flush writer` borrow; `close reader`, `close writer` and `close connection`
  consume.
- **Drivers.** A reader or writer lives in the host's extension resource table (Design 111) under
  the grant that acquired it, with a driver that adds read, write and flush to the resource
  protocol. Adapter-owned values cross as host values that the runtime converts to the
  instantiated Rava types an adapter supports.
- **Order and progress.** Every use checks the token and the grant before buffer mutation, then the
  request bounds, then cancellation and deadline, then the driver. A read returns 1..maximum bytes,
  or absent at clean end; a write accepts the whole input or reports its accepted prefix and
  uncertain interval; flush returns the adapter's receipt; close consumes on both branches and
  never flushes (Design 63 section 2).
- **Test registration.** No public operation acquires a reader or writer yet. Three private test
  operations, `memory reader`, `memory pipe` and `revoke memory adapters`, resolve only in
  compilations that enable them through the compiler library's standard context, never through
  the CLI or a manifest. A launch installs the registration only for a program that contains them:
  the reference engine reads it from the program, and a native program declares it with
  `rava_test_registration_v1`. The memory drivers reach nothing outside the process.
  `install_test_io` refuses a host whose resource table already exists, so it can never replace a
  table holding secret grants.

### Security

- **The host does the cryptography.** `rava_host::security` holds the pure functions (digest,
  public-key and signature checks, envelope and record grammars) and the secret table. Secret and
  key bytes live only in exact-capacity zeroizing host buffers; they reach the managed heap only
  through an export or as the caller's own `protect bytes` input. The frames, the sealed envelope
  and the password record are byte-exact as Design 64 section 4 writes them.
- **Codes.** The 16 pure operations are 158–173; the 26 authority operations are 174–199 in
  Design 64's table order, `secure bytes` 174 through `destroy signing key` 199.
- **Backends.** `ring` for SHA-256, HMAC-SHA256 and system entropy; `ed25519-dalek 3.0.0`
  (features `fast` and `zeroize`; version 3 has no `signature` feature, its `signature` dependency
  is unconditional); `chacha20poly1305 0.11.0` and `argon2 0.6.0` (feature `zeroize` each), all
  with default features off, in `rava-host`, each with an admission record in
  `stdlib/backends.json`. The AEAD and Argon2 records cite the published known answers
  (draft-irtf-cfrg-xchacha-03 A.3.1; RFC 9106 section 5.3).
- **Manifest spelling.** The three requests of Design 64 section 3 are `[grants.<name>]` tables
  whose `kind` is `entropy`, `secret` or `secret-export`, with exactly the fields of the schema, all
  required. `slots` and `create` are arrays of tables (inline or `[[grants.<name>.slots]]`), and
  may be empty. Entry parameters take `Rava.Security.EntropyGrant`, `Rava.Security.SecretGrant`
  or `Rava.Security.SecretExportGrant`. A `secret-export` table's `from` names a `secret` table
  that the same launch selects; otherwise the launch fails before entry.

  ```toml
  [grants.entropy]
  kind = "entropy"
  maximum_bytes = 4096
  maximum_calls = 64

  [grants.keys]
  kind = "secret"
  slots = [{ name = "signing", purpose = "signing-key", credential_env = "APP_SIGNING_KEY", encoding = "base64", uses = ["sign", "verification-key"] }]
  create = [{ purpose = "secret", uses = ["password-record", "verify-password"] }]
  maximum_live_handles = 8
  maximum_live_bytes = 65536
  maximum_operations = 1000
  maximum_password_operations = 4
  maximum_in_flight = 4

  [grants.export]
  kind = "secret-export"
  from = "keys"
  purposes = ["secret"]
  maximum_bytes = 1024
  maximum_calls = 4
  ```
- **Host state.** `rava_host::security` keeps one shared table per launch, shared with task
  hosts: each grant's request, its spent counters and in-flight count, each slot's resolved state
  and snapshot, and the launch ceilings of Design 64 section 3. Security grants are host entries
  whose `maximum` is a placeholder of one; their budgets live in their requests. Secrets and keys
  are resources of the `rava.security` extension in the existing extension resource table.
  Revoking a secret grant wipes the payloads of its open resources at once, and of resources in
  use when their call ends; destroy stays admitted.
- **Entropy.** `Host::real` uses ring's `SystemRandom`; `Host::memory` has no provider, so entropy
  is `Unavailable`; a test host may call `install_fixture_entropy(seed)`, whose stream is SHA-256
  of `RAVA-FIXTURE-ENTROPY`, the seed and a 64-bit block counter. No manifest field, argument or
  environment variable selects it. Test hosts install slots from explicit values with
  `Host::install_selections_with`.
- **Operation order.** Each operation runs Design 64 section 5's order: handles in signature
  order, bounds, quota reservation, entropy, the primitive, then revocation and cancellation
  before publication. Every Secret-effect operation except destroy spends one operation of its
  origin, acquisitions included. A call's secret operation, its entropy bytes and a seal's count
  are reserved together under one lock, so a refusal spends none of them; an admitted call that is
  cancelled has spent its quota. Entropy draws and the indivisible backend calls (Ed25519, AEAD,
  Argon2) hold a process-guard ticket for their duration.
- **Password work.** Before any entropy or derivation, the runtime checks that its logical heap can
  hold the 64 MiB Argon2 workspace plus 64 KiB on top of what is live; otherwise it faults, as
  Design 64 requires. The host reserves the 65,536 one-KiB blocks itself with a fallible
  reservation (`hash_password_into_with_memory`, so `argon2` needs no `alloc` feature), reports a
  refused allocation as `Exhausted`, and wipes the blocks after use. The verifier comparison uses
  `subtle` 2.6.1's `ConstantTimeEq`, locked through ed25519-dalek's admitted closure; ring's own
  comparison is deprecated and makes no side-channel promise.

## Deliberately not in this design

- The `Process` effect and subprocesses, which need their own design.
- Public file, console and network readers and writers: their domains.
- Linux arm64.
- FIPS, HSM and post-quantum claims, password-to-key derivation: Design 64 excludes them.
- Registry signatures and trust roots.
- Database transactions.

## Consequences

| File | Change |
| --- | --- |
| `crates/rava-compiler` | Language 0.0.2, the ten-effect profile, `Rava.IO`/`Work`/`Environment`/`Security` checking, affine resource rules |
| `crates/rava-core` | Environment and Secret effects; the carrier and module profile tables; registered grant and resource kinds |
| `crates/rava-runtime`, `crates/rava-reference` | Workers, channels, waits, deadlines, watchdog; security and generator bridges |
| `crates/rava-host` | Environment snapshots; entropy and secret resolution; IOWorkPolicy; settlement |
| `crates/rava-cli` and launchers | New grant kinds; IOWorkPolicy values; language selection |
| `stdlib/Rava/*.rava`, `stdlib/modules.json`, `stdlib/backends.json` | The five modules above; the backend admission records |
| `Cargo.toml`, `Cargo.lock` | The backends |
| `docs/spec/v0.1/` | Language 0.0.2 |

## Tests

- A 0.0.1 project cannot use Environment, Secret or ten-effect callbacks, and the four earlier
  callback APIs refuse them in 0.0.2 too; a manifest language other than 0.0.1, `0.1` or 0.0.2 is
  refused (1).
- A same-spelled project declaration cannot stand in for any of the five modules' types (2).
- WP08: the RFC 8439 Appendix A.1 block vectors, checked first against an independent
  implementation of the block function; the 32-byte seed rule; counts 0, 1, 63, 64, 65, 1,048,576
  and 1,048,577; positions just before, at and after `2^38`, including the last two blocks; split
  calls equal one call; a reused Generator replays; no entropy, clock or environment access;
  available in 0.0.1 and 0.0.2 (3).
- WP06: earlier ceilings preserved; forged and cross-task handles rejected; backpressure;
  immediate, deadline and cancellation arbitration; watchdog and reaping; cleanup under
  revocation; Environment snapshot, absent and empty values, denied names, no enumeration;
  launchers supply IOWorkPolicy, and a launcher without it cannot install the extension (3).
- WP07: known-answer, misuse and forgery tests; disclosure, export and revocation; malformed
  encodings; work and memory refusal; advisory and license inventory; on both engines (3).
- Each backend's admission names its exact version, features and evidence, and a changed version
  cannot reuse it (5).
