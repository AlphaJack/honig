# Names

Find the Rust name of a schema, operation or parameter in your description. `api` is the generated module, `ops` its `operations` and `types` its `types`.

## Words

A name splits into words at each character that is not a letter or a digit, and before each capital: `orderId` is `order_id`. One capital at the start before a capitalized word belongs to that word. In snake case `ETag` is `etag`, `OAuth2` is `oauth2` and `IPv4` is `ipv4`. A type name keeps both capitals: `ETag`, `OAuth2Scope`.

## Operations

| In the description | Rust name | Example |
|---|---|---|
| An `operationId` | The method of the `Api` and of the `Client`, and a module of `ops`, in snake case | `getProduct` is `get_product` and `ops::get_product` |
| The parameters and the body of an operation | `Params` in its module | `ops::get_product::Params` |
| The responses of an operation | `Response` in its module | `ops::get_product::Response` |
| A response status | A variant: the reason phrase of the status | `404` is `NotFound`, `410` is `Gone` |
| A `default` response | The variant `Default` with a `status` of the type `DefaultStatus` | `Response::Default { status, body }` |
| A `2XX` range | The variant `Successful` with a `status` of the type `SuccessfulStatus` | `Response::Successful { status }` |
| A response header | A field of the variant, in snake case | `X-Next` is `x_next`, `ETag` is `etag` |
| Several media types of one response | `MediaType` and a body enum named after the variant | `MediaType::Csv`, `OkBody::Csv` |
| A binary response, or one that is a sequence or a whole body | A second method with `_stream` | `get_product_photo_stream` |
| A `links` entry | A function in `links` of the module | `ops::get_product::links::delete_product` |
| A callback | A function for its URL, an operation named after the callback, and a variant of `api::webhooks::Webhook`; the operation comes first when two operations declare a callback of one name | `callbacks::export_ready_url`, `export_ready`, `Webhook::ExportReady` |
| A webhook | An operation and a variant of `api::webhooks::Webhook` named after it | `new_product`, `Webhook::NewProduct` |
| The receiving side of webhooks and callbacks | The module `api::webhooks`, with the names of the main side | `webhooks::Api`, `webhooks::Context`, `webhooks::serve` |
| Every operation | A variant of the enum `ops::Operation` | `getProduct` is `GetProduct` |

## Schemas

| In the description | Rust name | Example |
|---|---|---|
| A schema of `components` | Its name | `Product` is `types::Product` |
| A schema named like a Rust keyword or a type of the prelude | Its name with `_`; a plain alias of such a type is none: its references use the aliased type | `Box` is `types::Box_`, and `String: {type: string}` is `String` |
| A schema with `readOnly` or `writeOnly` properties | A second type for requests, with `Request` | `types::ProductRequest` |
| An inline schema of a property | The parent and the property | The `sku` of `Jar` is `JarSku` |
| An inline schema of a parameter | The operation and the parameter | The `limit` of `listProducts` is `ListProductsLimit` |
| An inline request body | The operation and `Body` | `SetGiftNoteBody` |
| A value of an `enum` | A variant; a leading sign is a word | `created` is `Created`, `-name` is `MinusName` |
| A branch of a `oneOf` or `anyOf` | A variant: the name of the branch, its `title`, or its type; untitled branches of one kind are numbered in the order of their schema text | `Product::Jar`, `Price::Integer`, `Object1`, `Object2` |
| A union that accepts any value | The extra variant `Other` | `Note::Other` |
| An `if`/`then` on a constant | A variant per constant and `Else` | `Notify::Email`, `Notify::Else` |
| A struct with a rule about the whole value | The checked type keeps the name; its plain struct gets `Properties` | `Product` and `ProductProperties` |

A name keeps every letter that Rust allows, but rustc warns with `uncommon_codepoints` about a rare one such as U+02BF. Add `#![allow(uncommon_codepoints)]` to your `lib.rs` or `main.rs`: rustc ignores it anywhere but at the root of the crate.

## Security schemes

A scheme called `account` gives these names. Each is the scheme's name in the case that Rust uses there:

| Item | Rust name |
|---|---|
| The method of your `Api` that verifies the credential | `verify_account` |
| The type of what that method returns | The associated type `Account` |
| The variant of `Security` in a handler | `Security::Account(value)`; with `account` as its only scheme, `Security` is the `Account` value itself |
| Two schemes of one alternative | A field per scheme: `Security { csrf, session }`; beside other alternatives a variant with both names in name order joined by `And`, such as `Security::CsrfAndSession { csrf, session }` |
| An empty alternative | `Security::Anonymous` |
| The setter of the client | `with_account` |
| The scopes of the scheme | `AccountScope`, with `orders:read` as `OrdersRead` |
| The OAuth2 functions | A module per scheme with a function per step, such as `oauth::account::authorization_url` and `oauth::account::exchange_refresh_token` |

Next: [schema to type](schema-types.md).
