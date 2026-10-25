# Rava café

The server serves a small menu, an HTML home page, health status and a JSON echo
endpoint. Six isolated request workers share the immutable route table. The
launch policy binds only to loopback and grants no file, database or provider access.

```sh
rava lock --manifest examples/cafe-server/rava.toml
rava run --manifest examples/cafe-server/rava.toml --grants examples/cafe-server/launch.toml
```

Open `http://127.0.0.1:8081/`. The companion `examples/cafe-client` fetches the
menu using a separate, GET-only loopback grant. Prices are sample data. This
example has no persistent orders, payments or customer information.

```sh
curl http://127.0.0.1:8081/api/menu
curl -H 'Content-Type: application/json' -d '{"drink":"Cortado"}' http://127.0.0.1:8081/api/echo
```

Malformed JSON receives 400, unknown paths receive 404 and unsupported methods
receive 405. HEAD and OPTIONS follow the server's automatic route behavior.
Ctrl-C stops admission and drains active requests under the launch policy.
