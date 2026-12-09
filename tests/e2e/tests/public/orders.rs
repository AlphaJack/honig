//! The orders of an account: its history, promo codes, sale prices and the feed of status changes.

use futures_util::StreamExt as _;
use honig::jiff::{SignedDuration, Timestamp};
use std::sync::Arc;

use shop::Shop;
use shop::api::public::{self as api, types};

use super::{CART, Creds, json, request, shop};

fn ann() -> Creds {
    Creds { session: Some("s-ann"), csrf: Some("c-ann"), ..Creds::default() }
}

fn bob() -> Creds {
    Creds { session: Some("s-bob"), csrf: Some("c-bob"), ..Creds::default() }
}

#[tokio::test]
async fn an_account_lists_only_its_own_orders() {
    let service = api::Server::new(shop()).into_service();
    let send = async |method, path, creds, body| service.handle(request(method, path, creds, body)).await;
    assert_eq!(send("POST", "/checkout", ann(), Some(CART)).await.status(), 201);
    assert_eq!(json(&send("GET", "/orders", ann(), None).await).as_array().map(Vec::len), Some(1));
    assert_eq!(json(&send("GET", "/orders", bob(), None).await), serde_json::json!([]));
    assert_eq!(send("DELETE", "/orders/0", bob(), None).await.status(), 404, "another account's order");
    assert_eq!(send("DELETE", "/orders/0", ann(), None).await.status(), 204);
}

#[tokio::test]
async fn a_cart_whose_jars_overflow_their_count_is_refused() {
    let service = api::Server::new(shop()).into_service();
    let half = i32::MAX / 2 + 1;
    let cart = format!(
        r#"{{"items": [{{"sku": "ACA-0500", "quantity": {half}}}, {{"sku": "CHE-0250", "quantity": {half}}}]}}"#
    );
    let resp = service.handle(request("POST", "/checkout", ann(), Some(cart.leak()))).await;
    assert_eq!(resp.status(), 422);
}

#[tokio::test]
async fn a_promo_code_takes_its_percentage_off_until_it_ends() {
    let in_a_day = Timestamp::now() + SignedDuration::from_hours(24);
    let yesterday = Timestamp::now() - SignedDuration::from_hours(24);
    let service =
        api::Server::new(shop().with_promo("SPRING", 10, in_a_day).with_promo("WINTER", 20, yesterday)).into_service();
    let checkout = async |code: &str| {
        let cart = CART.replacen('{', &format!(r#"{{"promoCode": "{code}", "#), 1).leak();
        service.handle(request("POST", "/checkout", ann(), Some(cart))).await
    };
    assert_eq!(json(&checkout("SPRING").await)["total"], "22.77", "25.30 with 10% off");
    assert_eq!(checkout("WINTER").await.status(), 422, "an expired code");
    assert_eq!(checkout("AUTUMN").await.status(), 422, "an unknown code");
}

#[test]
fn a_sale_price_without_its_end_does_not_decode() {
    let deal = r#"{"name": "Chestnut honey", "price": "7.50", "percentOff": 10, "salePrice": "6.00""#;
    assert!(serde_json::from_str::<types::Deal>(&format!("{deal}}}")).is_err());
    assert!(serde_json::from_str::<types::Deal>(&format!(r#"{deal}, "saleEnds": "2026-12-24T18:00:00Z"}}"#)).is_ok());
}

#[tokio::test]
async fn the_feed_shows_the_status_changes_of_the_callers_orders_only() {
    let shop = Arc::new(shop());
    let service = api::Server::new(Arc::clone(&shop)).into_service();
    for creds in [ann(), bob()] {
        assert_eq!(service.handle(request("POST", "/checkout", creds, Some(CART))).await.status(), 201);
    }
    let client = api::Client::new("", service).unwrap().with_session("s-ann");
    let Ok(api::Streamed::Stream(mut feed)) = client.order_events().await else { panic!("the feed") };
    let changed = |shop: &Shop, id| shop.set_status(id, types::OrderStatus::Shipped).unwrap();
    assert!(changed(&shop, 1), "bob's order");
    assert!(changed(&shop, 0), "ann's order");
    let change = feed.next().await.unwrap().unwrap().data.0;
    assert_eq!((change.order_id, change.status), (0, types::OrderStatus::Shipped), "bob's change never reaches ann");
}

/// A shopper that falls further behind than the feed keeps gets the end of the body, not a silent gap.
#[tokio::test]
async fn a_feed_that_falls_behind_ends() {
    let shop = Arc::new(shop());
    let service = api::Server::new(Arc::clone(&shop)).into_service();
    assert_eq!(service.handle(request("POST", "/checkout", ann(), Some(CART))).await.status(), 201);
    let client = api::Client::new("", service).unwrap().with_session("s-ann");
    let Ok(api::Streamed::Stream(feed)) = client.order_events().await else { panic!("the feed") };
    let mut feed = feed.no_reconnect();
    for _ in 0..70 {
        shop.set_status(0, types::OrderStatus::Shipped).unwrap();
    }
    let drained = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while let Some(change) = feed.next().await {
            change.unwrap();
        }
    });
    assert!(drained.await.is_ok(), "the feed ends");
}
