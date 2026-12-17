//! The `tests` module that each fixture generates, compiled here and not in a test build of the
//! library: the library of `e2e` has no tests of its own, so it compiles once.
#![expect(clippy::allow_attributes, reason = "each fixture trips a different part of what its root file allows")]

use std::path::Path;

/// One module per fixture with examples: its `api` and its `tests`, as the library would compile them.
macro_rules! fixtures {
    ($($fixture:ident => $api:literal,)*) => {
        $(
            #[path = $api]
            #[allow(
                clippy::type_complexity,
                clippy::too_many_lines,
                reason = "the root file of each fixture allows them, and this module stands in for that file"
            )]
            mod $fixture {
                pub(crate) use e2e::$fixture::api::*;
                mod tests;
            }
        )*
        const FIXTURES: &[&str] = &[$(stringify!($fixture)),*];
    };
}

fixtures! {
    asyncapi_order_feed => "../../src/asyncapi_order_feed/api",
    asyncapi_price_feed => "../../src/asyncapi_price_feed/api",
    v30_edge => "../../src/v30_edge/api",
    v32_coverage => "../../src/v32_coverage/api",
    v32_spec_examples => "../../src/v32_spec_examples/api",
    v32_spec_xml => "../../src/v32_spec_xml/api",
    v32_validation => "../../src/v32_validation/api",
    v32_xml => "../../src/v32_xml/api",
}

/// Every fixture that generates `tests` is listed above.
#[test]
#[expect(clippy::disallowed_methods, reason = "lists the fixtures on disk")]
fn every_fixture_with_examples_is_compiled_here() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut found: Vec<String> = std::fs::read_dir(&src)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|dir| dir.join("api").join("tests.rs").exists())
        .map(|dir| dir.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    found.sort();
    assert_eq!(found, FIXTURES);
}
