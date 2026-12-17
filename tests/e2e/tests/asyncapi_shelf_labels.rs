//! Hand-written checks for the `shelf-labels` fixture: a WebSocket channel whose messages are plain text and bytes.

use e2e::asyncapi_shelf_labels::api::{self, Client, Server, channels, operations as ops, server};
use honig::websocket::{CloseCode, CloseFrame, HyperUpgrades};
use honig::{Bytes, ReqwestTransport};
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::service::TowerToHyperService;

/// Prints each shelf label as the bytes of its text.
struct Printer;

/// One connection: it answers each label text with its printed label.
struct Labels {
    sender: ops::labels_socket::Sender,
}

impl server::Api for Printer {
    type LabelsSocket = Labels;

    async fn labels_socket(&self, req: ops::labels_socket::Request) -> Result<Labels, api::ApiError> {
        Ok(Labels { sender: req.sender })
    }
}

impl server::LabelsSocket for Labels {
    async fn receive_label_text(&mut self, message: String) -> Result<(), CloseFrame> {
        self.sender
            .send_label_image(Bytes::from(message.into_bytes()))
            .await
            .map_err(|closed| CloseFrame::new(CloseCode::GOING_AWAY, closed.to_string()))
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
            let upgrades = HyperUpgrades::new(service.clone(), TokioExecutor::new());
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
    let mut labels = client.open_labels().await.unwrap();
    labels.receive_label_text("A-17 Oak shelf 49.90".to_owned()).await.unwrap();
    let Some(Ok(channels::LabelsServerMessage::LabelImage(image))) = labels.recv().await else {
        panic!("no label image")
    };
    assert_eq!(image, Bytes::from_static(b"A-17 Oak shelf 49.90"));
}
