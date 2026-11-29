//! A browser client generated from a fixture and compiled for `wasm32`. `tests/regen.rs` keeps `tests/e2e` and
//! `examples/shop` fresh.

use std::path::Path;
use std::process::Command;

/// A browser client: client-only module with the `gloo-net` transport. It must
/// compile for `wasm32-unknown-unknown` (where futures are `!Send`). It must still
/// compile natively where the adapter is left out. It needs the wasm32 target:
/// `rustup target add wasm32-unknown-unknown`.
#[test]
#[ignore = "compiles generated crates"]
fn wasm_client() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = root.join("target").join("gen-tests").join("wasm-client");
    std::fs::remove_dir_all(&out).ok();
    let manifest = r#"[package]
name = "wasm-client"
version = "0.1.0"
edition = "2024"
publish = false

[dependencies]
serde = { version = "1", features = ["derive"] }
serde_json = "1"

[target.'cfg(target_arch = "wasm32")'.dependencies]
gloo-net = { version = "0.6", default-features = false, features = ["http"] }
"#;
    let opts = crate::emit::Options {
        server: false,
        tests: false,
        rust: crate::emit::rust::Options::default(),
        ..crate::emit::Options::default()
    };
    // Streams, OAuth flows and webhooks are the client paths that keep futures.
    let spec = root.join("tests").join("fixtures").join("v32").join("shop.yaml");
    let generated = crate::generate::generate(&spec, &opts).unwrap_or_else(|d| panic!("generation failed: {:?}", d.0));
    crate::disk::write_module(
        &out.join("src").join("api"),
        &out.join("src").join("api").join("mod.rs"),
        &generated.files,
    )
    .unwrap();
    std::fs::write(
        out.join("Cargo.toml"),
        super::common::with_runtime(manifest, &generated, &opts.rust.libs, &["gloo-net"]),
    )
    .unwrap();
    super::common::use_local_runtime(&out.join("Cargo.toml"));
    // `deny(warnings)`: a stray `+ Send` that refines the trait shows up as a lint.
    std::fs::write(
        out.join("src").join("lib.rs"),
        "#![deny(warnings)]\npub mod api;\n#[cfg(target_arch = \"wasm32\")]\npub fn client() -> api::Client<honig::browser::GlooTransport> {\n    api::Client::new(honig::browser::GlooTransport::new(\"/api\").expect(\"a base path\"))\n}\n",
    )
    .unwrap();
    for target in [Some("wasm32-unknown-unknown"), None] {
        let mut cmd = Command::new(env!("CARGO"));
        cmd.args(["check", "--quiet"])
            .current_dir(&out)
            .env("CARGO_TARGET_DIR", root.join("target").join("gen-tests").join("target"));
        if let Some(t) = target {
            cmd.args(["--target", t]);
        }
        let status = cmd.status().expect("cargo runs");
        assert!(status.success(), "wasm client does not compile for {}", target.unwrap_or("the host"));
    }
}

/// A binary that serves an API with webhooks and callbacks builds without warnings: it may serve only part of the API,
/// so its unused webhook and callback items are no dead code.
#[test]
#[ignore = "compiles generated crates"]
fn a_binary_server_builds_without_warnings() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = root.join("target").join("gen-tests").join("binary-server");
    std::fs::remove_dir_all(&out).ok();
    let manifest = "[package]\nname = \"binary-server\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n\
                    [dependencies]\nserde = { version = \"1\", features = [\"derive\"] }\nserde_json = \"1\"\n";
    let opts = crate::emit::Options {
        client: false,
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
    std::fs::write(out.join("src").join("main.rs"), "#![deny(warnings)]\nmod api;\nfn main() {}\n").unwrap();
    let status = Command::new(env!("CARGO"))
        .args(["check", "--quiet"])
        .current_dir(&out)
        .env("CARGO_TARGET_DIR", root.join("target").join("gen-tests").join("target"))
        .status()
        .expect("cargo runs");
    assert!(status.success(), "a binary server has warnings");
}

