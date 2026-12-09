//! String formats: the public API of the shop has a mail address, a decimal total and a date-time. We parse each and
//! see what a format refuses that a library alone accepts.

use shop::api::public::{self as api, jiff, types};

fn main() -> Result<(), api::BuildError> {
    // A mail address is always a string type of Honig. It needs the `idn` feature.
    let to = api::EmailStr::try_from("ann@example.com")?;
    println!("mail address: {} accepted, ann {}", to.as_str(), verdict(api::EmailStr::try_from("ann").is_ok()));

    // A decimal keeps every digit and does no arithmetic.
    let total = api::DecimalStr::try_from("17.80")?;
    let comma = verdict(api::DecimalStr::try_from("17,80").is_ok());
    println!("decimal:      {} accepted, 17,80 {comma}", total.as_str());

    // With the `jiff` feature a `date-time` is a `jiff::Timestamp`. Honig matches the format first, so a space in place
    // of the `T`, which jiff alone accepts, is refused.
    let change = |at: &str| format!(r#"{{"orderId": 7, "status": "shipped", "at": "{at}"}}"#);
    for at in ["2026-06-19T08:30:00Z", "2026-06-19 08:30Z"] {
        let jiff_alone = at.parse::<jiff::Timestamp>().is_ok();
        match serde_json::from_str::<types::OrderStatusChange>(&change(at)) {
            Ok(change) => println!("date-time:    {} accepted, jiff alone {}", change.at, verdict(jiff_alone)),
            Err(_) => println!("date-time:    {at} refused, jiff alone {}", verdict(jiff_alone)),
        }
    }
    Ok(())
}

/// The word for whether a value was accepted.
const fn verdict(accepted: bool) -> &'static str {
    if accepted { "accepted" } else { "refused" }
}
