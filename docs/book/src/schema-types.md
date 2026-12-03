# Schema to type

The Rust type of each schema. [Types](types.md) explains how to use them.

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

## Lists and maps

| Schema | Rust type |
|---|---|
| `type: array` | `Vec<T>` |
| An array with `uniqueItems` | A [checked type](types-checked.md) around a `Vec<T>`. |
| An array with `minItems` equal to `maxItems` | An array of that length. |
| An array with `prefixItems` | A tuple with one element per position. |
| An object with only `additionalProperties` | `BTreeMap<String, T>` |

## Objects and combinations

| Schema | Rust type |
|---|---|
| An object with `properties` | A struct with one field per property. |
| An `allOf` | One struct with the properties of every branch. |
| A `oneOf` or `anyOf` | An enum with one variant per branch. See [Unions](types-unions.md). |
| An `if` with `then` or `else` | An enum with one variant per case. See [Conditional schemas](schema-rules.md#conditional-schemas). |
| Several types, such as `type: [string, integer]` | An enum with one variant per type. |
| A type with `"null"`, such as `type: [string, "null"]` | `Option<T>`. See [Optional and nullable properties](types.md#optional-and-nullable-properties). |
| A named schema of a single value, such as `Name: {type: string}` | A type alias: `type Name = String`. |
| An empty schema `{}` | `serde_json::Value`. See [Untyped JSON](schema-rules.md#untyped-json). |

Next: [schema rules](schema-rules.md).
