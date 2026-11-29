//! Types: structs built from their required properties and strings that only a valid value can be.

use e2e::v32_catalog::api::{self, types};

/// `new` and the builder make the same value.
#[test]
fn a_struct_starts_from_its_required_properties() -> Result<(), e2e::v32_catalog::api::BuildError> {
    // ANCHOR: new
    let lamp = types::PhysicalRequest {
        sku: Some("LMP-0042".try_into()?),
        fragile: Some(true),
        ..types::PhysicalRequest::new("Desk lamp".to_owned())
    };
    // ANCHOR_END: new
    assert_eq!(lamp, types::PhysicalRequest::builder().name("Desk lamp").sku("LMP-0042").fragile(true).build()?);
    Ok(())
}

/// A union is an enum: one variant per branch around the struct of that branch.
#[test]
fn a_union_wraps_the_struct_of_its_branch() -> Result<(), e2e::v32_catalog::api::BuildError> {
    // ANCHOR: union
    let lamp = types::PhysicalRequest::builder().name("Desk lamp").sku("LMP-0042").build()?;
    let product = types::ProductRequest::Physical(lamp);
    let name = match &product {
        types::ProductRequest::Physical(physical) => &physical.name,
        types::ProductRequest::Digital(digital) => &digital.name,
    };
    // ANCHOR_END: union
    assert_eq!(name, "Desk lamp");
    Ok(())
}

/// A struct literal and a decoded text make the same value as the builder.
#[test]
fn a_literal_and_a_decoded_text_make_the_same_value() -> Result<(), Box<dyn std::error::Error>> {
    let built = types::PhysicalRequest::builder().name("Desk lamp").sku("LMP-0042").fragile(true).build()?;
    // ANCHOR: literal
    let lamp = types::PhysicalRequest {
        kind: types::PhysicalKind,
        name: "Desk lamp".to_owned(),
        fragile: Some(true),
        sku: Some("LMP-0042".try_into()?),
    };
    // ANCHOR_END: literal
    assert_eq!(lamp, built);
    // ANCHOR: decode
    let text = r#"{"kind": "physical", "name": "Desk lamp", "fragile": true, "sku": "LMP-0042"}"#;
    let lamp: types::PhysicalRequest = serde_json::from_str(text)?;
    // ANCHOR_END: decode
    assert_eq!(lamp, built);
    let off_pattern = r#"{"kind": "physical", "name": "Desk lamp", "sku": "lamp"}"#;
    assert!(serde_json::from_str::<types::PhysicalRequest>(off_pattern).is_err());
    Ok(())
}

#[test]
fn try_into_builds_a_checked_field() -> Result<(), e2e::v32_catalog::api::BuildError> {
    // ANCHOR: try-into
    let lamp = types::PhysicalRequest {
        sku: Some("LMP-0042".try_into()?),
        ..types::PhysicalRequest::new("Desk lamp".to_owned())
    };
    // ANCHOR_END: try-into
    assert_eq!(lamp.sku.as_deref(), Some("LMP-0042"));
    Ok(())
}

/// `try_into`, `parse` and `build` fail with one error type: a function that mixes them needs one `?` each and no
/// `Box<dyn Error>`.
#[test]
fn every_way_to_build_a_value_fails_with_build_error() {
    fn lamp(sku: &str) -> Result<types::PhysicalRequest, e2e::v32_catalog::api::BuildError> {
        let sku: types::PhysicalSku = sku.parse()?;
        let checked: types::PhysicalSku = sku.as_str().try_into()?;
        types::PhysicalRequest::builder().name("Desk lamp").sku(checked).build()
    }
    assert!(lamp("LMP-0042").is_ok());
    let e = lamp("lamp").expect_err("not the pattern");
    assert!(e.to_string().contains("does not match"), "{e}");
}

#[test]
fn a_pattern_string_is_checked_when_it_is_made() -> Result<(), Box<dyn std::error::Error>> {
    // ANCHOR: pattern
    let sku = types::PhysicalSku::try_from("LMP-0042")?; // checks `^[A-Z]{3}-[0-9]{4}$`
    assert!(types::PhysicalSku::try_from("lamp").is_err());
    println!("{}", sku.as_str());
    // ANCHOR_END: pattern
    Ok(())
}

#[test]
fn an_email_is_checked_when_it_is_made() -> Result<(), Box<dyn std::error::Error>> {
    // ANCHOR: email
    let to = honig::EmailStr::try_from("ann@example.com")?;
    assert!(honig::EmailStr::try_from("ann").is_err());
    println!("{}", to.as_str());
    // ANCHOR_END: email
    // It derefs to `str`, as every checked text does.
    assert_eq!(to.len(), "ann@example.com".len());
    assert_eq!(to, "ann@example.com");
    Ok(())
}

/// A builder parses each field and returns the first one that does not parse, with its pointer.
#[test]
fn a_builder_needs_one_question_mark() -> Result<(), Box<dyn std::error::Error>> {
    // ANCHOR: builder
    let lamp = types::PhysicalRequest::builder().name("Desk lamp").sku("LMP-0042").fragile(true).build()?;
    // ANCHOR_END: builder
    assert_eq!(lamp.sku.as_ref().map(types::PhysicalSku::as_str), Some("LMP-0042"));
    let err =
        types::PhysicalRequest::builder().name("Desk lamp").sku("lamp").build().expect_err("a SKU off its pattern");
    assert_eq!(err.to_string(), "/sku: does not match `^[A-Z]{3}-[0-9]{4}$`");
    Ok(())
}

// ANCHOR: nullable
/// What a digital product says about its downloads. The property is optional and nullable, so it has three states.
fn downloads(product: &types::Digital) -> String {
    match product.downloads {
        api::Nullable::Absent => "not stated".to_owned(),
        api::Nullable::Null => "no limit".to_owned(),
        api::Nullable::Value(left) => format!("{left} left"),
    }
}
// ANCHOR_END: nullable

#[test]
fn an_optional_nullable_property_has_three_states() {
    let decoded = |json: &str| downloads(&serde_json::from_str(json).unwrap());
    assert_eq!(decoded(r#"{"id": 1, "kind": "digital", "name": "E-book"}"#), "not stated");
    assert_eq!(decoded(r#"{"id": 1, "kind": "digital", "name": "E-book", "downloads": null}"#), "no limit");
    assert_eq!(decoded(r#"{"id": 1, "kind": "digital", "name": "E-book", "downloads": 3}"#), "3 left");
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
    let sku = types::PhysicalSku::try_from("LMP-0042")?;
    assert_eq!(sku, "LMP-0042"); // compares with a `&str`
    assert!(sku.starts_with("LMP")); // derefs to `str`
    let text: String = sku.into_inner();

    let limit = types::ListProductsLimit::try_from(20)?;
    assert!(limit < 50); // compares with its number
    let number: i32 = limit.get();
    // ANCHOR_END: checked-use
    assert_eq!((text.as_str(), number), ("LMP-0042", 20));
    Ok(())
}
