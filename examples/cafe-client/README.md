# Café client

Start the [café server](../cafe-server/README.md), then run:

```sh
rava lock --manifest examples/cafe-client/rava.toml
rava run --manifest examples/cafe-client/rava.toml --grants examples/cafe-client/launch.toml
```

The program fetches `/api/menu`, decodes the response as UTF-8 and returns its
content in an Outcome. Its grant allows GET requests only to the loopback café
server. URL, cookie policy, exchange and decoding failures retain their typed
reasons. This client performs no order or payment operation.
