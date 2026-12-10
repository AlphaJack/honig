# Parse mail addresses, decimals and dates

A string with a `format` becomes a type that only a string in that format can have. In this example we parse a mail address, a decimal total and a date-time from the shop's public API, and see what a format rejects that a library alone accepts.

## Run it

```console
{{#include generated/run/formats.console}}
```

## The program

```rust
{{#include ../../../examples/shop/examples/formats.rs}}
```

## Choose a type

A format becomes one of three types. The default is a string type of Honig, such as `api::UuidStr`: an alias of the generic struct `honig::Formatted`. `try_from` checks the text, the value keeps it as it came, and `as_str` returns it. Turn on a library's feature when the rest of your code already uses that library: `format: uuid` then becomes `uuid::Uuid`. The generated module re-exports each library, so `api::uuid::Uuid` needs no dependency of your own. Or map the format to a type of yours. [Format types](formats.md) lists the type of every format.

Mail addresses and host names are always string types of Honig. They need the `idn` feature.

### Stricter than the library

A library often accepts more than its format allows:

| Library | Accepts, although the OpenAPI standard does not |
|---|---|
| `jiff` | `2024-06-19 08:30Z` as a `date-time` |
| `uuid` | `{...}` |
| `url` | a space |

So Honig matches the string against the format first and lets the library parse it second, in a server and in a client. The `date-time` lines of the output show it.

## Use your own type

The `formats` setting maps a format to a type of yours:

```toml
{{#include ../manifests/formats.toml}}
```

The key is the format, and the value is the path of your type. Your type wins over a feature, for its format only: with `jiff` on and the table above, `date` stays `jiff::civil::Date`. It needs `Debug`, `Clone`, `PartialEq`, `Eq` and the serde traits, and Honig still matches the format before your type parses the string.

## Carry a decimal exactly

A number with `format: decimal` keeps every digit, where a float would round it. It is an `api::Decimal` in JSON and an `api::DecimalStr` in a string. `decimal128` gives `api::Decimal128` and `api::Decimal128Str`, which accept only what IEEE 754 decimal128 represents. These types store the digits and do no arithmetic.

Next: [unions](types-unions.md).
