//! The shop that the public API's tests serve.

use shop::Shop;
use shop::api::public::operations::AccountScope;

use super::{ANN, BOB};

/// Two sessions of the web shop, and one token of an app per set of permissions.
pub(crate) fn shop() -> Shop {
    Shop::default()
        .with_deal("Chestnut honey", "7.50".try_into().unwrap(), 10.try_into().unwrap(), 15.try_into().unwrap())
        .with_session("s-ann", "c-ann", ANN)
        .with_session("s-bob", "c-bob", BOB)
        .with_grant("read", ANN, &[AccountScope::OrdersRead])
        .with_grant("write", ANN, &[AccountScope::OrdersWrite])
        .with_grant("none", ANN, &[])
}