/// An `anyOf` whose branches each declare a property that the other lacks ties on a value of both. With
/// `keep_unknown_properties = true` the branch that it decodes as keeps the other's property too, so it encodes back
/// whole.
#[test]
#[ignore = "compiles generated crates"]
fn an_any_of_tie_keeps_every_member_with_keep_unknown_properties() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = root.join("target").join("gen-tests").join("any-of-tie");
    std::fs::remove_dir_all(&out).ok();
    let object = |extra: &str| serde_json::json!({"type": "object", "properties": {"name": {"type": "string"}, extra: {"type": "string"}}});
    let doc = serde_json::json!({"openapi": "3.2.0", "info": {"title": "t", "version": "1"}, "paths": {},
        "components": {"schemas": {"Listing": {"anyOf": [object("color"), object("price")]}}}});
    std::fs::create_dir_all(out.join("tests")).unwrap();
    let spec = out.join("openapi.json");
    std::fs::write(&spec, serde_json::to_vec(&doc).unwrap()).unwrap();
    let opts = crate::emit::Options { keep_unknown: true, tests: false, ..crate::emit::Options::default() };
    super::common::new_crate(&spec, &out, "any-of-tie", &opts);
    super::common::use_local_runtime(&out.join("Cargo.toml"));
    let test = r##"#[test]
fn a_tie_encodes_back_whole() {
    let text = r#"{"name":"Acacia honey","color":"black","price":"900"}"#;
    let listing: any_of_tie::api::types::Listing = serde_json::from_str(text).unwrap();
    let back: serde_json::Value = serde_json::to_value(&listing).unwrap();
    assert_eq!(back, serde_json::from_str::<serde_json::Value>(text).unwrap());
}
"##;
    std::fs::write(out.join("tests").join("tie.rs"), test).unwrap();
    let ran = Command::new(env!("CARGO"))
        .args(["test", "--quiet"])
        .current_dir(&out)
        .env("CARGO_TARGET_DIR", root.join("target").join("gen-tests").join("target"))
        .output()
        .expect("cargo runs");
    assert!(ran.status.success(), "{}{}", String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
}

/// Keywords beside a `$ref` to a checked type are checked on the value that it wraps, which the generated code reads
/// with `as_ref`: a checked type does not dereference to it.
#[test]
#[ignore = "compiles generated crates"]
fn keywords_beside_a_checked_type_check_its_value() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = root.join("target").join("gen-tests").join("beside-checked");
    std::fs::remove_dir_all(&out).ok();
    let doc = serde_json::json!({"openapi": "3.2.0", "info": {"title": "t", "version": "1"}, "paths": {},
        "components": {"schemas": {
            "Sku": {"type": "string", "maxLength": 10},
            "Quantity": {"type": "integer", "maximum": 100},
            "Line": {"type": "object", "required": ["sku", "quantity"], "properties": {
                "sku": {"$ref": "#/components/schemas/Sku", "minLength": 3},
                "quantity": {"$ref": "#/components/schemas/Quantity", "minimum": 1}}}}}});
    std::fs::create_dir_all(out.join("tests")).unwrap();
    let spec = out.join("openapi.json");
    std::fs::write(&spec, serde_json::to_vec(&doc).unwrap()).unwrap();
    let opts = crate::emit::Options { tests: false, ..crate::emit::Options::default() };
    super::common::new_crate(&spec, &out, "beside-checked", &opts);
    super::common::use_local_runtime(&out.join("Cargo.toml"));
    let test = r##"#[test]
