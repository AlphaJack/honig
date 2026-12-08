# String formats

A string with a `format` becomes a type that only a string of that format can have. In this example we parse a mail address, a decimal total and a date-time of the shop's public API, and see what a format refuses that a library alone accepts.

## Run it

```console
$ cargo run --package shop --example formats
email:    ann@example.com (ann refused: true)
decimal:  17.80 (17,80 refused: true)
date:     2026-06-19T08:30:00Z (jiff alone: true)
refused:  invalid value: string "2026-06-19 08:30Z", expected a valid date-time at line 1 column 61 (jiff alone: true)
```

## The program

```rust
{{#include ../../../examples/shop/examples/formats.rs}}
```

## Choose a type

By default the type is a string type of Honig, such as `api::UuidStr`. Turn on the feature of a library when the rest of your code already uses its type. You choose between:

1. A type of a library, such as `uuid::Uuid`.
2. A string type of Honig, such as `api::UuidStr`.
3. A type of your own.

[Format types](formats.md) lists the type of every format.

## Use a type of a library

Turn on the `uuid`, `url`, `ipnet` or `jiff` feature of the `honig` dependency.

With the `uuid` feature a `format: uuid` string is a `uuid::Uuid`. Without the feature it is the string type `api::UuidStr`.

The generated module re-exports each library, so `api::uuid::Uuid` needs no `uuid` dependency of your own.

### Stricter than the library

A library often accepts more than its format allows:

| Library | Accepts, although the OpenAPI standard does not |
|---|---|
| `jiff` | `2024-06-19 08:30Z` as a `date-time` |
| `uuid` | `{...}` |
| `url` | a space |

So Honig matches the string against the format first and lets the library parse it second, in a server and in a client. `jiff` stores nanoseconds: a fraction of a second with more than nine digits is cut to nine.

## Use a string type of Honig

Without its feature a format is a string type of Honig, such as `api::UuidStr` or `api::DateTimeStr`. Each is `honig::Formatted` with its format as the type parameter:

- `try_from`, `parse` and decoding accept the same strings as the library type.
- `as_str` returns the text.

Some formats need a Honig feature to be parsed. `generate` stops and prints the `cargo add` line when that feature is off.

Mail addresses and host names are always string types of Honig. They need the `idn` feature.

## Use a type of your own

The `formats` setting maps a format to a type of yours:

```toml
{{#include ../manifests/formats.toml}}
```

The key is the format. The value is the path of a type without generic arguments.

- **Precedence.** Your type wins over a feature, for its format only. With `jiff` on and the table above, `date` stays `jiff::civil::Date`.
- **Traits.** Your type must implement `Debug`, `Clone`, `PartialEq`, `Eq` and the serde traits. If one is missing, the compiler tells you.
- **Strictness.** The same as [for a library type](#stricter-than-the-library).
- **`Default`.** A struct with a required field of your type derives no `Default`.

## Carry a decimal exactly

A decimal keeps every digit of a number:

| Schema | Rust type | Notes |
|---|---|---|
| `{type: number, format: decimal}` | `api::Decimal` | Keeps every digit of the number. |
| `{type: string, format: decimal}` | `api::DecimalStr` | Keeps every digit. Accepts only a decimal. |
| `{type: number, format: decimal128}` | `api::Decimal128` | Keeps every digit. Accepts only what IEEE 754 decimal128 represents. |
| `{type: string, format: decimal128}` | `api::Decimal128Str` | Keeps every digit. Accepts only what IEEE 754 decimal128 represents. |

These types store the digits and do no arithmetic.

Next: [unions](types-unions.md).
