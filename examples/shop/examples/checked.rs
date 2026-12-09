//! Checked types: a value that breaks its schema can't exist. We parse a SKU and a page size, use them as the values
//! they are and build a gift note that the compiler checks.

use shop::api::internal::{self as api, types};
use shop::api::public::types::SetGiftNoteBody;

/// The gift note of every order. A note of more than 40 characters stops the crate from building.
const GIFT_NOTE: SetGiftNoteBody = SetGiftNoteBody::from_static("Enjoy your honey!").expect("a gift note");

fn main() -> Result<(), api::BuildError> {
    // `try_from` checks `^[A-Z]{3}-[0-9]{4}$` and fails with the first keyword that the value breaks.
    let sku = types::JarSku::try_from("ACA-0042")?;
    println!("sku:      {} (equals ACA-0042: {})", sku.as_str(), sku == "ACA-0042");
    if let Err(refused) = types::JarSku::try_from("acacia") {
        println!("refused:  {refused}");
    }
    // `parse` checks text too. `into_inner` returns the `String` and consumes the checked value.
    let parsed: types::JarSku = "CHE-0250".parse()?;
    let text: String = parsed.into_inner();
    println!("parsed:   {text}");

    // A checked number compares with its number, and `get` returns it.
    let limit = types::ListProductsLimit::try_from(20)?;
    println!("limit:    {} (under 50: {})", limit.get(), limit < 50);
    if let Err(refused) = types::ListProductsLimit::try_from(500) {
        println!("refused:  {refused}");
    }

    println!("note:     {}", GIFT_NOTE.as_str());
    Ok(())
}
