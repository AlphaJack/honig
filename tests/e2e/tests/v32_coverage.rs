//! Hand-written checks for the `coverage` fixture.

use e2e::v32_coverage::api::types;
use serde_json::json;

#[test]
fn const_properties_are_unit_types() {
    // `kind: {const: image}` is required. It is a unit struct and not a `String`.
    let note = types::ImageNote::new("https://x".to_owned());
    let filled = json!({"kind": "image", "url": "https://x", "width": 64, "frame": {"color": "white", "width": 2},
        "sizes": [320, 640], "public": false, "encoding": "png", "source": "upload"});
    assert_eq!(serde_json::to_value(&note).unwrap(), filled);
    assert_eq!(types::ImageNoteKind::VALUE, "image");
    let wrong = json!({"kind": "text", "url": "https://x"});
    assert!(serde_json::from_value::<types::ImageNote>(wrong).is_err(), "only `image` decodes");
}

#[test]
fn optional_const_properties_hold_only_their_value() {
    let t: types::TextNote = serde_json::from_value(json!({"kind": "text", "text": "hi"})).unwrap();
    assert_eq!(t.as_ref().kind, Some(types::TextNoteKind));
    let none: types::TextNote = serde_json::from_value(json!({"text": "hi"})).unwrap();
    assert_eq!(none.as_ref().kind, None);
}

#[test]
fn fixed_length_arrays_are_rust_arrays() {
    let t: types::TextNote = serde_json::from_value(json!({"text": "hi"})).unwrap();
    assert_eq!(t.as_ref().point, None);
    let full: types::TextNote =
        serde_json::from_value(json!({"text": "hi", "point": [1.5, 2.5], "rgb": [1, 2, 3]})).unwrap();
    let (point, rgb): (Option<[f64; 2]>, Option<[u8; 3]>) =
        (full.as_ref().point, full.as_ref().rgb.clone().map(Into::into));
    assert_eq!((point, rgb), (Some([1.5, 2.5]), Some([1, 2, 3])));
    let short = json!({"text": "hi", "point": [1.5]});
    assert!(serde_json::from_value::<types::TextNote>(short).is_err(), "a point has exactly 2 numbers");
}

#[test]
fn a_default_next_to_a_ref_fills_the_field() {
    // `width: {$ref: Pixels, default: 64}`. `Pixels` is an integer alias declared after `ImageNote`.
    let note: types::ImageNote = serde_json::from_value(json!({"kind": "image", "url": "https://x"})).unwrap();
    let width: types::Pixels = note.width;
    assert_eq!(width, 64);
}

#[test]
fn an_object_or_list_default_fills_the_field() {
    let note: types::ImageNote = serde_json::from_value(json!({"kind": "image", "url": "https://x"})).unwrap();
    assert_eq!((note.frame.color.as_deref(), note.frame.width), (Some("white"), Some(2)));
    assert_eq!(note.sizes, [320, 640]);
}

/// A default of a nullable union fills the field when the value is missing, and `null` stays `null`. A default of
/// a one-value `enum` or a `const` fills its field too.
#[test]
fn a_nullable_or_one_value_default_fills_the_field() {
    let note: types::ImageNote = serde_json::from_value(json!({"kind": "image", "url": "https://x"})).unwrap();
    assert_eq!(note.public, Some(false));
    assert_eq!((note.encoding, note.source), (types::ImageNoteEncoding, types::ImageNoteSource));
    let hidden = json!({"kind": "image", "url": "https://x", "public": null});
    assert_eq!(serde_json::from_value::<types::ImageNote>(hidden).unwrap().public, None);
}

#[test]
fn nested_one_of_variants_are_pascal_case() {
    let point: types::Crop = serde_json::from_value(json!({"x": 1, "y": 2})).unwrap();
    let types::CropVariants::Variant1(types::CropVariant1::Variant2(inner)) = point.as_ref() else {
        panic!("{point:?}")
    };
    assert_eq!((inner.x, inner.y), (Some(1), Some(2)));
}

/// A value that does not write out as JSON (a `NaN`) cannot be checked: building it fails, and the checks never run on
/// `null` in its place.
#[test]
fn a_value_that_does_not_write_out_does_not_build() {
    let fields =
        types::TextNoteProperties { point: Some([f64::NAN, 0.0]), ..types::TextNoteProperties::new("hi".to_owned()) };
    let err = types::TextNote::try_from(fields).expect_err("NaN is no JSON number");
    assert!(err.to_string().contains("NaN") || err.to_string().contains("finite"), "{err}");
}

/// A value that matches both object branches of an `anyOf` decodes as the one that keeps the most of its members, so
/// it encodes back whole. A value that only one branch's properties fill decodes as that one.
#[test]
fn an_any_of_keeps_every_member_that_a_matching_branch_declares() {
    let honey = json!({"name": "Acacia honey", "price": 900});
    let decoded: types::Overlap = serde_json::from_value(honey.clone()).unwrap();
    assert_eq!(serde_json::to_value(&decoded).unwrap(), honey);
    let named = json!({"name": "Acacia honey"});
    assert_eq!(serde_json::to_value(serde_json::from_value::<types::Overlap>(named.clone()).unwrap()).unwrap(), named);
}

/// A branch with a decimal decodes from the JSON text: the ranking holds there too, and every digit stays.
#[test]
fn an_any_of_with_a_decimal_branch_keeps_its_members_and_digits() {
    let text = r#"{"name":"Acacia honey","amount":12345678901234567.89}"#;
    let decoded: types::PricedOverlap = serde_json::from_str(text).unwrap();
    assert_eq!(serde_json::to_string(&decoded).unwrap(), text);
}

/// A `oneOf` without a discriminator refuses a value that two branches match: it never decodes it as the first.
#[test]
fn a_one_of_refuses_a_value_that_two_branches_match() {
    let refused = serde_json::from_value::<types::OneOfOverlap>(json!({"name": "Acacia honey", "price": 900}));
    assert!(refused.unwrap_err().to_string().contains("matches 2 of `oneOf`"));
}

/// A map whose values have only read-only properties sends `{}` for each key, and decodes each key back.
#[test]
fn a_map_of_read_only_objects_sends_each_key() {
    let tasting = types::TastingRequest {
        judges: Some([("ana".to_owned(), types::TastingJudgesValueRequest::new())].into()),
        ..types::TastingRequest::new()
    };
    let sent = serde_json::to_value(&tasting).unwrap();
    assert_eq!(sent, json!({"judges": {"ana": {}}}));
    let back: types::TastingRequest = serde_json::from_value(sent).unwrap();
    assert_eq!(back, tasting);
}

/// Names keep the letters of every script, and drop only what no identifier contains, such as the ideographic full stop.
#[test]
fn names_keep_their_letters() {
    let listing: types::Listing =
        serde_json::from_value(json!({"Preço por Frasco": 7.5, "estoque": "在庫切れ。"})).unwrap();
    assert_eq!(format!("{listing:?}"), "Listing { preço_por_frasco: Some(7.5), estoque: Some(在庫切れ) }");
}

/// Each shelf checks its own jars, so the list of shelves checks none a second time and still refuses a jar without
/// its `sku`.
#[test]
fn a_list_of_checked_items_still_refuses_a_bad_item() {
    let good: types::Shelves = serde_json::from_value(json!([[{"sku": "acacia"}], []])).unwrap();
    assert_eq!(serde_json::to_value(&good).unwrap(), json!([[{"sku": "acacia"}], []]));
    assert!(serde_json::from_value::<types::Shelves>(json!([[{"sku": "acacia"}], [{}]])).is_err());
}
