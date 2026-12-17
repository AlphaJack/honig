//! Hand-written checks for the `checkout` fixture: an AsyncAPI description of the client of an HTTP server, whose
//! `send` with a `reply` is a request and whose `receive` is a streamed response.

use e2e::asyncapi_checkout::api::{self, Client, Server, operations as ops, server, types};
use futures_util::StreamExt;

/// Places every order and prints one receipt.
struct Shop;

impl server::Api for Shop {
    async fn place_order(&self, req: ops::place_order::Request) -> Result<ops::place_order::Response, api::ApiError> {
        Ok(ops::place_order::Response::Ok(types::Placed::new(format!("O-{}", req.params.body.product_id))))
    }

    async fn follow_receipts(
        &self,
        _: ops::follow_receipts::Request,
    ) -> Result<ops::follow_receipts::Response, api::ApiError> {
        Ok(ops::follow_receipts::Response::Ok(api::Items::from(vec![types::Receipt::new("O-A-17", 49.9)])))
    }
}

/// What the client sends is the body of a request, and the reply to it the response.
#[tokio::test]
async fn a_sent_message_is_a_request_and_its_reply_the_response() {
    let client = Client::new("", Server::new(Shop).into_service()).unwrap();
    let order =
        types::Order::builder().product_id("A-17").quantity(types::OrderQuantity::new(2).unwrap()).build().unwrap();
    let placed = client.place_order(ops::place_order::Params::new(order)).await.unwrap();
    assert_eq!(placed, ops::place_order::Response::Ok(types::Placed::new("O-A-17")));
}

/// What the client receives is a stream of JSON lines that it asks for.
#[tokio::test]
async fn a_received_message_streams_as_json_lines() {
    let client = Client::new("", Server::new(Shop).into_service()).unwrap();
    let Ok(api::Streamed::Stream(receipts)) = client.follow_receipts().await else { panic!("no stream") };
    let receipts: Vec<types::Receipt> = receipts.map(Result::unwrap).collect().await;
    assert_eq!(receipts, [types::Receipt::new("O-A-17", 49.9)]);
}
