# Rava documentation service

This native Rava application discovers, validates and serves the static export
from ../frontend. Node.js builds the existing frontend. The running server,
route discovery and validation are Rava. No generated application source or
route placeholders are used.

## Build and run

Use a compiler with the eight-million-step analysis allowance in the current
source. Released rc-6 still has the earlier allowance. Select that compiler and
its compatible standard library and runtime archive explicitly when developing:

```sh
export RAVA_COMPILER=/absolute/path/to/rava
export RAVA_STANDARD_LIBRARY=/absolute/path/to/share/rava/stdlib
export RAVA_RUNTIME_LIB=/absolute/path/to/bin/librava_runtime.a

# Run from the repository root, after building site/frontend.
mkdir /absolute/path/to/new-preview
cp -R site/frontend/out /absolute/path/to/new-preview/export
cp site/service/launch.toml /absolute/path/to/new-preview/launch.toml
"$RAVA_COMPILER" lock --manifest site/service/rava.toml
"$RAVA_COMPILER" build --manifest site/service/rava.toml -o /absolute/path/to/new-preview/rava-site
"$RAVA_COMPILER" launch /absolute/path/to/new-preview/rava-site --grants /absolute/path/to/new-preview/launch.toml
```

The policy listens on loopback port 65409. Its file root is relative to the
policy file. Change the policy's address for another local port.

At startup, Inventory.discover lists the export recursively through its file
grant, validates regular files, reads their bytes and records SHA-256 digests.
Links, unsupported names/kinds, missing required pages, conflicting routes and
files larger than 16 MiB stop startup with an issue naming the operation and path.
The documentation version comes from the export's existing docs.txt redirect;
it must identify one local version with a matching overview page.

The server keeps a fixed route table. Handlers receive narrowed read-only
authority and refuse changed bytes with HTTP 503. Deploy each frontend update
to a new immutable export and restart the same executable against it. Adding
pages or assets does not require regenerating or recompiling Rava source.

Files have literal URL paths, extensionless HTML routes, trailing-slash and
documentation redirects, MIME types, cache/security headers, custom 404 pages,
GET/HEAD, and automatic OPTIONS/405 responses. Responses are buffered; the
16 MiB file limit matches the launch policy. Startup cost grows with export bytes
and route count; HttpServer's existing route conflict validation compares pairs.
The current frontend's CSP permits its inline scripts and styles.

## Focused verification

checks.toml contains pure Rava checks and a discovery inspection entry. Refresh
the lock for the manifest selected; manifests in this directory share rava.lock.
Explicit entries avoid rc-6's test-runner language-version issue:

```sh
"$RAVA_COMPILER" lock --manifest site/service/checks.toml
for name in 'documentation redirect' 'invalid documentation redirects' 'media classification' 'literal file urls' 'duplicate route refused'; do
  "$RAVA_COMPILER" reference --manifest site/service/checks.toml --entry "Checks.$name"
done
"$RAVA_COMPILER" reference --manifest site/service/checks.toml --entry Checks.inspect --read from=/absolute/path/to/new-preview/export
```

Each pure entry returns true; successful discovery returns perfect("ready").

verify.toml builds the Rava HTTP verifier at entry Verify.main. It accepts one
origin argument and two grants: using is an HTTP client allowed to reach that
origin; from reads a previously recorded inventory.json baseline. It checks
every recorded route's bytes, MIME/cache headers and redirects, plus HEAD,
OPTIONS, method refusal and missing routes. Its successful result is the number
of verified routes. The baseline is independent test data; the server never
reads it. Retain passed results for unchanged inputs.

The previous frontend and ../server remain available. Appearance, content,
search, themes and shared Tree-sitter grammar retain the copied frontend's
behavior. Public hosting, release routing, telemetry and streaming remain
separate delivery steps.
