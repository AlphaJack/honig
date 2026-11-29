# Types

Honig writes one Rust type per schema of the description. This page shows how a schema maps to a type and how you build a value.

## How a schema maps to a type

### Single values

| Schema | Rust type |
|---|---|
| `type: string` | `String` |
| `type: integer` | `i64`. With `format: int32` it is `i32`. A format from `int8` to `uint16` gives the Rust integer of the same width. |
| `type: number` | `f64`. With `format: float` it is `f32`. |
| `type: boolean` | `bool` |
| `type: "null"` | `()` |
| A string with a `format` | The type of the format. See [String formats](types-formats.md). |
| A string or number with a constraint such as `pattern` or `maximum` | A [checked type](types-checked.md). |
| A string or integer `enum` | An enum with one unit variant per listed value. It is `Copy`. |
| A `const` | A unit struct that decodes only its value. |

### Lists and maps

| Schema | Rust type |
|---|---|
| `type: array` | `Vec<T>` |
| An array with `uniqueItems` | A [checked type](types-checked.md) around a `Vec<T>`. |
| An array with `minItems` equal to `maxItems` | An array of that length. |
| An array with `prefixItems` | A tuple with one element per position. |
| An object with only `additionalProperties` | `BTreeMap<String, T>` |

### Objects and combinations

| Schema | Rust type |
|---|---|
| An object with `properties` | A struct with one field per property. |
| An `allOf` | One struct with the properties of every branch. |
| A `oneOf` or `anyOf` | An enum with one variant per branch. See [Unions and conditions](types-unions.md). |
| An `if` with `then` or `else` | An enum with one variant per case. See [Conditional schemas](types-unions.md#conditional-schemas). |
| Several types, such as `type: [string, integer]` | An enum with one variant per type. |
| A type with `"null"`, such as `type: [string, "null"]` | `Option<T>`. See [Optional and nullable properties](#optional-and-nullable-properties). |
| A named schema of a single value, such as `Name: {type: string}` | A type alias: `type Name = String`. |
| An empty schema `{}` | `serde_json::Value`. See [Untyped JSON](#untyped-json). |

## Build a struct

A struct can be built in four ways. The typestate builder is the preferred one.

### Typestate builder

Every struct has a typestate builder:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/schemas.rs:builder}}
```

The builder has one setter per property. A setter accepts anything that parses into the type of its field, such as a `&str` for a `String`.

"Typestate" means that the type of the builder records which required properties are set. Each setter of a required property returns a builder of another type. Only the type with every required property set has `build`.

`.build()` exists only after every required property is set. So a missing required property is a compile error. The order of the properties in the description does not matter.

`build` returns a `Result`. It parses every field and returns the first failure, such as a SKU that breaks its `pattern`. [Checked types](types-checked.md#build-a-struct-with-checked-fields) explains the parsing.

When the description adds a required property, code that builds the type stops compiling until it sets the property.

Downside: `build` always returns a `Result`, also when no field can fail.

### `new`

A struct also has `new` when its arguments cannot be confused.

`new` accepts the required properties. A property with a `default` starts at that default. Every other optional property starts empty:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/schemas.rs:new}}
```

A struct has `new` only when both of these conditions are true:

- No required property is a [checked type](types-checked.md).
- No two required properties have the same Rust type. An alias counts as the type behind it. For instance, `Sku` and `Title` that are both aliases of `String` count as one type, so `new` is not offered.

These restrictions have the following advantages:

- `new` is infallible.
- It is not possible to silently swap arguments after properties are reordered in the description.
- A change in number, format and type of properties becomes a type error.

Downsides: not every struct has `new`, and each optional property needs the struct update syntax with `Some`.

### Struct literal

Every field is public, so a struct literal works too:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/schemas.rs:literal}}
```

Downsides:

- A literal must specify every field, also the marker `kind` and each `Option`.
- A new optional property in the description breaks every literal. The builder and `new` keep compiling in that case.
- A checked field still needs its own parsing, such as `try_into`.

### Decode from JSON

Every struct implements `Deserialize`:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/schemas.rs:decode}}
```

