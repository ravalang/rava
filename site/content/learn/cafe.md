# A café API in Rava

The café example serves an HTML home page, a menu and a health endpoint. Its fourth
route accepts JSON and returns the same checked document. It uses a native HTTP
server with a fixed pool of six isolated request workers.

## Start the server

From the repository root, run `rava lock --manifest examples/cafe-server/rava.toml`,
then `rava run --manifest examples/cafe-server/rava.toml --grants examples/cafe-server/launch.toml`.
Open `http://127.0.0.1:8081/` in your browser.

<!-- example: examples/cafe-server/rava.toml -->

The route table names each endpoint with a variant case. The handler matches that
case and returns a checked response. GET `/api/menu` returns sample drink prices in
AOA. GET `/api/health` returns the ready status. POST `/api/echo` accepts UTF-8 JSON;
malformed JSON receives status 400. The router handles unknown paths (404),
unsupported methods (405), HEAD and OPTIONS.

The launch file grants only a loopback listener. It sets six workers, 32 connections,
32 queued requests and explicit request/response budgets. It grants no database,
file or provider access. Ctrl-C stops new requests and drains active requests.

## Fetch the menu

Start the companion with `rava lock --manifest examples/cafe-client/rava.toml`, then
`rava run --manifest examples/cafe-client/rava.toml --grants examples/cafe-client/launch.toml`.

<!-- example: examples/cafe-client/rava.toml -->

This program has a separate client grant: GET only, HTTP on loopback only, and only
the café origin. The example reports transport and decoding problems as typed
outcomes. It displays the response through the command's returned value.

The menu is fixed example data. Orders, payments and customer storage would require
their own application design and grants. See the [HTTP guide](/docs/latest/guides/http/)
for HTTPS, redirect policy, cookies, compression, proxies and server lifecycle.
