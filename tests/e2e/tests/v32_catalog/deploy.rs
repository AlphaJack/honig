//! The page "Deploy" of the book: TLS served by the process itself, with client certificates for `mutualTLS`.

use honig::ReqwestTransport;
use std::convert::Infallible;
use std::sync::Arc;

use sha2::Digest as _;
use tokio_rustls::rustls;
use tokio_rustls::rustls::pki_types::pem::PemObject;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tower::ServiceExt as _;

use super::{Shop, api, ops, types};

// ANCHOR: tls
/// Returns the TLS configuration of the server: its certificate, HTTP/2 and HTTP/1.1 by ALPN, and a client certificate
/// signed by `clients_ca` when the client has one. A client without one still connects for the other schemes.
fn tls_config(cert: &[u8], key: &[u8], clients_ca: &[u8]) -> Result<rustls::ServerConfig, Box<dyn std::error::Error>> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut roots = rustls::RootCertStore::empty();
    for ca in CertificateDer::pem_slice_iter(clients_ca) {
        let ca = ca?;
        roots.add(ca)?;
    }
    let verifier = rustls::server::WebPkiClientVerifier::builder_with_provider(Arc::new(roots), Arc::clone(&provider))
        .allow_unauthenticated()
        .build()?;
    let chain = CertificateDer::pem_slice_iter(cert).collect::<Result<Vec<_>, _>>()?;
    let key = PrivateKeyDer::from_pem_slice(key)?;
    let mut config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_client_cert_verifier(verifier)
        .with_single_cert(chain, key)?;
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(config)
}

/// The subject of each client certificate that the server knows, by the SHA-256 digest of the certificate.
type Subjects = Arc<Vec<([u8; 32], String)>>;

/// Serves `service` over TLS on `listener`. Each request carries the address of its client, where `honig::peer`
/// finds it. It also carries the headers that a TLS terminator in front would set: `x-client-verify` and
/// `x-client-subject` of the certificate of the connection, in place of any copy that the client sent.
async fn serve_tls<S>(
    listener: tokio::net::TcpListener,
    config: rustls::ServerConfig,
    subjects: Subjects,
    service: S,
) -> std::io::Result<()>
where
    S: tower::Service<http::Request<hyper::body::Incoming>, Response = api::Response, Error = Infallible>,
    S: Clone + Send + 'static,
    S::Future: Send,
{
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    loop {
        let (stream, addr) = listener.accept().await?;
        let (acceptor, service, subjects) = (acceptor.clone(), service.clone(), Arc::clone(&subjects));
        tokio::spawn(async move {
            // A failed handshake ends this connection only.
            let Ok(tls) = acceptor.accept(stream).await else { return };
            let presented = tls.get_ref().1.peer_certificates().and_then(|c| c.first());
            let digest: Option<[u8; 32]> = presented.map(|c| sha2::Sha256::digest(c).into());
            let subject = digest.and_then(|d| subjects.iter().find(|(known, _)| *known == d)).map(|(_, s)| s.clone());
            let service = service.map_request(move |mut req: http::Request<_>| {
                let headers = req.headers_mut();
                headers.remove("x-client-verify");
                headers.remove("x-client-subject");
                if let Some(subject) = subject.as_deref().and_then(|s| http::HeaderValue::from_str(s).ok()) {
                    headers.insert("x-client-verify", http::HeaderValue::from_static("SUCCESS"));
                    headers.insert("x-client-subject", subject);
                }
                req.extensions_mut().insert(addr);
                req
            });
            let builder = hyper_util::server::conn::auto::Builder::new(hyper_util::rt::TokioExecutor::new());
            let service = hyper_util::service::TowerToHyperService::new(service);
            let io = hyper_util::rt::TokioIo::new(tls);
            if let Err(error) = builder.serve_connection_with_upgrades(io, service).await {
                tracing::warn!(%error, "connection failed");
            }
        });
    }
}
// ANCHOR_END: tls

/// The warehouse reports the stock with its client certificate. A client without one gets `401` from that operation
/// and still calls the operations of the other schemes. A client cannot vouch for itself with the headers.
#[tokio::test]
async fn the_server_verifies_a_client_certificate_over_its_own_tls() {
    let (ca, client_pem) = (include_bytes!("certs/ca.pem"), include_bytes!("certs/client.pem"));
    let client_der = CertificateDer::from_pem_slice(client_pem).unwrap();
    let subjects = Arc::new(vec![(sha2::Sha256::digest(&client_der).into(), "CN=warehouse".to_owned())]);
    let config = tls_config(include_bytes!("certs/server.pem"), include_bytes!("certs/server.key"), ca).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("https://localhost:{}/api/internal/v1", listener.local_addr().unwrap().port());
    tokio::spawn(serve_tls(listener, config, subjects, api::Server::new(Shop::default()).into_service()));

    let ca = reqwest::Certificate::from_pem(ca).unwrap();
    let key = include_bytes!("certs/client.key");
    let connect = |identity: Option<reqwest::Identity>| {
        let builder = reqwest::Client::builder().tls_certs_only([ca.clone()]);
        let builder = builder.resolve("localhost", ([127, 0, 0, 1], 0).into());
        let builder = match identity {
            Some(identity) => builder.identity(identity),
            None => builder,
        };
        builder.build().unwrap()
    };
    let client = |http| api::Client::new(&base_url, ReqwestTransport::with_client(http)).unwrap();
    let warehouse = client(connect(Some(reqwest::Identity::from_pem(&[&client_pem[..], key].concat()).unwrap())));
    let stranger = client(connect(None));
    let line = || {
        let line = types::StockLine { sku: "ACA-0001".to_owned().try_into().unwrap(), jars: 12.try_into().unwrap() };
        ops::report_stock::Params::new(line)
    };
    assert_eq!(warehouse.report_stock(line()).await.unwrap(), ops::report_stock::Response::NoContent);
    assert!(stranger.report_stock(line()).await.is_err());
    let forged = connect(None)
        .post(format!("{base_url}/stock"))
        .header("x-client-verify", "SUCCESS")
        .header("x-client-subject", "CN=warehouse")
        .header("content-type", "application/json")
        .body(r#"{"sku":"ACA-0001","jars":12}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(forged.status(), 401, "a client sets the headers of the terminator itself");
}