Decoding parses the value as the server parses a request. A SKU that breaks its `pattern` is an error.

Downsides:

- The compiler does not see the text. A missing required property is an error only when the code runs.
- A misspelt optional property is ignored without an error, as every [undeclared property](#values-that-the-description-does-not-list) is.
- A change to the description does not stop the build. The text fails later, at run time.

## Request and response types

Some properties travel in one direction only:

| Keyword | Meaning | In this product |
|---|---|---|
| `readOnly` | The server sets it. A client must not send it. | `id` |
| `writeOnly` | A client sends it. The server never returns it. | `cost`, the price that the shop paid |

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

A schema with such properties becomes two types:

| Type | Used for | Fields |
|---|---|---|
| `Product` | Responses | `id` and `name`. No `cost`. |
| `ProductRequest` | Request bodies and parameters | `name` and `cost`. No `id`. |

Each field is required in Rust where the schema requires it. So the compiler stops three mistakes:

- A response cannot leak the `cost`. `Product` has no such field.
- A client cannot invent an `id`. `ProductRequest` has no such field.
- A request without a `cost` and a response without an `id` do not compile.

A type that contains such a type splits too. `Order` with a `Product` inside becomes `Order` and `OrderRequest`.

## Optional and nullable properties

| The property is | Rust type |
|---|---|
| Required and not nullable | `T` |
| Optional or nullable | `Option<T>` |
| Optional and nullable | `api::Nullable<T>` |

`api::Nullable<T>` has three variants: `Absent`, `Null` and `Value(T)`. A `PATCH` body needs all three. `Absent` leaves the property unchanged and `Null` clears it.

The `downloads` of a digital product in the tutorial catalog is optional and nullable:

```yaml
downloads:
  type:
    - integer
    - "null"
  format: int32
```

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/schemas.rs:nullable}}
```

## Enums

String and integer enums are closed. Each listed value is a variant. The `event` of a product event lists two values:

```yaml
event:
  type: string
  enum:
    - created
    - deleted
```

The inline schema is the `event` of `ProductEvent`, so the type is `ProductEventEvent`:

```rust
{{#include ../../../tests/e2e/tests/v32_catalog/schemas.rs:enum}}
```

Any other value fails `try_from` and fails decoding:

- A server answers `400` to a request with an unlisted value.
- A client returns a decode error for a response with an unlisted value.

When the server adds a value, update the description and generate again. To accept new values in a client before that, set `allow_unknown_values`, as the next section explains.

## Values that the description does not list

Two settings decide what happens to an unlisted property or value. They answer different questions:

| Setting | Applies to | Effect |
|---|---|---|
| `keep_unknown_properties = true` | Objects without `additionalProperties`, in requests and responses | The undeclared properties go into a map, so a value keeps them when you send it back. The default `false` ignores them. |
| `client = { allow_unknown_values = true }` | The responses of a client | A response accepts what a server added. An unlisted enum value or union branch decodes as `Other`. An undeclared property of a closed object is ignored. |

An object without `additionalProperties` never refuses an undeclared property. `keep_unknown_properties` only decides whether the property is kept.

A closed object has `additionalProperties: false`. It refuses an undeclared property unless `allow_unknown_values = true` applies to the response.

With `allow_unknown_values` the requests stay strict. Each affected type gets a closed copy for requests, `<Name>Request`.

## Untyped JSON

JSON that the description leaves untyped is a `serde_json::Value`:

- The undeclared properties of an object with `keep_unknown_properties = true`.
- A `{}` schema and an `additionalProperties` without a type.
- The `Other` variant of an open union.

A number in such a value loses precision in two cases: it is larger than a `u64`, or it has more significant digits than an `f64` stores, which is about 17. RFC 8259 section 6 allows this. A client that decodes such an object and sends it back can change that number. To keep a number exact, declare it with [`format: decimal`](types-formats.md#decimals).
