//! Checked types: a value that breaks its schema can't exist. We parse a SKU and a page size, use them as the values
//! they are and build a gift note that the compiler checks.

use shop::api::internal::{self as api, types};
use shop::api::public::types::SetGiftNoteBody;

/// The gift note of every order. A note of more than 40 characters stops the crate from building.
const GIFT_NOTE: SetGiftNoteBody = SetGiftNoteBody::from_static("Enjoy your honey!").expect("a short gift note");

fn main() -> Result<(), api::BuildError> {
    // `try_from` and `parse` check `^[A-Z]{3}-[0-9]{4}$` and fail with the first keyword that the value breaks.
    let sku = types::JarSku::try_from("ACA-0042")?;
    let parsed: types::JarSku = "CHE-0250".parse()?;
    println!("skus:     {sku} and {parsed} (equals ACA-0042: {})", sku == "ACA-0042");
    if let Err(rejected) = types::JarSku::try_from("acacia") {
        println!("rejected: {rejected}");
    }

    // A checked number compares with its number.
    let limit = types::ListProductsLimit::try_from(20)?;
    println!("limit:    {limit} (under 50: {})", limit < 50);
    if let Err(rejected) = types::ListProductsLimit::try_from(500) {
        println!("rejected: {rejected}");
    }

    println!("note:     {GIFT_NOTE}");
    Ok(())
}
