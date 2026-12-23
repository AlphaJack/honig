//! The client's side of security: sending the credentials an operation's requirements ask for.

use crate::auth::add_cookie;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

use crate::auth::{KeyIn, Requirement, Scheme};
#[cfg(feature = "base64")]
use crate::base64::base64;
use crate::transport::{BoxFuture, MaybeSend, MaybeSync};
use crate::{ClientError, Request, message::Message, params::cookie_pairs, params::percent_encode};

/// Credentials by scheme name. Basic credentials are `user:password`. `None`: a cookie that the browser or a cookie
/// store sends itself. `Op` is the generated enum of the operations that the client sends.
pub type Credentials<Op> = BTreeMap<String, Option<Credential<Op>>>;

/// The credential of a security scheme: a value, or a source that the client asks before each request.
///
/// A `String` or `&str` converts to a value: `client.with_account(token.access_token)`. A source converts with
/// [`Credential::source`].
///
/// `Op` is the generated enum of the operations that the client sends: `ops::Operation`, or `ops::WebhookOperation`
/// for the webhook client.
///
/// A later version may add a kind, so a `match` needs a wildcard arm:
///
/// ```compile_fail
/// fn is_fixed(credential: &honig::Credential<()>) -> bool {
///     match credential {
///         honig::Credential::Value(_) => true,
///         honig::Credential::Source(_) => false,
///     }
/// }
/// ```
#[non_exhaustive]
pub enum Credential<Op> {
    /// The value that the client sends with every request.
    Value(String),
    /// The source that the client asks for the value before each request that needs it.
    Source(Arc<dyn TokenSource<Op>>),
}

impl<Op> Clone for Credential<Op> {
    fn clone(&self) -> Self {
        match self {
            Self::Value(value) => Self::Value(value.clone()),
            Self::Source(source) => Self::Source(Arc::clone(source)),
        }
    }
}

impl<Op> Credential<Op> {
    /// Returns the credential that `source` gives before each request.
    pub fn source(source: impl TokenSource<Op> + 'static) -> Self {
        Self::Source(Arc::new(source))
    }
}

impl<Op> std::fmt::Debug for Credential<Op> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Value(_) => "Value(<hidden>)",
            Self::Source(_) => "Source",
        })
    }
}

impl<Op> From<String> for Credential<Op> {
    fn from(value: String) -> Self {
        Self::Value(value)
    }
}

impl<Op> From<&str> for Credential<Op> {
    fn from(value: &str) -> Self {
        Self::Value(value.to_owned())
    }
}

impl<Op> From<&String> for Credential<Op> {
    fn from(value: &String) -> Self {
        Self::Value(value.clone())
    }
}

/// Gives the credential of a scheme before each request that needs it: a token that it refreshes, or one per
/// operation.
///
/// `Op` is the generated enum of the operations: a source that picks a token by operation matches on it.
pub trait TokenSource<Op>: MaybeSend + MaybeSync {
    /// Returns the credential for a request of `operation`.
    ///
    /// # Errors
    /// The request is not sent and its call returns the error.
    fn token(&self, operation: Op) -> BoxFuture<'_, Result<String, ClientError>>;
}

/// A closure is a source: `|operation| async move { .. }`.
impl<Op, F, Fut> TokenSource<Op> for F
where
    F: Fn(Op) -> Fut + MaybeSend + MaybeSync,
    Fut: Future<Output = Result<String, ClientError>> + MaybeSend + 'static,
{
    fn token(&self, operation: Op) -> BoxFuture<'_, Result<String, ClientError>> {
        Box::pin(self(operation))
    }
}

