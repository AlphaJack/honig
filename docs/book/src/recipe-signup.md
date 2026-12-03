# Create an account

Use this when your API lets people create an account with an email and a password.

A shopper sends an email and a password. The password must never come back out, and the description already guarantees that.

This recipe uses the [public API](authentication.md#two-credentials-at-once) of the honey shop:

```yaml
{{#include ../../../examples/shop/public.yaml:sign-up}}
```

The `password` is `writeOnly` and the `id` is `readOnly`:

```yaml
{{#include ../../../examples/shop/public.yaml:account}}
```

So Honig generates two types: `AccountRequest` with the email and the password, and `Account` with the ID and the email. A response can't leak the password, because `Account` has no field for it. [Types](types.md#tell-request-and-response-types-apart) explains the split.

## The handler

```rust
{{#include ../../../examples/shop/src/public.rs:stored-account}}
```

```rust
{{#include ../../../examples/shop/src/public.rs:sign-up}}
```

An invalid email or a password outside 12 to 128 characters never gets here: the server answers `400`. The email is checked again after the password is hashed, so two sign-ups with one email at once create one account.

Hashing runs off the async threads. Sign-in checks a hash for an unknown email too, so the time of its answer does not tell which emails have an account:

```rust
{{#include ../../../examples/shop/src/public.rs:password-hash}}
```

Next: [sign in with a session cookie](recipe-login.md).
