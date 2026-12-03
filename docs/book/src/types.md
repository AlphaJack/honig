# Types

Build values of the generated types, and see what each type protects you from.

Honig writes one Rust type per schema of your description. [Schema to type](schema-types.md) lists which type each schema becomes. This page shows how to build a value and what the types protect you from.

## Build a struct

Use the builder. Three other ways exist for the cases below.

### Typestate builder

Every struct has a builder:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/schemas.rs:builder}}
```

The builder has one setter per property. A setter accepts anything that parses into the type of its field, such as a `&str` for a `String`. A property named `build`, `builder`, `iter` or `new` gets a setter with `_`, such as `new_`: the builder has methods of those names.

You can't forget a required property: only a builder with all of them set has a `build` method. A required property not set yet has the type `honig::Unset` in the builder, so a compiler error about a missing `build` shows `Unset` in its place. So when the description adds a required property, your code stops compiling until you set it.

When a field has a checked type, a format or a decimal, `build` returns a `Result`. It parses every field and returns the first failure, such as a SKU that breaks its `pattern`. [Checked types](types-checked.md#build-a-struct-with-checked-fields) explains the parsing. Without such a field nothing can fail: each setter accepts anything that converts with `Into`, and `build` returns the struct. Adding a `pattern` to a field later turns `build` into a `Result`, so your code stops compiling where it needs to handle the error.

### `new`

Some structs also have `new`. It accepts the required properties. An argument accepts anything that converts into its type without loss: a `&str` for a `String`, an `i32` for an `i64`, a `Vec<u8>` for bytes. A property with a `default` starts at that default, and every other optional property starts empty:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/schemas.rs:new}}
```

A struct has `new` only when both of these are true:

- No required property is a [checked type](types-checked.md). So `new` can't fail.
- No two required properties have the same Rust type. An alias counts as the type behind it: `Sku` and `Title` that are both aliases of `String` count as one type.

The second rule stops a silent bug: with `new(name, sku)` and two strings, a reordered description would swap your arguments.

### Struct literal

Every field is public:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/schemas.rs:literal}}
```

A literal is the most verbose way:

- A literal must set every field, also the marker `kind` and each `Option`.
- A new optional property in the description breaks every literal. The builder and `new` keep compiling in that case.
- A checked field still needs its own parsing, such as `try_into`.

### Decode from JSON

Every struct implements `Deserialize`:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/schemas.rs:decode}}
```

Decoding parses the value as the server parses a request. It is handy for fixtures, but you give up the compiler:

- A missing required property is an error only when the code runs.
- A misspelt optional property is ignored without an error, as every [undeclared property](#accept-values-that-the-description-does-not-list) is.
- A change to the description doesn't stop the build. The text fails later, at run time.

## Tell request and response types apart

Some properties travel in one direction only:

| Keyword | Meaning | In this product |
|---|---|---|
| `readOnly` | The server sets it. A client must not send it. | `id` |
| `writeOnly` | A client sends it. The server never returns it. | `cost`, the price that the shop paid the beekeeper |

```yaml
Product:
  type: object
  required:
    - id
    - name
    - cost
  properties:
    id:
      type: integer
      readOnly: true
    name:
      type: string
    cost:
      type: integer
      writeOnly: true
```

Honig turns such a schema into two types:

| Type | Used for | Fields |
|---|---|---|
| `Product` | Responses | `id` and `name`. No `cost`. |
| `ProductRequest` | Request bodies and parameters | `name` and `cost`. No `id`. |

The compiler then stops three mistakes:

- A response can't leak the `cost`. `Product` has no such field.
- A client can't invent an `id`. `ProductRequest` has no such field.
- A request without a `cost` and a response without an `id` don't compile.

A type that contains such a type splits too. `Order` with a `Product` inside becomes `Order` and `OrderRequest`.

A server usually answers with what the client sent, plus what the server chose. `Product::from_request(request, id)` moves every field of the request into the response and drops `cost`. Its other arguments are the properties that only a response has, so a new property of both types needs no change to the handler. A union of such types has it too, when every branch takes the same arguments.

`from_request` exists only when the fields of the two types match, each argument is required, and no two arguments have the same Rust type.

## Leave out or null a property

| The property is | Rust type |
|---|---|
| Required and not nullable | `T` |
| Optional or nullable | `Option<T>` |
| Optional and nullable | `api::Nullable<T>` |

`api::Nullable<T>` has three variants: `Absent`, `Null` and `Value(T)`. You need all three in a `PATCH` body, where `Absent` means "leave it alone" and `Null` means "clear it".

What each shape decodes, for a property of type `T`:

| The property is | Missing | `null` | A value |
|---|---|---|---|
| Required and not nullable | Error | Error | `v` |
| Optional | `None` | Error | `Some(v)` |
| Required and nullable | Error | `None` | `Some(v)` |
| Optional and nullable | `Nullable::Absent` | `Nullable::Null` | `Nullable::Value(v)` |

An array follows the same rows. A missing optional array is `None`, not an empty `Vec`, so "not sent" and "sent empty" stay apart.

The `seats` of a course in the tutorial catalog is optional and nullable. A course can state its free seats, state that it has no limit or state nothing:

```yaml
seats:
  type:
    - integer
    - "null"
  format: int32
```

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/schemas.rs:nullable}}
```

## Match an enum

String and integer enums are closed: each listed value is a variant and nothing else gets in. The `event` of a product event lists two values:

```yaml
event:
  type: string
  enum:
    - created
    - deleted
```

This inline schema is the `event` of `ProductEvent`, so its type is `ProductEventEvent`:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/schemas.rs:enum}}
```

Any other value fails `try_from` and fails decoding:

- A server answers `400` to a request with an unlisted value.
- A client returns a decode error for a response with an unlisted value.

When the server adds a value, update the description and generate again. The next section shows how a client accepts new values before that.

## Accept values that the description does not list

Two settings decide what your code does with a property or a value that the description doesn't list:

| Setting | Applies to | Effect |
|---|---|---|
| `keep_unknown_properties = true` | Objects without `additionalProperties`, in requests and responses | The undeclared properties go into a map, so a value keeps them when you send it back. The default `false` ignores them. |
| `client = { allow_unknown_values = true }` | The responses of a client | A response accepts what a server added. An unlisted enum value or union branch decodes as `Other`. An undeclared property of a closed object is ignored. |

- An object without `additionalProperties` never refuses an undeclared property. `keep_unknown_properties` only decides whether the property is kept.
- A closed object has `additionalProperties: false`. It refuses an undeclared property unless `allow_unknown_values = true` applies to the response.

With `allow_unknown_values` your requests stay strict. Each affected type gets a closed copy for requests, `<Name>Request`.

Next: [checked types](types-checked.md).
