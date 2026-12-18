//! The server's side of security: which requirements a request's credentials satisfy.

use crate::auth::{HIDDEN, KeyIn, Requirement, Scheme};
#[cfg(feature = "base64")]
use crate::base64::unbase64;
use crate::params::parse_cookies;

/// What the satisfied security requirements presented and require. Its `Debug` shows the schemes of the credentials.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct PresentedCredentials {
    /// Credentials of every satisfied requirement with their scheme. Each scheme comes once.
    pub auth: Vec<(Scheme, String)>,
    /// The alternative that passed: empty until the server has verified its credentials.
    pub alternative: &'static [Requirement],
}

impl std::fmt::Debug for PresentedCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PresentedCredentials")
            .field("schemes", &schemes(&self.auth))
            .field("alternative", &self.alternative)
            .finish_non_exhaustive()
    }
}

/// Returns the name of the scheme of each credential, and not the credential.
pub(crate) fn schemes(auth: &[(Scheme, String)]) -> Vec<&'static str> {
    auth.iter().map(|(s, _)| s.name()).collect()
}

impl PresentedCredentials {
    /// Keeps the credentials of `alternative`, the one that passed. A credential of another alternative was presented
    /// but no `verify_` method accepted it.
    pub(crate) fn keep(&mut self, alternative: &'static [Requirement]) {
        self.auth.retain(|(s, _)| alternative.iter().any(|(r, _)| r == s));
        self.alternative = alternative;
    }

    /// The scopes that the alternative that passed requires across its schemes.
    pub(crate) fn scopes(&self) -> impl Iterator<Item = &'static str> {
        self.alternative.iter().flat_map(|(_, scopes)| scopes.iter().copied())
    }
}

/// What a `verify_` method of the `Api` found for a credential and the scopes that the credential grants.
///
/// The `Api` has one `verify_` method and one associated type per security scheme that its operations use. It does
/// not compile without them.
///
/// The server does three things for each request:
///
/// 1. It rejects a request without the credentials that its operation declares.
/// 2. It calls the `verify_` method of each scheme of an alternative, at most once per request.
/// 3. It compares the scopes that the credentials grant with the scopes that the operation needs.
///
/// The handler of each operation then gets what its `security` asks for in its `security` argument:
///
/// | Operation `security` | `security` argument | Outcome when no alternative passes |
/// |---|---|---|
/// | None (`security: []`) | None | The handler runs |
/// | An empty alternative (`[{}, {apiKey: []}]`) | Its `Security`, `Anonymous` for none | `Anonymous`; 401 when a method rejected a credential |
/// | Credentials required | Its `Security` | 401; 403 when only a scope is missing |
///
/// The `Security` of an operation has one variant per alternative, with the value of each of its schemes. An
/// alternative of two schemes gives both values, and the handler can compare them. An operation whose only
/// alternative is one scheme gets the value of that scheme itself: its `Security` is that associated type.
///
/// A scheme with scopes or roles grants them as its generated scope enum. The server compares the scopes with the requirement of the operation and answers `403` when one is missing. A
/// bearer token also gets `WWW-Authenticate: Bearer error="insufficient_scope"` with the scopes required (RFC 6750).
/// Other schemes get no challenge.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Granted<V, S> {
    /// Who sent the request.
    pub value: V,
    /// The scopes or roles that the credential grants.
    pub scopes: Vec<S>,
}

impl<V, S> Granted<V, S> {
    /// Returns who sent the request and the scopes that the credential grants.
    pub const fn new(value: V, scopes: Vec<S>) -> Self {
        Self { value, scopes }
    }
}

/// What a `verify_` method returned, with the scopes as text: `None` when the credential is not valid.
pub type Verdict<V> = Option<Granted<V, &'static str>>;

/// A credential that grants no scope: `Some(account.into())`.
impl<V, S> From<V> for Granted<V, S> {
    fn from(value: V) -> Self {
        Self::new(value, Vec::new())
    }
}

/// The Security Requirement Object of an operation's `security` that a request passed.
///
/// Its index and the value of each of its schemes in its order. The generated code makes the `Security` of the
/// operation of it. A layer finds it with [`OperationRequest::security`](crate::OperationRequest::security). It is absent for an anonymous request that an empty
/// alternative (`{}`) let in.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SecurityRequirement<V> {
    /// The index of the alternative in the operation's `security`.
    pub alternative: usize,
    /// What the `verify_` method of each scheme of the alternative found.
    pub values: Vec<V>,
}

