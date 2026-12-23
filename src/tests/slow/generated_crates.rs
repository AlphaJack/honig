//! Generated crates compiled and tested on their own. `tests/regen.rs` keeps `tests/e2e` and `examples/shop` fresh.

use crate::settings::ServerSettings;
use std::path::Path;
use std::process::Command;

/// The empty folder of the generated crate `name`, under the target folder.
fn fresh(name: impl AsRef<Path>) -> std::path::PathBuf {
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("gen-tests").join(name);
    std::fs::remove_dir_all(&out).ok();
    out
}

/// `cargo <verb> --quiet` in the crate at `out`, with the target folder that every generated crate shares.
fn cargo(verb: &str, out: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO"));
    cmd.args([verb, "--quiet"])
        .current_dir(out)
        .env("CARGO_TARGET_DIR", Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("gen-tests").join("target"));
    cmd
}

/// A binary that serves an API with webhooks and callbacks builds without warnings: it may serve only part of the API,
/// so its unused webhook and callback items are no dead code, and what its handlers call is no dead code either.
#[test]
#[ignore = "compiles generated crates"]
fn a_binary_server_builds_without_warnings() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = fresh("binary-server");
    let manifest = "[package]\nname = \"binary-server\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n\
                    [dependencies]\nserde = { version = \"1\", features = [\"derive\"] }\nserde_json = \"1\"\n";
    let opts = crate::emit::Options {
        client: None,
        tests: false,
        rust: crate::emit::rust::Options { binary: true, ..Default::default() },
        ..crate::emit::Options::default()
    };
    let spec = root.join("tests").join("fixtures").join("v32").join("webhooks.yaml");
    let generated = crate::generate::generate(&spec, &opts).unwrap_or_else(|d| panic!("generation failed: {:?}", d.0));
    let api = out.join("src").join("api");
    crate::disk::write_module(&api, &api.join("mod.rs"), &generated.files).unwrap();
    std::fs::write(out.join("Cargo.toml"), super::common::with_runtime(manifest, &generated, &opts.rust.libs, &[]))
        .unwrap();
    super::common::use_local_runtime(&out.join("Cargo.toml"));
    std::fs::write(out.join("src").join("main.rs"), BINARY_SERVER).unwrap();
    let status = cargo("check", &out).status().expect("cargo runs");
    assert!(status.success(), "a binary server has warnings");
}

/// The coverage description, with its client and a server that implements no operation, builds in a binary that
/// denies `unused` and the lints of `tests/e2e`.
#[test]
#[ignore = "compiles generated crates"]
fn the_coverage_description_builds_in_a_strict_binary() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = fresh("strict-binary");
    let manifest = "[package]\nname = \"strict-binary\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n\
                    [dependencies]\nserde = { version = \"1\", features = [\"derive\"] }\nserde_json = \"1\"\n";
    let opts = crate::emit::Options {
        server: Some(ServerSettings { allow_unimplemented: true }),
        tests: false,
        rust: crate::emit::rust::Options { binary: true, ..Default::default() },
        ..crate::emit::Options::default()
    };
    let spec = root.join("tests").join("fixtures").join("v32").join("coverage.yaml");
    let generated = crate::generate::generate(&spec, &opts).unwrap_or_else(|d| panic!("generation failed: {:?}", d.0));
    let api = out.join("src").join("api");
    crate::disk::write_module(&api, &api.join("mod.rs"), &generated.files).unwrap();
    std::fs::write(out.join("Cargo.toml"), super::common::with_runtime(manifest, &generated, &opts.rust.libs, &[]))
        .unwrap();
    super::common::use_local_runtime(&out.join("Cargo.toml"));
    let strict = ["warnings", "unused"].iter().chain(crate::fixtures::LINTS);
    let lints: Vec<&str> = strict.copied().collect();
    let main = format!("#![deny({})]\n{STRICT_BINARY}", lints.join(", "));
    std::fs::write(out.join("src").join("main.rs"), main).unwrap();
    let built = cargo("clippy", &out).output().expect("cargo runs");
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
}

/// The coverage description passes the lints of `tests/e2e` in a private module of a library too. Clippy leaves the
/// public functions of a public module alone.
#[test]
#[ignore = "compiles generated crates"]
fn the_coverage_description_builds_in_a_private_module() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = fresh("private-module");
    let manifest = "[package]\nname = \"private-module\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n\
                    [dependencies]\nserde = { version = \"1\", features = [\"derive\"] }\nserde_json = \"1\"\n";
    let opts = crate::emit::Options { tests: false, ..crate::emit::Options::default() };
    let spec = root.join("tests").join("fixtures").join("v32").join("coverage.yaml");
    let generated = crate::generate::generate(&spec, &opts).unwrap_or_else(|d| panic!("generation failed: {:?}", d.0));
    let api = out.join("src").join("api");
    crate::disk::write_module(&api, &api.join("mod.rs"), &generated.files).unwrap();
    std::fs::write(out.join("Cargo.toml"), super::common::with_runtime(manifest, &generated, &opts.rust.libs, &[]))
        .unwrap();
    super::common::use_local_runtime(&out.join("Cargo.toml"));
    let lib = format!("//! The coverage description.\n#![deny({})]\nmod api;\n", crate::fixtures::LINTS.join(", "));
    std::fs::write(out.join("src").join("lib.rs"), lib).unwrap();
    let built = cargo("clippy", &out).output().expect("cargo runs");
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
}

