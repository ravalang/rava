# Design 159: HTTP clients and API servers

The design builds on the client (130), launch policies and grants (132, 135), grant lineage
(136), tasks (35), bounded I/O (63), backend admission (112), and the complete capability map.
The implementation uses the Rust host on both native and reference engines. A JavaScript
runtime is not part of the server or its deployment.

## 1. The ordinary server API

`Rava.HttpServer`, conventionally imported as `Server`, supplies the serving operation,
routes, requests, responses and low-level listener operations. The ordinary entry point is:

```
serve(on: HttpListener, with: C, handling: Function(request: Request, with: C) -> Response)
  -> Outcome of ServeReport because ServerIssue
```

The notation above describes the contract; the published library signature follows Rava's
function-type syntax. The handler is an ordinary named Rava function, passed with `function`.
The context contains immutable application data and the explicitly supplied grants. The
program's handler matches a typed route name and calls its own functions. Authentication,
authorization, logging and error mapping compose as ordinary functions around that handler.
A separate middleware framework is unnecessary for this delivery.

`serve` requires `Network` plus the handler's concrete effect set. Its compiler operation
specializes the dispatcher to the supplied function type and propagates that set through
checking, lowering and core verification. This supplies the effect information already present
on a function; it introduces no public general-purpose effect-variable syntax. Taking a
specialized serving function as a value retains its concrete effects. Caller declarations and
grants still have to cover every operation. Database handlers declare the effects of the
actual database API, including `FileRead`, `FileWrite` and `State` where needed; there is no
invented `Database` effect.

The listener grant authorizes the bounded server workers. `Task` is required only when the
handler itself calls task operations. The serving operation conveys no general task authority.

## 2. Routing and request data

A program declares its own route variant and constructs `Route<RouteName>` values with a method,
a path template and a name. The checked `routes(from:)` constructor builds a reusable route
table. `route(of: request, in: table)` gives a matched name and parameters, or a ready response
for 404 or 405. A variant match is exhaustively checked by the language.

Supported methods are GET, HEAD, POST, PUT, PATCH, DELETE and OPTIONS. Templates contain literal
segments and whole-segment `{name}` parameters. Duplicate method/path shapes and duplicate
parameter names are `InvalidRoutes`. Literal segments take precedence over parameters; ties
between equally specific shapes are refused at construction. A method mismatch returns 405
with `Allow`. An explicit HEAD route wins; otherwise GET handles HEAD and the transport omits
the body. Automatic OPTIONS lists allowed methods unless the application provides its own route.
Trailing slashes remain distinct. A route table never authorizes filesystem access.

A `Request` contains the method, encoded path, decoded query pairs, received headers, Bytes
body, peer address/class, request identifier and cancellation/deadline context. Repeated query
keys and headers remain ordered values. Routing splits the encoded path before decoding each
segment once; an encoded slash stays inside its parameter rather than creating a new segment.
Malformed percent escapes and invalid UTF-8 in decoded components return 400. `+` is literal
in paths and a space in form-style queries. Dot segments, repeated slashes and case are not
silently normalized. Helpers distinguish missing fields from present empty values.

`header values`, `query values`, `text body` and `json body` avoid discarding duplicates or
malformed input. The singular helpers return the first value and document that choice.
Applications decide how duplicate security-sensitive fields such as authorization are handled;
transport-owned framing fields have stricter rules before a handler runs.

## 3. Responses

The response value contains status, validated header values and Bytes. Small helpers construct
text, JSON, HTML, arbitrary bytes and empty responses, with their content types. Header helpers
use the existing checked `Rava.Http` names and values. Repeated `Set-Cookie` fields remain
separate. The host owns framing, connection and upgrade fields.

The sending boundary validates the complete response before sending its head: a final status
must be 200–599; informational and upgrade responses need a future streaming contract. An
invalid status/header combination, an oversized response, or a forbidden body produces a
local response failure. `respond` returns its reason; `serve` sends a sanitized 500 and counts
the failure. No partial application response precedes this check. HEAD, 204 and 304 body rules
are enforced by the transport. Common response helpers remain simple pure value construction.

## 4. Concurrent handlers and lifecycle

The host owns bounded connection I/O and admission. `serve` dispatches each admitted request to
a fresh child runtime on a fixed worker pool. Immutable context is transferred through the
existing checked snapshot path. Each request has separate managed values, ticks, allocation
accounting and task-local resources. Grants retain their authority, revocation lineage and
shared cumulative limits. An affine resource already open in the parent cannot be copied into
all workers; pass its grant and open an independent resource in the handler. Shared application
state belongs in an explicitly granted database or other existing shared service.