/// The credentials of an `http basic` scheme. Its `Debug` hides the password.
#[derive(Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Basic<'a> {
    /// The user.
    pub user: &'a str,
    /// The password.
    pub password: &'a str,
}

impl std::fmt::Debug for Basic<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Basic").field("user", &self.user).field("password", &HIDDEN).finish()
    }
}

impl<'a> Basic<'a> {
    /// Returns the user and the password of `user:password`. A credential without `:` is a user with no password.
    #[must_use]
    #[doc(hidden)]
    pub fn of(credential: &'a str) -> Self {
        let (user, password) = credential.split_once(':').unwrap_or((credential, ""));
        Self { user, password }
    }
}

/// Returns, on the server side, the credentials of every requirement whose credentials are all present. `None` if there is none. Whether they are valid is for the `Api` to check.
///
/// `query` is the query string without `?`: it is parsed only for an API key in it.
pub fn check_auth(
    headers: &http::HeaderMap,
    query: &str,
    requirements: &[&[Requirement]],
) -> Option<PresentedCredentials> {
    if requirements.is_empty() {
        return Some(PresentedCredentials::default());
    }
    let header = |name: &str| crate::message::first_header(headers, name);
    let auth = crate::message::first_header(headers, http::header::AUTHORIZATION).unwrap_or_default();
    let (mut g, mut satisfied) = (PresentedCredentials::default(), false);
    'alt: for alt in requirements {
        // Credentials of this requirement that no earlier one presented: dropped again unless every one is present.
        let kept = g.auth.len();
        for (s, _) in *alt {
            // An empty credential (`X-API-Key:` or `Bearer `) is no credential. Mutual TLS has none to carry.
            match credential(*s, &header, &auth, query) {
                Some(c) if !c.trim().is_empty() || matches!(s, Scheme::MutualTls(_)) => {
                    if !g.auth.iter().any(|(n, _)| n.name() == s.name()) {
                        g.auth.push((*s, c.into_owned()));
                    }
                }
                Some(_) | None => {
                    g.auth.truncate(kept);
                    continue 'alt;
                }
            }
        }
        satisfied = true;
    }
    satisfied.then_some(g)
}

/// Returns the credential of `s` in the request: `header` finds a header, `auth` is `Authorization`.
fn credential<'a>(
    s: Scheme,
    header: &impl Fn(&str) -> Option<std::borrow::Cow<'a, str>>,
    auth: &'a str,
    query: &'a str,
) -> Option<std::borrow::Cow<'a, str>> {
    use std::borrow::Cow;
    match s {
        Scheme::ApiKey(_, KeyIn::Header, p) => header(p),
        Scheme::ApiKey(_, KeyIn::Query, p) => {
            form_urlencoded::parse(query.as_bytes()).find(|(k, _)| k == p).map(|(_, v)| v)
        }
        Scheme::ApiKey(_, KeyIn::Cookie, p) => parse_cookies(&header("cookie").unwrap_or_default())
            .into_iter()
            .find(|(k, _)| k == p)
            .map(|(_, v)| Cow::Owned(v)),
        #[cfg(feature = "base64")]
        Scheme::Basic(_) => {
            // UTF-8 or else ISO-8859-1: some clients encode Basic credentials in Latin-1.
            strip_scheme(auth, "basic")
                .and_then(unbase64)
                .map(|b| Cow::Owned(String::from_utf8(b).unwrap_or_else(|e| crate::header::latin1(e.as_bytes()))))
        }
        Scheme::Bearer(_) => strip_scheme(auth, "bearer").map(Cow::Borrowed),
        Scheme::Http(_, scheme) => strip_scheme(auth, scheme).map(Cow::Borrowed),
        Scheme::MutualTls(_) => Some(Cow::Borrowed("")),
    }
}

