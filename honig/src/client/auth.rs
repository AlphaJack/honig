//! The client's side of security: sending the credentials an operation's requirements ask for.

#[cfg(feature = "cookie")]
use crate::auth::add_cookie;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

use crate::auth::{KeyIn, Requirement, Scheme};
#[cfg(feature = "base64")]
use crate::base64::base64;
use crate::transport::{MaybeSend, MaybeSync, Pending};
use crate::{ClientError, Message, Request, params::pct};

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
    fn token(&self, operation: Op) -> Pending<'_, Result<String, ClientError>>;
}

/// Applies the first requirement whose schemes all have credentials. `with` pairs each scheme by name with the client
/// method that sets its credential. A source gives its credential for `operation`.
///
/// An empty requirement (`{}`) means that credentials are optional. It sends none. So it is the last resort and the
/// credentials that you configured are sent.
///
/// # Errors
/// - [`ClientError::MissingCredentials`] when the client has the credentials of no requirement and none is optional: a
///   server would answer 401, so the request is not sent.
/// - A credential that a header or the query cannot carry: it contains a line break or another control character.
/// - The error of a source.
pub async fn apply_auth<Op: Copy>(
    req: &mut Request,
    creds: &Credentials<Op>,
    requirements: &[&[Requirement]],
    with: &[(&str, &str)],
    operation: Op,
) -> Result<(), ClientError> {
    let Some(alt) = requirements
        .iter()
        .filter(|alt| !alt.is_empty())
        .find(|alt| alt.iter().all(|(s, _)| matches!(s, Scheme::MutualTls(_)) || creds.contains_key(s.name())))
    else {
        let optional = requirements.iter().any(|alt| alt.is_empty());
        if optional || requirements.is_empty() {
            return Ok(());
        }
        let listed = |sep: &str, item: &dyn Fn(&str) -> Option<String>| {
            let alt = |alt: &&[Requirement]| alt.iter().filter_map(|(s, _)| item(s.name())).collect::<Vec<_>>();
            requirements.iter().map(|a| alt(a).join(sep)).collect::<Vec<_>>().join(" or ")
        };
        let setter = |name: &str| with.iter().find(|(n, _)| *n == name).map(|(_, f)| format!("`{f}`"));
        let (names, setters) = (listed(" + ", &|n| Some(format!("`{n}`"))), listed(" and ", &setter));
        return Err(ClientError::MissingCredentials(format!("{names}: call {setters}")));
    };
    for (s, _) in *alt {
        // No credential, or a cookie that the browser or a cookie store sends.
        let Some(Some(credential)) = creds.get(s.name()) else {
            continue;
        };
        let c = match credential {
            Credential::Value(value) => Cow::Borrowed(value.as_str()),
            Credential::Source(source) => Cow::Owned(source.token(operation).await?),
        };
        match s {
            Scheme::ApiKey(_, KeyIn::Header, p) => req.set_header(p, c.into_owned())?,
            Scheme::ApiKey(_, KeyIn::Query, p) => {
                let target = req.uri().to_string();
                let sep = if target.contains('?') { '&' } else { '?' };
                let target = format!("{target}{sep}{}={}", pct(p, false), pct(&c, false));
                *req.uri_mut() = http::Uri::try_from(target).map_err(|e| ClientError::Encode(e.to_string()))?;
            }
            #[cfg(feature = "cookie")]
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
            crate::block_on(apply_auth(&mut request(), creds, requirements, with, ()))
        };
        let err = applied(&creds(&[]), &[key, session]).unwrap_err();
        let wanted = "`key` or `session`: call `Client::with_key` or `Client::with_session`";
        assert!(matches!(&err, ClientError::MissingCredentials(w) if w == wanted), "{err}");
        assert!(applied(&creds(&["session"]), &[key, session]).is_ok());
        assert!(applied(&creds(&[]), &[key, &[]]).is_ok(), "an optional alternative sends none");
        assert!(applied(&creds(&[]), &[]).is_ok(), "no security needs none");
    }
}