/// A binary that serves a channel of text and binary messages, and has no client, uses every item of `channels.rs`
/// and passes the lints of `tests/e2e`.
#[test]
#[ignore = "compiles generated crates"]
fn a_binary_socket_server_builds_without_warnings() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = fresh("binary-socket-server");
    let manifest = "[package]\nname = \"binary-socket-server\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n\
                    [dependencies]\nserde = { version = \"1\", features = [\"derive\"] }\nserde_json = \"1\"\n";
    let opts = crate::emit::Options {
        client: None,
        tests: false,
        rust: crate::emit::rust::Options { binary: true, ..Default::default() },
        ..crate::emit::Options::default()
    };
    let spec = root.join("tests").join("fixtures").join("asyncapi").join("shelf-labels.yaml");
    let generated = crate::generate::generate(&spec, &opts).unwrap_or_else(|d| panic!("generation failed: {:?}", d.0));
    let api = out.join("src").join("api");
    crate::disk::write_module(&api, &api.join("mod.rs"), &generated.files).unwrap();
    std::fs::write(out.join("Cargo.toml"), super::common::with_runtime(manifest, &generated, &opts.rust.libs, &[]))
        .unwrap();
    super::common::use_local_runtime(&out.join("Cargo.toml"));
    let strict = ["warnings", "unused"].iter().chain(crate::fixtures::LINTS);
    let lints: Vec<&str> = strict.copied().collect();
    let main = format!("#![deny({})]\n{BINARY_SOCKET_SERVER}", lints.join(", "));
    std::fs::write(out.join("src").join("main.rs"), main).unwrap();
    let built = cargo("clippy", &out).output().expect("cargo runs");
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
}

/// `main.rs` of the socket server: it answers each label text with its bytes and each print with its store and SKU.
const BINARY_SOCKET_SERVER: &str = r#"//! A server of the shelf labels.
mod api;

use std::future::{Future, ready};

use honig::websocket::{CloseCode, CloseFrame};

/// The shop.
struct Printer;

impl api::Api for Printer {
    type LabelsSocket = api::operations::labels_socket::Sender;

    fn labels_socket(
        &self,
        req: api::operations::labels_socket::Request,
    ) -> impl Future<Output = Result<api::operations::labels_socket::Sender, api::ApiError>> + Send {
        ready(Ok(req.sender))
    }

    async fn receive_label_text(
        &self,
        sender: &mut api::operations::labels_socket::Sender,
        text: String,
    ) -> Result<(), CloseFrame> {
        sender
            .send_label_image(honig::Bytes::from(text))
            .await
            .map_err(|closed| CloseFrame::new(CloseCode::GOING_AWAY, closed.to_string()))
    }

    type PrintsSocket = String;

    fn prints_socket(
        &self,
        req: api::operations::prints_socket::Request,
    ) -> impl Future<Output = Result<String, api::ApiError>> + Send {
        ready(Ok(req.params.store))
    }

    fn receive_print(
        &self,
        store: &mut String,
        print: api::types::Print,
    ) -> impl Future<
        Output = Result<
            api::channels::PrintsServerMessage,
            honig::websocket::Close<api::channels::PrintsServerMessage>,
        >,
    > + Send {
        let label = format!("{store} {}", print.sku);
        ready(Ok(api::channels::PrintsServerMessage::Printed(honig::Bytes::from(label))))
    }
}

fn main() {
    let _server = api::Server::new(Printer);
}
"#;

/// `main.rs` of the strict binary: its `Api` serves no operation and refuses every credential.
const STRICT_BINARY: &str = r"//! A server of the coverage description.
mod api;

/// The shop.
struct Shop;

impl api::Api for Shop {
    type Bearer = ();
    type ApiKey = ();
    type Oauth2 = ();

    fn error_response(rejection: api::RejectedRequest) -> honig::Response {
        rejection.text(rejection.message())
    }
}

fn main() {
    drop(api::Server::new(Shop).into_service());
}
";

/// `main.rs` of the binary server: a handler answers through a generic `From`, and the webhooks go unused.
const BINARY_SERVER: &str = r#"#![deny(warnings)]
mod api;

use api::operations as ops;

struct Shop;

struct Refusal {
    reason: String,
}

impl Refusal {
    fn reason(&self) -> &str {
        &self.reason
    }
}

impl From<Refusal> for ops::subscribe::Response {
    fn from(refusal: Refusal) -> Self {
        assert!(!refusal.reason().is_empty());
        Self::Created
    }
}

