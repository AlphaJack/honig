# Create an account

A shopper sends an email and a password. The password must never come back out, and the description already guarantees that.

This recipe uses the [storefront](authentication.md#two-credentials-at-once) of the honey shop:

```yaml
{{#include ../../../tests/fixtures/v32/storefront.yaml:sign-up}}
```

The `password` is `writeOnly` and the `id` is `readOnly`:

```yaml
{{#include ../../../tests/fixtures/v32/storefront.yaml:account}}
```

So Honig generates two types: `AccountRequest` with the email and the password, and `Account` with the ID and the email. A response can't leak the password, because `Account` has no field for it. [Types](types.md#request-and-response-types) explains the split.

## The handler

```rust
{{#include ../../../tests/e2e/tests/v32_storefront/main.rs:stored-account}}
```

```rust
{{#include ../../../tests/e2e/tests/v32_storefront/main.rs:sign-up}}
```

An invalid email or a password outside 12 to 128 characters never gets here: the server answers `400`.

Next: [sign in with a session cookie](recipe-login.md).