Each request gets a deadline covering queue time, body transfer and handler execution. Runtime
polls and host waits observe it. Runtime faults affect that response, producing a sanitized 500;
deadline/cancellation produces 503 if response headers have not been committed. Logs and the
serve report contain structured categories and request IDs, without bodies, credentials or
private backtraces by default. A slow handler does not hold the accept loop or another worker.

This isolation is within one process. A defect in trusted native code can affect the process;
a blocking native adapter that ignores cancellation cannot be forcibly unwound safely. Such
adapters must satisfy the cancellation contract for this serving profile. Deployments needing
hard termination use process isolation and a supervisor; they retain the same HTTP API. Worker
count, memory limits and deployment limits remain explicit rather than promises of unlimited
parallelism.

## 5. Listener authority and limits

A launch policy installs an `http-server` grant with literal IPv4/IPv6 listen addresses, allowed
peer address classes/CIDRs, TLS configuration and limits. Hostnames are unnecessary for binding;
DNS names remain certificate identities. All configured listeners bind atomically before serving;
a failed bind closes the newly opened set. Port zero is supported, and `server addresses(of:)`
returns all actual addresses. `--listen LABEL=ADDRESS` grants one plain loopback listener with
default limits. Non-loopback binding uses an explicit launch policy.

```
[grants.shop]
kind = "http-server"
listen = ["127.0.0.1:8080"]
peers = ["loopback"]
workers = 8
maximum_connections = 256
maximum_pending_requests = 256
maximum_request_bytes = 1048576
maximum_response_bytes = 16777216
maximum_header_bytes = 65536
maximum_in_flight_bytes = 67108864
header_timeout_seconds = 10
body_timeout_seconds = 30
request_timeout_seconds = 30
idle_timeout_seconds = 60
drain_seconds = 10
compress = true
```

These values are defaults except `workers`, which defaults to available processor parallelism.
All bounds are positive, checked against representable platform sizes, and configurable. The
host checks global in-flight accounting as well as per-message limits, including HTTP/2 streams.
A full queue gives 503 without admitting a handler. Oversized headers/bodies give 431/413;
malformed framing gives 400 and closes the affected HTTP/1 connection. Read deadlines bound
slow peers. Accepting a socket conveys no authority to contact its advertised headers or URLs.

Header count defaults to 256 and concurrent HTTP/2 streams per connection to 128, with the
same configurable positive-bound rule. The global pending/worker/byte bounds also apply, so
opening more connections cannot multiply application capacity past the grant.

Optional `tls = { certificate = "tls/server.pem", key = "tls/server-key.pem" }` selects HTTPS.
Paths are resolved relative to the launch policy, read by the host at launch and bounded; private
key bytes never enter Rava values or diagnostics. The grant remains valid only while its
lineage is live. Revocation stops new admissions and cancels its active requests. Narrowing can
reduce addresses, peers and limits while sharing parent totals; it cannot change the TLS identity
or increase authority. `rava plan` shows the effective scope, limits and TLS configuration.

## 6. Transport, compression and shutdown

The server supports HTTP/1.1 keep-alive and HTTP/2 over TLS through ALPN. Cleartext uses HTTP/1.1.
The admitted HTTP implementation enforces framing and HTTP/2 state; Rava adds policy and budget
checks around it. Conflicting Content-Length/Transfer-Encoding, invalid duplicate framing,
obsolete folding and malformed pseudo-headers are refused. H2 stream, header-table, header-list
and connection budgets are bounded before application admission. The server does not accept
CONNECT tunnels or upgrades in this delivery.

Gzip is negotiated from `Accept-Encoding`, including quality values and explicit refusals, for
compressible responses of at least 1 KiB. Existing content encoding, bodyless responses,
`Cache-Control: no-transform`, range responses and an explicit response opt-out suppress it.
The host manages `Vary`, content length and validators consistently. `compress = false` disables
it for a listener. A response-level opt-out supports secret-bearing responses for which shared
compression would be inappropriate. Compression work and output obey the response and aggregate
budgets. Inbound compressed request bodies remain explicit application data; this server does
not silently inflate an upload.