fn strip_scheme<'a>(auth: &'a str, scheme: &str) -> Option<&'a str> {
    let (s, rest) = auth.split_once(' ')?;
    s.eq_ignore_ascii_case(scheme).then_some(rest.trim())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Context;

    const READ: Scheme = Scheme::Bearer("pat");
    const KEY: Scheme = Scheme::ApiKey("key", KeyIn::Header, "X-Key");

    fn request(headers: &[(&'static str, &'static str)]) -> crate::Request {
        let mut r = crate::message::new_request("GET", "/".to_owned(), vec![]).unwrap();
        for (k, v) in headers {
            crate::message::Message::set_header(&mut r, k, *v).unwrap();
        }
        r
    }

    fn check(
        headers: &[(&'static str, &'static str)],
        requirements: &[&[Requirement]],
    ) -> Option<PresentedCredentials> {
        check_auth(request(headers).headers(), "", requirements)
    }

    #[test]
    fn either_permission_on_one_token_presents_it_once() {
        let alts: &[&[Requirement]] = &[&[(READ, &["issues:read"])], &[(READ, &["issues:write"])]];
        let g = check(&[("Authorization", "Bearer t")], alts).expect("token present");
        assert_eq!(g.auth, [(READ, "t".to_owned())], "the token once");
    }

    #[test]
    fn and_requires_every_scheme() {
        const ALTS: &[&[Requirement]] = &[&[(KEY, &["a"]), (READ, &["b"])]];
        assert_eq!(check(&[("Authorization", "Bearer t")], ALTS), None, "the key is missing");
        let mut g = check(&[("Authorization", "Bearer t"), ("X-Key", "k")], ALTS).expect("both present");
        g.keep(ALTS[0]);
        assert_eq!(g.scopes().collect::<Vec<_>>(), ["a", "b"]);
    }

    #[test]
    fn keep_drops_the_credentials_of_the_other_alternatives() {
        const ALTS: &[&[Requirement]] = &[&[(KEY, &["admin"])], &[(READ, &["issues:read"])]];
        let mut g = check(&[("Authorization", "Bearer t"), ("X-Key", "k")], ALTS).expect("both present");
        g.keep(ALTS[1]);
        assert_eq!(g.auth, [(READ, "t".to_owned())]);
        assert_eq!(g.scopes().collect::<Vec<_>>(), ["issues:read"]);
    }

    /// A layer for any API gets each credential by the kind of its scheme, not by the scheme's name.
    #[cfg(feature = "base64")]
    #[test]
    fn credentials_are_presented_by_kind() {
        use crate::Presents as _;
        const BASIC: Scheme = Scheme::Basic("login");
        let alts: &[&[Requirement]] = &[&[(KEY, &[])], &[(BASIC, &[])]];
        let basic = format!("Basic {}", crate::base64::base64(b"ann:open sesame"));
        let mut req = request(&[("X-Key", "k1")]);
        crate::message::Message::set_header(&mut req, "Authorization", basic).unwrap();
        let g = check_auth(req.headers(), "", alts).expect("both present");
        let ctx = Context::new(req, crate::server::serve::TestOp, g);
        assert_eq!(
            ctx.presented(),
            [
                crate::auth::Presented::ApiKey("k1"),
                crate::auth::Presented::Basic { user: "ann", password: "open sesame" }
            ]
        );
    }

    #[test]
    fn a_basic_credential_splits_at_the_first_colon() {
        assert_eq!(Basic::of("ann:a:b"), Basic { user: "ann", password: "a:b" });
        assert_eq!(Basic::of("ann"), Basic { user: "ann", password: "" });
    }

    #[test]
    fn a_context_gives_the_headers_of_its_request() {
        let req = request(&[("X-Trace", "abc")]);
        let ctx = Context::new(req, crate::server::serve::TestOp, PresentedCredentials::default());
        assert_eq!(ctx.headers().get("X-Trace").map(http::HeaderValue::as_bytes), Some(&b"abc"[..]));
    }

    /// An empty credential is no credential: `Bearer ` with nothing after it presents none.
    #[test]
    fn an_empty_credential_presents_nothing() {
        let alts: &[&[Requirement]] = &[&[(KEY, &[])]];
        assert_eq!(check(&[("X-Key", " ")], alts), None);
        assert!(check(&[("X-Key", "k")], alts).is_some());
    }

    #[test]
    fn the_schemes_of_credentials_are_their_names() {
        assert_eq!(schemes(&[(READ, "t".to_owned()), (KEY, "k".to_owned())]), ["pat", "key"]);
    }
}
