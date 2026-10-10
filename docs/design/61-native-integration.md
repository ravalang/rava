# Design 61 — Trusted native integration

**Status:** Implemented in Rava 0.0.2 through Designs
[110](110-authorized-native-builds.md) and [111](111-native-adapter-admission.md),
which define the build commands and the first adapter profile. Since then native
builds need no authorization record: an admitted build uses only admissions the
host policy selects, whose digests must equal the code being built. An amendment
adds Core-owned paired finite Float64 conversion hooks exclusively for an admitted
database bridge, retaining the public SDK opaque-layout boundary.

## Problem and governing contracts

Rava already reuses native implementations for exact numbers, Unicode-related
mechanisms, HTTPS, audio and host resources. The compiler and runtime agree on
private value handles and operation tables. A package author currently has no
supported way to add another implementation while preserving those contracts.
Exposing raw runtime symbols would lose module identity, ownership, checked
representations and the grant boundary.

A public Rava contract sits above its implementation. Designs
[54](54-configuration-and-authority.md), [55](55-failure-and-evidence-contracts.md)
and [56](56-bundled-standard-library.md) govern host authority, evidence and
bundled bridges. Designs [59](59-shared-tooling-metadata.md) and
[60](60-explicit-codecs.md) govern tooling identity and explicit conversions.
R011, R053–R054, R058 and R065–R068 remain applicable.

## Decisions

1. **Support source adapters, paired with the selected toolchain.** An adapter is
   reviewed Rust source plus declared native inputs, built against an exact Rava
   SDK/toolchain identity. Generated Rust bindings implement declared, labelled
   Rava operations. Static composition produces one paired runtime and reference
   runner for the selected adapter set. Compiler/runtime symbols and Rust layouts
   remain private to that build. The SDK has a versioned source contract; v1 makes
   no cross-release binary ABI promise. General C calls from Rava, dynamic plugins
   and embedding retain separate designs.

2. **Admit exact implementations, never names.** A reviewed descriptor binds
   source-owned bridge names to checked operation signatures and their package
   instance. [Design 62](62-package-identity-and-resolution.md) owns package,
   release and resolved instance identity. Native artifact/build identity adds
   toolchain, target, native dependency closure and adapter contract. An explicit
   host trust policy selects acceptable admission authorities and exact records.
   A manifest, registry result, publisher name or checksum alone grants neither
   native admission nor runtime authority.

3. **Start external packages with immutable values and synchronous pure callbacks.**
   The `value-v1` profile supports monomorphic boundary signatures over transparent
   immutable values, with checked exact conversions and pure owner-thread callbacks.
   Public Rava wrappers may be generic while each native boundary remains concrete.
   This profile has empty effects, no grants, retained resources, native-created
   threads, ambient I/O or callbacks after return. Existing effectful runtime
   adapters keep their paired internal paths. The annex defines the shared host
   extension protocol for new effectful/resource domains; Designs 63 and 64 and a
   database design supply their specific public operations and lifecycle meanings
   before admission.

4. **Own copies and account for all live work.** The SDK receives bounded owned
   values, never runtime handles or borrowed managed pointers. Call-local native
   buffers are released before returning. A result is validated and published as
   one complete immutable value. Input, output, callback and foreign scratch
   budgets are explicit; nested calls retain the parent's reservations. The
   runtime's logical heap limit remains distinct from process RSS.

5. **Use an explicit callback transition.** The owner runtime pins callback roots,
   releases its mutable borrow, enters a bounded callback frame and invokes the
   checked closure. It validates the result, leaves that frame and resumes the
   adapter. Existing `STATE` borrowing cannot be held across this transition.
   Foreign-thread, retained and asynchronous callbacks are rejected by v1. An
   execution fault poisons the call and cannot become a recoverable Outcome.

6. **Keep failures in their owning domain.** Declared operation failures remain
   typed `Outcome` reasons. Malformed native results, panics, exhausted execution
   budgets and violated ownership are execution faults. Rust unwinds stop at the
   generated Rust boundary; foreign exceptions must be contained by their native
   shim. Arbitrary memory corruption, aborts and process faults remain outside
   in-process containment. Untrusted native execution needs an OS-isolation design.

7. **Qualify the same observable contract in both engines.** Every initial
   external adapter requires native and reference support on each admitted target.
   Both use the same checked bridge and native implementation. Domain-approved
   future single-engine profiles must explicitly revise availability; missing
   support cannot silently fall back to a different implementation. Target-provided
   libraries have declared ABI/version and loader requirements; redistributable
   payloads carry exact bytes, notices and provenance.