/// Returns the first requirement whose schemes all have credentials. `None` when there is none: the error that the
/// client returns then, or `Ok(None)` when credentials are optional or not needed.
fn chosen<'r, Op>(
    creds: &Credentials<Op>,
    requirements: &'r [&'r [Requirement]],
    with: &[(&str, &str)],
) -> Result<Option<&'r [Requirement]>, ClientError> {
    if let Some(alt) = requirements
        .iter()
        .filter(|alt| !alt.is_empty())
        .find(|alt| alt.iter().all(|(s, _)| matches!(s, Scheme::MutualTls(_)) || creds.contains_key(s.name())))
    {
        return Ok(Some(alt));
    }
    let optional = requirements.iter().any(|alt| alt.is_empty());
    if optional || requirements.is_empty() {
        return Ok(None);
    }
    let listed = |sep: &str, item: &dyn Fn(&str) -> Option<String>| {
        let alt = |alt: &&[Requirement]| alt.iter().filter_map(|(s, _)| item(s.name())).collect::<Vec<_>>();
        requirements.iter().map(|a| alt(a).join(sep)).collect::<Vec<_>>().join(" or ")
    };
    let setter = |name: &str| with.iter().find(|(n, _)| *n == name).map(|(_, f)| format!("`{f}`"));
    let (names, setters) = (listed(" + ", &|n| Some(format!("`{n}`"))), listed(" and ", &setter));
    Err(ClientError::MissingCredentials(format!("{names}: call {setters}")))
}

/// Returns `creds` with a value in place of each source of the requirement that [`apply_auth`] picks, as the source
/// gives it for `operation`. Without such a source it borrows `creds`: no copy and no wait.
///
/// # Errors
/// - [`ClientError::MissingCredentials`] as [`apply_auth`].
/// - The error of a source.
pub async fn resolve_auth<'c, Op: Copy>(
    creds: &'c Credentials<Op>,
    requirements: &[&[Requirement]],
    with: &[(&str, &str)],
    operation: Op,
) -> Result<Cow<'c, Credentials<Op>>, ClientError> {
    let Some(alt) = chosen(creds, requirements, with)? else { return Ok(Cow::Borrowed(creds)) };
    let is_source = |s: &Scheme| matches!(creds.get(s.name()), Some(Some(Credential::Source(_))));
    if !alt.iter().any(|(s, _)| is_source(s)) {
        return Ok(Cow::Borrowed(creds));
    }
    let mut resolved = creds.clone();
    for (s, _) in alt {
        if let Some(Some(Credential::Source(source))) = creds.get(s.name()) {
            let value = source.token(operation).await?;
            resolved.insert(s.name().to_owned(), Some(Credential::Value(value)));
        }
    }
    Ok(Cow::Owned(resolved))
}

/// The credentials of a generated client, which `encode_request` of each operation reads: the values by scheme, and
/// the client method that sets each scheme's credential.
pub trait ClientCredentials {
    /// The operation that a source of a credential is asked for.
    type Operation;
    /// The credential of each scheme, by name.
    fn values(&self) -> &Credentials<Self::Operation>;
    /// Each scheme by name with the client method that sets its credential.
    fn with(&self) -> &'static [(&'static str, &'static str)];
}

/// The credentials that the client resolved for one call, borrowed or with a source's fresh value.
impl<C: ClientCredentials + Clone> ClientCredentials for Cow<'_, C> {
    type Operation = C::Operation;

    fn values(&self) -> &Credentials<Self::Operation> {
        (**self).values()
    }

    fn with(&self) -> &'static [(&'static str, &'static str)] {
        (**self).with()
    }
}

/// Does `req` carry a parameter called `name` in `place`?
fn carries(req: &Request, place: KeyIn, name: &str) -> bool {
    match place {
        KeyIn::Header => req.headers().contains_key(name),
        KeyIn::Query => req.uri().query().is_some_and(|q| form_urlencoded::parse(q.as_bytes()).any(|(k, _)| k == name)),
        KeyIn::Cookie => req
            .headers()
            .get(http::header::COOKIE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| cookie_pairs(v).any(|(k, _)| k == name)),
    }
}

