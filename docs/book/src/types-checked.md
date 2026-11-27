# Checked types

A checked type is a type that only a valid value can have. honig writes one for each constrained string or number. Your handler then never sees an invalid SKU, and your client cannot send one.

## Which schemas become checked types

| Schema | Keywords that make it a checked type |
|---|---|
| String | `pattern`, `minLength`, `maxLength` |
| Integer or number | `minimum`, `maximum`, `exclusiveMinimum`, `exclusiveMaximum`, `multipleOf` |

The catalog of the [tutorial](tutorial-server.md) has a product with a SKU:

```yaml
{{#include ../../../examples/shop/openapi.yaml:physical}}
```

`try_from` validates the keywords and returns the first keyword that the value breaks. Decoding does the same:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/schemas.rs:pattern}}
```

So a server answers `400` to a request with an invalid value. A client returns a decode error for a response with an invalid value.

`pattern` needs the `regress` feature of honig. A `pattern` that is not an ECMA-262 regular expression fails generation.

## Use a checked value

A checked type behaves as its value:

| Type | Behaviour |
|---|---|
| Checked string | It derefs to `str` and compares with `&str`. |
| Checked number | It derefs to its number and compares with that number. |

`get` and `into_inner` return the value. `parse` builds a checked value from text.

## Build a struct with checked fields

`try_into` builds the value where Rust knows the type of the field:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/schemas.rs:try-into}}
```

A builder is shorter for several fields. Each setter accepts anything that converts to the type of its field: a number for a checked number, a `&str` for a string, a checked string or an enum. `build` converts every field and returns the first failure. So the whole value needs one `?`:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/schemas.rs:builder}}
```

The error points to the field with a JSON pointer, as a refused request does: ``/sku: does not match `^[A-Z]{3}-[0-9]{4}$` ``.

The builder of `Physical` is the type `types::builders::Physical`.

## Handle the error

`try_from`, `parse` and `build` all fail with `api::BuildError`. A function that mixes them needs no `Box<dyn Error>`.

In a handler `?` turns a `BuildError` into a `500`. The inputs of a handler are already valid, so an invalid value there came from the data of the server itself.

## Build a constant

A string with only `minLength` and `maxLength` has `from_static`. It counts the characters when the crate builds, so a literal outside the limits is a build error:

```rust
const GREETING: AddNoteBody = AddNoteBody::from_static("hi").expect("a note");
```

A type with a `pattern` or a `format` has no `from_static`. Those checks cannot run in a constant.

## Defaults

A `default` of the description is already a checked value in the field that starts at it.

A `default` that its own schema refuses fails generation. A field cannot start at a value that its type does not allow.

## How keywords apply

- **Integers are exact.** A fractional bound rounds inward. `multipleOf: 2.5` on an integer accepts the multiples of 5.
- **An impossible bound refuses every value.** `maximum: -1` on a `uint8` leaves no valid value.
- **`format: byte`:** `minLength`, `maxLength` and `pattern` apply to the base64 text.
- **A `format` with its own type**, such as `uuid` or `date-time`: `pattern`, `minLength` and `maxLength` apply to the text that the value serializes to.
- **`x-rust-type`:** a constraint applies to the JSON value before it converts to [your type](types-custom.md).

## Whole schemas

Some keywords say what no Rust type can express:

- `not`, `contains` and `dependentRequired`
- `if`/`then` beyond the constants of one property
- a `oneOf` with a discriminator that does not pin its branches
- tuples and `$dynamicRef`

A struct or union whose schema has such keywords is a checked type around its shape. `Product` wraps a `ProductFields`. `Vehicle` wraps a `VehicleVariants`. The checked type derefs to its shape. `try_from` and decoding validate the whole schema. The builder fills the fields and validates the whole value in `build`.

This product schema uses many of these keywords:

```yaml
{{#include ../../../tests/fixtures/v32/kitchen-sink.yaml:product}}
```

```rust
{{#include ../../../tests/e2e/tests/v32_kitchen_sink.rs:whole-schema}}
```

A property, parameter or body with such keywords of its own gets a checked type with its own name, such as `ProductAttrs`. A type of yours (`x-rust-type`) is never wrapped. It keeps its own invariants.
