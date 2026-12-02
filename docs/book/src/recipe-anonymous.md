# Limit anonymous requests

An operation often wants two kinds of visitors: anonymous ones with a tight limit and signed-in ones without. Let's build that.

First the description. An operation accepts both kinds of request when its `security` contains an empty alternative, such as `[{}, {session: []}]`. Every operation of the internal API needs its token. The [public API](authentication.md#two-credentials-at-once) of the shop is more welcoming: anyone can browse its deals.

```yaml
{{#include ../../../examples/shop/public.yaml:deals}}
```

The limit is an `operation_layer`. It runs after the server verified the credentials, so it can tell the two kinds apart:

```rust
{{#include ../../../tests/e2e/tests/public/main.rs:optional-rate-limit}}
```

How does the layer know who is signed in?

- When the session passed, `api::Passed` is in the extensions of the request. Its type parameter is `api::server::SchemeValue<Shop>`: the generated enum of what the `verify_` methods of your `Api` return. `Shop` is your type that implements `Api`.
- A session that your `Api` refuses gets `401`. So an invalid session never falls back to the anonymous limit.

The handler sees the same difference in its `security` argument. Here a shopper who signed in gets a better deal:

```rust
{{#include ../../../examples/shop/src/public.rs:deals}}
```

The counter of the layer keeps the example short. A real limiter counts per client address (`honig::peer`) and per time window.
