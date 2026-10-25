# Provider authority and HTTPS transport

M06-03c adds local provider initialization and the host transport used by the speech, text and mail adapters. Native AOT and reference execution share the same grant and initialization implementation. The three initialization calls are executable. M06-03d adds [transcription and summarization](../guides/INTELLIGENCE-SERVICES.md); mail payload operations are implemented in [M06-03e](../guides/MAIL.md).

## Configure a provider

A program receives a named ProviderGrant from its launch arguments, then configures the appropriate provider:

```rava
domain Providers

def main(using grant of ProviderGrant)
    ret Outcome of SpeechProvider because InitializationIssue =
  return call configure speech(using: grant)
```

`examples/providers/rava.toml` contains the complete package and grant declaration. From the repository:

```sh
./target/debug/rava check --manifest examples/providers/rava.toml
./target/debug/rava reference --manifest examples/providers/rava.toml --grant using=speech
./target/debug/rava run --manifest examples/providers/rava.toml --grant using=speech
```

With its named environment variable absent, this example returns `imperfect(InitializationIssue.MissingCredential)`. A syntactically valid local fixture credential yields `perfect(SpeechProvider)`. Initialization checks local configuration and credential availability; authentication is established by a subsequent service response. The example's `.invalid` origin is a placeholder, and initialization performs no network request.

`configure speech(using: ProviderGrant)`, `configure text(using: ProviderGrant)` and `configure mail(using: ProviderGrant)` return the corresponding provider inside an Outcome with InitializationIssue. They retain an empty effect set. The later service operations require Network effect and their typed provider.

The six initialization situations distinguish absent adapters, absent credentials, incompatible pinned versions, invalid configuration, denied/revoked authority and unsupported service features. An unknown implementation returns AdapterUnavailable; a known implementation with an unavailable exact version returns IncompatibleVersion. Requesting speech initialization from a text configuration returns UnsupportedFeature. Empty credentials count as missing; malformed credentials produce InvalidConfiguration.

## Manifest identity and authority

A provider grant declares recognized unique operations, unique normalized HTTPS origins, the credential environment reference, maximum_bytes and timeout_nanoseconds. Each grant binds at most one adapter configuration. The first declared origin is the primary destination; order remains significant. Current adapters are `openai-speech`, `openai-text` and `resend-mail`, version 1.0.0/schema 1, with initialization-ready availability.

The compiler and launch parser share the pure provider-request validator. Compilation reads declarative references only. Actual credentials are resolved once when a selected named grant is installed. Reusing that grant preserves its credential snapshot. A memory host uses an empty resolver; embedding hosts can install a CredentialResolver for their secret store. Unknown or unavailable adapter versions resolve no credential.

ProviderGrant and the three provider types have private constructors and storage. A configured provider keeps its original launch grant reachable across local scopes and tail transfers. The host checks host identity, generation, service kind and revocation. Revocation clears stored credentials and cancels active requests. Reinstalling a revoked named grant creates a new identity; old handles stay revoked.

## Host transport

Rust operation adapters call `Host::dispatch_provider` with a typed provider token, owned body, Content-Type, optional mail idempotency key and Cancellation token. The selected adapter fixes method and route: POST `/v1/audio/transcriptions`, `/v1/responses` or `/emails`. The request carries its provider's primary origin and authorization. Additional arbitrary URLs or authorization headers are outside this interface.

Each request makes one attempt. Redirects produce Redirected, and compressed responses produce UnsupportedEncoding. Verified TLS checks the certificate chain and server name. Automatic proxies, cookies, redirects, retries and decompression are disabled. The implementation uses pinned Reqwest 0.12.28, Rustls and HTTP/1.1.

The host resolves the destination once, checks every returned address, and pins that result into the HTTP client's connection resolver. An unexpected additional lookup is rejected. Public-unicast addresses follow the explicit address profile; private, loopback, link-local, mapped-private, multicast and reserved addresses need separate host authority. The local TLS test policy grants only its fixture address and certificate root. A source manifest cannot add private-address or certificate trust.

The default SystemResolver permits four underlying lookups. Its permit survives cancellation until the OS lookup finishes, bounding lingering resolution work. Embedding hosts can select a different positive bound or install their own Resolver. Dropping a cancelled request releases its HTTP work; an OS lookup already in progress may finish separately with its bounded resolver state.

The executor starts lazily on the first request and runs owned Rust data on a host I/O thread. Rava managed values stay on their execution thread. Concurrent request admission has a separate host limit, and a full executor returns Busy before transmission. M06-04 builds task scheduling above this interface.

## Deadlines, partial responses and commitment

One monotonic deadline covers admission, DNS, connection, transmission and response reading. Cancellation and revocation are checked before submission and while the request runs. Pre-submission failures retain NotSubmitted. Interruption after dispatch retains Unknown, together with bounded received status, headers and body bytes when present. A complete HTTP response provides the raw observation; M06-03d validates speech/text responses and constructs acknowledgements and service outcomes; M06-03e applies the same boundary to mail.

The transport distinguishes request/response/header limits, denied or revoked authority, connection unavailability, invalid responses, redirects, unsupported encoding, deadline expiry and cancellation. HTTP statuses such as 401, 429 and 503 remain available to the operation adapter. Selected response headers retain Content-Type, Content-Length, Retry-After and provider request identifiers. Retry scheduling remains an application decision.

## Budgets and storage

maximum_bytes bounds the outgoing entity and incoming entity separately. Declared Content-Length is checked before reading a response body; streamed chunks are checked before extending retained storage. Response capacity grows geometrically up to the permitted entity size. Partial results retain at most the same allowance.

TransportPolicy defaults are 32 active requests, 64 resolved addresses, 65,536 credential bytes and 32,768 retained header bytes. Request-header checks include authorization, origin, route, Content-Type, optional idempotency key and 512 bytes of framing allowance. These are embedding-host settings. Additional roots and private-address exceptions are explicit policy values.

Header checks run after HTTP parsing and before retaining the selected headers. The pinned Hyper HTTP/1 parser has its own 100-header and 417,792-byte read-buffer bounds. TLS, kernel socket buffers and temporary HTTP header copies have their library/OS allocation behavior. The grant's response-body allowance governs retained entity bytes. Routine Debug output shows safe status, names and byte counts; stored secrets use zeroizing memory and authorization headers are marked sensitive.

## Verification

Focused tests exercise the three configuration calls through native and reference execution, relocated binaries, missing or malformed synthetic credentials, version and kind errors, scope retention, allocation rollback and opaque storage. Local TLS tests cover exact routes and credentials, DNS pinning, private-address policy, certificates and hostnames, status preservation, redirects, compression, header/body limits, truncation, cancellation, revocation and deadlines. Each fixture server shuts down and joins its worker threads.

This host boundary is separate from the service payload adapters. Test inputs and credentials are synthetic.
