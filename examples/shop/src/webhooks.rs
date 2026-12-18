//! The callbacks that the shop sends: signed over the body, and only to public addresses over `https`.

use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use hmac::{Hmac, KeyInit as _, Mac as _};
use honig::OperationRequest;
use honig::http::{HeaderValue, StatusCode};
use sha2::Sha256;
use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::api::internal::{self as api, types};
use crate::store::lock;
use honig::ReqwestTransport;

// ANCHOR: signed-body
/// The key from which the shop derives the key of each receiver. A real one comes from the configuration.
const SHOP_KEY: &[u8] = b"a key of at least 32 random bytes";
/// How far the time of a signature may be from now. An older request is a replay.
pub const TOLERANCE: Duration = Duration::from_mins(5);

/// The key that the shop and one receiver share.
pub type Key = [u8; 32];

/// Returns an HMAC-SHA256 under `key`.
#[expect(clippy::expect_used, reason = "HMAC accepts a key of any length")]
fn hmac(key: &[u8]) -> Hmac<Sha256> {
    Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts a key of any length")
}

/// Returns the key of the receiver at `url`: the HMAC of its origin under the shop's key. The receiver gets it when it
/// signs up, so a callback signed for one receiver fails at every other.
///
/// # Errors
///
/// When `url` is not a URL with a scheme, a host and a port.
pub fn receiver_key(url: &str) -> Result<Key, String> {
    let origin = reqwest::Url::parse(url).map_err(|e| e.to_string())?.origin();
    if !origin.is_tuple() {
        return Err(format!("{url} has no origin"));
    }
    Ok(hmac(SHOP_KEY).chain_update(origin.ascii_serialization()).finalize().into_bytes().into())
}

/// Returns the HMAC-SHA256 of a request under `key` over `id.timestamp.body`.
fn mac(key: &Key, id: &[u8], timestamp: &[u8], body: &[u8]) -> Hmac<Sha256> {
    let mut mac = hmac(key);
    for part in [id, b".", timestamp, b".", body] {
        mac.update(part);
    }
    mac
}

/// Returns the value of the `webhook-signature` header of a request under `key`.
pub fn signature(key: &Key, id: &str, timestamp: &str, body: &[u8]) -> String {
    let mac = mac(key, id.as_bytes(), timestamp.as_bytes(), body).finalize().into_bytes();
    format!("v1,{}", BASE64_STANDARD.encode(mac))
}

/// Returns the seconds since the Unix epoch.
fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Signs a request under `key` in the transport of a client, where the request is final and includes the body.
///
/// # Panics
///
/// Never: the ID, the timestamp and the signature are ASCII.
#[expect(clippy::expect_used, reason = "the header values are ASCII")]
pub fn sign(key: &Key, mut req: api::Request) -> api::Request {
    static SENT: AtomicU64 = AtomicU64::new(0);
    let id = format!("msg_{}_{}", now(), SENT.fetch_add(1, Ordering::Relaxed));
    let timestamp = now().to_string();
    let signature = signature(key, &id, &timestamp, req.body().bytes());
    for (name, value) in [("webhook-id", id), ("webhook-timestamp", timestamp), ("webhook-signature", signature)] {
        req.headers_mut().insert(name, HeaderValue::try_from(value).expect("the value is ASCII"));
    }
    req
}

/// Verifies the signature under `key` of a request over its body. The filter owns the request, so it collects the body
/// itself. The operation then decodes the same bytes and collects nothing again.
///
/// # Errors
///
/// `401` when the signature does not match the body under `key`, is older than [`TOLERANCE`] or signs an ID that was
/// accepted before.
pub async fn verify<Id, V>(
    key: Key,
    mut req: OperationRequest<Id, V>,
) -> Result<OperationRequest<Id, V>, api::ApiError> {
    /// The time and the ID of each accepted request whose time is within [`TOLERANCE`].
    static ACCEPTED_IDS: Mutex<BTreeSet<(u64, String)>> = Mutex::new(BTreeSet::new());
    let header = |name| req.headers().get(name).and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned();
    let (id, timestamp, signature) = (header("webhook-id"), header("webhook-timestamp"), header("webhook-signature"));
    let now = now();
    let time = timestamp.parse::<u64>().ok().filter(|t| now.abs_diff(*t) <= TOLERANCE.as_secs());
    let mac = mac(&key, id.as_bytes(), timestamp.as_bytes(), honig::read_body(&mut req).await?);
    // The header may carry several signatures, one per key in use: any of them may match.
    let signed = (signature.split(' '))
        .filter_map(|s| s.strip_prefix("v1,"))
        .filter_map(|s| BASE64_STANDARD.decode(s).ok())
        .any(|s| mac.clone().verify_slice(&s).is_ok());
    if let Some(time) = time
        && signed
    {
        let mut accepted_ids = lock(&ACCEPTED_IDS)?;
        // An older request fails the time check, so its ID is dropped.
        *accepted_ids = accepted_ids.split_off(&(now.saturating_sub(TOLERANCE.as_secs()), String::new()));
        if accepted_ids.insert((time, id)) {
            return Ok(req);
        }
    }
    Err(api::ApiError::new(StatusCode::UNAUTHORIZED, &types::Error::new("invalid signature")))
}
// ANCHOR_END: signed-body

