//! A `mutualTLS` requirement is satisfied only when `verify_mtls` says so. Nothing in the request proves a client
//! certificate. So the `Api` checks what the TLS terminator vouched for.

use crate::support;

use honig::__private::new_request;
use honig::__private::new_response;
use honig::Body;
use honig::Pkce;
use honig::http::HeaderName;
use honig::http::HeaderValue;
use honig::http::StatusCode;
use std::sync::{Arc, Mutex};

use e2e::v32_mtls::api::{self, operations as ops};

/// Trusts a certificate that its TLS terminator vouched for (`x-client-verify: SUCCESS`) and every other credential.
/// Each credential stands for who sent it.
struct Server;

impl api::Api for Server {
    type Mtls = String;
    type Bearer = String;
    type QueryKey = String;
    type BasicAuth = String;
    /// The TLS terminator in front verified the certificate. It says so in headers that it sets itself. The subject of
    /// the certificate is who sent the request.
    async fn verify_mtls(&self, request: &api::Request) -> Result<Option<String>, api::ApiError> {
        let header = |name: &str| request.headers().get(name).and_then(|v| v.to_str().ok());
        if header("x-client-verify") != Some("SUCCESS") {
            return Ok(None);
        }
        Ok(header("x-client-subject").map(str::to_owned))
    }
    async fn verify_bearer(&self, token: &str, _: &api::Request) -> Result<Option<String>, api::ApiError> {
        Ok(Some(token.to_owned()))
    }
    async fn verify_query_key(&self, key: &str, _: &api::Request) -> Result<Option<String>, api::ApiError> {
        Ok(Some(key.to_owned()))
    }
    async fn verify_basic_auth(
        &self,
        login: api::Basic<'_>,
        _: &api::Request,
    ) -> Result<Option<String>, api::ApiError> {
        Ok(Some(login.user.to_owned()))
    }

    async fn keyed(&self, req: ops::keyed::Request<Self>) -> Result<ops::keyed::Response, api::ApiError> {
        Ok(ops::keyed::Response::Ok(req.security.basic_auth))
    }
    async fn private(&self, req: ops::private::Request<Self>) -> Result<ops::private::Response, api::ApiError> {
        Ok(ops::private::Response::Ok(req.security))
    }
    async fn token(&self, req: ops::token::Request<Self>) -> Result<ops::token::Response, api::ApiError> {
        Ok(ops::token::Response::Ok(req.security))
    }
}

/// The status and the body of the answer to a `GET` of `path` with `headers`.
async fn get(path: &str, headers: &[(&str, &str)]) -> (u16, String) {
    let mut req = new_request("GET", path.to_owned(), vec![]).unwrap();
    for (k, v) in headers {
        req.headers_mut().append(HeaderName::try_from(*k).unwrap(), HeaderValue::try_from((*v).to_owned()).unwrap());
    }
    let resp = api::Server::new(Server).into_service().handle(req).await;
    (resp.status().as_u16(), String::from_utf8_lossy(resp.body().bytes()).into_owned())
}

#[tokio::test]
async fn unverified_mutual_tls_is_refused() {
    assert_eq!(get("/private", &[]).await.0, 401);
}

#[tokio::test]
async fn other_schemes_need_no_certificate() {
    assert_eq!(get("/token", &[("authorization", "Bearer t")]).await, (200, "\"t\"".to_owned()));
}

#[tokio::test]
async fn the_verify_method_of_the_scheme_decides() {
    assert_eq!(get("/private", &[("x-client-verify", "FAILED")]).await.0, 401);
    let verified = [("x-client-verify", "SUCCESS"), ("x-client-subject", "CN=partner")];
    assert_eq!(get("/private", &verified).await, (200, "\"CN=partner\"".to_owned()));
}

/// Takes the key `k1` and the login `ann:pw`, and nothing else.
struct Strict;

impl api::Api for Strict {
    type Mtls = &'static str;
    type Bearer = &'static str;
    type QueryKey = &'static str;
    type BasicAuth = &'static str;

    async fn verify_mtls(&self, _: &api::Request) -> Result<Option<&'static str>, api::ApiError> {
        Ok(None)
    }
    async fn verify_bearer(&self, _: &str, _: &api::Request) -> Result<Option<&'static str>, api::ApiError> {
        Ok(None)
    }
    async fn verify_query_key(&self, key: &str, _: &api::Request) -> Result<Option<&'static str>, api::ApiError> {
        Ok(bool::from(key.as_bytes().ct_eq(b"k1")).then_some("key holder"))
    }
    async fn verify_basic_auth(
        &self,
        login: api::Basic<'_>,
        _: &api::Request,
    ) -> Result<Option<&'static str>, api::ApiError> {
        Ok((login.user == "ann" && login.password == "pw").then_some("ann"))
    }

    async fn keyed(&self, req: ops::keyed::Request<Self>) -> Result<ops::keyed::Response, api::ApiError> {
        let ops::keyed::Security { basic_auth: login, query_key: key } = &req.security;
        assert_eq!((*key, *login), ("key holder", "ann"), "the value of each scheme of the alternative");
        Ok(ops::keyed::Response::Ok(format!("{login} with the {key}")))
    }
    async fn private(&self, req: ops::private::Request<Self>) -> Result<ops::private::Response, api::ApiError> {
        Ok(ops::private::Response::Ok(req.security.to_owned()))
    }
    async fn token(&self, req: ops::token::Request<Self>) -> Result<ops::token::Response, api::ApiError> {
        Ok(ops::token::Response::Ok(req.security.to_owned()))
    }
}

