# Descriptions and modules

Each table `[package.metadata.honig.<module>]` of your `Cargo.toml` is one generated module. `cargo honig init openapi.yaml` writes the table of the module `api`:

```toml
[package.metadata.honig.api]
descriptions = ["openapi.yaml"]
client = true
server = true
```

[Settings](settings.md) lists every setting. This page explains the tasks that need more than one line.

## Generate only the client or only the server

`client` and `server` each accept `true`, `false` or a table. A table turns that half on and sets its options:

| Value | What is generated | Ideal for |
|---|---|---|
| `client = true` | A strict client. It refuses a response that does not fit the description. | A server that follows its description. |
| `client = { allow_unknown_values = true }` | A lenient client whose responses accept values that are not listed in the description. See [Types](types.md#values-that-the-description-does-not-list). | Compatibility with new values introduced in future API revisions. |
| `client = false` | No client. | A crate that only serves the API. |
| `server = true` | A strict server that must implement every operation. | A complete implementation of the description. |
| `server = { allow_unimplemented = true }` | A server where a missing `Api` method answers `501 Not Implemented`. | A partial implementation. Each method that you write still has the full types of its operation. |
| `server = false` | No server. | A crate that only calls the API. |

## Generate a subset of the operations

`operations` keeps only the listed operations by their `operationId`:

```toml
[package.metadata.honig.api]
descriptions = ["openapi.yaml"]
operations = ["getOrder"]
```

The setting applies to the client and the server. The module contains only the types that the listed operations reach.

## Merge several root documents

Some APIs (e.g. Matrix) describe themselves in many complete documents, one per area. A `*` matches the files of a directory:

```toml
[package.metadata.honig.api]
descriptions = ["specs/*.yaml"]
```

Honig bundles each file against its own directory and upgrades it to OpenAPI 3.2 alone. Then the paths, webhooks, components and tags merge into one module. These rules apply:

- Same host: files whose one server differs only in its path share the host. The base path of each file moves into its paths. `/login` under `/api/client/v3` becomes `/api/client/v3/login`. One base URL of the client then serves every operation.
- Different hosts: the files keep their servers on their path items.
- Conflicts: one method of one path in two files is an error. One component name with two different values is an error too.

Overlays apply to the merged document.

## Patch a description with overlays

An [Overlay](https://spec.openapis.org/overlay/latest.html) changes a description that you do not own without editing the description itself.
Add the overlays in the module table:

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

- Overlays apply in the listed order to the description as written. This happens before Honig bundles the `$ref`s.
- Honig supports Overlay 1.0 to 1.2 with every action: `update`, `remove`, `copy` and the reusable actions under `components.actions`.
- Targets are RFC 9535 JSONPath.
- Honig reports a broken action with its index and skips it. The other actions still apply.
- `cargo honig generate --check` applies the overlays too. A changed overlay makes the module stale.

## Generate several APIs in one crate

A crate can serve its own API and call other APIs. Add one table per module:

```toml
[package.metadata.honig.api]
descriptions = ["own.yaml"]
client = false

[package.metadata.honig.billing]
descriptions = ["vendor/billing.yaml"]
server = false
operations = ["createInvoice", "getInvoice"]
```

Then declare each module with `mod api;` and `mod billing;`.

- The table name is the module name. It must be a Rust identifier and not a keyword.
- The generated code of a module depends only on its description and its table.
- The `honig` dependency needs the features of every module. One module with XML bodies needs the `xml` feature for the crate.
- Each module has its own types. Identical schemas in two descriptions are two types, so the two APIs can change independently. Write `From` impls between the types.

`cargo honig init billing.yaml --module billing` adds the table of a second module.

`cargo honig generate` writes every module. `cargo honig generate billing` writes one module and still checks the features of all modules. `validate` accepts a module name in the same way.

The `examples/shop` crate of the [tutorial](tutorial-server.md) has a second module, `supplier`, that is a client for a book supplier.

## Use a workspace

Each member of a workspace keeps its own `[package.metadata.honig.<module>]` tables. Run the commands in the member or at the workspace root:

| Command at a virtual workspace root | Effect |
|---|---|
| `cargo honig generate` | Runs for every member with module tables. |
| `cargo honig generate -p shop` | Runs for the member `shop` only. |
| `cargo honig generate billing` | Runs for each member with the module `billing`. |

A member with `honig = { workspace = true }` still manages its own Honig features. The `[workspace.dependencies]` table of the root pins the version.