fn answer<R: From<Refusal>>(result: Result<R, Refusal>) -> Result<R, api::ApiError> {
    Ok(result.unwrap_or_else(R::from))
}

impl api::Api for Shop {
    async fn subscribe(&self, req: ops::subscribe::Request) -> Result<ops::subscribe::Response, api::ApiError> {
        let callback = req.params.body.callback_url;
        if callback.as_str().starts_with("https:") {
            return answer(Ok(ops::subscribe::Response::Created));
        }
        answer(Err(Refusal { reason: format!("{} is not https", callback.as_str()) }))
    }
}

fn main() {
    drop(api::Server::new(std::sync::Arc::new(Shop)).into_service());
}
"#;

/// A schema of every date and time format: with `jiff`, a `time` keeps its offset and its leap second in
/// `::honig::FullTime`.
fn shift_schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "required": ["day", "opens", "starts", "local", "ends"],
        "properties": {
            "day": {"type": "string", "format": "date"},
            "opens": {"type": "string", "format": "time"},
            "starts": {"type": "string", "format": "date-time"},
            "local": {"type": "string", "format": "date-time-local"},
            "ends": {"type": "string", "format": "time-local"},
        },
    })
}

/// The test of the dates of the generated crate.
const SHIFT_TEST: &str = r##"#[cfg(test)]
mod dates {
use super::api;

#[test]
fn a_shift_keeps_every_offset_as_sent() {
    let text = r#"{"day":"2024-02-29","opens":"23:59:60Z","starts":"2024-02-29T08:30:06+02:00","local":"2024-02-29T08:30:06","ends":"17:00:00"}"#;
    let shift: api::types::Shift = serde_json::from_str(text).unwrap();
    assert!(shift.opens.leap_second);
    assert_eq!(shift.starts, "2024-02-29T06:30:06Z".parse::<jiff::Timestamp>().unwrap());
    assert_eq!(serde_json::to_value(&shift).unwrap()["opens"], "23:59:60Z");
    assert!(serde_json::from_str::<api::types::Shift>(&text.replace("23:59:60Z", "10:00:00")).is_err());
}
}
"##;

/// A struct with a checked format in every place a field can contain one: itself, `Option`, `::honig::Nullable`, a
/// list, a tuple, an array, an alias, the undeclared properties, a union branch and a newtype.
fn validated_schemas() -> serde_json::Value {
    serde_json::json!({
        "Stamp": {"type": "string", "format": "date-time"},
        "ByKind": {"oneOf": [{"type": "string", "format": "date-time"}, {"type": "integer"}]},
        "SameKind": {"oneOf": [{"type": "string", "format": "date-time"}, {"type": "string", "format": "uuid"}]},
        "Rec": {
            "type": "array",
            "prefixItems": [
                {"type": "string", "format": "date"},
                {"oneOf": [{"$ref": "#/components/schemas/Rec"}, {"type": "null"}]},
            ],
            "items": false,
            "minItems": 2,
        },
        "Validated": {
            "type": "object",
            "required": ["at", "id", "maybe_at"],
            "properties": {
                "at": {"type": "string", "format": "date-time"},
                "id": {"type": "string", "format": "uuid"},
                "maybe_at": {"type": ["string", "null"], "format": "date-time"},
                "home": {"type": "string", "format": "uri"},
                "net": {"type": "string", "format": "ipv4-cidr"},
                "day": {"type": ["string", "null"], "format": "date"},
                "clock": {"type": "string", "format": "time-local"},
                "local": {"type": "string", "format": "date-time-local"},
                "seen": {"type": "array", "items": {"type": "string", "format": "date-time"}},
                "pair": {
                    "type": "array",
                    "prefixItems": [{"type": "string", "format": "date"}, {"type": "integer"}],
                    "items": false,
                    "minItems": 2,
                },
                "two": {"type": "array", "items": {"type": "string", "format": "date"}, "minItems": 2, "maxItems": 2},
                "stamp": {"$ref": "#/components/schemas/Stamp"},
                "by_kind": {"$ref": "#/components/schemas/ByKind"},
                "same_kind": {"$ref": "#/components/schemas/SameKind"},
                "rec": {"$ref": "#/components/schemas/Rec"},
            },
            "additionalProperties": {"type": "string", "format": "date"},
        },
    })
}

/// The test of the generated crate: each place refuses a text that its library alone would accept.
const VALIDATED_TEST: &str = r##"#[cfg(test)]
mod types {
use super::api;

const OK: &str = r#"{"at":"2024-06-19T08:30:06Z","id":"01234567-89ab-4def-8123-456789abcdef","maybe_at":null,
"home":"https://example.com/a","net":"192.168.0.0/24","day":"2024-06-19","clock":"08:30:06",
"local":"2024-06-19T08:30:06","seen":["2024-06-19T08:30:06Z"],"pair":["2024-06-19",1],
"two":["2024-06-19","2024-06-20"],"stamp":"2024-06-19T08:30:06Z","extra":"2024-06-19",
"by_kind":"2024-06-19T08:30:06Z","same_kind":"01234567-89ab-4def-8123-456789abcdef","rec":["2024-06-19",null]}"#;

