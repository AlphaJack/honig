//! Hand-written checks for the `checkout` fixture: an AsyncAPI description of the client of an HTTP server, whose
//! `send` with a `reply` is a request and whose `receive` is a streamed response. The `http` binding of a reply gives
//! its status code and headers.

use e2e::asyncapi_checkout::api::{self, Client, Server, operations as ops, server, types};
use futures_util::StreamExt;
use honig::http::{Request as HttpRequest, StatusCode, header};
use tower::ServiceExt;

/// Places every order but those of a sold-out product, and prints one receipt.
struct Shop;

impl server::Api for Shop {
    fn error_response(rejection: &api::RejectedRequest) -> types::Rejected {
        types::Rejected::new(rejection.message())
    }

    async fn place_order(&self, req: ops::place_order::Request) -> Result<ops::place_order::Response, api::ApiError> {
        let product = req.params.body.product_id;
        if product == "Z-0" {
            return Ok(ops::place_order::Response::unprocessable_entity(types::Rejected::new("sold out")));
        }
        let id = format!("O-{product}");
        Ok(ops::place_order::Response::created(types::Placed::new(&id), format!("/orders/{id}")))
    }

    async fn follow_receipts(
        &self,
        req: ops::follow_receipts::Request,
    ) -> Result<ops::follow_receipts::Response, api::ApiError> {
        let receipt = types::Receipt::new(req.params.order_id, 49.9);
        Ok(ops::follow_receipts::Response::Ok(api::Items::from(vec![receipt])))
    }
}

fn order(product: &str) -> ops::place_order::Params {
    let quantity = types::OrderQuantity::new(2).unwrap();
    ops::place_order::Params::new(types::Order::builder().product_id(product).quantity(quantity).build().unwrap())
}

/// What the client sends is the body of a request, and the reply to it the response, with the status code and the
/// headers of its `http` binding.
#[tokio::test]
async fn a_sent_message_is_a_request_and_its_reply_the_response() {
    let client = Client::new("", Server::new(Shop).into_service()).unwrap();
    let placed = client.place_order(order("A-17")).await.unwrap();
    assert_eq!(placed, ops::place_order::Response::created(types::Placed::new("O-A-17"), "/orders/O-A-17".into()));
}

/// Each reply goes out with the status code and the headers of its `http` binding: `422` for a sold-out product.
#[tokio::test]
async fn each_reply_has_the_status_code_of_its_binding() {
    let service = Server::new(Shop).into_service();
    let request = HttpRequest::post("/orders")
        .header("host", "shop.example.com")
        .header(header::CONTENT_TYPE, "application/json")
        .body(http_body_util::Full::new(bytes::Bytes::from_static(br#"{"productId":"A-17","quantity":2}"#)))
        .unwrap();
    let response = service.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    assert_eq!(response.headers()[header::LOCATION], "/orders/O-A-17");
    let client = Client::new("", service).unwrap();
    let refused = client.place_order(order("Z-0")).await.unwrap();
    assert_eq!(refused, ops::place_order::Response::unprocessable_entity(types::Rejected::new("sold out")));
}

/// What the client receives is a stream of JSON lines that it asks for.
#[tokio::test]
async fn a_received_message_streams_as_json_lines() {
    let client = Client::new("", Server::new(Shop).into_service()).unwrap();
    let Ok(api::Streamed::Stream(receipts)) = client.follow_receipts("O-B-2".to_owned()).await else {
        panic!("no stream")
    };
    let receipts: Vec<types::Receipt> = receipts.map(Result::unwrap).collect().await;
    assert_eq!(receipts, [types::Receipt::new("O-B-2", 49.9)], "the receipt of the order in the address");
}
