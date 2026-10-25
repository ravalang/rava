# HTTP clients and API servers

Rava.HttpServer serves concurrent HTTP/1.1 and HTTPS HTTP/2 requests. Rava.HttpClient sends requests under explicit origin, address, method and resource grants. Both execution engines use the same transport and policy checks.

## Run an API server

The complete example lives in `examples/http-server`. Its manifest admits Rava.HttpServer and Rava.HttpClient. Start it with:

```sh
rava run --manifest examples/http-server/rava.toml --grants examples/http-server/launch.toml
curl http://127.0.0.1:8080/echo/coffee
```

Its typed route names make application dispatch exhaustive:

```rava
domain Application
import Rava.HttpClient as Client
import Rava.HttpServer as Server

public type Endpoint is either
  Home
  or Echo

def answer(
    request request of Server.Request,
    with routes of Server.RouteTable of (Endpoint)
)
    ret Server.Response =
  return when call Server.route(of: request, in: routes)
    is imperfect with _ then
      yield call Server.text response(content: "Invalid request", status: 400)
    is perfect with selected then
      yield when selected
        is Server.Routed.Respond with response then
          yield response
        is Server.Routed.Matched with matched then
          yield when matched.name
            is Endpoint.Home then
              yield call Server.text response(content: "Hello from Rava", status: 200)
            is Endpoint.Echo then
              yield call Server.text response(content: request.path, status: 200)

def main(on listener of Server.HttpListener)
    ret Outcome of Server.ServeReport because Server.ServerIssue
    requires [Network] =
  let routes be when call Server.routes(
    from: [
      Server.Route { method: Client.Method.Get, path: "/", name: Endpoint.Home },
      Server.Route { method: Client.Method.Get, path: "/echo/{name}", name: Endpoint.Echo }
    ]
  )
    is imperfect with issue then
      return imperfect with issue
    is perfect with routes then
      yield routes
  return call Server.serve(on: listener, with: routes, handling: function answer)
```

`serve` accepts a handler and immutable context. Each request runs in an isolated runtime, with the configured number of workers. A handler may perform effects supported by its supplied grants; the enclosing call must declare those effects as well as Network. Task-local cells, streams and reply handles cannot cross into handlers. To share changing application data, pass an admitted database or other suitable service grant. The listener owns concurrency, so serving does not require a Task grant.

Routes match complete encoded path segments. Parameters decode once; an encoded slash remains inside its segment. Explicit routes take precedence over automatic HEAD and OPTIONS responses. Missing paths return 404; unsupported methods return 405 with Allow. Duplicate or equally specific ambiguous routes are refused when building the table. A trailing slash remains significant.

Use `text response`, `bytes response`, `json response`, `html response`, `empty response` and `response headers` to build replies. The host checks status, headers, framing and body rules before sending. `header values` and `query values` preserve duplicate values in order. `text body` validates UTF-8; `json body` distinguishes text decoding from JSON errors. `request id`, `request remaining` and `request stopped` expose the request context without providing reply authority.

## Listener scope and limits

The example launch permits only 127.0.0.1:8080 and loopback peers. A public deployment explicitly selects its listening addresses and allowed peer classes or CIDRs. TLS reads the certificate and private key from host configuration; their bytes remain outside Rava values:

```toml
schema = 2
profile = "local-v1"
[bindings]
on = "api"
[grants.api]
kind = "http-server"
listen = ["127.0.0.1:8443"]
peers = ["loopback"]
tls = { certificate = "tls/server.pem", key = "tls/server-key.pem" }
workers = 6
maximum_connections = 128
maximum_pending_requests = 128
maximum_request_bytes = 1048576
maximum_response_bytes = 16777216
maximum_in_flight_bytes = 67108864
request_timeout_seconds = 30
drain_seconds = 5
```

Every limit is positive and configurable. Defaults are 256 connections, 256 queued requests, 1 MiB per request, 16 MiB per response, 64 KiB and 256 fields per header set, 64 MiB of aggregate transport storage, and 128 HTTP/2 streams per connection. Header, body, whole-request and idle deadlines default to 10, 30, 30 and 60 seconds. The worker default follows available processors. `maximum_requests` optionally stops after a fixed count. `limit listener`, `narrow listener to addresses` and `narrow listener to peers` derive smaller scopes with shared accounting; they cannot enlarge the parent grant.

A full queue returns 503. Oversized request bodies return 413; oversized headers return 431. Invalid framing is refused before dispatch. TLS negotiates HTTP/2 or HTTP/1.1; cleartext uses HTTP/1.1. Responses may use gzip when requested and eligible; ranges, no-transform, bodyless statuses and a response's `compress = false` preserve their required behavior.