/// Decodes `json` as a server decodes a request and a client a response: the text of library types is matched
/// against its format.
fn decodes(json: &str) -> bool {
    serde_json::from_str::<api::types::Validated>(json).is_ok()
}

/// jiff accepts a space in a `date-time`. Decoding refuses it before jiff parses it, on either side.
#[test]
fn text_that_the_library_reads_but_the_format_refuses_does_not_decode() {
    let spaced = OK.replace("\"at\":\"2024-06-19T08:30:06Z\"", "\"at\":\"2024-06-19 08:30:06Z\"");
    assert!(serde_json::from_str::<api::types::Validated>(&spaced).is_err());
}

#[test]
fn every_place_checks_its_text() {
    assert!(decodes(OK), "{:?}", serde_json::from_str::<api::types::Validated>(OK).err());
    assert!(decodes(&OK.replace("08:30:06Z\",\"id", "08:30:06.1234567891Z\",\"id")), "more than 9 fraction digits");
    let mut decoded = vec![];
    for (valid, invalid) in [
        ("\"at\":\"2024-06-19T08:30:06Z\"", "\"at\":\"2024-06-19 08:30:06Z\""),
        ("\"maybe_at\":null", "\"maybe_at\":\"2024-06-19T08:30:06+0100\""),
        ("\"id\":\"01234567-89ab-4def-8123-456789abcdef\"", "\"id\":\"{01234567-89ab-4def-8123-456789abcdef}\""),
        ("\"home\":\"https://example.com/a\"", "\"home\":\"https://example.com/a b\""),
        ("\"net\":\"192.168.0.0/24\"", "\"net\":\"192.168.000.0/24\""),
        ("\"day\":\"2024-06-19\"", "\"day\":\"+2024-06-19\""),
        ("\"clock\":\"08:30:06\"", "\"clock\":\"08:30\""),
        ("\"local\":\"2024-06-19T08:30:06\"", "\"local\":\"2024-06-19 08:30:06\""),
        ("\"seen\":[\"2024-06-19T08:30:06Z\"]", "\"seen\":[\"2024-06-19T08:30Z\"]"),
        ("\"pair\":[\"2024-06-19\",1]", "\"pair\":[\"2024-6-9\",1]"),
        ("\"two\":[\"2024-06-19\",\"2024-06-20\"]", "\"two\":[\"2024-06-19\",\"20240620\"]"),
        ("\"stamp\":\"2024-06-19T08:30:06Z\"", "\"stamp\":\"2024-06-19T08:30:06+01\""),
        ("\"extra\":\"2024-06-19\"", "\"extra\":\"2024-06-19T00:00:00\""),
        ("\"by_kind\":\"2024-06-19T08:30:06Z\"", "\"by_kind\":\"2024-06-19 08:30:06Z\""),
        ("\"rec\":[\"2024-06-19\",null]", "\"rec\":[\"20240619\",null]"),
    ] {
        assert!(OK.contains(valid), "{valid}");
        if decodes(&OK.replace(valid, invalid)) {
            decoded.push(invalid);
        }
    }
    assert!(decoded.is_empty(), "decoded: {decoded:?}");
}

/// A branch of an untagged union accepts only its own format. Text that no branch accepts does not decode.
#[test]
fn an_untagged_branch_checks_its_text() {
    use api::types::SameKind;
    let pick = |s: &str| serde_json::from_str::<SameKind>(s);
    assert!(matches!(pick("\"2024-06-19T08:30:06Z\""), Ok(SameKind::DateTime(_))));
    assert!(matches!(pick("\"01234567-89ab-4def-8123-456789abcdef\""), Ok(SameKind::Uuid(_))));
    assert!(pick("\"2024-06-19 08:30:06Z\"").is_err());
    assert!(pick("\"{01234567-89ab-4def-8123-456789abcdef}\"").is_err());
}
}
"##;

