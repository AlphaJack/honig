//! The shipping fee decodes into the shop's own `Cents`, which refuses more than two decimal places.

use honig::__private::xml_decode;
use shop::Cents;
use shop::shipping::types::Fee;

fn fee(amount: &str) -> Result<Fee, honig::ClientError> {
    let wire = format!("<Fee currency=\"EUR\">{amount}</Fee>");
    xml_decode(Some(200), wire.as_bytes())
}

#[test]
fn a_fee_is_whole_cents() {
    assert_eq!(fee("7.50").expect("decodes").amount, Cents(750));
    assert_eq!(fee("7.5").expect("decodes").amount, Cents(750));
    assert_eq!(fee("-0.25").expect("decodes").amount, Cents(-25));
    assert_eq!(Cents(-25).to_string(), "-0.25");
}

#[test]
fn a_third_decimal_place_is_refused() {
    assert!(fee("7.505").is_err());
}

#[test]
fn a_sign_inside_the_amount_is_refused() {
    for amount in ["1.-5", "1.+5", "+1.50", "7.", ".50"] {
        assert!(amount.parse::<Cents>().is_err(), "{amount}");
    }
}
