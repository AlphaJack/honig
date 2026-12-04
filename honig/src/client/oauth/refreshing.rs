//! A token source that renews its token once it expires.

use std::time::Duration;

use futures_util::lock::Mutex;

use super::Token;
use crate::transport::{MaybeSend, MaybeSync, Pending, now};
use crate::{ClientError, Credential, TokenSource};

/// A [`TokenSource`] that renews its token once it expires. Concurrent requests wait for one renewal and all send the
/// new token. A token without `expires_in` never expires.
///
/// `renew` gets the expired token and returns the next one, often with the refresh flow of the scheme. Its error is
/// the error of the request that waited for it.
pub struct Refreshing {
    /// The token and when it expires on the clock of [`now`].
    current: Mutex<(Token, Option<Duration>)>,
    renew: Box<dyn Renew>,
}

/// A function that returns the token after an expired one.
trait Renew: Fn(Token) -> Pending<'static, Result<Token, ClientError>> + MaybeSend + MaybeSync {}

impl<F: Fn(Token) -> Pending<'static, Result<Token, ClientError>> + MaybeSend + MaybeSync> Renew for F {}

impl Refreshing {
    /// Returns the source that gives `token` until it expires, then the token that `renew` returns.
    pub fn new<F, R>(token: Token, renew: F) -> Self
    where
        F: Fn(Token) -> R + MaybeSend + MaybeSync + 'static,
        R: Future<Output = Result<Token, ClientError>> + MaybeSend + 'static,
    {
        let expires = expiry(&token);
        let renew = move |expired| -> Pending<'static, _> { Box::pin(renew(expired)) };
        Self { current: Mutex::new((token, expires)), renew: Box::new(renew) }
    }
}

/// Returns when `token` expires: `expires_in` seconds from now.
fn expiry(token: &Token) -> Option<Duration> {
    token.expires_in.map(|s| now() + Duration::from_secs(s))
}

impl<Op> TokenSource<Op> for Refreshing {
    fn token(&self, _: Op) -> Pending<'_, Result<String, ClientError>> {
        Box::pin(async move {
            let mut current = self.current.lock().await;
            if current.1.is_some_and(|at| now() >= at) {
                let token = (self.renew)(current.0.clone()).await?;
                let expires = expiry(&token);
                *current = (token, expires);
            }
            Ok(current.0.access_token.clone())
        })
    }
}

impl<Op> From<Refreshing> for Credential<Op> {
    fn from(source: Refreshing) -> Self {
        Self::source(source)
    }
}

impl std::fmt::Debug for Refreshing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Refreshing").finish_non_exhaustive()
    }
}