/// Operations whose parameters, bodies and response headers are library types.
fn validated_paths() -> serde_json::Value {
    serde_json::json!({
        "/items/{id}": {"get": {
            "operationId": "getItem",
            "parameters": [
                {"name": "id", "in": "path", "required": true, "schema": {"type": "string", "format": "uuid"}},
                {"name": "since", "in": "query", "schema": {"type": "string", "format": "date-time"}},
                {"name": "X-Day", "in": "header", "schema": {"type": "string", "format": "date"}},
                {"name": "days", "in": "query", "schema": {"type": "array", "items": {"type": "string", "format": "date"}}},
            ],
            "responses": {"200": {
                "description": "The time of the item.",
                "headers": {"Location": {"schema": {"type": "string", "format": "uri"}}},
                "content": {"application/json": {"schema": {"type": "string", "format": "date-time"}}},
            }},
        }},
        "/stamps": {"post": {
            "operationId": "postStamp",
            "requestBody": {"required": true, "content": {"application/json": {"schema": {"type": "string", "format": "date-time"}}}},
            "responses": {"200": {
                "description": "The stamp it kept.",
                "content": {"application/json": {"schema": {"type": "string", "format": "date-time"}}},
            }},
        }},
        "/days": {"post": {
            "operationId": "postDays",
            "requestBody": {"required": true, "content": {"application/jsonl": {"itemSchema": {"type": "string", "format": "date"}}}},
            "responses": {"204": {"description": "Kept."}, "422": {"description": "An item is not a date."}},
        }},
        "/log": {"get": {
            "operationId": "getLog",
            "parameters": [
                {"name": "from", "in": "query", "required": true, "schema": {"type": "string", "format": "date"}},
            ],
            "responses": {"200": {
                "description": "One day per line.",
                "content": {"application/jsonl": {"itemSchema": {"type": "string", "format": "date"}}},
            }},
        }},
    })
}

/// A library type accepts more than its format allows: `jiff` accepts `2024-06-19 08:30:06Z`, `uuid` accepts `{...}`,
/// `url` accepts a space and `ipnet` accepts `01.2.3.4/8`. Generated code checks the text first, in every place a
/// field can contain it and in the parameters and bodies of requests. Responses are left to the library. One crate
/// tests all of it, so it compiles once.
#[test]
#[ignore = "compiles generated crates"]
fn library_types_read_only_their_format() {
    let out = fresh("validated");
    let manifest = "[package]\nname = \"validated\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n\
                    [dependencies]\nserde = { version = \"1\", features = [\"derive\"] }\nserde_json = \"1\"\n\
                    jiff = { version = \"1\", features = [\"serde\"] }\n\
                    uuid = { version = \"1\", features = [\"serde\"] }\n\
                    url = { version = \"2\", features = [\"serde\"] }\n\
                    ipnet = { version = \"2\", features = [\"serde\"] }\n";
    let libs = crate::settings::FormatLibs { uuid: true, url: true, ipnet: true, jiff: true, ..Default::default() };
    let opts = crate::emit::Options {
        tests: false,
        rust: crate::emit::rust::Options { libs, ..Default::default() },
        ..crate::emit::Options::default()
    };
    let mut schemas = validated_schemas();
    schemas["Shift"] = shift_schema();
    let doc = super::common::spec("3.2.0", &validated_paths(), &serde_json::json!({"schemas": schemas}));
    let generated =
        super::common::generate(&doc, &[], &opts).unwrap_or_else(|d| panic!("generation failed: {:?}", d.0));
    let api = out.join("src").join("api");
    crate::disk::write_module(&api, &api.join("mod.rs"), &generated.files).unwrap();
    let manifest = super::common::with_runtime(manifest, &generated, &opts.rust.libs, &[]);
    std::fs::write(out.join("Cargo.toml"), manifest).unwrap();
    super::common::use_local_runtime(&out.join("Cargo.toml"));
    let lib = format!("#![deny(warnings)]\npub mod api;\n\n{VALIDATED_TEST}{VALIDATED_HTTP_TEST}{SHIFT_TEST}");
    std::fs::write(out.join("src").join("lib.rs"), lib).unwrap();
    let status = cargo("test", &out).status().expect("cargo runs");
    assert!(status.success(), "the validated crate does not build or its test fails");
}

/// The test of the generated client and server: a request with text that only the library accepts fails. A response
/// with it is decoded.
const VALIDATED_HTTP_TEST: &str = r#"#[cfg(test)]
mod http {
use super::api::{self, operations as ops};

const ID: &str = "01234567-89ab-4def-8123-456789abcdef";

struct Items;

impl api::Api for Items {

    async fn get_item(&self, req: ops::get_item::Request) -> Result<ops::get_item::Response, api::ApiError> {
        let body = req.params.since.unwrap_or_else(|| "2024-06-19T08:30:06Z".parse().unwrap());
        Ok(ops::get_item::Response::Ok { body, location: None })
    }

    async fn post_stamp(&self, req: ops::post_stamp::Request) -> Result<ops::post_stamp::Response, api::ApiError> {
        Ok(ops::post_stamp::Response::Ok(req.params.body))
    }

    async fn post_days(&self, req: ops::post_days::Request) -> Result<ops::post_days::Response, api::ApiError> {
        Ok(match req.params.body.collect().await {
            Ok(_) => ops::post_days::Response::NoContent,
            Err(_) => ops::post_days::Response::UnprocessableEntity,
        })
    }

