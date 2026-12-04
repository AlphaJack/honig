//! A bearer token that is a JWT: its signature, its expiry, its issuer and its audience checked in `verify_bearer`.

use honig::http::StatusCode;
use jsonwebtoken::jwk::JwkSet;
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation};
use std::collections::BTreeMap;

use shop::api::internal::{self as api, operations as ops, types};
use tower::ServiceExt;

/// The operations that a server of this file does not serve. Those after `;` take no parameters.
macro_rules! not_here {
    ($($operation:ident),*; $($bare:ident),*) => {
        not_here!($($operation),*);
        $(
            async fn $bare(
                &self,
                _: ops::$bare::Security<Self>,
                _: &api::Context<'_>,
            ) -> Result<ops::$bare::Response, api::ApiError> {
                Err(api::ApiError::new(StatusCode::NOT_IMPLEMENTED, &api::types::Error::new("not here")))
            }
        )*
    };
    ($($operation:ident),*) => {$(
        async fn $operation(
            &self,
            _: ops::$operation::Params,
            _: ops::$operation::Security<Self>,
            _: &api::Context<'_>,
        ) -> Result<ops::$operation::Response, api::ApiError> {
            Err(api::ApiError::new(StatusCode::NOT_IMPLEMENTED, &api::types::Error::new("not here")))
        }
    )*};
}

/// Who signs the tokens, and who they are for.
const ISSUER: &str = "https://login.shop.example.com";
const AUDIENCE: &str = "shop-internal";

// ANCHOR: keys
/// The public keys of the identity provider by their `kid`, loaded at startup from its JWK set. A new key in the set
/// signs tokens without a deploy.
struct Keys(BTreeMap<String, DecodingKey>);

impl Keys {
    /// The keys of a JWK set. A key without a `kid`, or of a kind that `jsonwebtoken` does not read, is left out.
    fn new(set: &JwkSet) -> Self {
        let keys = set.keys.iter().filter_map(|jwk| {
            let kid = jwk.common.key_id.clone()?;
            Some((kid, DecodingKey::from_jwk(jwk).ok()?))
        });
        Self(keys.collect())
    }
}
// ANCHOR_END: keys

// ANCHOR: claims
/// The member of the staff that a token stands for: its `sub`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct StaffId(String);

/// The claims that the shop reads. `jsonwebtoken` checks `exp`, `iss` and `aud` itself.
#[derive(serde::Serialize, serde::Deserialize)]
struct Claims {
    sub: String,
    /// The scopes, separated by spaces, as in OAuth 2.0.
    #[serde(default)]
    scope: String,
    exp: u64,
    iss: String,
    aud: String,
}
// ANCHOR_END: claims

/// A catalog whose staff signs in with an identity provider.
struct Signed {
    keys: Keys,
}

impl api::Api for Signed {
    fn error_response(rejection: api::Rejection) -> api::Response {
        super::error_body(rejection)
    }

    // ANCHOR: verify
    type Bearer = StaffId;

    /// The member of the staff that the token stands for, and its scopes. `None` for a token that is not signed by a
    /// key of the set, has expired, or was issued by or for someone else: the server answers 401.
    async fn verify_bearer(
        &self,
        token: &str,
        _: &api::Request,
    ) -> Result<Option<api::Granted<StaffId, ops::BearerScope>>, api::ApiError> {
        let Some(key) =
            jsonwebtoken::decode_header(token).ok().and_then(|h| h.kid).and_then(|kid| self.keys.0.get(&kid))
        else {
            return Ok(None);
        };
        let mut validation = Validation::new(Algorithm::EdDSA);
        validation.set_issuer(&[ISSUER]);
        validation.set_audience(&[AUDIENCE]);
        validation.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
        let Ok(token) = jsonwebtoken::decode::<Claims>(token, key, &validation) else {
            return Ok(None);
        };
        // The provider may issue scopes for other APIs too: those this API does not know are left out.
        let scopes = token.claims.scope.split_whitespace().filter_map(ops::BearerScope::from_name).collect();
        Ok(Some(api::Granted { value: StaffId(token.claims.sub), scopes }))
    }
    // ANCHOR_END: verify