/// Applies the first requirement whose schemes all have credentials. An API key that the request carries already, as a
/// parameter of the operation, keeps that value and is sent once.
///
/// An empty requirement (`{}`) means that credentials are optional. It sends none. So it is the last resort and the
/// credentials that you configured are sent.
///
/// # Errors
/// - [`ClientError::MissingCredentials`] when the client has the credentials of no requirement and none is optional: a
///   server would answer 401, so the request is not sent.
/// - [`ClientError::MissingCredentials`] for a source that [`resolve_auth`] did not turn into a value: only the async
///   method of the client asks a source.
/// - A credential that a header or the query cannot carry: it contains a line break or another control character.
pub fn apply_auth<Op>(
    req: &mut Request,
    creds: &Credentials<Op>,
    requirements: &[&[Requirement]],
    with: &[(&str, &str)],
) -> Result<(), ClientError> {
    let Some(alt) = chosen(creds, requirements, with)? else { return Ok(()) };
    for (s, _) in alt {
        // No credential, or a cookie that the browser or a cookie store sends.
        let Some(Some(credential)) = creds.get(s.name()) else {
            continue;
        };
        let c = match credential {
            Credential::Value(value) => value.as_str(),
            Credential::Source(_) => {
                return Err(ClientError::MissingCredentials(format!(
                    "`{}` has a token source, which only the async method of the client asks",
                    s.name()
                )));
            }
        };
        match s {
            Scheme::ApiKey(_, place, p) if carries(req, *place, p) => {}
            Scheme::ApiKey(_, KeyIn::Header, p) => req.set_header(p, c.to_owned())?,
            Scheme::ApiKey(_, KeyIn::Query, p) => {
                // Only the path and query change: the scheme and authority are not written and parsed again.
                let mut parts = std::mem::take(req.uri_mut()).into_parts();
                let old = parts.path_and_query.as_ref().map_or("/", http::uri::PathAndQuery::as_str);
                let sep = if old.contains('?') { '&' } else { '?' };
                let target = format!("{old}{sep}{}={}", percent_encode(p, false), percent_encode(c, false));
                let encode = |e: &dyn std::fmt::Display| ClientError::Encode(e.to_string());
                parts.path_and_query = Some(http::uri::PathAndQuery::try_from(target).map_err(|e| encode(&e))?);
                *req.uri_mut() = http::Uri::from_parts(parts).map_err(|e| encode(&e))?;
            }
            Scheme::ApiKey(_, KeyIn::Cookie, p) => add_cookie(req, &format!("{p}={c}"))?,
            #[cfg(feature = "base64")]
            Scheme::Basic(_) => req.set_header("Authorization", format!("Basic {}", base64(c.as_bytes())))?,
            Scheme::Bearer(_) => req.set_header("Authorization", format!("Bearer {c}"))?,
            Scheme::Http(_, scheme) => req.set_header("Authorization", format!("{scheme} {c}"))?,
            Scheme::MutualTls(_) => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> Request {
        crate::__private::new_request("GET", "/a".to_owned(), vec![]).unwrap()
    }

    /// A key in the query goes after the query that the request has, percent-encoded. The scheme, host and path stay.
    #[test]
    fn a_query_key_goes_after_the_query_of_the_target() {
        let key: &[Requirement] = &[(Scheme::ApiKey("key", KeyIn::Query, "api key"), &[])];
        let creds = Credentials::<()>::from([("key".to_owned(), Some(Credential::from("a&b")))]);
        let target = |path: &str, query: Vec<String>| {
            let mut req = crate::__private::new_request("GET", path.to_owned(), query).unwrap();
            apply_auth(&mut req, &creds, &[key], &[]).unwrap();
            req.uri().to_string()
        };
        let with_query = target("https://shop.example/v1/products", vec!["limit=20".to_owned()]);
        assert_eq!(with_query, "https://shop.example/v1/products?limit=20&api%20key=a%26b");
        assert_eq!(target("/v1/products", vec![]), "/v1/products?api%20key=a%26b");
    }

    /// A key that is also a parameter of the operation is sent once, with the value of the parameter. An operation
    /// without a value for that parameter sends the credential.
    #[test]
    fn a_key_that_a_parameter_carries_is_sent_once() {
        let creds = Credentials::<()>::from([("key".to_owned(), Some(Credential::from("credential")))]);
        let sent = |place: KeyIn, parameter: bool| {
            let query =
                if parameter && place == KeyIn::Query { vec!["shop%20key=parameter".to_owned()] } else { vec![] };
            let mut req = crate::__private::new_request("GET", "/a".to_owned(), query).unwrap();
            let name = if place == KeyIn::Query { "shop key" } else { "Shop-Key" };
            match place {
                KeyIn::Header if parameter => req.set_header("shop-key", "parameter".to_owned()).unwrap(),
                KeyIn::Cookie if parameter => add_cookie(&mut req, "Shop-Key=parameter").unwrap(),
                KeyIn::Header | KeyIn::Query | KeyIn::Cookie => {}
            }
            apply_auth(&mut req, &creds, &[&[(Scheme::ApiKey("key", place, name), &[])]], &[]).unwrap();
            let lines = req.headers().values().map(|v| v.to_str().unwrap().to_owned());
            req.uri().query().map(str::to_owned).into_iter().chain(lines).collect::<Vec<_>>()
        };
        assert_eq!(sent(KeyIn::Header, true), ["parameter"]);
        assert_eq!(sent(KeyIn::Header, false), ["credential"]);
        assert_eq!(sent(KeyIn::Query, true), ["shop%20key=parameter"]);
        assert_eq!(sent(KeyIn::Query, false), ["shop%20key=credential"]);
        assert_eq!(sent(KeyIn::Cookie, true), ["Shop-Key=parameter"]);
        assert_eq!(sent(KeyIn::Cookie, false), ["Shop-Key=credential"]);
    }

    /// An operation that needs credentials fails before it is sent when the client has none for any alternative. One
    /// alternative with its credentials, or an optional one, sends.
    #[test]
    fn missing_credentials_fail_before_the_request_is_sent() {
        let key: &[Requirement] = &[(Scheme::ApiKey("key", KeyIn::Header, "X-Key"), &[])];
        let session: &[Requirement] = &[(Scheme::ApiKey("session", KeyIn::Query, "s"), &[])];
        let creds = |names: &[&str]| -> Credentials<()> {
            names.iter().map(|n| ((*n).to_owned(), Some(Credential::from("v")))).collect()
        };
        let with = &[("key", "Client::with_key"), ("session", "Client::with_session")];
        let applied = |creds: &Credentials<()>, requirements: &[&[Requirement]]| {
            apply_auth(&mut request(), creds, requirements, with)
        };
        let err = applied(&creds(&[]), &[key, session]).unwrap_err();
        let wanted = "`key` or `session`: call `Client::with_key` or `Client::with_session`";
        assert!(matches!(&err, ClientError::MissingCredentials(w) if w == wanted), "{err}");
        assert!(applied(&creds(&["session"]), &[key, session]).is_ok());
        assert!(applied(&creds(&[]), &[key, &[]]).is_ok(), "an optional alternative sends none");
        assert!(applied(&creds(&[]), &[]).is_ok(), "no security needs none");
    }

    #[derive(Clone)]
    struct Resolved(Credentials<()>);

    impl ClientCredentials for Resolved {
        type Operation = ();
        fn values(&self) -> &Credentials<()> {
            &self.0
        }
        fn with(&self) -> &'static [(&'static str, &'static str)] {
            &[("key", "Client::with_key")]
        }
    }

    /// Credentials resolved for one call name the client methods of the client that they come from.
    #[test]
    fn resolved_credentials_name_the_methods_of_their_client() {
        let resolved = Resolved(Credentials::default());
        assert_eq!(Cow::Borrowed(&resolved).with(), [("key", "Client::with_key")]);
    }
}
