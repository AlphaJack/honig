//! Hand-written checks for the `shelf-labels` fixture: a WebSocket channel whose messages are plain text and bytes.

use e2e::asyncapi_shelf_labels::api::{self, Client, Server, channels, operations as ops, server, types};
use honig::websocket::hyper::Handoff;
use honig::websocket::{Close, CloseCode, CloseFrame, Message, open};
use honig::{Bytes, ReqwestTransport};
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::service::TowerToHyperService;

/// Prints each shelf label as the bytes of its text.
struct Printer;

/// The most characters that fit on the edge of a shelf.
const LABEL_WIDTH: usize = 32;

/// Returns the printed label of `text`: the bytes of its text.
fn print(text: String) -> Result<Bytes, api::ApiError> {
    if text.chars().count() > LABEL_WIDTH {
        return Err(std::io::Error::other("the label is wider than the shelf edge").into());
    }
    Ok(Bytes::from(text.into_bytes()))
}

/// One connection: it answers each label text with its printed label.
struct Labels {
    sender: ops::labels_socket::Sender,
}

impl server::Api for Printer {
    type LabelsSocket = Labels;
    /// The store that asks for the labels.
    type PrintsSocket = String;

    async fn labels_socket(&self, req: ops::labels_socket::Request) -> Result<Labels, api::ApiError> {
        Ok(Labels { sender: req.sender })
    }

    async fn receive_label_text(&self, labels: &mut Labels, message: String) -> Result<(), CloseFrame> {
        let image = print(message)?;
        labels
            .sender
            .send_label_image(image)
            .await
            .map_err(|closed| CloseFrame::new(CloseCode::GOING_AWAY, closed.to_string()))
    }

    async fn prints_socket(&self, req: ops::prints_socket::Request) -> Result<String, api::ApiError> {
        Ok(req.params.store)
    }

    async fn receive_print(
        &self,
        store: &mut String,
        message: types::Print,
    ) -> Result<channels::PrintsServerMessage, Close<channels::PrintsServerMessage>> {
        let label = format!("{store} {}", message.sku);
        let image = print(label).map_err(|e| Close::from(CloseFrame::from(e)))?;
        Ok(channels::PrintsServerMessage::Printed(image))
    }
}

/// Serves the generated router of the fixture on a local port and returns its base URL.
async fn serve() -> String {
    let service = Server::new(Printer).into_service();
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let upgrades = Handoff::new(service.clone(), TokioExecutor::new());
            tokio::spawn(async move {
                let connection = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), TowerToHyperService::new(upgrades));
                let _closed: Result<(), hyper::Error> = connection.with_upgrades().await;
            });
        }
    });
    base
}

/// The client sends a text message and receives the bytes that the server answers.
#[tokio::test]
async fn a_text_label_comes_back_as_bytes() {
    let client = Client::new(&serve().await, ReqwestTransport::new()).unwrap();
    let labels = client.open_labels().await.unwrap();
    labels.receive_label_text("A-17 Oak shelf 49.90".to_owned()).await.unwrap();
    let Some(Ok(channels::LabelsServerMessage::LabelImage(image))) = labels.recv().await else {
        panic!("no label image")
    };
    assert_eq!(image, Bytes::from_static(b"A-17 Oak shelf 49.90"));
}

/// `?` on an `ApiError` in a method of the channel closes the connection with `1011`, never with the error's message.
#[tokio::test]
async fn an_api_error_of_a_method_closes_with_1011() {
    let (mut req, mut opening) =
        open("http://shop.example.com/labels".parse().unwrap(), http::Version::HTTP_11).unwrap();
    req.headers_mut().insert(http::header::HOST, http::HeaderValue::from_static("shop.example.com"));
    *req.body_mut() = opening.frames().unwrap();
    let resp = tower::ServiceExt::oneshot(Server::new(Printer).into_service(), req).await.unwrap();
    assert_eq!(resp.status(), http::StatusCode::SWITCHING_PROTOCOLS);
    let (head, body) = resp.into_parts();
    let mut socket = opening.finish(&head, body.into_stream(), 1 << 16).unwrap().0;
    socket.send(Message::Text("A-17 Oak shelf 49.90, solid oak, 180 cm wide".to_owned())).await.unwrap();
    while socket.recv().await.is_some() {}
    let frame = socket.close_frame().unwrap();
    assert_eq!((frame.code(), frame.reason()), (CloseCode::INTERNAL_ERROR, "Internal Server Error"));
}

/// A JSON request that bytes answer has no request method: the client sends it and receives the bytes from `recv`.
#[tokio::test]
async fn a_json_request_comes_back_as_bytes() {
    let client = Client::new(&serve().await, ReqwestTransport::new()).unwrap();
    let prints = client.open_prints("north".to_owned()).await.unwrap();
    prints.receive_print(types::Print::new("A-17")).await.unwrap();
    let Some(Ok(channels::PrintsServerMessage::Printed(image))) = prints.recv().await else { panic!("no print") };
    assert_eq!(image, Bytes::from_static(b"north A-17"), "the label of the SKU for the store in the address");
}
