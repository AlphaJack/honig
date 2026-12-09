//! The types of the catalog: how we build a product, what a type refuses and how we read a value back.

use shop::api::internal::{self as api, types};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // The builder: `build` exists only once every required property is set. A checked field such as the SKU makes it
    // return a `Result`.
    let honey = types::JarRequest::builder().name("Acacia honey").sku("ACA-0042").raw(true).build()?;
    println!("builder:             {}", serde_json::to_string(&honey)?);

    // `new` accepts the required properties. Every optional one starts empty.
    let clover = types::JarRequest::new("Clover honey");
    println!("new:                 {}", serde_json::to_string(&clover)?);

    // A SKU off its `pattern` is no SKU: the builder refuses it and says which field.
    if let Err(refused) = types::JarRequest::builder().name("Acacia honey").sku("acacia").build() {
        println!("builder, SKU acacia: {refused}");
    }

    // A checked value behaves as its text.
    let sku = types::JarSku::try_from("ACA-0042")?;
    println!("SKU as text:         {} starts with ACA: {}", sku.as_str(), sku.as_str().starts_with("ACA"));

    // A request has no `id`: the description marks it `readOnly`, so the server chooses it.
    let product = types::Product::from_request(honey.into(), 7);
    println!("response of request: {} has the id {}", product.name(), product.id());

    // A product is a jar or a course: one variant per branch of the `oneOf`.
    let kind = match &product {
        types::Product::Jar(jar) => format!("a jar, raw: {:?}", jar.raw),
        types::Product::Course(_) => "a course".to_owned(),
    };
    println!("branch of the oneOf: {kind}");

    // The seats of a course are optional and nullable: three states, not two.
    for (label, text) in [
        ("seats missing:", r#"{"id": 1, "kind": "course", "name": "Beekeeping"}"#),
        ("seats null:", r#"{"id": 1, "kind": "course", "name": "Beekeeping", "seats": null}"#),
        ("seats 3:", r#"{"id": 1, "kind": "course", "name": "Beekeeping", "seats": 3}"#),
    ] {
        let course: types::Course = serde_json::from_str(text)?;
        let seats = match course.seats {
            api::Nullable::Absent => "not stated".to_owned(),
            api::Nullable::Null => "no limit".to_owned(),
            api::Nullable::Value(left) => format!("{left} left"),
        };
        println!("{label:<20} {seats}");
    }

    // An enum accepts its listed values and nothing else.
    let event = types::ProductEventEvent::try_from("created")?;
    let unlisted = types::ProductEventEvent::try_from("renamed");
    let unlisted = if unlisted.is_err() { "refused" } else { "accepted" };
    println!("enum:                {} accepted, renamed {unlisted}", event.as_str());
    Ok(())
}
