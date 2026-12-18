//! The tests of the generated code, as one binary: a change to the runtime or the generator links one binary. Each
//! allocation test is a binary of its own for its global allocator.

mod malformed;
mod support;
#[path = "support/wide_events.rs"]
mod wide_events;

mod asyncapi_checkout;
mod asyncapi_live_orders;
mod asyncapi_order_feed;
mod asyncapi_price_feed;
mod asyncapi_restocks;
mod asyncapi_shelf_labels;
mod asyncapi_stock_alerts;
#[path = "documented_examples/main.rs"]
mod documented_examples;
#[path = "internal/main.rs"]
mod internal;
#[path = "public/main.rs"]
mod public;
mod request_future_size;
mod v20_collection_formats;
mod v30_edge;
#[path = "v32_catalog/main.rs"]
mod v32_catalog;
mod v32_conditional;
mod v32_conformance;
mod v32_coverage;
mod v32_download;
mod v32_formats;
mod v32_generics;
mod v32_lambda;
mod v32_lenient;
mod v32_mtls;
mod v32_multipart;
mod v32_named_formats;
mod v32_routing;
mod v32_scopes;
mod v32_security;
mod v32_sse_items;
mod v32_styles;
mod v32_text_bodies;
mod v32_uploads;
mod v32_validation;
mod v32_webhooks;
mod v32_wide;
mod v32_xml;
mod warehouse;
mod websocket_upgrade;

/// `autotests = false` builds no test file on its own: each is a module here or a test target in `Cargo.toml`.
#[test]
#[expect(clippy::disallowed_methods, reason = "lists the test files")]
fn every_test_file_is_built() {
    let root = include_str!("generated.rs");
    let manifest = include_str!("../Cargo.toml");
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut skipped: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter_map(|path| match path.extension() {
            Some(ext) if ext == "rs" => path.file_stem().map(|stem| stem.to_string_lossy().into_owned()),
            None if path.join("main.rs").exists() => path.file_name().map(|name| name.to_string_lossy().into_owned()),
            _ => None,
        })
        .filter(|name| !root.contains(&format!("mod {name};")) && !manifest.contains(&format!("name = \"{name}\"")))
        .collect();
    skipped.sort();
    assert!(skipped.is_empty(), "declare these in tests/generated.rs: {skipped:?}");
}