SIGINT, SIGTERM, `stop serving(on:)`, revocation or `maximum_requests` stops new admissions.
Keep-alive connections stop accepting further requests and HTTP/2 sends GOAWAY. Existing requests
may finish within `drain_seconds`, then cancel. Pending requests receive 503 where the transport
still allows a response. The server returns `ServeReport` with accepted/served counts, status
classes, handler faults, cancellations and longest duration. Reported durations use a monotonic
clock. A failure before binding is `AddressInUse`, `AddressNotGranted`, invalid TLS or another
specific `ServerIssue`. Structured outcomes preserve the stop reason.

The fallback API is `accept request(on:, wait:)`, `respond(to:, with:)`, `server addresses(of:)`
and `stop serving(on:)`. The first accept, serve or address query activates the complete listener
set; each requires `Network`. Accept returns `Arrived`, `Idle` or `Stopped`; examples cover all three.
The request's reply authority is affine, task-local and single-use. An unanswered dropped request
gets 503. A manual loop gives explicit sequential control; ordinary applications use `serve`.

## 7. Client redirects and cookies

Existing `send request` remains one attempt without automatic redirects or cookies. Explicit
helpers add them, and an options form composes both in one exchange. Redirect results retain
status and destination for each hop and the final response. Hops, aggregate bytes and a single
call deadline are bounded. The operation never retries a potentially committed application
request implicitly.

Redirect handling covers 301, 302, 303, 307 and 308. POST becomes GET for 301/302; 303 becomes GET
except HEAD remains HEAD. 307/308 preserve the method and replayable bounded body. Body-specific
headers are removed when the body is removed. A missing or invalid Location, a loop or exhausted
hop bound has a specific reason and retained progress. Each hop repeats scheme, origin, port,
method, path, actions, protected-destination and address checks, including resolution. Bound
credentials are selected afresh. Caller authorization/cookie headers are dropped across origins;
forwarding other application headers across origins requires an explicit list. HTTPS downgrade
is refused by default and requires both an explicit option and grant permission.

A `CookieJar` is an immutable, bounded value, supplied and returned explicitly. Domain/path,
host-only, Secure, HttpOnly, expiry and Max-Age semantics follow RFC 6265; a pinned public-suffix
list prevents a domain cookie from covering an unrelated registrable domain. Invalid cookies are
ignored with diagnostic counts. Defaults are 300 cookies in a jar, 50 per domain, 4 KiB per
cookie and 1 MiB total. These positive bounds can be configured when constructing the jar.
Eviction is oldest last-access first, then oldest creation, with a stable domain/path/name tie.
Concurrent calls
produce separate jars; merging is explicit and deterministic.

HttpOnly records protocol semantics; this native client has no browser script boundary.
SameSite metadata is retained, and a caller may provide site/navigation context when it needs
browser-style filtering. Without browser context this is an application HTTP client, so it does
not claim browser CSRF protection. Cookie persistence is an explicit file operation under a
separate grant. Time needed for protocol expiry is host-internal to the Network operation;
it does not expose a general Clock capability.

## 8. Client compression, pooling and proxies

The client advertises gzip/deflate when enabled and decodes incrementally. Decoded response bytes
count against buffered/streamed and cumulative download bounds; encoded input and decoder scratch
also have bounds, preventing unbounded work on an empty-output compressed stream. Invalid/truncated
encoding is an explicit response failure. Headers report the decoded representation consistently,
with original encoding/length available in exchange metadata. `decompress = false` returns the
wire content and suppresses automatic Accept-Encoding. Existing streaming readers retain bounded
buffers, cancellation and shared download accounting.

Connections pool by grant lineage and effective policy, origin, verified peer address, proxy,
and TLS trust. They never cross origins through H2 coalescing. Each request rechecks its current
authority and credentials; revocation closes affected pooled state. Fresh DNS results must pass
all address checks before a connection is selected. Idle lifetime, connection count and queued
requests are bounded. HTTP/2 is negotiated through ALPN; HTTP/1.1 remains the fallback. Pooling
never expands the allowed origins, actions or addresses.

An explicit proxy entry names an HTTP proxy URL, its allowed address classes/CIDRs and optional
host-held proxy credential. Ambient proxy environment variables are ignored. Proxy scope is
separate from destination scope so allowing a private corporate proxy does not authorize private
targets. Both proxy and target are resolved, checked and pinned. HTTPS uses CONNECT to the approved
target IP and port while TLS verifies the original target hostname; a proxy cannot perform a
second unchecked target lookup. Plain HTTP uses the same pinned target tunnel. Proxy credentials
appear only in the proxy handshake; origin credentials appear only inside the target request.

