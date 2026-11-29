# Limit anonymous requests

A public endpoint often wants two kinds of visitors: anonymous ones with a tight limit and signed-in ones without. Let's build that.

First the description. An operation accepts both kinds of request when its `security` contains an empty alternative, such as `[{}, {bearer: []}]`. Every operation of the tutorial catalog needs its key, so this example is another API, for deals. Anyone can browse them:

```yaml
{{#include ../../../tests/fixtures/v32/security.yaml:deals}}
```

The limit is an `operation_layer`. It runs after the server verified the credentials, so it can tell the two kinds apart:

```rust
{{#include ../../../tests/e2e/tests/v32_security.rs:optional-rate-limit}}
```

How does the layer know who is signed in?

- When the token passed, `api::Passed` is in the extensions of the request. Its type parameter is `api::server::SchemeValue<Server>`: the generated enum of what the `verify_` methods of your `Api` return. `Server` is your type that implements `Api`.
- A token that your `Api` refuses gets `401`. So an invalid token never falls back to the anonymous limit.

The counter keeps the example short. A real limiter counts per client address (`honig::peer`) and per time window.
