# Read a list page by page

A catalog with thousands of products doesn't fit in one response. The server sends a page and a cursor that points at the next one. The client sends the cursor back until there is none. In this example we read five products two at a time.

## Run it

```console
$ cargo run --package shop --example pagination
page:   Acacia honey, Buckwheat honey (next: 2)
page:   Chestnut honey, Clover honey (next: 4)
page:   Heather honey (next: none)
forged: 400 unknown cursor
```

## The program

```rust
{{#include ../../../examples/shop/examples/pagination.rs}}
```

## Describe it

The catalog takes the cursor and the page size as query parameters. A page holds 1 to 100 products, 20 when the client sends no `limit`, so a page is never empty and never the whole catalog:

```yaml
{{#include ../../../examples/shop/internal.yaml:cursor}}
```

Each page carries the cursor of the next one in the header `X-Next`. The last page has none. A link says how the next request is built from a page:

```yaml
{{#include ../../../examples/shop/internal.yaml:next}}
```

## Serve a page

The shop stores its products by ID, so the cursor is the ID that the next page starts at. The client never reads it: it only sends it back. A cursor that is not an ID gets a `400`:

```rust
{{#include ../../../examples/shop/src/internal.rs:page}}
```

## Read every page

The link becomes `ops::list_products::links::next`. It accepts the parameters of a call and the decoded `X-Next` of its page, and returns the parameters of the next call. The client stops at the page without one. The `limit` comes in parsed, as `types::ListProductsLimit`: parse the number where it enters the program, such as a command-line argument.

Next: the [command line](cli.md) reference.
