# Descriptions and modules

Set up which description becomes which module, in one crate or a workspace.

You tell Honig what to generate in your `Cargo.toml`. Each table `[package.metadata.honig.<module>]` is one generated module. `cargo honig init openapi.yaml` writes the first one for you, the module `api`:

```toml
[package.metadata.honig.api]
descriptions = ["openapi.yaml"]
client = true
server = true
```

Most projects never need more than this. This page covers the cases where you do. [Settings](settings.md) lists every setting.

## Generate only the client or only the server

You call an API but don't serve it? Turn the server off. `client` and `server` each accept `true`, `false` or a table with options:

| Value | What you get | Good for |
|---|---|---|
| `client = true` | A strict client. It refuses a response that doesn't fit the description. | A server that follows its description. |
| `client = { allow_unknown_values = true }` | A lenient client. Its responses accept values that the description doesn't list. See [Types](types.md#accept-values-that-the-description-does-not-list). | A server that adds new values before you update. |
| `client = false` | No client. | A crate that only serves the API. |
| `server = true` | A strict server. You must implement every operation. | A complete implementation. |
| `server = { allow_unimplemented = true }` | A server where a missing `Api` method answers `501 Not Implemented`. | A partial implementation. Each method that you do write still has its full types. |
| `server = false` | No server. | A crate that only calls the API. |

## Generate a subset of the operations

A large description and you need two operations of it? List them by their `operationId`:

```toml
[package.metadata.honig.api]
descriptions = ["openapi.yaml"]
operations = ["getOrder"]
```

The setting applies to the client and the server. The module then contains only the types that those operations reach, so it stays small.

## Merge several root documents

Some APIs describe themselves in many complete documents, one per area. A `*` matches the files of a directory:

```toml
[package.metadata.honig.api]
descriptions = ["specs/*.yaml"]
```

Honig merges the paths, webhooks, components and tags into one module. Here's how it treats the servers and the conflicts:

- **Same host.** Files whose server differs only in its path share the host. The base path of each file moves into its paths: `/login` under `/api/client/v3` becomes `/api/client/v3/login`. So one base URL of the client serves every operation.
- **Different hosts.** The files keep their servers on their path items.
- **Conflicts.** One method of one path in two files is an error. So is one component name with two different values, and one `operationId` in two files. Rename one of the two operations in its file, or, in a file you don't own, with an [overlay](#patch-a-description-with-overlays) action that updates its `operationId`.

Overlays apply to the merged document.

## Patch a description with overlays

Sometimes a description that you don't own is wrong or has more than you want. Don't edit it: your changes would be lost with the next version. Write an [Overlay](https://spec.openapis.org/overlay/latest.html) instead and list it in the module table:

```toml
[package.metadata.honig.api]
descriptions = ["vendor/openapi.yaml"]
overlays = ["errata.overlay.yaml"]
```

This overlay removes one path and sets one `operationId`:

```yaml
overlay: 1.2.0
info: {title: Public operations, version: "1"}
actions:
  - target: $.paths['/internal']
    remove: true
  - target: $.paths['/products'].get
    update: {operationId: listProducts}
```

A few things to know:

- Overlays apply in the listed order, to the description as written.
- Honig supports Overlay 1.0 to 1.2 with every action. Targets are RFC 9535 JSONPath.
- Honig reports a broken action with its index and skips it. The other actions still apply.
- `cargo honig generate --check` applies the overlays too, so a changed overlay makes the module stale.

## Generate several APIs in one crate

Your crate serves its own API and calls the API of a provider? Add one table per module:

```toml
[package.metadata.honig.api]
descriptions = ["own.yaml"]
client = false

[package.metadata.honig.billing]
descriptions = ["vendor/billing.yaml"]
server = false
operations = ["createInvoice", "getInvoice"]
```

Then declare each module with `mod api;` and `mod billing;`. `cargo honig init billing.yaml --module billing` adds the table of a second module for you.

- The table name is the module name. It must be a Rust identifier and not a keyword.
- The `honig` dependency needs the features of every module. One module with XML bodies needs the `xml` feature for the crate.
- Each module has its own types. Identical schemas in two descriptions are two types, so the two APIs can change independently. Write `From` impls between them where you need to.

`cargo honig generate` writes every module. `cargo honig generate billing` writes one. `validate` accepts a module name in the same way.

Want to see it for real? The `examples/shop` crate of the [tutorial](tutorial-server.md) has a second module, `shipping`. It's a client for the shipping provider of the shop.

## Use a workspace

Each member of a workspace keeps its own `[package.metadata.honig.<module>]` tables. Run the commands in the member or at the workspace root:

| Command at a virtual workspace root | Effect |
|---|---|
| `cargo honig generate` | Runs for every member with module tables. |
| `cargo honig generate -p shop` | Runs for the member `shop` only. |
| `cargo honig generate billing` | Runs for each member with the module `billing`. |

A member with `honig = { workspace = true }` still manages its own Honig features. The `[workspace.dependencies]` table of the root pins the version.

Next: [settings](settings.md).
