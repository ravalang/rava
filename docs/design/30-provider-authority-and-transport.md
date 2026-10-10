# Design 30 — Provider authority and HTTPS execution

**Status:** Implemented in Rava 0.0.2. Design 29 and `LIBRARY.md` sections 9–10 govern it; Designs 31–33 build the payload operations on it.

## Purpose and boundaries

Service configuration needs executable capability handles, and the next speech/text/mail adapters need a shared request lifecycle. The compiler validates declarative configuration. The host resolves selected credential references at launch, creates opaque grants, and enforces their authority during transport. Native and reference execution use the same Rust implementation. This design activates local configure speech/text/mail; payload normalization and service calls from Rava source are Designs 31–33.

## Grants, absence and initialization

Add ProviderGrant to the existing launch kinds. Request carries optional structured ProviderRequest data; non-provider requests have none. ProviderRequest is a pure shared service structure containing the selected adapter binding, allowed operations, normalized HTTPS origins in declared order, credential reference, maximum_bytes and timeout_nanoseconds. The first origin is the explicit primary endpoint; later origins remain reserved authority. Redirects are returned as transport failures for this profile. Only transcribe, summarize and send are recognized operations. Sets must be nonempty and unique after normalization. Provider configuration and operation matching use the existing exact registry/schema rules.

Host credential resolution is injected through a CredentialResolver. The real launch implementation reads only the selected credential_env. Memory hosts use an empty resolver, and tests supply synthetic secrets. Resolution happens once per newly installed named grant, after all launch mappings are parsed. Grant reuse retains the existing secret snapshot. Missing/empty credentials are represented inside the grant and produce MissingCredential at configuration. Invalid credential encoding/size produces InvalidConfiguration. Unknown adapters resolve no credential. Compilation and source checking retain their pure declarative path.

The three configure operations keep their established signatures and return InitializationIssue. Order: grant lifetime/kind; binding presence; adapter implementation; exact version; service-kind compatibility; configuration; credential presence/encoding. Absent or unknown implementations give AdapterUnavailable, a known implementation with a missing exact version gives IncompatibleVersion, a mismatched service operation gives UnsupportedFeature, and a revoked/foreign grant gives Denied. Successful configuration is local and produces a typed provider token linked to its original grant. A token preserves the exact configuration, primary origin and bounds. Source code cannot construct or inspect grant/provider storage. Runtime storage identity is checked at the native ABI boundary.

Existing descriptors move from schema-only to initialization-ready; Designs 31–33 make the operations executable. Three pure runtime operations are assigned codes 101 configure speech, 102 configure text, 103 configure mail. ProviderGrant privately wraps a launch index; typed providers privately reference that original ProviderGrant and a host token.

## Ownership and lifecycle

The host owns credential storage and grant lifetime. Secret Debug output is redacted and stored bytes use zeroizing storage. Requests hold only the temporary header copy needed by HTTP; headers are marked sensitive and transport errors contain fixed codes. Body bytes, credential values and arbitrary peer headers stay outside routine diagnostic formatting.

Revoking a grant cancels its active requests and clears its stored secret. Runtime collection of a provider value removes its token metadata; it preserves the original grant graph edge while the value is live. Host-owned handles use shared immutable state, so concurrent tasks can use them without transferring managed Rava values to I/O threads. Repeated configuration shares the grant rather than creating another credential store.

## Transport contract

rava-host contains a provider module and a transport module. rava-services retains pure configuration and result structures. Reqwest 0.12.28 uses Rustls with built-in WebPKI roots, HTTP/1.1, strict certificates/hostnames, explicit timeouts, no automatic retry, redirect, proxy, cookie or decompression behavior. The enabled features and full Cargo closure are recorded. Ordinary builds run offline with the pinned toolchain.

A host-owned Tokio executor receives owned request data. Its synchronous submission boundary waits for the completion; host locks are released before I/O. A bounded admission counter controls live work. Initialization stays independent of executor creation; the executor is started lazily for the first transport operation. Executor shutdown cancels pending work and releases the thread/runtime. Task scheduling is separate.

