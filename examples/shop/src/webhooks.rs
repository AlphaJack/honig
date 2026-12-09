//! The callbacks that the shop sends: signed over the body, and only to public addresses over `https`.

use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use hmac::{Hmac, KeyInit as _, Mac as _};
use honig::OperationRequest;
use honig::http::{HeaderValue, StatusCode};
use sha2::Sha256;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::api::internal::{self as api, types};

// ANCHOR: signed-body
/// The key that the sender and the receiver share. A real one comes from the configuration.
const SIGNING_KEY: &[u8] = b"a key of at least 32 random bytes";
/// How far the time of a signature may be from now. An older request is a replay.
pub const TOLERANCE: Duration = Duration::from_mins(5);

/// Returns the HMAC-SHA256 of a request over `id.timestamp.body`.
#[expect(clippy::expect_used, reason = "HMAC accepts a key of any length")]
fn mac(id: &[u8], timestamp: &[u8], body: &[u8]) -> Hmac<Sha256> {
    let mut mac = Hmac::<Sha256>::new_from_slice(SIGNING_KEY).expect("HMAC accepts a key of any length");
    for part in [id, b".", timestamp, b".", body] {
        mac.update(part);
    }
    mac
}

/// Returns the value of the `webhook-signature` header of a request.
pub fn signature(id: &str, timestamp: &str, body: &[u8]) -> String {
    let mac = mac(id.as_bytes(), timestamp.as_bytes(), body).finalize().into_bytes();
    format!("v1,{}", BASE64_STANDARD.encode(mac))
}

/// Returns the seconds since the Unix epoch.
fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Signs a request in the transport of a client, where the request is final and includes the body.
///
/// # Panics
///
/// Never: the ID, the timestamp and the signature are ASCII.
#[expect(clippy::expect_used, reason = "the header values are ASCII")]
pub fn sign(mut req: api::Request) -> api::Request {
    static SENT: AtomicU64 = AtomicU64::new(0);
    let id = format!("msg_{}_{}", now(), SENT.fetch_add(1, Ordering::Relaxed));
    let timestamp = now().to_string();
    let signature = signature(&id, &timestamp, req.body().bytes());
    for (name, value) in [("webhook-id", id), ("webhook-timestamp", timestamp), ("webhook-signature", signature)] {
        req.headers_mut().insert(name, HeaderValue::try_from(value).expect("the value is ASCII"));
    }
    req
}

/// Verifies the signature of a request over its body. The filter owns the request, so it collects the body itself.
/// The operation then decodes the same bytes and collects nothing again.
///
/// # Errors
///
/// `401` when the signature does not match the body or is older than [`TOLERANCE`].
pub async fn verify<Id, V>(mut req: OperationRequest<Id, V>) -> Result<OperationRequest<Id, V>, api::ApiError> {
    let header = |name| req.headers().get(name).and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned();
    let (id, timestamp, signature) = (header("webhook-id"), header("webhook-timestamp"), header("webhook-signature"));
    let fresh = timestamp.parse::<u64>().is_ok_and(|t| now().abs_diff(t) <= TOLERANCE.as_secs());
    let mac = mac(id.as_bytes(), timestamp.as_bytes(), honig::read_body(&mut req).await?);
    // The header may carry several signatures, one per key in use: any of them may match.
    let signed = (signature.split(' '))
        .filter_map(|s| s.strip_prefix("v1,"))
        .filter_map(|s| BASE64_STANDARD.decode(s).ok())
        .any(|s| mac.clone().verify_slice(&s).is_ok());
    if fresh && signed {
        Ok(req)
    } else {
        Err(api::ApiError::new(StatusCode::UNAUTHORIZED, &types::Error::new("invalid signature")))
    }
}
// ANCHOR_END: signed-body

// ANCHOR: sender
/// Returns a client that signs each callback and reaches only the public addresses of the host of `url`, over
/// `https`. A client chooses `url`, so without this check it could make the shop call its own network.
///
/// # Errors
///
/// When `url` is not `https` or its host resolves to an address that is not public.
pub async fn sender(url: &str) -> Result<api::WebhookClient, String> {
    let url = reqwest::Url::parse(url).map_err(|e| e.to_string())?;
    let host = url.host_str().filter(|_| url.scheme() == "https").ok_or("a callback URL is https")?;
    let addrs: Vec<SocketAddr> = (tokio::net::lookup_host((host, url.port_or_known_default().unwrap_or(443))).await)
        .map_err(|e| e.to_string())?
        .collect();
    if addrs.is_empty() || !addrs.iter().all(|a| public(a.ip())) {
        return Err(format!("{host} is not a public address"));
    }
    // The connection uses the addresses checked here: the name cannot resolve to another one in between.
    let client = (reqwest::Client::builder().https_only(true).resolve_to_addrs(host, &addrs).build())
        .map_err(|e| e.to_string())?;
    Ok(signed(honig::ReqwestTransport::with_client(client)))
}

/// Returns whether `ip` is reachable from the internet: not private, loopback, link-local or reserved.
fn public(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => {
            let shared = v4.octets()[0] == 100 && v4.octets()[1] & 0xc0 == 64;
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_documentation()
                || shared)
        }
        IpAddr::V6(v6) => {
            !(v6.is_loopback() || v6.is_unspecified() || v6.is_unique_local() || v6.is_unicast_link_local())
        }
    }
}

/// Returns a client over `transport` that signs each callback.
pub fn signed(transport: impl honig::Transport) -> api::WebhookClient {
    api::WebhookClient::new(tower::ServiceBuilder::new().map_request(sign).service(transport))
}
// ANCHOR_END: sender
