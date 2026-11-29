# Charge exact amounts

`0.1 + 0.2` is not `0.3` in floating point. So money should never be a float: not in the description, not on the wire and not in your code.

## Describe it

The [storefront](authentication.md#two-credentials-at-once) of the honey shop declares the total of an order as a string with `format: decimal`:

```yaml
{{#include ../../../tests/fixtures/v32/storefront.yaml:total}}
```

The field is an `honig::DecimalStr`. It accepts only a decimal number and keeps every digit. The server answers `400` to a value such as `"7,50"`.

## Calculate with a decimal library

`DecimalStr` stores the digits and does no arithmetic. The storefront adds up a cart with the `rust_decimal` crate:

```rust
{{#include ../../../tests/e2e/tests/v32_storefront/main.rs:prices}}
```

The other direction is a `parse`. A client works out what a jar costs with a deal:

```rust
{{#include ../../../tests/e2e/tests/v32_storefront/main.rs:deal-price}}
```

[String formats](types-formats.md#decimals) lists the other decimal types.