// ANCHOR: sender
/// Returns a client that signs each callback for the receiver at `url` and reaches only its public addresses.
///
/// It signs under the key of that receiver and sends over `https`. A client chooses `url`, so without this check it
/// could make the shop call its own network.
///
/// # Errors
///
/// When `url` is not `https` or its host resolves to an address that is not public.
pub async fn sender(url: &str) -> Result<api::WebhookClient, String> {
    let url = reqwest::Url::parse(url).map_err(|e| e.to_string())?;
    let host = url.host_str().filter(|_| url.scheme() == "https").ok_or("the URL is not https")?;
    let addrs: Vec<SocketAddr> = (tokio::net::lookup_host((host, url.port_or_known_default().unwrap_or(443))).await)
        .map_err(|e| e.to_string())?
        .collect();
    if addrs.is_empty() || !addrs.iter().all(|a| public(a.ip())) {
        return Err(format!("{host} is not a public address"));
    }
    // The connection uses the addresses checked here: the name cannot resolve to another one in between.
    let client = builder().resolve_to_addrs(host, &addrs).build().map_err(|e| e.to_string())?;
    Ok(signed(ReqwestTransport::with_client(client), receiver_key(url.as_str())?))
}

/// Returns the client settings of `sender`. A redirect or a proxy would reach an address that `sender` never checked.
fn builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder().https_only(true).redirect(reqwest::redirect::Policy::none()).no_proxy()
}

/// Returns a client over `transport` that signs each callback under `key`.
pub fn signed(transport: impl honig::Transport, key: Key) -> api::WebhookClient {
    api::WebhookClient::new(tower::ServiceBuilder::new().map_request(move |req| sign(&key, req)).service(transport))
}
// ANCHOR_END: sender

/// The IPv4 blocks that the internet does not route to a host: the special-purpose ones of IANA, multicast and the
/// reserved block.
const NOT_PUBLIC_V4: [(Ipv4Addr, u8); 14] = [
    (Ipv4Addr::UNSPECIFIED, 8),
    (Ipv4Addr::new(10, 0, 0, 0), 8),
    (Ipv4Addr::new(100, 64, 0, 0), 10),
    (Ipv4Addr::new(127, 0, 0, 0), 8),
    (Ipv4Addr::new(169, 254, 0, 0), 16),
    (Ipv4Addr::new(172, 16, 0, 0), 12),
    (Ipv4Addr::new(192, 0, 0, 0), 24),
    (Ipv4Addr::new(192, 0, 2, 0), 24),
    (Ipv4Addr::new(192, 88, 99, 0), 24),
    (Ipv4Addr::new(192, 168, 0, 0), 16),
    (Ipv4Addr::new(198, 18, 0, 0), 15),
    (Ipv4Addr::new(198, 51, 100, 0), 24),
    (Ipv4Addr::new(203, 0, 113, 0), 24),
    (Ipv4Addr::new(224, 0, 0, 0), 3),
];

/// The special-purpose IPv6 blocks inside the global unicast block `2000::/3`.
const NOT_PUBLIC_V6: [(Ipv6Addr, u8); 4] = [
    (Ipv6Addr::new(0x2001, 0, 0, 0, 0, 0, 0, 0), 23),
    (Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 0), 32),
    (Ipv6Addr::new(0x2002, 0, 0, 0, 0, 0, 0, 0), 16),
    (Ipv6Addr::new(0x3fff, 0, 0, 0, 0, 0, 0, 0), 20),
];

/// Returns whether `ip` is reachable from the internet: a unicast address outside every special-purpose block. An
/// address of the NAT64 prefix `64:ff9b::/96` is the IPv4 address that it ends with.
fn public(ip: IpAddr) -> bool {
    let within = |ip: u128, net: u128, len: u8, bits: u8| (ip ^ net) >> (bits - len) == 0;
    match ip.to_canonical() {
        IpAddr::V4(v4) => {
            !NOT_PUBLIC_V4.iter().any(|(net, len)| within(u32::from(v4).into(), u32::from(*net).into(), *len, 32))
        }
        IpAddr::V6(v6) => match v6.segments() {
            [0x64, 0xff9b, 0, 0, 0, 0, _, _] => {
                let [.., a, b, c, d] = v6.octets();
                public(IpAddr::V4(Ipv4Addr::new(a, b, c, d)))
            }
            _ => {
                within(v6.to_bits(), 0x2000 << 112, 3, 128)
                    && !NOT_PUBLIC_V6.iter().any(|(net, len)| within(v6.to_bits(), net.to_bits(), *len, 128))
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_addresses_that_the_internet_routes_are_public() {
        let routed = ["8.8.4.4", "1.1.1.1", "2a00:1450::1", "64:ff9b::808:404"];
        let unrouted = [
            "0.1.2.3",
            "10.0.0.1",
            "100.64.0.1",
            "127.0.0.1",
            "169.254.169.254",
            "198.18.0.1",
            "224.0.0.1",
            "240.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "::ffff:127.0.0.1",
            "64:ff9b::a00:1",
            "64:ff9b:1::1",
            "fc00::1",
            "fe80::1",
            "ff02::1",
            "2001:db8::1",
            "2002:a00:1::1",
        ];
        for address in routed {
            assert!(public(address.parse().unwrap()), "{address}");
        }
        for address in unrouted {
            assert!(!public(address.parse().unwrap()), "{address}");
        }
    }

    /// A redirect is the answer: the client never sends the callback to the address that it names.
    #[tokio::test]
    async fn a_redirect_is_not_followed() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = axum::Router::new()
            .route("/", axum::routing::post(|| async { axum::response::Redirect::temporary("/inside") }))
            .route("/inside", axum::routing::post(|| async { "inside" }));
        tokio::spawn(async move { axum::serve(listener, app).await });
        let client = builder().https_only(false).build().unwrap();
        let answer = client.post(format!("http://{addr}/")).send().await.unwrap();
        assert_eq!(answer.status(), StatusCode::TEMPORARY_REDIRECT);
    }
}