This requires a connector that controls the tunnel destination. Enabling a library's generic
proxy switch is insufficient if it delegates target resolution. The granted proxy is a trusted
network intermediary: Rava fixes the requested tunnel destination, while the proxy operator
controls its actual onward connection. HTTP proxies that only permit
CONNECT to selected ports can reject other targets; the resulting proxy refusal is explicit.
TLS interception requires an explicitly selected trust root. SOCKS, PAC discovery and proxy
failover remain separate future transport options.

## 9. Implementation and acceptance

The shared host owns transport and policy. Core carrier/operation contracts, compiler dispatch,
native code generation, reference execution, resource ownership, grant derivation, `plan`, bridge
identity, SDK closure and notices all evolve together. The standard library supplies pure route
and response helpers plus documented effectful entry points. New dependency features are pinned,
admitted and audited; existing locked TLS/HTTP/compression code is reused where its contract fits.

Implementation order within this delivery:

1. Server grant, bounded transport, TLS/H1/H2, low-level operations and pure routing/response values.
2. Effect-specialized serving dispatcher and isolated concurrent handlers on both engines.
3. Client pooling/compression, explicit redirect and cookie composition, and pinned proxy transport.
4. Shutdown, narrowing/revocation, adversarial limits and full native/reference integration.
5. A Rava café/API server and Rava client in the playground, guides, site examples and release evidence.

Affected tests run first through the existing incremental cache. The final gate reuses exact
successful evidence and runs affected binaries and product checks. Acceptance includes 100
simultaneous clients, a slow and a faulting handler beside successful requests, bound/deadline
failures, repeated/ambiguous routes, duplicate headers, smuggling inputs, H2 pressure/reset cases,
private-CA ALPN, gzip refusal/bombs, redirects leaving scope, cookie scope/expiry, pinned proxy
CONNECT, credential separation, counted connection reuse, revocation during I/O and shutdown
with in-flight work. Both engines execute real server/client programs. Published examples run
through the installed Rust-served site and toolchain.

## Limits and tradeoffs

Buffered server bodies simplify ownership and reliable error handling and have explicit size and
aggregate bounds. Large uploads can be chunked at the application protocol or handled through an
explicitly selected external reverse proxy until the streaming API is delivered. A fixed worker
pool makes capacity predictable; applications size it and their database concurrency together.
Typed route names give exhaustive dispatch with a small library surface, at the cost of one
application dispatch function. The specialized serving operation carries a small compiler/runtime
integration cost and keeps effect declarations precise.

Streaming server bodies, SSE, WebSockets, mTLS, certificate pinning, raw TCP/UDP, DNS/discovery and
specialized methods remain visible in the delivery backlog. They need their own lifetime, trust
or transport contracts and do not reduce this design's approved HTTP scope. A deployment may use
a reverse proxy for these front-end requirements under an explicit deployment configuration.

Protocol references: [HTTP semantics](https://www.rfc-editor.org/rfc/rfc9110.html),
[HTTP/1.1](https://www.rfc-editor.org/rfc/rfc9112.html),
[HTTP/2](https://www.rfc-editor.org/rfc/rfc9113.html), and
[cookie storage and matching](https://www.rfc-editor.org/rfc/rfc6265.html).

## Qualification capacity and artifact stability

The complete configured-library fixture now reaches 68,404,346 retained metadata bytes while
admitting the HTTP additions, above the former 64 MiB ceiling. Extend the single shared
package-metadata allowance to 128 MiB for this library release. The retained caller baseline,
pre-allocation charges, exact-boundary refusals and all distinct source, wire, execution and
HTTP limits remain unchanged. This permits larger admitted packages to retain more metadata;
it also gives the complete bundled library room for ordinary application declarations.
Design 116 continues to define the accounting model with this updated capacity.

Run the complete-program product stage after the other product checks. Its meeting fixture
asks Cargo to prepare its test executable and can refresh Cargo's public compiler path.
Serializing that stage keeps this preparation outside other checks' frozen-artifact intervals.
Other independent product checks keep their two-worker concurrency and existing cache keys.

The bridge validator still compares the complete expected descriptor for equality. Its
failure message reports the mismatch without printing both full descriptors for each deliberate
mutation; the failed mutation tests produced almost a gigabyte of duplicated output.

## Complete-library concept metadata

The expanded standard library needs more than 1 MiB for its combined concept facts and
retained source ownership. Concept verification has a distinct 2 MiB metadata allowance,
checked before indexes are built. Record schemas retain their separate 1 MiB allowance.
The complete configured-library fixture exercises admission and execution across every
bundled module; oversized concept names and lowering recipes still exercise refusal.
