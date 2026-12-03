//! Types: structs built from their required properties and strings that only a valid value can be.

use honig::EmailStr;
use shop::api::internal::{self as api, types};

/// `new` and the builder make the same value.
#[test]
fn a_struct_starts_from_its_required_properties() -> Result<(), shop::api::internal::BuildError> {
    // ANCHOR: new
    let honey = types::JarRequest {
        sku: Some("ACA-0042".try_into()?),
        raw: Some(true),
        ..types::JarRequest::new("Acacia honey")
    };
    // ANCHOR_END: new
    assert_eq!(honey, types::JarRequest::builder().name("Acacia honey").sku("ACA-0042").raw(true).build()?);
    Ok(())
}

/// A union is an enum: one variant per branch around the struct of that branch. `into` wraps a branch, and a property
/// that every branch has reads without a `match`.
#[test]
fn a_union_wraps_the_struct_of_its_branch() -> Result<(), shop::api::internal::BuildError> {
    // ANCHOR: union
    let honey = types::JarRequest::builder().name("Acacia honey").sku("ACA-0042").build()?;
    let product: types::ProductRequest = honey.into();
    assert_eq!(product.name(), "Acacia honey");
    // ANCHOR_END: union
    // ANCHOR: union-match
    use types::ProductRequest;
    let raw = match &product {
        ProductRequest::Jar(jar) => jar.raw,
        ProductRequest::Course(_) => None,
    };
    // ANCHOR_END: union-match
    assert_eq!(raw, None);
    Ok(())
}

/// A product moves out of its request with the ID that the server chose, field by field as a handler would write it.
#[test]
fn a_product_is_built_from_its_request() {
    let request = types::JarRequest { raw: Some(true), ..types::JarRequest::new("Acacia honey") };
    let by_hand = types::Product::Jar(types::Jar { raw: Some(true), ..types::Jar::new(7, "Acacia honey".to_owned()) });
    assert_eq!(types::Product::from_request(types::ProductRequest::Jar(request), 7), by_hand);
}

/// A struct literal and a decoded text make the same value as the builder.
#[test]
fn a_literal_and_a_decoded_text_make_the_same_value() -> Result<(), Box<dyn std::error::Error>> {
    let built = types::JarRequest::builder().name("Acacia honey").sku("ACA-0042").raw(true).build()?;
    // ANCHOR: literal
    let honey = types::JarRequest {
        kind: types::JarKind,
        name: "Acacia honey".to_owned(),
        raw: Some(true),
        sku: Some("ACA-0042".try_into()?),
    };
    // ANCHOR_END: literal
    assert_eq!(honey, built);
    // ANCHOR: decode
    let text = r#"{"kind": "jar", "name": "Acacia honey", "raw": true, "sku": "ACA-0042"}"#;
    let honey: types::JarRequest = serde_json::from_str(text)?;
    // ANCHOR_END: decode
    assert_eq!(honey, built);
    let off_pattern = r#"{"kind": "jar", "name": "Acacia honey", "sku": "acacia"}"#;
    assert!(serde_json::from_str::<types::JarRequest>(off_pattern).is_err());
    Ok(())
}

#[test]
fn try_into_builds_a_checked_field() -> Result<(), shop::api::internal::BuildError> {
    // ANCHOR: try-into
    let honey = types::JarRequest { sku: Some("ACA-0042".try_into()?), ..types::JarRequest::new("Acacia honey") };
    // ANCHOR_END: try-into
    assert_eq!(honey.sku.as_ref().map(types::JarSku::as_str), Some("ACA-0042"));
    Ok(())
}

/// `try_into`, `parse` and `build` fail with one error type: a function that mixes them needs one `?` each and no
/// `Box<dyn Error>`.
#[test]
fn every_way_to_build_a_value_fails_with_build_error() {
    fn honey(sku: &str) -> Result<types::JarRequest, shop::api::internal::BuildError> {
        let sku: types::JarSku = sku.parse()?;
        let checked: types::JarSku = sku.as_str().try_into()?;
        types::JarRequest::builder().name("Acacia honey").sku(checked).build()
    }
    assert!(honey("ACA-0042").is_ok());
    let e = honey("acacia").expect_err("not the pattern");
    assert!(e.to_string().contains("does not match"), "{e}");
}