Only compiled adapter routes can be dispatched: speech POST /v1/audio/transcriptions, text POST /v1/responses, mail POST /emails. WireRequest supplies body, a checked Content-Type and an optional mail idempotency key. It supplies neither an arbitrary URL nor authorization headers. Each request uses the provider's primary origin and fixed route. The application host may explicitly trust private destination addresses and additional certificate roots through a Rust policy; source manifests alone cannot enlarge that deployment policy. Public-network destinations are checked before connection. IPv4-mapped IPv6 is normalized before filtering, and loopback, private, link-local, multicast and reserved ranges are denied by default.

Resolve the selected name once within the total deadline, validate every returned address, and pin the resulting addresses into the per-request client. An unexpected later DNS query is rejected. IP literals receive the same destination checks. This ties checked addresses to the actual connection while preserving TLS server-name verification. The default host policy uses system DNS; deterministic tests inject a resolver. Host policy bounds resolution results, request concurrency and response header bytes.

maximum_bytes bounds request entity bytes and response entity bytes separately. Content-Length is checked before reading; streamed chunks are checked before growth. Response-header limits are checked before retaining a selected header set. HTTP parser buffers additionally retain the dependency's documented structural limits. Automatic decompression is disabled; compressed Content-Encoding produces UnsupportedEncoding. Empty successful responses are preserved for operation-specific validation.

One monotonic deadline covers admission, resolution, connection, request and response. Cancellation is idempotent and checked before submission and while I/O runs. A cancelled or expired pre-submission operation has NotSubmitted. Once dispatch begins, interruption has Unknown unless a complete provider acknowledgement is later established by the operation adapter. Connection establishment failures can establish NotSubmitted. HTTP status alone is retained as an observation and does not create Acknowledged. The operation adapters map validated receipts to the existing CommitState and service issue families.

TransportResult preserves bounded status, selected headers, body and request observation. Failure kinds distinguish denial/revocation, request/header/response limits, busy admission, unavailable connection, invalid response, redirect, unsupported encoding, cancellation and deadline. Partial response bytes are bounded and available to the typed adapter; Debug formatting gives only safe codes and byte counts. Request bodies are transmitted once. RetryAdvice and retry scheduling remain at the operation/application layer.

## Scope and consequences

The design touches rava-services request/configuration types, host grant selection/lifetime and HTTPS modules, core capability shapes/operations, runtime provider storage, launch entry validation and catalog availability. Existing file/state/clock/application-URL behavior remains unchanged.

Mail body/address validation, speech multipart encoding, text prompts and provider response normalization belong to Designs 31–33. Transport tests use explicit local TLS authority and synthetic credentials and perform no live provider operation or mail delivery.

## Tests

Tests cover pure provider-manifest validation and canonical origins; absent credentials and adapters; incompatible versions and service kinds; secret redaction; grant reuse/revocation/foreign-host tokens; source opacity and ABI forgery; native/reference configuration and relocation. A local TLS server covers authentication placement, wrong certificates/hostnames, disallowed addresses, DNS pinning, redirects, content encodings, response/header limits, truncated bodies, delayed headers/chunks, cancellation before/during requests, request-count assertions and admission limits. Every server fixture is shut down by the test.

Primary API reference: https://docs.rs/reqwest/0.12.28/reqwest/struct.ClientBuilder.html . Local pinned crate sources govern resolver, retry, TLS and executor calls.

## Integration refinements

System DNS holds a bounded query permit until its underlying blocking lookup returns, including after the request deadline cancels its waiter. The default resolver permits four queries; embedding hosts can install SystemResolver with their chosen positive bound or a different checked resolver. Pending lookups retain only resolver/input state. Native request concurrency and DNS concurrency are separate counters.

Request-header accounting includes the authorization value, host, route, content type, optional idempotency key and a fixed allowance for HTTP framing. Response buffers grow geometrically within the granted entity bound. Reinstalling a named provider after revocation creates a fresh state and resolves its credential once; previous handles retain revoked identity. Unexpected executor termination reports uncertain commitment.
