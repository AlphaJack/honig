# Reject an invalid value when you parse it

Honig writes one Rust newtype for each constrained string or number. So your handler never sees an invalid SKU, and your client can't send one.
In this example we parse a SKU and a page size, use their value, and build a gift note that is checked at compile time.

## Run it

```console
{{#include generated/run/checked.console}}
```

## The program

```rust
{{#include ../../../examples/shop/examples/checked.rs}}
```

## Find which schemas become checked types

| Schema | Checked-type keywords |
|---|---|
| String | `pattern`, `minLength`, `maxLength` |
| Number | `minimum`, `maximum`, `exclusiveMinimum`, `exclusiveMaximum`, `multipleOf` |

The jar's SKU has a `pattern`, so it becomes the checked type `JarSku`, named after its place in `Jar`:

```yaml
{{#include ../../../examples/shop/internal.yaml:jar}}
```

A server answers `400` to a request with an invalid SKU, and a client returns a decode error for a response with one. [Schema rules](schema-rules.md#how-keywords-apply) says how each keyword applies.

## Use a checked value

`try_from` and `parse` check a value. A checked value prints as its value, `as_str` and `get` return it, and `into_inner` gives back the plain value. A check fails with `api::BuildError`, as `build` does. In a handler `?` turns that error into a `500`: a handler's inputs are already valid, so an invalid value there came from your own data.

## Build a constant

`from_static` checks a fixed value when the crate builds. The gift note of the public API has a `maxLength`: try a `GIFT_NOTE` past 40 characters, and the compiler reports the `expect` with its message `a short gift note`. Only a string checked by `minLength` and `maxLength` alone has `from_static`, since a `pattern` or a `format` can't run in a constant.

Next: [parse mail addresses, decimals and dates](types-formats.md).