#[test]
fn a_pattern_string_is_checked_when_it_is_made() -> Result<(), Box<dyn std::error::Error>> {
    // ANCHOR: pattern
    let sku = types::JarSku::try_from("ACA-0042")?; // checks `^[A-Z]{3}-[0-9]{4}$`
    assert!(types::JarSku::try_from("acacia").is_err());
    println!("{}", sku.as_str());
    // ANCHOR_END: pattern
    Ok(())
}

#[test]
fn an_email_is_checked_when_it_is_made() -> Result<(), Box<dyn std::error::Error>> {
    // ANCHOR: email
    let to = EmailStr::try_from("ann@example.com")?;
    assert!(honig::EmailStr::try_from("ann").is_err());
    println!("{}", to.as_str());
    // ANCHOR_END: email
    assert_eq!(to.as_str().len(), "ann@example.com".len());
    assert_eq!(to, "ann@example.com");
    Ok(())
}

/// A builder parses each field and returns the first one that does not parse, with its pointer.
#[test]
fn a_builder_needs_one_question_mark() -> Result<(), Box<dyn std::error::Error>> {
    // ANCHOR: builder
    let honey = types::JarRequest::builder().name("Acacia honey").sku("ACA-0042").raw(true).build()?;
    // ANCHOR_END: builder
    assert_eq!(honey.sku.as_ref().map(types::JarSku::as_str), Some("ACA-0042"));
    let err =
        types::JarRequest::builder().name("Acacia honey").sku("acacia").build().expect_err("a SKU off its pattern");
    assert_eq!(err.to_string(), "/sku: does not match `^[A-Z]{3}-[0-9]{4}$`");
    Ok(())
}

// ANCHOR: nullable
/// What a course says about its seats. The property is optional and nullable, so it has three states.
fn seats(product: &types::Course) -> String {
    match product.seats {
        api::Nullable::Absent => "not stated".to_owned(),
        api::Nullable::Null => "no limit".to_owned(),
        api::Nullable::Value(left) => format!("{left} left"),
    }
}
// ANCHOR_END: nullable

#[test]
fn an_optional_nullable_property_has_three_states() {
    let decoded = |json: &str| seats(&serde_json::from_str(json).unwrap());
    assert_eq!(decoded(r#"{"id": 1, "kind": "course", "name": "Beekeeping course"}"#), "not stated");
    assert_eq!(decoded(r#"{"id": 1, "kind": "course", "name": "Beekeeping course", "seats": null}"#), "no limit");
    assert_eq!(decoded(r#"{"id": 1, "kind": "course", "name": "Beekeeping course", "seats": 3}"#), "3 left");
}

#[test]
fn an_enum_has_one_variant_per_listed_value() -> Result<(), api::BuildError> {
    // ANCHOR: enum
    let event = types::ProductEventEvent::try_from("created")?;
    assert_eq!(event, types::ProductEventEvent::Created);
    assert_eq!(event.as_str(), "created");
    assert!(types::ProductEventEvent::try_from("renamed").is_err());
    // ANCHOR_END: enum
    Ok(())
}

#[test]
fn a_checked_value_behaves_as_its_value() -> Result<(), api::BuildError> {
    // ANCHOR: checked-use
    let sku = types::JarSku::try_from("ACA-0042")?;
    assert_eq!(sku, "ACA-0042"); // compares with a `&str`
    assert!(sku.as_str().starts_with("ACA"));
    let text: String = sku.into_inner();

    let limit = types::ListProductsLimit::try_from(20)?;
    assert!(limit < 50); // compares with its number
    let number: i32 = limit.get();
    // ANCHOR_END: checked-use
    assert_eq!((text.as_str(), number), ("ACA-0042", 20));
    Ok(())
}
