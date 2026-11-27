# String formats

A string with a `format` becomes a type that only text of that format can have. You choose between the text types of honig and the types of a library. [Format types](formats.md) lists the type of every format.

## Choose library types with features

The type features of the `honig` dependency select the type of each format:

```toml
[dependencies]
honig = { version = "=x.y.z", features = ["client", "server", "uuid", "url", "ipnet", "jiff"] }
```

With the `uuid` feature a `format: uuid` string is a `uuid::Uuid`. Without the feature it is the text type `api::UuidStr`.

honig re-exports each library. Generated code refers to `honig::uuid::Uuid`, so your crate needs no `uuid` dependency of its own. Your code can still write `uuid::Uuid` with its own `uuid` dependency of the same major version. Cargo then builds one copy.

## Text types

A format without its feature is a text type of honig, such as `api::UuidStr` or `api::DateTimeStr`:

- `try_from`, `parse` and decoding validate the text as the library does when it parses.
- The type derefs to `str`.

Some formats need a honig feature for their validation. `generate` stops and prints the `cargo add` line when that feature is off. [Cargo features](features.md) lists the features.

Mail addresses and host names are always text types of honig. They need the `idn` feature:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/schemas.rs:email}}
```

## Validation before the library parses

A library accepts more than its format allows:

| Library | Accepts, although the format does not |
|---|---|
| `jiff` | `2024-06-19 08:30Z` as a `date-time` |
| `uuid` | `{...}` |
| `url` | a space |

So honig validates the text first and the library parses it second. This applies wherever the type appears:

- a property or a newtype
- a branch of a union
- a parameter or a body

A server that decodes a request and a client that decodes a response validate in the same way. The items of a streamed body are validated one at a time.

`jiff` stores nanoseconds. A fraction of a second with more than nine digits is cut to nine.

## Use your own type for a format

The `formats` setting maps a format to a type of yours:

```toml
[package.metadata.honig.api]
formats = { date-time = "crate::Stamp", uuid = "crate::ids::OrderId" }
```

The key is the format. The value is the path of a type without generic arguments. These rules apply:

- **Precedence:** your type wins over a feature for its format only. With `jiff` on and the table above, `date` stays `jiff::civil::Date`.
- **Traits:** the type must implement `Debug`, `Clone`, `PartialEq`, `Eq` and the serde traits. honig does not verify this. The compiler reports a type that lacks a trait.
- **Validation:** honig validates the text first and your type parses it second.
- **Fractions:** for `date-time`, `date-time-local` and `time-local` honig cuts a fraction of a second to nine digits before your type parses it.
- **`Default`:** a struct with a required field of your type derives no `Default`.

## Times with an offset

`format: time` has an offset, as in `08:30:06+02:00`. No `jiff` time type supports an offset. So the type is `api::FullTime` with or without the `jiff` feature. `FullTime` has each part of the time and of its offset as a plain number. It also records a leap second.

With `jiff` on, `time()` and `offset()` return the parts as `jiff` types.

## Decimals

| Schema | Rust type | Notes |
|---|---|---|
| `{type: number, format: decimal}` | `api::Decimal` | Keeps every digit of the number. |
| `{type: string, format: decimal}` | `api::DecimalStr` | Keeps every digit. Validated as a decimal. |
| `{type: number, format: decimal128}` | `api::Decimal` | Enforces the limits of IEEE 754 decimal128. |
| `{type: string, format: decimal128}` | `api::Decimal128Str` | Enforces the limits of IEEE 754 decimal128. |

`api::Decimal` parses the exact text of the number. `12345678901234567.89` arrives and leaves as written. An `f64` rounds that number.

The exact text is kept wherever the number appears, also in the branches of a `oneOf`. One exception exists. The `Other` variant of an open union stores a `serde_json::Value`, and that value rounds.

For arithmetic, parse the digits into a decimal type of a library:

```rust
d.as_str().parse::<rust_decimal::Decimal>()
```

decimal128 allows at most 34 significant digits within its exponent range. Use it for numbers past the 28 significant digits that `rust_decimal` supports.

## Binary data

`contentEncoding: base64url` gives `api::Base64Url`. It stores bytes and serializes them in the URL-safe alphabet.
