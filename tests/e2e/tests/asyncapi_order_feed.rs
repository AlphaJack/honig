//! Hand-written checks for the `order-feed` fixture: AsyncAPI channels on an HTTP server, served and called as the
//! operations of `OpenAPI` paths. Each request asks for the key of a partner, and an order also for a token.

use std::sync::{Arc, Mutex};

use e2e::asyncapi_order_feed::api::{self, Client, Server, operations as ops, server, types};
use futures_util::StreamExt;
use honig::http::{Request as HttpRequest, StatusCode, header};
use honig::{Granted, Request};
use subtle::ConstantTimeEq as _;
use tower::ServiceExt;

/// The key of a partner.
const KEY: &str = "partner-key";

/// Takes orders, and records the idempotency key of each order placed and the parameters of each order that a client
/// follows.
#[derive(Clone, Default)]
struct Shop {
    placed: Arc<Mutex<Vec<String>>>,
    followed: Arc<Mutex<Vec<ops::follow_order::Params>>>,
}

/// The product of the tests.
const PRODUCT: &str = "A-17";

/// `product`, with `quantity` of it in stock.
fn level(product: &str, quantity: i64) -> types::StockLevel {
    types::StockLevel::builder()
        .product_id(product)
        .quantity(types::StockLevelQuantity::new(quantity).unwrap())
        .build()
        .unwrap()
}

/// A client of `shop` with the key of a partner and the token of a clerk.
fn client(shop: Shop) -> Client {
    Client::new("", Server::new(shop).into_service()).unwrap().with_partner(KEY).with_clerk("clerk")
}

impl server::Api for Shop {
    type Partner = ();
    type Clerk = ();

    async fn verify_partner(&self, credential: &str, _: &Request) -> Result<Option<()>, api::ApiError> {
        Ok(bool::from(credential.as_bytes().ct_eq(KEY.as_bytes())).then_some(()))
    }

    /// `clerk` may place orders.
    async fn verify_clerk(
        &self,
        credential: &str,
        _: &Request,
    ) -> Result<Option<Granted<(), ops::ClerkScope>>, api::ApiError> {
        Ok(bool::from(credential.as_bytes().ct_eq(b"clerk"))
            .then(|| Granted::new((), vec![ops::ClerkScope::OrdersWrite])))
    }

    async fn place_order(
        &self,
        req: ops::place_order::Request<Self>,
    ) -> Result<ops::place_order::Response, api::ApiError> {
        let mut placed = self.placed.lock().unwrap();
        let ahead = i64::try_from(placed.len()).unwrap();
        placed.push(req.params.idempotency_key.to_string());
        Ok(ops::place_order::Response::Ok {
            body: types::Accepted::new(format!("O-{}", req.params.body.product_id)),
            x_queue_position: types::PlaceOrderOkXQueuePosition::new(ahead),
        })
    }

    async fn follow_order(
        &self,
        req: ops::follow_order::Request<Self>,
    ) -> Result<ops::follow_order::Response, api::ApiError> {
        let order_id = req.params.order_id.clone();
        self.followed.lock().unwrap().push(req.params);
        let shipped = types::Shipped::builder().order_id(order_id.clone()).carrier("parcel").build();
        let events = vec![
            types::FollowOrderOkItem::Packed(types::Packed::new(order_id)),
            types::FollowOrderOkItem::Shipped(shipped),
        ];
        Ok(ops::follow_order::Response::Ok(api::Items::from(events)))
    }

    async fn list_offers(
        &self,
        req: ops::list_offers::Request<Self>,
    ) -> Result<ops::list_offers::Response, api::ApiError> {
        Ok(ops::list_offers::Response::Ok(api::Items::from(vec![level(&req.params.product_id, 4)])))
    }

    async fn watch_stock(
        &self,
        req: ops::watch_stock::Request<Self>,
    ) -> Result<ops::watch_stock::Response, api::ApiError> {
        let events = [3, 2].map(|n| types::WatchStockOkItem::builder().data(level(&req.params.product_id, n)).build());
        Ok(ops::watch_stock::Response::Ok(api::Items::from(events.to_vec())))
    }
}

