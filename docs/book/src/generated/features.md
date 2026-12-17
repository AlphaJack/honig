<!-- Generated from honig/Cargo.toml by src/tests/docs_pages.rs. Edit the source, not this file. -->

| Feature | Crate | Provides | Requirement |
|---|---|---|---|
| `client` | `tower-service` | The generated client: the `Transport` bound over tower services and `TowerTransport`; with `base64` also the `OAuth` 2.0 flows: token grants, device authorization, discovery and `Refreshing` | Required for the client |
| `server` | `tower-service` | The generated server: a tower `Service`, routing, conditional requests and a `tracing` span per request | Required for the server |
| `reqwest` | `reqwest` | `ReqwestTransport`: async client with streaming bodies | For this library |
| `reqwest-middleware` | `reqwest-middleware` | `ReqwestMiddlewareTransport`: retries, tracing and caching from your middleware stack | For this library |
| `ureq` | `ureq` | `UreqTransport`: blocking client | For this library |
| `gloo-net` | `gloo-net` | `GlooTransport`: browser `fetch` on `wasm32` only | For this library |
| `axum` | `axum` | The address of the client from the `ConnectInfo` of axum | For this library |
| `tracing-opentelemetry` | `opentelemetry` | W3C Trace Context: `traceparent` and `tracestate` | For this library |
| `jiff` | `jiff` | `date-time`, `date`, `date-time-local` and `time-local` as `jiff` types, and `FullTime` in them | For these types |
| `uuid` | `uuid` | `uuid` as `uuid::Uuid` | For these types |
| `url` | `url` | `uri` as `url::Url` | For these types |
| `ipnet` | `ipnet` | `ipv4-cidr` and `ipv6-cidr` as `ipnet` networks | For these types |
| `idn` | `idna` | The formats `email`, `idn-email`, `hostname` and `idn-hostname` | Required by the description |
| `pattern` | `corvus-regex-ecma262` | `pattern` and `patternProperties` (ECMA-262) | Required by the description |
| `pkce` | `hmac-sha256` | `Pkce`, `authorization_url` and `exchange_code`: the OAuth 2.0 authorization code flow; outside wasm32 `Pkce::new` makes a verifier from OS randomness | Required by the description |
| `base64` | `encodify` | Binary data in JSON (`format: byte`, `contentEncoding`, `base64url`), `http basic` credentials and `multipart/*` bodies and parts | Required by the description |
| `websockets` | `sha1_smol` | WebSocket (RFC 6455) sockets over any HTTP version, with no runtime: the request body brings the peer's frames and the response body takes this end's; not on wasm32, where a browser opens sockets only through its own API | Required by the description |
| `hyper` | `hyper` | WebSocket over HTTP/1.1 under hyper or axum: `hyper_upgrades` turns the upgraded connection into the bodies of the socket | For this library |
| `xml` | `quick-xml` | XML bodies and parts | Required by the description |
| `simd` | `sonic-rs` | SIMD for large JSON bodies with `sonic-rs` (`x86_64` and `aarch64`); UTF-8 checks, base64 and multipart boundaries use SIMD with or without it | For large JSON bodies |