    async fn list_products(
        &self,
        _: ops::list_products::Params,
        staff: ops::list_products::Security<Self>,
        _: &api::Context<'_>,
    ) -> Result<ops::list_products::Response, api::ApiError> {
        Ok(ops::list_products::Response::Ok { body: vec![], x_next: Some(staff.0.clone()) })
    }

    async fn create_product(
        &self,
        params: ops::create_product::Params,
        _: ops::create_product::Security<Self>,
        _: &api::Context<'_>,
    ) -> Result<ops::create_product::Response, api::ApiError> {
        Ok(ops::create_product::Response::Created(types::Product::from_request(params.body, 0)))
    }
    not_here!(
        get_product,
        export_products,
        create_export,
        delete_product,
        get_product_photo,
        put_product_photo;
        stream_product_events
    );
    no_back_office!();
}

/// An identity provider of the test: an Ed25519 key pair made at run time, and the JWK set of its public key.
struct Provider {
    key: EncodingKey,
    set: JwkSet,
}

impl Provider {
    fn new(kid: &str) -> Self {
        let pair = aws_lc_rs::signature::Ed25519KeyPair::generate().unwrap();
        let key = EncodingKey::from_ed_der(pair.to_pkcs8v1().unwrap().as_ref());
        let mut jwk = jsonwebtoken::jwk::Jwk::from_encoding_key(&key, Algorithm::EdDSA).unwrap();
        jwk.common.key_id = Some(kid.to_owned());
        Self { key, set: JwkSet { keys: vec![jwk] } }
    }

    /// A token for Ann with `scope`, for `aud`, that expires `ttl` seconds from now (a negative one has expired).
    fn token(&self, kid: &str, scope: &str, aud: &str, ttl: i64) -> String {
        let now = jsonwebtoken::get_current_timestamp();
        let claims = Claims {
            sub: "ann".to_owned(),
            scope: scope.to_owned(),
            exp: now.saturating_add_signed(ttl),
            iss: ISSUER.to_owned(),
            aud: aud.to_owned(),
        };
        let header = Header { kid: Some(kid.to_owned()), ..Header::new(Algorithm::EdDSA) };
        jsonwebtoken::encode(&header, &claims, &self.key).unwrap()
    }
}

/// The status of `request` with `token` against a server that trusts the keys of `provider`.
async fn status(provider: &Provider, request: axum::http::request::Builder, body: &'static str, token: &str) -> u16 {
    let service = api::Server::new(Signed { keys: Keys::new(&provider.set) }).into_service();
    let req = request
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(axum::body::Body::from(body))
        .unwrap();
    axum::Router::new().fallback_service(service).oneshot(req).await.unwrap().status().as_u16()
}

/// A valid token reaches an operation of its scope. An expired one, one for another audience and one signed by a key
/// outside the set get 401. One without the scope of the operation gets 403.
#[tokio::test]
async fn a_jwt_reaches_only_the_operations_of_its_scopes() {
    let provider = Provider::new("2026-12");
    let list = || axum::http::Request::get("/api/internal/v1/products");
    let create = || axum::http::Request::post("/api/internal/v1/products");
    let jar = r#"{"kind": "jar", "name": "Acacia honey"}"#;
    let hour = 3600;
    assert_eq!(status(&provider, list(), "", &provider.token("2026-12", "", AUDIENCE, hour)).await, 200);
    let staff = provider.token("2026-12", "staff profile", AUDIENCE, hour);
    assert_eq!(status(&provider, create(), jar, &staff).await, 201);
    assert_eq!(status(&provider, create(), jar, &provider.token("2026-12", "", AUDIENCE, hour)).await, 403);
    assert_eq!(status(&provider, list(), "", &provider.token("2026-12", "staff", AUDIENCE, -hour)).await, 401);
    assert_eq!(status(&provider, list(), "", &provider.token("2026-12", "staff", "shop-public", hour)).await, 401);
    let stranger = Provider::new("2026-12");
    assert_eq!(status(&provider, list(), "", &stranger.token("2026-12", "staff", AUDIENCE, hour)).await, 401);
    assert_eq!(status(&provider, list(), "", &provider.token("2025-01", "staff", AUDIENCE, hour)).await, 401);
}