## Shape and integration

The [interface annex](61-native-integration/CONTRACT.md) fixes descriptor and
admission records, generated bindings, call states, conversion rules, callback
transition, domain-host extensions, budgets and build inputs. Its support matrix
separates the first independently admissible profile from domain extensions.
The fixture adapter in `fixtures/native/value-witness` shows labelled
operations, explicit typed failure and callback composition.

Import resolves ordinary Rava wrappers. Only a verified descriptor grants access
to its module-local bridge bindings. The compiler checks exact types, labels,
effects and visibility; core verifies an `AdapterCall` identity against the
admitted table. Native generation calls the exact adapter-set link guard before
entry initialization. The reference runner carries that same table and identity.
Changing an implementation changes build/admission identity while preserving the
public nominal type identity rules of Design 62.

Designs 65 and 110 implement the build action and distribution lifecycle. This
contract fixes its inputs and output identities: an explicitly selected offline
Rust/native toolchain, source and dependency closure, recipe, target prerequisites,
paired runtime/reference runner, static adapter payloads and conformance record.
Imports and ordinary source checks run no build scripts or native constructors.

### Explicit R066 clarification

R066 said that build scripts and foreign libraries run as separately authorized
host processes, while trusted in-process runtime implementations are also
admitted. The clarified sentence is:

> Build scripts and application-invoked foreign host programs run as separately
> authorized host processes with their own grants. Reviewed native implementation
> adapters may be statically incorporated into a paired Rava runtime under an
> explicit admission policy. They belong to the trusted implementation and must
> enforce the same public signatures, effects, capabilities and resource contracts.
> Importing a package does not authorize either form of execution.

This design clarifies the scope of R066; it does not expose unrestricted foreign
calls. R067 continues to govern every checked interoperation boundary.

## Ownership, absence, lifecycle and cost

Native maintainers submit descriptors and qualification evidence; an admission
names its maintainer and reviewer, and one identity may hold both roles; the
application host selects trusted admission authorities. The
project release authority governs bundled/official admission. Missing policy,
missing supported target/engine, stale required review or a mismatched input
blocks new composition. Existing programs use the launch trust snapshot bound to
their build; refreshed policy is explicit and cannot rewrite executable bytes.

Admissions move through proposed, admitted, suspended and retired. Input changes require a new admission; revocation and review keep their
history. A build
validates before execution, composes into private staging and publishes only after
identity and conformance checks. Failed builds retain prior artifacts.

Conversion traverses logical values and copied bytes; repeated sharing may require
repeated copies. Exact rational normalization/validation also incurs bounded
big-integer arithmetic and gcd work, whose algorithmic bound belongs in the
operation contract. Callback work is additional. The adapter
records bounded foreign time/scratch growth and cancellation checkpoints. Build
and qualification costs grow with adapter closure, supported target/engine pairs
and native dependencies; no process-spawning action is hidden in import.

## Consequences, tests and scope

| Owner | Change |
| --- | --- |
| Compiler/core | Trusted bridge resolution, checked adapter-call metadata, origin/visibility checks and original source sites. |
| SDK/runtime/reference/codegen | Generated typed bindings, budgets, call/callback state, paired adapter-set guard and identical dispatch. |
| Host/domain owners | Register reviewed extension contracts for grants/resources; preserve revocation, affinity, settlement and task isolation. |
| Package, build and registry tools | Carry immutable package and native closure; select explicit trust policy; run build actions; retain payloads/prerequisites and notices. |
| Docs/diagnostics/release | Expose Rava operations and current target support; use Design 55 evidence; retain signed/locally trusted admission observations separately. |
| Specification | Apply the explicit R066 clarification and version the new checked adapter profile. |

The [acceptance matrix](61-native-integration/ACCEPTANCE.md) covers identity spoofing,
private representations, malformed output, numeric boundaries, callback reentry,
resource extension refusals, cancellation, foreign faults, budget rollback,
reference/native equivalence and package composition.

Design 63 retains I/O/backpressure and asynchronous resource APIs; Design 64 owns
security algorithms and key protection; a database design owns database
semantics. Design 65 owns execution and packaging of builds; a registry design
owns registry transport. Dynamic plugins, public C FFI, embedding, native worker
isolation, freestanding support and stable binary ABI remain separately designed
facilities.
