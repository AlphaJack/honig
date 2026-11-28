# Limit anonymous requests

A public endpoint often limits anonymous requests and not the requests of a signed-in user.

An operation accepts both kinds of request when its `security` contains an empty alternative, such as `[{}, {bearer: []}]`. Anyone can browse the deals of this shop:

```yaml
{{#include ../../../tests/fixtures/v32/security.yaml:deals}}
```

The limit is an `operation_layer`. It runs after the server verified the credentials:

- When the token passed, `api::Passed` is in the extensions of the request.
- A token that the `Api` refuses gets `401`. So an invalid token never falls back to the anonymous limit.

```rust
{{#include ../../../tests/e2e/tests/v32_security.rs:optional-rate-limit}}
```