SIGINT, SIGTERM, `stop serving`, revocation and the request-count limit stop admission and drain existing work. `ServeReport` records counts and the stop reason. A second interruption can terminate an owned native process. Rava execution and host waits observe cancellation; a foreign operation that cannot cooperate requires process isolation for hard termination.

For sequential or custom dispatch, `accept request` returns Arrived, Idle or Stopped. An arrival contains request data and a single-use Reply. `respond` consumes that authority; `discard reply` settles it without an application response. Dropping an unanswered reply settles 503 where the connection is still available. A listener has one dispatcher at a time; competing dispatch receives Busy.

## Client exchanges

`send request` performs one request. `open response` exposes a bounded streaming body. `send exchange` explicitly composes redirects and cookie state around the same transport. Its ExchangeOptions specify following redirects, hop and aggregate byte limits, HTTPS downgrade permission, cross-origin application headers, a cookie jar, optional browser context and decompression. `exchange options(follow:, cookies:)` supplies defaults: ten hops, 16 MiB, no downgrade, no cross-origin application headers and decompression enabled.

An Exchange retains the final response, original wire encoding/length metadata, redirect hops, the resulting cookie jar, ignored/evicted cookie counts and commitment. An imperfect result retains completed progress in ExchangeFailure. HTTP status 404 is a response, not a transport failure. Commitment Unknown means the peer may have received the request; application retries require an explicit decision.

Redirects support 301, 302, 303, 307 and 308. POST changes to GET for 301/302; 303 changes methods other than HEAD to GET. 307/308 preserve the bounded replayable body. Each destination repeats all grant and fresh DNS checks. Caller Authorization and Cookie headers are removed across origins; other application headers cross only when explicitly named. Bound host credentials are selected afresh for each allowed destination. Downgrade requires both the exchange option and the grant's scheme permission.

Connections reuse a pool only for the same effective grant, origin, freshly checked address set, proxy and TLS trust. Revocation closes affected connections. Automatic transport retries and cross-origin HTTP/2 coalescing are disabled. Gzip and deflate decode incrementally under independent encoded and decoded bounds. Set `decompress = false` for wire bytes and no automatic Accept-Encoding. Unsupported or truncated encodings return explicit failures.

## Cookie jars and proxies

`cookie jar(limits:)` constructs an immutable CookieJar; `default cookie limits()` supplies 300 entries, 50 per domain, 4 KiB per cookie and 1 MiB total. Domain/path, host-only, Secure, HttpOnly, expiry, Max-Age and cookie prefixes are checked against a bundled public suffix list. Limits include retained metadata and bounded deletion records. Oldest-access entries are evicted first, with stable tie breaking.

Each exchange returns its own jar. `merge cookie jars` resolves entries deterministically using update times and stable ties, retaining the smaller input limits. Bounded deletion records prevent stale values from returning while those records remain retained; after eviction, merging a much older snapshot can restore its old entry. Applications needing durable concurrent session ownership should serialize jar updates in their own state store. `cookie jar bytes` and `read cookie jar` support explicit persistence through a separate file grant. Treat serialized jars as credentials and restrict their storage.

SameSite metadata is retained. Supply CookieContext with the initiating site and navigation flag for browser-style matching; a native application without that context uses ordinary application HTTP semantics. HttpOnly records the cookie's protocol property; Rava has no browser-script access boundary.

A grant may configure an explicit HTTP proxy URL, allowed proxy address classes/CIDRs and a host-held credential. Proxy and destination scopes are independent. Rava resolves and checks both, then requests CONNECT to the admitted destination IP and port; TLS checks the original hostname. Proxy credentials stay in the handshake. Ambient proxy variables are ignored. A proxy that refuses CONNECT to a destination returns ProxyRefused. The proxy operator controls the actual onward connection, so select a trusted intermediary. SOCKS, PAC discovery and automatic proxy failover are separate future options.

## Current boundaries

Server request and response bodies are buffered within explicit bounds. The manual API supports custom dispatch; streaming server responses, SSE, WebSockets, mutual TLS and raw TCP need their own contracts. Applications can use a reverse proxy for deployment concerns such as certificate renewal and routing across processes. The API and launch policy remain explicit in either deployment.

The companion `examples/http-exchange` program calls the running local server and returns its status while preserving typed setup and exchange failures. Run it in another terminal with `rava run --manifest examples/http-exchange/rava.toml --grants examples/http-exchange/launch.toml`. Both examples need a lock for the selected installed standard library; create it with `rava lock --manifest` and the example's manifest path before the first run.
