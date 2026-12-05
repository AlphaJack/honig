# Read a list page by page

Use this when a list is too long for one response.

A catalog with thousands of products doesn't fit in one response. The server sends a page and a cursor that points at the next one. The client sends the cursor back until there is none.

## Describe it

The catalog takes the cursor and the page size as query parameters. A page holds 1 to 100 products, 20 when the client sends no `limit`, so a page is never empty and never the whole catalog:

```yaml
{{#include ../../../examples/shop/internal.yaml:cursor}}
```

Each page carries the cursor of the next one in the header `X-Next`. The last page has none.

## Serve a page

The shop stores its products by ID, so the cursor is the ID that the next page starts at. The client never reads it: it only sends it back. A cursor that is not an ID gets a `400`:

```rust
{{#include ../../../examples/shop/src/internal.rs:page}}
```

## Read every page

The client puts the `X-Next` of each page into the parameters of the next call. It stops at the page without one:

```rust
{{#include ../../../examples/shop/tests/client.rs:pages}}
```

The `limit` comes in parsed, as `types::ListProductsLimit`. The caller parses the number where it enters the program, such as a command-line argument.

Next: the [command line](cli.md) reference.
