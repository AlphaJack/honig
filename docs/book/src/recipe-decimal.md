# Charge exact amounts

Use this when the API carries prices, totals or any amount that must add up to the cent.

`0.1 + 0.2` is not `0.3` in floating point. So money should never be a float: not in the description, not on the wire and not in your code.

## Describe it

The [public API](authentication.md#two-credentials-at-once) of the honey shop declares the total of an order as a string with `format: decimal`:

```yaml
{{#include ../../../examples/shop/public.yaml:total}}
```

The field is an `honig::DecimalStr`. It accepts only a decimal number and keeps every digit. The server answers `400` to a value such as `"7,50"`.

## Calculate with a decimal library

`DecimalStr` stores the digits and does no arithmetic. The public API adds up a cart with the `rust_decimal` crate:

```rust
{{#include ../../../examples/shop/src/public.rs:prices}}
```

The other direction is a `parse`. A client works out what a jar costs with a deal:

```rust
{{#include ../../../examples/shop/src/public.rs:deal-price}}
```

## Calculate in whole cents

A description you own should store an amount as an integer of cents. A description you call may not. The shipping provider of the shop sends its fee as a decimal string, and the shop maps the format to a type of its own:

```toml
{{#include ../../../examples/shop/Cargo.toml:cents}}
```

`Cents` parses `"7.50"` as 750 and refuses `"7.505"`. Two decimal places are the shop's own limit: it pays in euros only.

```rust
{{#include ../../../examples/shop/src/lib.rs:cents-type}}
```

Why honig maps no decimal crate: see [`DecimalStr`](https://docs.rs/honig/latest/honig/type.DecimalStr.html). [String formats](types-formats.md#carry-a-decimal-exactly) lists the other decimal types.

Next: [read a list page by page](recipe-pagination.md).
