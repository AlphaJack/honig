//! String formats: the public API of the shop has a mail address, a decimal total and a date-time. We parse each and
//! see what a format refuses that a library alone accepts.

use shop::api::public::{self as api, jiff, types};

fn main() -> Result<(), api::BuildError> {
    // A mail address is always a string type of Honig. It needs the `idn` feature.
    let to = api::EmailStr::try_from("ann@example.com")?;
    println!("email:    {} (ann refused: {})", to.as_str(), api::EmailStr::try_from("ann").is_err());

    // A decimal keeps every digit and does no arithmetic.
    let total = api::DecimalStr::try_from("17.80")?;
    println!("decimal:  {} (17,80 refused: {})", total.as_str(), api::DecimalStr::try_from("17,80").is_err());

    // With the `jiff` feature a `date-time` is a `jiff::Timestamp`. Honig matches the format first, so a space in place
    // of the `T`, which jiff alone accepts, is refused.
    let change = |at: &str| format!(r#"{{"orderId": 7, "status": "shipped", "at": "{at}"}}"#);
    for at in ["2026-06-19T08:30:00Z", "2026-06-19 08:30Z"] {
        let jiff_alone = at.parse::<jiff::Timestamp>().is_ok();
        match serde_json::from_str::<types::OrderStatusChange>(&change(at)) {
            Ok(change) => println!("date:     {} (jiff alone: {jiff_alone})", change.at),
            Err(error) => println!("refused:  {error} (jiff alone: {jiff_alone})"),
        }
    }
    Ok(())
}