fn both_rules_hold() {
    use beside_checked::api::types::Line;
    let line = |sku: &str, quantity: i64| serde_json::from_str::<Line>(&format!(r#"{{"sku":"{sku}","quantity":{quantity}}}"#));
    assert!(line("ACA-0042", 5).is_ok());
    assert!(line("AC", 5).is_err(), "minLength beside the $ref");
    assert!(line("ACA-0042-XL", 5).is_err(), "maxLength of Sku");
    assert!(line("ACA-0042", 0).is_err(), "minimum beside the $ref");
    assert!(line("ACA-0042", 101).is_err(), "maximum of Quantity");
}
"##;
    std::fs::write(out.join("tests").join("rules.rs"), test).unwrap();
    let ran = Command::new(env!("CARGO"))
        .args(["test", "--quiet"])
        .current_dir(&out)
        .env("CARGO_TARGET_DIR", root.join("target").join("gen-tests").join("target"))
        .output()
        .expect("cargo runs");
    assert!(ran.status.success(), "{}{}", String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
}

/// A `oneOf` decodes a JSON value as it decodes its text. Two branches that only an unpinned discriminator tells apart
/// both match `{"kind": "Jar", "glass": true}`, and only `Candle` matches `{"kind": "Jar", "glass": 5}`: `glass` is
/// undeclared there and a boolean in `Jar`.
#[test]
#[ignore = "compiles generated crates"]
fn a_one_of_decodes_a_value_as_its_text() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = root.join("target").join("gen-tests").join("one-of-value");
    std::fs::remove_dir_all(&out).ok();
    let kind = serde_json::json!({"type": "string"});
    let doc = serde_json::json!({"openapi": "3.2.0", "info": {"title": "t", "version": "1"}, "paths": {},
        "components": {"schemas": {
            "Item": {"oneOf": [{"$ref": "#/components/schemas/Candle"}, {"$ref": "#/components/schemas/Jar"}],
                "discriminator": {"propertyName": "kind"}},
            "Candle": {"type": "object", "required": ["kind"], "properties": {"kind": kind}},
            "Jar": {"type": "object", "required": ["kind"], "properties": {"kind": kind, "glass": {"type": "boolean"}}}}}});
    std::fs::create_dir_all(out.join("tests")).unwrap();
    let spec = out.join("openapi.json");
    std::fs::write(&spec, serde_json::to_vec(&doc).unwrap()).unwrap();
    let opts = crate::emit::Options { tests: false, ..crate::emit::Options::default() };
    super::common::new_crate(&spec, &out, "one-of-value", &opts);
    super::common::use_local_runtime(&out.join("Cargo.toml"));
    let test = r##"#[test]
fn text_and_value_agree() {
    use one_of_value::api::types::Item;
    for text in [r#"{"kind":"Jar","glass":5}"#, r#"{"kind":"Candle","glass":5}"#, r#"{"kind":"Jar","glass":true}"#] {
        let by_text = serde_json::from_str::<Item>(text).map_err(|e| e.to_string());
        let value: serde_json::Value = serde_json::from_str(text).unwrap();
        let by_value = serde_json::from_value::<Item>(value).map_err(|e| e.to_string());
        assert_eq!(by_text, by_value, "{text}");
    }
}
"##;
    std::fs::write(out.join("tests").join("agree.rs"), test).unwrap();
    let ran = Command::new(env!("CARGO"))
        .args(["test", "--quiet"])
        .current_dir(&out)
        .env("CARGO_TARGET_DIR", root.join("target").join("gen-tests").join("target"))
        .output()
        .expect("cargo runs");
    assert!(ran.status.success(), "{}{}", String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
}

/// A shared response with one schema in several media types is that type, encoded in the media type that `Accept`
/// chose: `XML` for `application/xml`, the first one for a media type of the success that it does not declare.
#[test]
#[ignore = "compiles generated crates"]
fn a_shared_response_goes_out_in_the_chosen_media_type() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = root.join("target").join("gen-tests").join("shared-media");
    std::fs::remove_dir_all(&out).ok();
    let product = serde_json::json!({"$ref": "#/components/schemas/Product"});
    let error = serde_json::json!({"$ref": "#/components/schemas/Error"});
    let doc = serde_json::json!({"openapi": "3.2.0", "info": {"title": "t", "version": "1"},
        "paths": {"/products/{id}": {"get": {"operationId": "getProduct",
            "parameters": [{"name": "id", "in": "path", "required": true, "schema": {"type": "integer"}}],
            "responses": {
                "200": {"description": "found", "content": {"application/json": {"schema": product},
                    "application/xml": {"schema": product}, "text/plain": {"schema": {"type": "string"}}}},
                "404": {"$ref": "#/components/responses/NotFound"}}}}},
        "components": {
            "responses": {"NotFound": {"description": "no such product",
                "content": {"application/json": {"schema": error}, "application/xml": {"schema": error}}}},
            "schemas": {
                "Product": {"type": "object", "required": ["name"], "properties": {"name": {"type": "string"}}},
                "Error": {"type": "object", "required": ["message"], "properties": {"message": {"type": "string"}}}}}});
    std::fs::create_dir_all(out.join("tests")).unwrap();
    let spec = out.join("openapi.json");
    std::fs::write(&spec, serde_json::to_vec(&doc).unwrap()).unwrap();
    let opts = crate::emit::Options { tests: false, ..crate::emit::Options::default() };
    super::common::new_crate(&spec, &out, "shared-media", &opts);
    super::common::use_local_runtime(&out.join("Cargo.toml"));
    let test = r#"use shared_media::api::{self, operations as ops, types};

struct Shop;

impl api::Api for Shop {
    fn error_response(rejection: api::Rejection) -> honig::Response {
        rejection.json(&types::Error::new(rejection.message()))
    }

    async fn get_product(&self, _: ops::get_product::Params, _: &api::Context<'_>) -> ops::get_product::Result {
        Ok(ops::get_product::Response::NotFound(types::Error::new("no such product".to_owned())))
    }
}

fn answer(accept: &str) -> (u16, String) {
    use honig::Service;
    let mut service = api::Server::new(Shop).into_service();
    let req = honig::http::Request::builder().uri("/products/7").header("accept", accept).body(String::new()).unwrap();
    let resp = honig::block_on(service.call(req)).unwrap();
    (resp.status().as_u16(), resp.headers()["content-type"].to_str().unwrap().to_owned())
}

#[test]
fn the_not_found_takes_the_chosen_media_type() {
    assert_eq!(answer("application/xml"), (404, "application/xml".to_owned()));
    assert_eq!(answer("application/json"), (404, "application/json".to_owned()));
    assert_eq!(answer("text/plain"), (404, "application/json".to_owned()), "the first one of the 404");
}
"#;
    std::fs::write(out.join("tests").join("media.rs"), test).unwrap();
    let ran = Command::new(env!("CARGO"))
        .args(["test", "--quiet"])
        .current_dir(&out)
        .env("CARGO_TARGET_DIR", root.join("target").join("gen-tests").join("target"))
        .output()
        .expect("cargo runs");
    assert!(ran.status.success(), "{}{}", String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
}

/// The date and time formats with `jiff`: a `time` keeps its offset and its leap second in `::honig::FullTime`.
#[test]
#[ignore = "compiles generated crates"]
fn jiff_dates() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = root.join("target").join("gen-tests").join("jiff-dates");
    std::fs::remove_dir_all(&out).ok();
    let manifest = r#"[package]
name = "jiff-dates"
version = "0.1.0"
edition = "2024"
publish = false

[dependencies]
serde = { version = "1", features = ["derive"] }
serde_json = "1"
jiff = { version = "1", features = ["serde"] }
"#;
    let doc = super::common::spec(
        "3.2.0",
        &serde_json::json!({}),
        &serde_json::json!({"schemas": {"Shift": {
            "type": "object",
            "required": ["day", "opens", "starts", "local", "ends"],
            "properties": {
                "day": {"type": "string", "format": "date"},
                "opens": {"type": "string", "format": "time"},
                "starts": {"type": "string", "format": "date-time"},
                "local": {"type": "string", "format": "date-time-local"},
                "ends": {"type": "string", "format": "time-local"},
            },
        }}}),
    );
    let libs = crate::settings::FormatLibs { jiff: true, ..Default::default() };
    let opts = crate::emit::Options {
        client: false,
        server: false,
        tests: false,
        rust: crate::emit::rust::Options { libs, ..Default::default() },
        ..crate::emit::Options::default()
    };
    let spec = super::common::write("jiff-dates", &doc, &[]);
    let generated = crate::generate::generate(&spec, &opts).unwrap_or_else(|d| panic!("generation failed: {:?}", d.0));
    let api = out.join("src").join("api");
    crate::disk::write_module(&api, &api.join("mod.rs"), &generated.files).unwrap();
    std::fs::write(out.join("Cargo.toml"), super::common::with_runtime(manifest, &generated, &opts.rust.libs, &[]))
        .unwrap();
    super::common::use_local_runtime(&out.join("Cargo.toml"));
    std::fs::write(
        out.join("src").join("lib.rs"),
        r##"#![deny(warnings)]
pub mod api;

#[test]
fn a_shift_keeps_every_offset_as_sent() {
    let text = r#"{"day":"2024-02-29","opens":"23:59:60Z","starts":"2024-02-29T08:30:06+02:00","local":"2024-02-29T08:30:06","ends":"17:00:00"}"#;
    let shift: api::types::Shift = serde_json::from_str(text).unwrap();
    assert!(shift.opens.leap_second);
    assert_eq!(shift.starts, "2024-02-29T06:30:06Z".parse::<jiff::Timestamp>().unwrap());
    assert_eq!(serde_json::to_value(&shift).unwrap()["opens"], "23:59:60Z");
    assert!(serde_json::from_str::<api::types::Shift>(&text.replace("23:59:60Z", "10:00:00")).is_err());
}
"##,
    )
    .unwrap();
    let status = Command::new(env!("CARGO"))
        .args(["test", "--quiet"])
        .current_dir(&out)
        .env("CARGO_TARGET_DIR", root.join("target").join("gen-tests").join("target"))
        .status()
        .expect("cargo runs");
    assert!(status.success(), "the jiff crate does not build or its test fails");
}

/// A library type accepts more than its format allows: `jiff` accepts `2024-06-19 08:30:06Z`, `uuid`
/// accepts `{...}`, `url` accepts a space and `ipnet` accepts `01.2.3.4/8`. Generated code checks the text first, in
/// every place a field can contain it.
#[test]
#[ignore = "compiles generated crates"]
fn library_types_read_only_their_format() {
    let types = Crate { paths: serde_json::json!({}), schemas: validated_schemas(), test: VALIDATED_TEST, http: false };
    let libs = crate::settings::FormatLibs { uuid: true, url: true, ipnet: true, jiff: true, ..Default::default() };
    let jiff = "jiff = { version = \"1\", features = [\"serde\"] }";
    build_validated("validated-jiff", jiff, libs, &types);
}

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
const VALIDATED_TEST: &str = r##"#![deny(warnings)]
pub mod api;

#[cfg(test)]
mod tests {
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
    for (good, bad) in [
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
        assert!(OK.contains(good), "{good}");
        if decodes(&OK.replace(good, bad)) {
            decoded.push(bad);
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

/// The description and the test of a generated crate. `http` generates its client and server too.
struct Crate<'a> {
    paths: serde_json::Value,
    schemas: serde_json::Value,
    test: &'a str,
    http: bool,
}

/// Generates `krate` with `libs` into a crate named `name` that depends on `lib` too, and runs its test.
fn build_validated(name: &str, lib: &str, libs: crate::settings::FormatLibs, krate: &Crate<'_>) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = root.join("target").join("gen-tests").join(name);
    std::fs::remove_dir_all(&out).ok();
    let manifest = format!(
        "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n[dependencies]\n\
         serde = {{ version = \"1\", features = [\"derive\"] }}\nserde_json = \"1\"\n{lib}\n\
         uuid = {{ version = \"1\", features = [\"serde\"] }}\nurl = {{ version = \"2\", features = [\"serde\"] }}\n\
         ipnet = {{ version = \"2\", features = [\"serde\"] }}\n"
    );
    let opts = crate::emit::Options {
        client: krate.http,
        server: krate.http,
        tests: false,
        rust: crate::emit::rust::Options { libs, ..Default::default() },
        ..crate::emit::Options::default()
    };
    let doc = super::common::spec("3.2.0", &krate.paths, &serde_json::json!({"schemas": krate.schemas}));
    let spec = super::common::write(name, &doc, &[]);
    let generated = crate::generate::generate(&spec, &opts).unwrap_or_else(|d| panic!("generation failed: {:?}", d.0));
    let api = out.join("src").join("api");
    crate::disk::write_module(&api, &api.join("mod.rs"), &generated.files).unwrap();
    let manifest = super::common::with_runtime(&manifest, &generated, &opts.rust.libs, &[]);
    std::fs::write(out.join("Cargo.toml"), manifest).unwrap();
    super::common::use_local_runtime(&out.join("Cargo.toml"));
    std::fs::write(out.join("src").join("lib.rs"), krate.test).unwrap();
    let status = Command::new(env!("CARGO"))
        .args(["test", "--quiet"])
        .current_dir(&out)
        .env("CARGO_TARGET_DIR", root.join("target").join("gen-tests").join("target"))
        .status()
        .expect("cargo runs");
    assert!(status.success(), "{name} does not build or its test fails");
}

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
            "responses": {"204": {"description": "Kept."}},
        }},
        "/days": {"post": {
            "operationId": "postDays",
            "requestBody": {"required": true, "content": {"application/jsonl": {"itemSchema": {"type": "string", "format": "date"}}}},
            "responses": {"204": {"description": "Kept."}, "422": {"description": "An item is not a date."}},
        }},
        "/log": {"get": {
            "operationId": "getLog",
            "responses": {"200": {
                "description": "One day per line.",
                "content": {"application/jsonl": {"itemSchema": {"type": "string", "format": "date"}}},
            }},
        }},
    })
}

