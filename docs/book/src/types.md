# Types

honig writes one Rust type per schema of the description. This page shows how a schema maps to a type and how you build a value.

## How a schema maps to a type

| Schema | Rust type |
|---|---|
| An object | A struct with one field per property. |
| A string or integer `enum` | An enum with one unit variant per listed value. It is `Copy`. |
| A `oneOf` or `anyOf` | An enum with one variant per branch. See [Unions and conditions](types-unions.md). |
| A string with a `format` | The type of the format. See [String formats](types-formats.md). |
| A string or number with a constraint such as `pattern` or `maximum` | A [checked type](types-checked.md). |
| A `const` | A unit struct that decodes only its value. |
| An array with `minItems == maxItems` | `[T; N]`. |
| An integer with a format from `int8` to `uint16` | The Rust integer of the same width. |
| An empty schema `{}` | `serde_json::Value`. See [Untyped JSON](#untyped-json). |

## Build a struct

Every struct has a builder. A struct also has `new` when its arguments cannot be confused.

`new` accepts the required properties. A property with a `default` starts at that default. Every other optional property starts empty:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/schemas.rs:new}}
```

A struct has `new` only when both of these conditions are true:

- No required property is a [checked type](types-checked.md).
- No two required properties have the same Rust type. An alias counts as the type behind it. `Sku` and `Title` that are both aliases of `String` count as one type.

So two swapped arguments of `new` are always a type error.

The builder has one setter per property. `build` exists only after every required property is set, so a missing property is a compile error. The order of the properties in the description does not matter. [Checked types](types-checked.md#build-a-struct-with-checked-fields) shows a builder.

When the description adds a required property, the property becomes an argument. Code that builds the type stops compiling until it sets the property.

## Request and response types

A schema with `readOnly` or `writeOnly` properties becomes two types. Here `Login` has a `readOnly` property `token` and a `writeOnly` property `password`:

| Type | Used for | Fields |
|---|---|---|
| `Login` | Responses | `token`. No `password`. |
| `LoginRequest` | Request bodies and parameters | `password`. No `token`. |

Each field is required in Rust where the schema requires it. A request without a password is a compile error and not a runtime failure.

A type that contains such a type splits too. `Session` with a `Login` inside becomes `Session` and `SessionRequest`.

## Optional and nullable properties

| The property is | Rust type |
|---|---|
| Required and not nullable | `T` |
| Optional or nullable, but not both | `Option<T>` |
| Optional and nullable | `api::Nullable<T>` |

`api::Nullable<T>` has three variants: `Absent`, `Null` and `Value(T)`. A `PATCH` body needs all three. `Absent` leaves the property unchanged and `Null` clears it.

## Enums

String and integer enums are closed. Each listed value is a variant. Any other value fails `try_from` and fails decoding:

- A server answers `400` to a request with an unlisted value.
- A client returns a decode error for a response with an unlisted value.

When the server adds a value, update the description and generate again. A client that must accept new values before that sets `allow_unknown_values`, as the next section explains.

## Values that the description does not list

Two settings decide what happens to an unlisted property or value. They answer different questions:

| Setting | Applies to | Effect |
|---|---|---|
| `keep_unknown_fields = true` | Objects without `additionalProperties`, in requests and responses | The undeclared properties go into a map, so a value keeps them when you send it back. The default `false` ignores them. |
| `client = { allow_unknown_values = true }` | The responses of a client | A response accepts what a server added. An unlisted enum value or union branch decodes as `Other`. An undeclared property of a closed object is ignored. |

An object without `additionalProperties` never refuses an undeclared property. `keep_unknown_fields` only decides whether the property is kept.

A closed object has `additionalProperties: false`. It refuses an undeclared property unless `allow_unknown_values = true` applies to the response.

With `allow_unknown_values` the requests stay strict. Each affected type gets a closed copy for requests, `<Name>Request`.

## Untyped JSON

JSON that the description leaves untyped is a `serde_json::Value`:

- The undeclared properties of an object with `keep_unknown_fields = true`.
- A `{}` schema and an `additionalProperties` without a type.
- The `Other` variant of an open union.

A number in such a value loses precision in two cases: it is larger than a `u64`, or it has more significant digits than an `f64` stores, which is about 17. RFC 8259 section 6 allows this. A client that decodes such an object and sends it back can change that number. To keep a number exact, declare it with [`format: decimal`](types-formats.md#decimals).
