//! String formats: the public API of the shop has a mail address, a decimal total and a date-time. We parse each and
//! see what a format rejects that a library alone accepts.

use shop::api::public::{self as api, jiff, types};

fn main() -> Result<(), api::BuildError> {
    // A mail address is always a string type of Honig. It needs the `idn` feature.
    let to = api::EmailStr::try_from("ann@example.com")?;
    println!("mail address: {to} accepted, ann {}", verdict(api::EmailStr::try_from("ann").is_ok()));

    // A decimal keeps every digit and does no arithmetic.
    let total = api::DecimalStr::try_from("17.80")?;
    println!("decimal:      {total} accepted, 17,80 {}", verdict(api::DecimalStr::try_from("17,80").is_ok()));

    // With the `jiff` feature a `date-time` is a `jiff::Timestamp`. Honig matches the format first, so a space in place
    // of the `T`, which jiff alone accepts, is rejected.
    for at in ["2026-06-19T08:30:00Z", "2026-06-19 08:30Z"] {
        // The generated decoder of `OrderStatusChange` matches `at` against the format, then jiff parses it.
        let change = serde_json::json!({"orderId": 7, "status": "shipped", "at": at});
        let honig = serde_json::from_value::<types::OrderStatusChange>(change).is_ok();
        let jiff_alone = at.parse::<jiff::Timestamp>().is_ok();
        println!("date-time:    {at} {}, jiff alone {}", verdict(honig), verdict(jiff_alone));
    }
    Ok(())
}

/// The word for whether a value was accepted.
const fn verdict(accepted: bool) -> &'static str {
    if accepted { "accepted" } else { "rejected" }
}
