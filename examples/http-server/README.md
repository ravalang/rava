# HTTP API example

`rava lock --manifest examples/http-server/rava.toml` selects the installed standard library. Run `rava run --manifest examples/http-server/rava.toml --grants examples/http-server/launch.toml` from the repository root. Open http://127.0.0.1:8080/ or request `/echo/coffee`.

The listener permits loopback peers and uses six isolated workers. Stop with Ctrl-C to receive the serving report. The companion `examples/http-exchange` client and [HTTP guide](../../docs/guides/HTTP.md) cover client options, deployment scope and limits.