/// Parameters and bodies of requests that are library types have their text matched against the format. Responses
/// are left to the library.
#[test]
#[ignore = "compiles generated crates"]
fn library_types_in_requests_read_only_their_format() {
    let http =
        Crate { paths: validated_paths(), schemas: serde_json::json!({}), test: VALIDATED_HTTP_TEST, http: true };
    let jiff = "jiff = { version = \"1\", features = [\"serde\"] }";
    let libs = crate::settings::FormatLibs { uuid: true, url: true, ipnet: true, jiff: true, ..Default::default() };
    build_validated("validated-http", jiff, libs, &http);
}

/// The test of the generated client and server: a request with text that only the library accepts fails. A response
/// with it is decoded.
const VALIDATED_HTTP_TEST: &str = r#"#![deny(warnings)]
pub mod api;

#[cfg(test)]
mod tests {
use super::api::{self, operations as ops};

const ID: &str = "01234567-89ab-4def-8123-456789abcdef";

struct Items;

impl api::Api for Items {

    async fn get_item(&self, _: ops::get_item::Params, _: &api::Context<'_>) -> Result<ops::get_item::Response, honig::ApiError> {
        Ok(ops::get_item::Response::Ok { body: "2024-06-19T08:30:06Z".parse().unwrap(), location: None })
    }

