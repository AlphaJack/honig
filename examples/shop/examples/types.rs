//! The types of the catalog: how we build a product, what a type refuses and how we read a value back.

use shop::api::internal::{self as api, types};

fn main() -> Result<(), api::BuildError> {
    // The builder: `build` exists only once every required property is set. A checked field such as the SKU makes it
    // return a `Result`.
    let honey = types::JarRequest::builder().name("Acacia honey").sku("ACA-0042").raw(true).build()?;
    println!("built:     {}", json(&honey));

    // `new` accepts the required properties. Every optional one starts empty.
    let clover = types::JarRequest::new("Clover honey");
    println!("new:       {}", json(&clover));

    // A SKU off its `pattern` is no SKU: the builder refuses it and says which field.
    let refused = types::JarRequest::builder().name("Acacia honey").sku("acacia").build();
    println!("refused:   {}", refused.expect_err("a SKU off its pattern"));

    // A checked value behaves as its text.
    let sku = types::JarSku::try_from("ACA-0042")?;
    println!("sku:       {} (starts with ACA: {})", sku.as_str(), sku.as_str().starts_with("ACA"));

    // A request has no `id`: the description marks it `readOnly`, so the server chooses it.
    let product = types::Product::from_request(honey.into(), 7);
    println!("product:   {} has the id {}", product.name(), product.id());

    // A product is a jar or a course: one variant per branch of the `oneOf`.
    let kind = match &product {
        types::Product::Jar(jar) => format!("a jar, raw: {:?}", jar.raw),
        types::Product::Course(_) => "a course".to_owned(),
    };
    println!("kind:      {kind}");

    // The seats of a course are optional and nullable: three states, not two.
    for text in [
        r#"{"id": 1, "kind": "course", "name": "Beekeeping"}"#,
        r#"{"id": 1, "kind": "course", "name": "Beekeeping", "seats": null}"#,
        r#"{"id": 1, "kind": "course", "name": "Beekeeping", "seats": 3}"#,
    ] {
        let course: types::Course = serde_json::from_str(text).expect("a valid course");
        let seats = match course.seats {
            api::Nullable::Absent => "not stated".to_owned(),
            api::Nullable::Null => "no limit".to_owned(),
            api::Nullable::Value(left) => format!("{left} left"),
        };
        println!("seats:     {seats}");
    }

    // An enum accepts its listed values and nothing else.
    let event = types::ProductEventEvent::try_from("created")?;
    let unlisted = types::ProductEventEvent::try_from("renamed");
    println!("event:     {} (renamed is refused: {})", event.as_str(), unlisted.is_err());
    Ok(())
}

/// The JSON text of `value`.
fn json(value: &impl serde::Serialize) -> String {
    serde_json::to_string(value).expect("a generated type encodes")
}
