//! A secret that a client sends or a server receives shows in no `Debug`, error, response body or wide event.

use honig::__private::{PresentedCredentials, Scheme, new_request};
use honig::Presented;
use honig::Presents as _;
use honig::ReqwestTransport;
use std::sync::{Arc, Mutex};

use shop::api::internal::{self as api, operations as ops};

use super::auth::Server;
use crate::wide_events::recorded;

/// The secret that each credential carries.
const CANARY: &str = "canary-5ecret";

fn assert_hidden<'a>(shown: impl IntoIterator<Item = &'a String>) {
    for shown in shown {
        assert!(!shown.contains(CANARY), "{shown}");
    }
}

#[test]
fn no_credential_shows_its_secret() {
    let token: honig::Token =
        serde_json::from_value(serde_json::json!({"access_token": CANARY, "refresh_token": CANARY})).unwrap();
    let device: honig::DeviceCode = serde_json::from_value(serde_json::json!({
        "device_code": CANARY, "user_code": "WDJB-MJHT", "verification_uri": "https://example.com/device", "expires_in": 600
    }))
    .unwrap();
    let client = api::Client::new("http://127.0.0.1:9", ReqwestTransport::new()).unwrap().with_bearer(CANARY);
    let login = format!("ann:{CANARY}");
    let mut request = new_request("GET", format!("/products?key={CANARY}"), vec![]).unwrap();
    request.headers_mut().insert("authorization", format!("Bearer {CANARY}").try_into().unwrap());
    let satisfied = PresentedCredentials {
        auth: vec![(Scheme::Bearer("bearer"), CANARY.to_owned())],
        ..PresentedCredentials::default()
    };
    assert_hidden(&[
        format!("{client:?}"),
        format!("{:?}", honig::OAuthClient::new("app").with_secret(CANARY)),
        format!("{token:?}"),
        format!("{device:?}"),
        format!("{:?}", honig::Pkce::from_verifier(CANARY)),
        format!("{:?}", honig::Credential::<ops::Operation>::from(CANARY.to_owned())),
        format!("{:?}", honig::Basic::of(&login)),
        format!("{:?}", Presented::Basic { user: "ann", password: CANARY }),
        format!("{:?}", [Presented::Bearer(CANARY), Presented::ApiKey(CANARY)]),
        format!("{:?}", Presented::Http { scheme: "Digest", value: CANARY }),
        format!("{satisfied:?}"),
        format!("{:?}", honig::Context::new(request, (), satisfied)),
    ]);
}

/// What a layer that logs each request shows, the response and the wide event, for a request that the server takes
/// and for one that it refuses.
#[tokio::test]
async fn a_server_shows_no_credential_of_a_request() {
    for verify in [|_: &str, _: &api::Request| Some("ann".to_owned()), |_: &str, _: &api::Request| None] {
        let logged = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&logged);
        let logging = tower::filter::FilterLayer::new(move |req: api::OperationRequest<Server>| {
            let line = format!("{req:?} {:?} {:?}", req.presented(), api::server::credentials(&req));
            log.lock().unwrap().push(line);
            Ok::<_, api::ApiError>(req)
        });
        let service = api::Server::new(Server(verify)).operation_layer(logging).into_service();
        let client = api::Client::new("", service).unwrap().with_bearer(CANARY);
        let (answer, records) = recorded(client.list_products(ops::list_products::Params::new())).await;
        let answer = match answer {
            Ok(resp) => format!("{resp:?}"),
            Err(e) => format!("{e} {e:?}"),
        };
        let records: Vec<String> = records.iter().map(ToString::to_string).collect();
        assert_hidden(logged.lock().unwrap().iter().chain([&answer]).chain(&records));
    }
}