    async fn get_log(&self, req: ops::get_log::Request) -> Result<ops::get_log::Response, api::ApiError> {
        Ok(ops::get_log::Response::Ok(honig::Items::from(vec![req.params.from])))
    }
}

/// The status the server answers.
fn status(method: &str, uri: &str, header: Option<(&str, &str)>, body: &str) -> u16 {
    use honig::Service;
    let mut service = api::Server::new(Items).into_service();
    let ct = if uri == "/days" { "application/jsonl" } else { "application/json" };
    let mut req =
        honig::http::Request::builder().method(method).uri(uri).header("host", "localhost").header("content-type", ct);
    if let Some((name, value)) = header {
        req = req.header(name, value);
    }
    let req = req.body(body.to_owned()).unwrap();
    honig::block_on(service.call(req)).unwrap().status().as_u16()
}

#[test]
fn the_server_checks_parameters_and_bodies() {
    let item = format!("/items/{ID}");
    let mut wrong = vec![];
    let mut expect = |want: u16, method: &str, uri: &str, header: Option<(&str, &str)>, body: &str| {
        let got = status(method, uri, header, body);
        if got != want {
            wrong.push(format!("{method} {uri} {header:?} {body}: {got}, not {want}"));
        }
    };
    expect(200, "GET", &item, None, "");
    expect(400, "GET", "/items/%7B01234567-89ab-4def-8123-456789abcdef%7D", None, "");
    expect(200, "GET", &format!("{item}?since=2024-06-19T08:30:06Z"), None, "");
    expect(400, "GET", &format!("{item}?since=2024-06-19%2008:30:06Z"), None, "");
    expect(200, "GET", &item, Some(("x-day", "2024-06-19")), "");
    expect(400, "GET", &item, Some(("x-day", "20240619")), "");
    expect(200, "GET", &format!("{item}?days=2024-06-19&days=2024-06-20"), None, "");
    expect(400, "GET", &format!("{item}?days=2024-06-19&days=20240620"), None, "");
    expect(200, "POST", "/stamps", None, "\"2024-06-19T08:30:06Z\"");
    expect(400, "POST", "/stamps", None, "\"2024-06-19 08:30:06Z\"");
    expect(204, "POST", "/days", None, "\"2024-06-19\"\n\"2024-06-20\"\n");
    // The body is decoded as it arrives: the wrong item reaches the handler as an error, and it answers 422.
    expect(422, "POST", "/days", None, "\"2024-06-19\"\n\"20240620\"\n");
    expect(200, "GET", "/log?from=2024-06-19", None, "");
    expect(400, "GET", "/log?from=20240619", None, "");
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A transport that answers every request with one response.
#[derive(Clone)]
struct Answer {
    content_type: &'static str,
    location: &'static str,
    body: &'static str,
}

impl honig::Service<honig::Request> for Answer {
    type Response = honig::Response;
    type Error = std::convert::Infallible;
    type Future = std::future::Ready<Result<honig::Response, std::convert::Infallible>>;

    fn poll_ready(&mut self, _: &mut std::task::Context<'_>) -> std::task::Poll<Result<(), Self::Error>> {
        std::task::Poll::Ready(Ok(()))
    }

    fn call(&mut self, _: honig::Request) -> Self::Future {
        let response = honig::http::Response::builder()
            .status(200)
            .header("content-type", self.content_type)
            .header("location", self.location)
            .body(honig::Body::from(self.body))
            .unwrap();
        std::future::ready(Ok(response))
    }
}

/// A client checks the text before its library parses it, as the server does: jiff accepts a space and url accepts one
/// too, but the formats refuse them.
#[test]
fn the_client_reads_only_what_the_format_allows() {
    let item = |location: &'static str, body: &'static str| {
        let client = api::Client::new("", Answer { content_type: "application/json", location, body }).unwrap();
        honig::block_on(client.get_item(ops::get_item::Params::new(ID.parse().unwrap()))).is_ok()
    };
    let streamed = |body: &'static str| {
        let client = api::Client::new("", Answer { content_type: "application/jsonl", location: "/", body }).unwrap();
        let from: jiff::civil::Date = "2024-06-19".parse().unwrap();
        let params = ops::get_log::builders::Params { from }.build().unwrap();
        honig::block_on(async {
            match client.get_log(params).await {
                Ok(honig::Streamed::Stream(mut items)) => {
                    let mut decoded = true;
                    while let Some(item) = items.recv().await {
                        decoded &= item.is_ok();
                    }
                    decoded
                }
                _ => false,
            }
        })
    };
    let read = [
        item("https://example.com/a", "\"2024-06-19 08:30:06Z\""),
        item("https://example.com/a b", "\"2024-06-19T08:30:06Z\""),
        streamed("\"2024-06-19\"\n\"20240620\"\n"),
    ];
    let what = "a space in a date-time, a space in a URL, a date without hyphens as it arrives";
    assert_eq!(read, [false; 3], "{what}");
}
}
"#;