/// A message that the application receives is the body of a request, and the reply to it the response. The headers
/// of each message are the headers of its request or response.
#[tokio::test]
async fn a_received_message_is_a_request_and_its_reply_the_response() {
    let shop = Shop::default();
    let client = client(shop.clone());
    for (key, ahead) in [("order-0042", 0), ("order-0043", 1)] {
        let order = types::Order::builder()
            .product_id(PRODUCT)
            .quantity(types::OrderQuantity::new(2).unwrap())
            .build()
            .unwrap();
        let params = ops::place_order::Params::builder().idempotency_key(key).body(order).build().unwrap();
        let Ok(ops::place_order::Response::Ok { body, x_queue_position }) = client.place_order(params).await else {
            panic!("no reply")
        };
        assert_eq!(body, types::Accepted::new("O-A-17"));
        assert_eq!(x_queue_position, types::PlaceOrderOkXQueuePosition::new(ahead));
    }
    assert_eq!(*shop.placed.lock().unwrap(), ["order-0042", "order-0043"]);
}

/// The messages that the application sends are a stream of JSON lines, one item per message, at the address with
/// its parameters and the `query` of the `http` binding.
#[tokio::test]
async fn sent_messages_stream_as_json_lines() {
    let shop = Shop::default();
    let client = client(shop.clone());
    let params = ops::follow_order::Params::new("O-1").since(4);
    let Ok(api::Streamed::Stream(events)) = client.follow_order(params.clone()).await else { panic!("no stream") };
    let events: Vec<types::FollowOrderOkItem> = events.map(Result::unwrap).collect().await;
    assert!(matches!(events.as_slice(), [types::FollowOrderOkItem::Packed(_), types::FollowOrderOkItem::Shipped(_)]));
    assert_eq!(*shop.followed.lock().unwrap(), [params]);
}

/// A message of `text/event-stream` is the `data` of one event. The client reconnects at the end of an event stream,
/// so it takes the two events that the shop sends.
#[tokio::test]
async fn an_event_stream_message_is_the_data_of_an_event() {
    let client = client(Shop::default());
    let params = ops::watch_stock::Params::builder().product_id(PRODUCT);
    let Ok(api::Streamed::Stream(events)) = client.watch_stock(params).await else { panic!("no stream") };
    let levels: Vec<Option<types::StockLevel>> = events.take(2).map(|e| e.unwrap().data).collect().await;
    assert_eq!(levels, [Some(level(PRODUCT, 3)), Some(level(PRODUCT, 2))]);
}

/// An address with a character that a URL path refuses is served at the path with it percent-encoded, and the
/// client calls that path.
#[tokio::test]
async fn an_address_with_brackets_is_percent_encoded() {
    let request = HttpRequest::get("/v1/offers/%5Bweekly%5D?productId=B-2")
        .header("host", "shop.example.com")
        .header("x-partner-key", KEY)
        .body(http_body_util::Empty::<bytes::Bytes>::new())
        .unwrap();
    let resp = Server::new(Shop::default()).into_service().oneshot(request).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = http_body_util::BodyExt::collect(resp.into_body()).await.unwrap().to_bytes();
    let offer: types::StockLevel = serde_json::from_slice(body.trim_ascii_end()).unwrap();
    assert_eq!(offer, level("B-2", 4), "the offer of the product in the query");
    let params = ops::list_offers::Params::builder().product_id(PRODUCT);
    let Ok(api::Streamed::Stream(offers)) = client(Shop::default()).list_offers(params).await else {
        panic!("no stream")
    };
    let offers: Vec<types::StockLevel> = offers.map(Result::unwrap).collect().await;
    assert_eq!(offers, [level(PRODUCT, 4)]);
}

/// The key of the server alone places no order: the operation asks for a token too.
#[tokio::test]
async fn an_order_needs_the_security_of_the_server_and_of_the_operation() {
    let order = r#"{"productId": "A-17", "quantity": 2}"#;
    let request = HttpRequest::post("/v1/orders")
        .header("host", "shop.example.com")
        .header("x-partner-key", KEY)
        .header(header::CONTENT_TYPE, "application/json")
        .body(http_body_util::Full::new(bytes::Bytes::from_static(order.as_bytes())))
        .unwrap();
    let resp = Server::new(Shop::default()).into_service().oneshot(request).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}