    async fn post_stamp(&self, _: ops::post_stamp::Params, _: &api::Context<'_>) -> Result<ops::post_stamp::Response, honig::ApiError> {
        Ok(ops::post_stamp::Response::NoContent)
    }

    async fn post_days(&self, p: ops::post_days::Params, _: &api::Context<'_>) -> Result<ops::post_days::Response, honig::ApiError> {
        Ok(match p.body.collect().await {
            Ok(_) => ops::post_days::Response::NoContent,
            Err(_) => ops::post_days::Response::UnprocessableEntity,
        })
    }

    async fn get_log(&self, _: ops::get_log::Params, _: &api::Context<'_>) -> Result<ops::get_log::Response, honig::ApiError> {
        Ok(ops::get_log::Response::Ok(honig::Items::List(vec![])))
    }
}

/// The status the server answers.
fn status(method: &str, uri: &str, header: Option<(&str, &str)>, body: &str) -> u16 {
    use honig::Service;
    let mut service = api::Server::new(Items).into_service();
    let ct = if uri == "/days" { "application/jsonl" } else { "application/json" };
    let mut req = honig::http::Request::builder().method(method).uri(uri).header("content-type", ct);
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
    expect(204, "POST", "/stamps", None, "\"2024-06-19T08:30:06Z\"");
    expect(400, "POST", "/stamps", None, "\"2024-06-19 08:30:06Z\"");
    expect(204, "POST", "/days", None, "\"2024-06-19\"\n\"2024-06-20\"\n");
    // The body is decoded as it arrives: the wrong item reaches the handler as an error, and it answers 422.
    expect(422, "POST", "/days", None, "\"2024-06-19\"\n\"20240620\"\n");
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
        let client = api::Client::new(Answer { content_type: "application/json", location, body });
        honig::block_on(client.get_item(ops::get_item::Params::new(ID.parse().unwrap()))).is_ok()
    };
    let streamed = |body: &'static str| {
        let client = api::Client::new(Answer { content_type: "application/jsonl", location: "/", body });
        honig::block_on(async {
            match client.get_log(ops::get_log::Params {}).await {
                Ok(honig::Streamed::Ok(items)) => honig::Items::Stream(items).collect().await.is_ok(),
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
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = root.join("target").join("gen-tests").join("declared-security");
    std::fs::remove_dir_all(&out).ok();
    std::fs::create_dir_all(&out).unwrap();
    let doc = super::common::spec(
        "3.2.0",
        &serde_json::json!({"/items": {"get": {"operationId": "listItems", "security": [{"key": []}],
            "responses": {"204": {"description": "Listed"}}}}}),
        &serde_json::json!({"securitySchemes": {"key": {"type": "apiKey", "in": "header", "name": "X-Key"}}}),
    );
    let spec = out.join("openapi.json");
    std::fs::write(&spec, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
    super::common::new_crate(&spec, &out, "declared-security", &crate::emit::Options::default());
    super::common::use_local_runtime(&out.join("Cargo.toml"));
    let build = |verify: &str| {
        let lib = format!(
            "pub mod api;\npub use api::*;\nstruct Shop;\nimpl api::Api for Shop {{\n    type Key = ();\n{verify}\n\
             async fn list_items(&self, _: api::operations::list_items::Params, \
             _: api::operations::list_items::Security<Self>,
             _: &api::Context<'_>) \
             -> Result<api::operations::list_items::Response, honig::ApiError> {{\n\
             Ok(api::operations::list_items::Response::NoContent)\n}}\n}}\n\
             pub fn service() -> impl Sized {{\n    api::Server::new(Shop).into_service()\n}}\n"
        );
        std::fs::write(out.join("src").join("lib.rs"), lib).unwrap();
        Command::new(env!("CARGO"))
            .args(["build", "--quiet"])
            .current_dir(&out)
            .env("CARGO_TARGET_DIR", root.join("target").join("gen-tests").join("target"))
            .output()
            .expect("cargo runs")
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
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = root.join("target").join("gen-tests").join("served-subset");
    std::fs::remove_dir_all(&out).ok();
    std::fs::create_dir_all(&out).unwrap();
    let spec = out.join("openapi.json");
    std::fs::write(&spec, serde_json::to_vec_pretty(&served_subset()).unwrap()).unwrap();
    let opts = crate::emit::Options {
        client: false,
        allow_unimplemented: true,
        operations: Some(vec!["createOrder".to_owned()]),
        ..crate::emit::Options::default()
    };
    super::common::new_crate(&spec, &out, "served-subset", &opts);
    super::common::use_local_runtime(&out.join("Cargo.toml"));
    let types = std::fs::read_to_string(out.join("src").join("api").join("types.rs")).unwrap();
    assert!(types.contains("pub struct Order"), "the served operation's body");
    assert!(!types.contains("Unused"), "only the operation that the server does not serve reaches `Unused`");
    let built = Command::new(env!("CARGO"))
        .args(["build", "--quiet"])
        .current_dir(&out)
        .env("CARGO_TARGET_DIR", root.join("target").join("gen-tests").join("target"))
        .output()
        .expect("cargo runs");
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
}

/// Three security sections: basic or `OAuth` 2.0 by scope with some operations anonymous, `OAuth` 2.0 by scope, and one
/// bearer scheme for every operation. Each generates a client and a server that compile without a warning.
#[test]
#[ignore = "compiles generated crates"]
fn security_shapes_compile() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for name in ["tracker", "accounting", "compute"] {
        let out = root.join("target").join("gen-tests").join(format!("security-{name}"));
        std::fs::remove_dir_all(&out).ok();
        std::fs::create_dir_all(&out).unwrap();
        let spec = out.join("openapi.yaml");
        std::fs::copy(root.join("tests").join("fixtures").join("security").join(format!("{name}.yaml")), &spec)
            .unwrap();
        super::common::new_crate(&spec, &out, &format!("security-{name}"), &crate::emit::Options::default());
        super::common::use_local_runtime(&out.join("Cargo.toml"));
        let built = Command::new(env!("CARGO"))
            .args(["check", "--quiet"])
            .current_dir(&out)
            .env("CARGO_TARGET_DIR", root.join("target").join("gen-tests").join("target"))
            .env("RUSTFLAGS", "-D warnings")
            .output()
            .expect("cargo runs");
        assert!(built.status.success(), "{name}: {}", String::from_utf8_lossy(&built.stderr));
    }
}