/// An API whose operations declare `security` has one `verify_` method per scheme in its `Api`: a present key alone
/// proves nothing. An `Api` without it does not compile, and the error says which one is missing.
#[test]
#[ignore = "compiles generated crates"]
fn declared_security_needs_a_verify_method() {
    let out = fresh("declared-security");
    std::fs::create_dir_all(&out).unwrap();
    let doc = super::common::spec(
        "3.2.0",
        &serde_json::json!({"/items": {"get": {"operationId": "listItems", "security": [{"key": []}],
            "responses": {"204": {"description": "Listed"}}}}}),
        &serde_json::json!({"securitySchemes": {"key": {"type": "apiKey", "in": "header", "name": "X-Key"}}}),
    );
    let spec = out.join("openapi.json");
    std::fs::write(&spec, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
    let opts = crate::emit::Options { client: None, ..crate::emit::Options::default() };
    super::common::new_crate(&spec, &out, "declared-security", &opts);
    super::common::use_local_runtime(&out.join("Cargo.toml"));
    let build = |verify: &str| {
        let lib = format!(
            "pub mod api;\npub use api::*;\nstruct Shop;\nimpl api::Api for Shop {{\n    type Key = ();\n{verify}\n\
             async fn list_items(&self, \
             _: api::operations::list_items::Request<Self>) \
             -> Result<api::operations::list_items::Response, honig::ApiError> {{\n\
             Ok(api::operations::list_items::Response::NoContent)\n}}\n}}\n\
             pub fn service() -> impl Sized {{\n    api::Server::new(Shop).into_service()\n}}\n"
        );
        std::fs::write(out.join("src").join("lib.rs"), lib).unwrap();
        cargo("check", &out).output().expect("cargo runs")
    };
    let unchecked = build("");
    let stderr = String::from_utf8_lossy(&unchecked.stderr);
    assert!(!unchecked.status.success(), "an `Api` that checks no credential builds");
    assert!(stderr.contains("missing: `verify_key`"), "{stderr}");
    let checked = build(
        "async fn verify_key(&self, key: &str, _: &honig::Request) -> Result<Option<()>, honig::ApiError> { \
         Ok((key == \"secret\").then_some(())) }",
    );
    assert!(checked.status.success(), "{}", String::from_utf8_lossy(&checked.stderr));
}

/// A description for a server of one operation: its body checks reach types only through `not`, `if`/`then` and
/// `contains`. Another operation, which the server does not serve, is the only one that refers to `Unused`.
fn served_subset() -> serde_json::Value {
    super::common::spec(
        "3.2.0",
        &serde_json::json!({
            "/orders": {"post": {"operationId": "createOrder",
                "requestBody": {"required": true, "content": {"application/json": {"schema": {"$ref": "#/components/schemas/Order"}}}},
                "responses": {"204": {"description": "Created"}}}},
            "/reports": {"get": {"operationId": "getReport",
                "responses": {"200": {"description": "A report", "content": {"application/json": {"schema": {"$ref": "#/components/schemas/Unused"}}}}}}}
        }),
        &serde_json::json!({"schemas": {
            "Order": {
                "type": "object",
                "required": ["lines"],
                "properties": {
                    "lines": {"type": "array", "items": {"type": "integer"}, "contains": {"$ref": "#/components/schemas/Positive"}},
                    "code": {"type": "string", "not": {"$ref": "#/components/schemas/Reserved"}}
                },
                "if": {"$ref": "#/components/schemas/Rush"},
                "then": {"$ref": "#/components/schemas/Express"}
            },
            "Positive": {"type": "integer", "minimum": 1},
            "Reserved": {"type": "string", "enum": ["admin", "root"]},
            "Rush": {"type": "object", "required": ["rush"], "properties": {"rush": {"const": true}}},
            "Express": {"type": "object", "required": ["courier"], "properties": {"courier": {"type": "string"}}},
            "Unused": {"type": "object", "properties": {"title": {"type": "string"}}}
        }}),
    )
}

/// A server for a subset of the operations contains only the types that they reach, also those that only its checks
/// reach. It builds, and a type that no served operation reaches is left out.
#[test]
#[ignore = "compiles generated crates"]
fn a_server_for_some_operations_holds_the_types_they_reach() {
    let out = fresh("served-subset");
    std::fs::create_dir_all(&out).unwrap();
    let spec = out.join("openapi.json");
    std::fs::write(&spec, serde_json::to_vec_pretty(&served_subset()).unwrap()).unwrap();
    let opts = crate::emit::Options {
        client: None,
        server: Some(ServerSettings { allow_unimplemented: true }),
        operations: Some(crate::settings::Selection {
            ids: vec!["createOrder".to_owned()],
            ..crate::settings::Selection::default()
        }),
        ..crate::emit::Options::default()
    };
    super::common::new_crate(&spec, &out, "served-subset", &opts);
    super::common::use_local_runtime(&out.join("Cargo.toml"));
    let types = std::fs::read_to_string(out.join("src").join("api").join("types.rs")).unwrap();
    assert!(types.contains("pub struct Order"), "the served operation's body");
    assert!(!types.contains("Unused"), "only the operation that the server does not serve reaches `Unused`");
    let built = cargo("check", &out).output().expect("cargo runs");
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
}

/// The coverage description builds as a server alone: honig then has its `server` feature and not its `client` one.
#[test]
#[ignore = "compiles generated crates"]
fn a_server_without_a_client_builds() {
    let out = fresh("server-only");
    std::fs::create_dir_all(&out).unwrap();
    let spec = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join("v32").join("coverage.yaml");
    let opts = crate::emit::Options {
        client: None,
        server: Some(ServerSettings { allow_unimplemented: true }),
        ..crate::emit::Options::default()
    };
    super::common::new_crate(&spec, &out, "server-only", &opts);
    super::common::use_local_runtime(&out.join("Cargo.toml"));
    let built = cargo("check", &out).output().expect("cargo runs");
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
}

/// What `cargo check` prints for `spec`, generated as the module of a binary whose server implements no operation,
/// in a crate that denies warnings. `None` when it builds clean.
fn binary_warnings(name: &str, spec: &Path) -> Option<String> {
    let out = fresh(name);
    let manifest = format!(
        "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n\
         [dependencies]\nserde = {{ version = \"1\", features = [\"derive\"] }}\nserde_json = \"1\"\n"
    );
    let opts = crate::emit::Options {
        server: Some(ServerSettings { allow_unimplemented: true }),
        tests: false,
        rust: crate::emit::rust::Options { binary: true, ..Default::default() },
        ..crate::emit::Options::default()
    };
    let generated = crate::generate::generate(spec, &opts).unwrap_or_else(|d| panic!("generation failed: {:?}", d.0));
    let api = out.join("src").join("api");
    crate::disk::write_module(&api, &api.join("mod.rs"), &generated.files).unwrap();
    std::fs::write(out.join("Cargo.toml"), super::common::with_runtime(&manifest, &generated, &opts.rust.libs, &[]))
        .unwrap();
    super::common::use_local_runtime(&out.join("Cargo.toml"));
    std::fs::write(out.join("src").join("main.rs"), "#![deny(warnings)]\nmod api;\n\nfn main() {}\n").unwrap();
    let built = cargo("check", &out).env("CARGO_TERM_COLOR", "never").output().expect("cargo runs");
    (!built.status.success()).then(|| String::from_utf8_lossy(&built.stderr).into_owned())
}

/// A description whose only credentials carry no value, such as mutual TLS, builds as a binary.
#[test]
#[ignore = "compiles generated crates"]
fn a_binary_of_schemes_without_a_value_builds_without_warnings() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures");
    for version in ["oai-v31", "oai-v32"] {
        let spec = fixtures.join(version).join("pass").join("mega.yaml");
        assert_eq!(binary_warnings(&format!("binary-mega-{version}"), &spec), None, "{version}");
    }
}

