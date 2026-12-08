# Layers

Honig uses tower layers as they are. The one new idea is where a layer goes: inside the server or outside it. In this example we build the router of the shop's internal API with a timeout and a rate limit inside, and CORS, a limit on every request and the address of the client behind a proxy outside. Then we send it requests and print what each layer does.

## Run it

```console
$ cargo run --package shop --example layers
cors:      200 for https://shop.example.com
full:      503 {"message":"service overloaded"}
write:     201 {"id":0,"kind":"jar","name":"Acacia honey"}
secret:    200 [{"id":0,"kind":"jar","name":"Acacia honey"}]
secret:    429 (Retry-After: 60) {"message":"rate limit exceeded"}
service:   200 [{"id":0,"kind":"jar","name":"Acacia honey"}]
203.0.113.7 204
203.0.113.7 429 (Retry-After: 60) {"message":"rate limit exceeded"}
203.0.113.8 204
```

## The program

The router and its layers are the module `layers` of the shop:

```rust
{{#include ../../../examples/shop/src/layers.rs}}
```

The program sends it requests:

```rust
{{#include ../../../examples/shop/examples/layers.rs}}
```

## Choose where a layer goes

```mermaid
flowchart LR
    request(["Request"]) --> outside
    subgraph outside["Outside: Router::layer"]
        subgraph server["The Honig server"]
            routing["Routing and credentials"] --> inside
            subgraph inside["Inside: operation_layer"]
                handler["Your handler"]
            end
        end
    end
```

`Server::operation_layer` adds a tower layer inside the server, between routing and the operations. `Router::layer` of axum adds one outside.

{{#include generated/operation-layer.md:5:}}

A rule of thumb: if the layer needs to know the operation or the sender, it goes inside. If it must see every request, it goes outside.

## Read the operation in a layer

An operation layer runs after routing and the credentials. Its request is an `api::OperationRequest<Shop>`, where `Shop` is your type that implements `Api`. It carries what the server found, and it dereferences to the HTTP request:

| You want | Call | See |
|---|---|---|
| The operation | `req.operation()` | `rate_limit` in the program |
| The credentials that the request presented | `api::server::credentials(&req)` | [Credentials in a layer](authentication.md#read-credentials-in-a-layer) |
| What your `verify_` methods returned | `req.verified()` | [Optional credentials](authentication.md#make-a-credential-optional) |
| A field in the wide event | `tracing::info!(tenant)` | [Observability](observability.md#add-your-own-fields) |
| The address of the client | `honig::peer(req.extensions())` | [Find the client behind a proxy](#find-the-client-behind-a-proxy) |
| The body, before the operation decodes it | `honig::read_body(&mut req).await` | [Verify a signature over the body](authentication.md#verify-a-signature-over-the-body) |

A layer outside the server finds none of these: it runs before routing.

## How the layers answer

| Layer | Where | Its failure |
|---|---|---|
| `TimeoutLayer`, `LoadShed`, `ConcurrencyLimit` | `operation_layer` | `503` in the error schema of the description. |
| A layer that returns `Err(api::ApiError)`, such as `rate_limit` | `operation_layer` | Its status and body, in the error schema. It runs before the body is consumed. |
| A layer outside that fails with an error and writes no answer, such as the full queue | `Router::layer` | `HandleErrorLayer` of axum catches the error, and `outer_error` builds the answer with `errors()`. A client decodes it as its typed error. |

`rate_limit` matches on `req.operation()`, the generated `ops::Operation` enum, so a write can cost more than a query. The `match` lists every operation, so a new operation stops this code compiling until you decide its cost.

`count_by_operation` serves any Honig server: it is generic over the `honig::Operation` trait, which every generated enum implements. `name()` gives a label such as `get_product`, and `route()` gives the path template.

## Find the client behind a proxy

Behind a reverse proxy every connection comes from the proxy, so `honig::peer` returns the address of the proxy. The proxy writes the address that it saw into `X-Forwarded-For`. A client can send that header too, so only you know which proxies to trust. A layer of yours decides and inserts the address that it found as a `honig::ClientAddr` extension. From then on `peer` returns that address.

The layer goes outside the server, so the address is there when your `verify_` methods and your operation layers run. Serve the router with `into_make_service_with_connect_info::<SocketAddr>()`, so that each request carries the address of its connection.

| Request | Address that `peer` returns |
|---|---|
| From the proxy with `X-Forwarded-For: 1.2.3.4, 203.0.113.7` | `203.0.113.7`. The proxy appended it. `1.2.3.4` is what the client claimed. |
| From any other address with `X-Forwarded-For: 1.2.3.4` | The address of the connection. The header counts for nothing. |

Next: [adapters](adapters.md).
