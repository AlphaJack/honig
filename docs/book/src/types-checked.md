# Checked types

A checked type is a type that only a valid value can have. Honig writes one for each constrained string or number. So your handler never sees an invalid SKU, and your client can't send one.

## Find which schemas become checked types

| Schema | Keywords that make it a checked type |
|---|---|
| String | `pattern`, `minLength`, `maxLength` |
| Number | `minimum`, `maximum`, `exclusiveMinimum`, `exclusiveMaximum`, `multipleOf` |

The catalog of the [tutorial](tutorial-server.md) has a jar of honey with a SKU:

```yaml
{{#include ../../../examples/shop/internal.yaml:jar}}
```

`try_from` parses a value into the type. It fails with the first keyword that the value breaks. Decoding does the same:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/schemas.rs:pattern}}
```

An inline schema gets its name from its place: `JarSku` is the `sku` of `Jar`. [Names](names.md) lists every such rule.

A server answers `400` to a request with an invalid value. A client returns a decode error for a response with one.

`pattern` needs the `regress` feature of Honig. A `pattern` that is not an ECMA-262 regular expression fails generation. A `pattern` is read in Unicode mode, as JSON Schema asks. One that compiles only without Unicode mode is checked that way when all that Unicode mode refuses is a needless escape of punctuation, such as `\_`. Any other such `pattern` reads another way without Unicode mode. In a description for OAS 3.1 or later it fails generation with the part that differs: `\p{Print}`, `{1-20}` or `\A`. OAS 2.0 and 3.0 ask for ECMA-262 5.1, which has no Unicode mode, so there it is checked without and a warning says what differs.

## Use a checked value

A checked type behaves as its value:

| Type | Behaviour |
|---|---|
| Checked string | `as_str` returns the text. It compares with `&str`. |
| Checked number | `get` returns the number. It compares with that number. |

`into_inner` returns the value and consumes the checked one. `parse` builds a checked value from text.

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/schemas.rs:checked-use}}
```

## Build a struct with checked fields

[Build a struct](types.md#build-a-struct) shows the four ways to build a value. Two things are specific to a checked field:

- **Parsing.** A setter of the builder accepts a number for a checked number and a `&str` for a checked string, and parses it. In a struct literal, `try_into` does the same.
- **The error.** A failure points to the field with a JSON pointer, just as a refused request does. An example is ``/sku: does not match `^[A-Z]{3}-[0-9]{4}$` ``.

## Handle the error

`try_from`, `parse` and `build` all fail with `api::BuildError`.

In a handler `?` turns a `BuildError` into a `500`: the inputs of a handler are already valid, so an invalid value there came from your own data.

## Build a constant

`from_static` checks a fixed value once, when the crate builds.

The internal API has no such string. The [public API](authentication.md#read-the-credential-in-a-handler) of the shop has one: the gift note of an order.

```yaml
{{#include ../../../examples/shop/public.yaml:gift-note}}
```

```rust
{{#include ../../../tests/e2e/tests/public/main.rs:constant}}
```

`GIFT_NOTE` is a checked value, and nothing is parsed at run time. Try a text of more than 40 characters and the crate doesn't build: the compiler reports the `expect` with its message `a gift note`.

Only a string whose constraints are `minLength` and `maxLength` has `from_static`. A `pattern` or a `format` can't be matched in a constant.

## Find more rules of checked types

[Schema rules](schema-rules.md) covers defaults, how each keyword applies and rules about a whole value such as `dependentRequired`.

Next: [string formats](types-formats.md).