/// A field whose enum the binary keeps private builds without a `private_interfaces` warning.
#[test]
#[ignore = "compiles generated crates"]
fn a_binary_of_a_private_nested_enum_builds_without_warnings() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join("v32");
    for name in ["spec-examples", "validation"] {
        let spec = fixtures.join(format!("{name}.yaml"));
        assert_eq!(binary_warnings(&format!("binary-{name}"), &spec), None, "{name}");
    }
}

/// A security scheme that no operation requires builds without an unused import, with and without operations.
#[test]
#[ignore = "compiles generated crates"]
fn a_scheme_that_no_operation_requires_builds_without_warnings() {
    let key = serde_json::json!({"type": "apiKey", "in": "header", "name": "X-Key"});
    let account = serde_json::json!({"type": "oauth2", "flows": {"clientCredentials": {
        "tokenUrl": "https://auth.example.com/token", "scopes": {"orders:read": "Read orders"},
    }}});
    let orders = serde_json::json!({"/orders": {"get": {
        "operationId": "listOrders", "responses": {"204": {"description": "No orders"}},
    }}});
    let none = serde_json::json!({});
    let mut warnings = vec![];
    for (name, paths, scheme) in [
        ("unrequired-scopes", &orders, &account),
        ("unrequired-key-alone", &none, &key),
        ("unrequired-scopes-alone", &none, &account),
    ] {
        let out = fresh(name);
        std::fs::create_dir_all(&out).unwrap();
        let spec = out.join("openapi.json");
        let doc = super::common::spec("3.2.0", paths, &serde_json::json!({"securitySchemes": {"account": scheme}}));
        std::fs::write(&spec, doc.to_string()).unwrap();
        super::common::new_crate(&spec, &out, name, &crate::emit::Options::default());
        super::common::use_local_runtime(&out.join("Cargo.toml"));
        // A binary allows `unused_imports`, a library does not.
        std::fs::write(out.join("src").join("lib.rs"), "#![deny(warnings)]\npub mod api;\n").unwrap();
        let built = cargo("check", &out).env("CARGO_TERM_COLOR", "never").output().expect("cargo runs");
        if !built.status.success() {
            warnings.push(String::from_utf8_lossy(&built.stderr).into_owned());
        }
    }
    assert!(warnings.is_empty(), "{}", warnings.join("\n"));
}
