//! A union: the product of the shop is a `oneOf` of a jar and a course. We wrap a jar into a product, read it back and
//! decode both branches.

use shop::api::internal::{self as api, types};

fn main() -> Result<(), api::BuildError> {
    // `into` wraps the struct of a branch. Every branch has a `name`, so the union has a `name()` method.
    let honey = types::JarRequest::builder().name("Acacia honey").sku("ACA-0042").raw(true).build()?;
    let product: types::ProductRequest = honey.into();
    println!("name():         {}", product.name());

    // A property that only some branches have takes a `match`.
    let raw = match &product {
        types::ProductRequest::Jar(jar) => jar.raw,
        types::ProductRequest::Course(_) => None,
    };
    println!("raw of the jar:  {raw:?}");

    // Each branch pins `kind` with a `const`, so exactly one branch accepts a value.
    for (kind, text) in [
        ("course", r#"{"id": 1, "kind": "course", "name": "Beekeeping"}"#),
        ("jar", r#"{"id": 2, "kind": "jar", "name": "Clover honey"}"#),
        ("candle", r#"{"id": 3, "kind": "candle", "name": "Beeswax candle"}"#),
    ] {
        let branch = match serde_json::from_str::<types::Product>(text) {
            Ok(types::Product::Course(course)) => format!("the course {}", course.name),
            Ok(types::Product::Jar(jar)) => format!("the jar {}", jar.name),
            Err(error) => format!("refused, {error}"),
        };
        println!("{:<15} {branch}", format!("kind {kind}:"));
    }
    Ok(())
}
