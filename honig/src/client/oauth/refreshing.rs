//! A token source that renews its token before it expires.

use std::time::Duration;

use futures_util::lock::Mutex;

use super::Token;
use crate::transport::{BoxFuture, MaybeSend, MaybeSync, now};
use crate::{ClientError, Credential, TokenSource};

/// A [`TokenSource`] that renews its token 30 seconds before it expires.
///
/// A request then does not arrive with an expired token. A token that lives 30 seconds or less is renewed before each
/// request. Concurrent requests wait for one renewal and all send the new token. A token without `expires_in` never
/// expires.
///
/// `renew` gets the token that expires and returns the next one, often with the refresh flow of the scheme. Its error
/// is the error of the request that waited for it.
pub struct Refreshing {
    /// The token and when it is renewed on the clock of [`now`].
    current: Mutex<(Token, Option<Duration>)>,
    renew: Box<dyn Renew>,
}

/// A function that returns the token after one that expires.
trait Renew: Fn(Token) -> BoxFuture<'static, Result<Token, ClientError>> + MaybeSend + MaybeSync {}

impl<F: Fn(Token) -> BoxFuture<'static, Result<Token, ClientError>> + MaybeSend + MaybeSync> Renew for F {}

impl Refreshing {
    /// Returns the source that gives `token` until 30 seconds before it expires, then the token that `renew` returns.
    pub fn new<F, R>(token: Token, renew: F) -> Self
    where
        F: Fn(Token) -> R + MaybeSend + MaybeSync + 'static,
        R: Future<Output = Result<Token, ClientError>> + MaybeSend + 'static,
    {
        let expires = expiry(&token);
        let renew = move |expiring| -> BoxFuture<'static, _> { Box::pin(renew(expiring)) };
        Self { current: Mutex::new((token, expires)), renew: Box::new(renew) }
    }
}

/// How long before its expiry a token is renewed: a fixed time, since the time a request takes to reach the server
/// does not grow with the lifetime of the token.
const MARGIN: Duration = Duration::from_secs(30);

/// Returns when `token` is renewed: [`MARGIN`] before `expires_in` seconds from now.
fn expiry(token: &Token) -> Option<Duration> {
    token.expires_in.map(|s| (now() + Duration::from_secs(s)).saturating_sub(MARGIN))
}

impl<Op> TokenSource<Op> for Refreshing {
    fn token(&self, _: Op) -> BoxFuture<'_, Result<String, ClientError>> {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn token(access_token: &str, expires_in: u64) -> Token {
        Token {
            access_token: access_token.to_owned(),
            token_type: "Bearer".to_owned(),
            expires_in: Some(expires_in),
            refresh_token: None,
            scope: None,
        }
    }

    /// A token with 5 seconds left would expire on its way to the server, so the request sends the next one. A token
    /// with an hour left is sent as it is.
    #[test]
    fn a_token_with_5_seconds_left_is_renewed_before_it_is_sent() {
        let sent = |expires_in| {
            let source = Refreshing::new(token("issued", expires_in), |_| async { Ok(token("renewed", 3600)) });
            crate::block_on(TokenSource::<()>::token(&source, ())).unwrap()
        };
        assert_eq!(sent(5), "renewed");
        assert_eq!(sent(3600), "issued");
    }
}