/// `[{query_key, basic-auth}]`: both credentials must be valid. A present but forged one fails the whole alternative.
#[tokio::test]
async fn an_and_requirement_needs_every_credential_valid() {
    let keyed = async |key: &str, login: &str| {
        let path = format!("/keyed?key={key}");
        let mut req = new_request("GET", path, vec![]).unwrap();
        let basic = format!("Basic {}", honig::__private::base64(login.as_bytes()));
        req.headers_mut().append("authorization", HeaderValue::try_from(basic).unwrap());
        api::Server::new(Strict).into_service().handle(req).await.status().as_u16()
    };
    assert_eq!(keyed("k1", "ann:pw").await, 200);
    assert_eq!(keyed("forged", "ann:pw").await, 401, "a forged key with a valid login");
    assert_eq!(keyed("k1", "ann:guess").await, 401, "a valid key with a wrong password");
}

/// RFC 7636, Appendix B: the PKCE challenge is the own SHA-256 of honig.
#[test]
fn pkce_challenge_matches_the_rfc() {
    let p = Pkce::from_verifier("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk");
    assert_eq!(p.challenge, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
}

/// A verifier longer than one 64-byte block exercises the block loop.
#[test]
fn pkce_challenge_of_a_long_verifier() {
    let p = Pkce::from_verifier(&"x".repeat(200));
    assert_eq!(p.challenge, "qiDCPjIBg0BQZ54diJQbmm_tBVfJpwXLLDFeLmP9SG0");
}

/// SHA-256 padding edges. 55 and 56 bytes straddle the length field. 63 to
/// 64 and 119 to 120 straddle the block boundary. Expected values come from `openssl dgst`.
#[test]
fn pkce_challenge_at_padding_edges() {
    let cases = [
        (0, "47DEQpj8HBSa-_TImW-5JCeuQeRkm5NMpJWZG3hSuFU"),
        (55, "1eKFaDzU78AtAhpcYgFGlJWJAQBdb3HongmJ-sd-QHI"),
        (56, "BMJiYTcO51QVSdFt7jIMcj4_0UZx5moJmv4KN3wWiI4"),
        (63, "dSILRyGCeOZW8gE7uPDEVaJerwHobGSSTp1I2Jd21vI"),
        (64, "fOEAlx9k5wAej-WlGXPs3-HO1Cvv5-6NX9YhlQa1OTw"),
        (119, "AAtI1O3w-nvuPGI27NJ4W6pdtO64u1Q0GwKeDZ-l-ww"),
        (120, "E_BaC1lHh_Xs0xXtyWFBvTJDID0bfU8INvNzCLJ2upg"),
        (128, "JNobgdCxbfZCju5zxp_LKpPHa8bfcG8MZnD-a_6ABGQ"),
    ];
    for (n, want) in cases {
        assert_eq!(Pkce::from_verifier(&"x".repeat(n)).challenge, want, "{n} bytes");
    }
}

/// Keeps the last request a client sent.
type Seen = Arc<Mutex<Option<api::Request>>>;

fn recorder(seen: &Seen) -> impl api::Transport {
    let keep = seen.clone();
    support::loopback(move |req: api::Request| {
        *keep.lock().unwrap() = Some(req);
        let mut resp = new_response(StatusCode::OK);
        resp.headers_mut().insert("content-type", HeaderValue::from_static("application/json"));
        *resp.body_mut() = Body::from(b"\"ann\"".to_vec());
        std::future::ready(resp)
    })
}

#[tokio::test]
async fn typed_setters_put_each_credential_where_its_scheme_says() {
    let seen = Seen::default();
    let client = api::Client::new("", recorder(&seen))
        .unwrap()
        .with_query_key("k1")
        .with_basic_auth("ann", "pw")
        .with_bearer("t0k");
    assert!(matches!(client.keyed().await.unwrap(), ops::keyed::Response::Ok(sender) if sender == "ann"));
    let req = seen.lock().unwrap().take().expect("sent");
    assert!(req.uri().to_string().ends_with("?key=k1"), "{}", req.uri().to_string());
    // `ann:pw` in base64.
    assert_eq!(req.headers().get("authorization").and_then(|v| v.to_str().ok()), Some("Basic YW5uOnB3"));
    client.token().await.unwrap();
    let req = seen.lock().unwrap().take().expect("sent");
    assert_eq!(req.headers().get("authorization").and_then(|v| v.to_str().ok()), Some("Bearer t0k"));
}

use crate::malformed;
use subtle::ConstantTimeEq as _;

static FIXTURE: malformed::Fixture = malformed::Fixture {
    routes: &[
        (ops::private::METHOD, ops::private::PATH),
        (ops::token::METHOD, ops::token::PATH),
        (ops::keyed::METHOD, ops::keyed::PATH),
    ],
    segments: &[],
    query_names: &["key"],
    header_names: &[],
};

proptest::proptest! {
    #![proptest_config(malformed::config())]

    #[test]
    fn malformed_requests_get_a_client_error(case in malformed::case(&FIXTURE)) {
        malformed::check(api::Server::new(Server).into_service(), &case)?;
    }
}
