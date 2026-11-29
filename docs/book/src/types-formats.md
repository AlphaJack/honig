# String formats

A `format: uuid` string shouldn't be a plain `String` in your code. With Honig it isn't: a string with a `format` becomes a type that only a string of that format can have.

You choose what that type is. There are three options, and this page walks through them:

1. A type of a library, such as `uuid::Uuid`.
2. A string type of Honig, such as `api::UuidStr`.
3. A type of your own.

[Format types](formats.md) lists the type of every format.

## 3rd-party library types

Do you already use `uuid`, `url`, `ipnet` or `jiff`? Turn on the feature of the same name on the `honig` dependency:

```toml
[dependencies]
honig = { version = "=x.y.z", features = ["client", "server", "uuid", "url", "ipnet", "jiff"] }
```

With the `uuid` feature a `format: uuid` string is a `uuid::Uuid`. Without the feature it is the string type `api::UuidStr`.

You don't need a `uuid` dependency of your own. The generated module re-exports each library, so you can write `api::uuid::Uuid`. If you do have your own `uuid` dependency of the same major version, `uuid::Uuid` is the same type.

### Stricter than the library

Here's a subtle trap that Honig handles for you. A library often accepts more than its format allows:

| Library | Accepts, although the OpenAPI standard does not |
|---|---|
| `jiff` | `2024-06-19 08:30Z` as a `date-time` |
| `uuid` | `{...}` |
| `url` | a space |

So Honig matches the string against the format first and lets the library parse it second. You get the format of the description, not the format of the library. This applies everywhere the type appears, in a server and in a client.

One thing to know about `jiff`: it stores nanoseconds. A fraction of a second with more than nine digits is cut to nine.

## Honig string types

Without its feature a format is a string type of Honig, such as `api::UuidStr` or `api::DateTimeStr`:

- `try_from`, `parse` and decoding accept the same strings as the library type.
- The type derefs to `str`.

Some formats need a Honig feature to be parsed. You don't have to remember which: `generate` stops and prints the `cargo add` line when that feature is off. [Cargo features](features.md) lists them.

Mail addresses and host names are always string types of Honig. They need the `idn` feature:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/schemas.rs:email}}
```

## Your own types

Maybe your crate already has an `OrderId` type and you want every `uuid` to be one. The `formats` setting maps a format to a type of yours:

```toml
[package.metadata.honig.api]
formats = { date-time = "crate::Stamp", uuid = "crate::ids::OrderId" }
```

The key is the format. The value is the path of a type without generic arguments. A few rules:

- **Precedence.** Your type wins over a feature, for its format only. With `jiff` on and the table above, `date` stays `jiff::civil::Date`.
- **Traits.** Your type must implement `Debug`, `Clone`, `PartialEq`, `Eq` and the serde traits. If one is missing, the compiler tells you.
- **Strictness.** The same as [for a library type](#stricter-than-the-library).
- **`Default`.** A struct with a required field of your type derives no `Default`.

## Times with an offset

`format: time` has an offset, as in `08:30:06+02:00`. No `jiff` time type supports an offset. So the type is always `api::FullTime`, with or without the `jiff` feature. It has each part of the time and of its offset as a plain number.

With `jiff` on, `time()` and `offset()` return the parts as `jiff` types.

## Decimals

Money and floats don't mix. Declare an exact number as a decimal and it keeps every digit:

| Schema | Rust type | Notes |
|---|---|---|
| `{type: number, format: decimal}` | `api::Decimal` | Keeps every digit of the number. |
| `{type: string, format: decimal}` | `api::DecimalStr` | Keeps every digit. Accepts only a decimal. |
| `{type: number, format: decimal128}` | `api::Decimal128` | Keeps every digit. Accepts only what IEEE 754 decimal128 represents. |
| `{type: string, format: decimal128}` | `api::Decimal128Str` | Keeps every digit. Accepts only what IEEE 754 decimal128 represents. |

[Charge exact amounts](recipe-decimal.md) shows a whole example. These types carry the digits. They don't calculate. For arithmetic, parse the digits into a decimal type of a library with `d.as_str().parse::<rust_decimal::Decimal>()`.

One exception: the `Other` variant of an open union stores a `serde_json::Value`, and that value rounds.

## Binary data

`contentEncoding: base64url` gives `api::Base64Url`. It stores bytes and encodes them in the URL-safe alphabet.
