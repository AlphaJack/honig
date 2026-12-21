//! The request that a layer inside the server gets.

use std::ops::{Deref, DerefMut};

use crate::server::serve::MatchedOperation;
use crate::{Request, SecurityRequirement};

/// A request inside [`Server::operation_layer`](super::service::Server::operation_layer): routed to its operation,
/// with its credentials verified. It dereferences to the [`Request`]. The generated `api::OperationRequest<A>` names
/// it for one API.
///
/// Its `Debug` shows the method, the path, the schemes of the credentials and the operation, and no header, query or
/// credential.
pub struct OperationRequest<Id, V> {
    pub(crate) request: Request,
    pub(crate) operation: Id,
    pub(crate) passed: Option<SecurityRequirement<V>>,
    pub(crate) matched: MatchedOperation,
}

impl<Id: std::fmt::Debug, V> std::fmt::Debug for OperationRequest<Id, V> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OperationRequest")
            .field("method", self.request.method())
            .field("path", &self.request.uri().path())
            .field("schemes", &crate::server::auth::schemes(&self.matched.satisfied.auth))
            .field("operation", &self.operation)
            .finish_non_exhaustive()
    }
}

impl<Id: Copy, V> OperationRequest<Id, V> {
    /// Returns the operation that the request reached: the generated `Operation` enum.
    pub fn operation(&self) -> Id {
        self.operation
    }

    /// Returns the [`values`](SecurityRequirement::values) of [`security`](Self::security), empty when it is `None`.
    pub fn verified(&self) -> &[V] {
        self.passed.as_ref().map_or(&[], |p| &p.values)
    }

    /// Returns the alternative of the operation's `security` that passed. `None` for an anonymous request: an empty
    /// alternative (`{}`) let it in, or the operation has no `security`.
    pub fn security(&self) -> Option<&SecurityRequirement<V>> {
        self.passed.as_ref()
    }
}

impl<Id, V> Deref for OperationRequest<Id, V> {
    type Target = Request;

    fn deref(&self) -> &Request {
        &self.request
    }
}

impl<Id, V> DerefMut for OperationRequest<Id, V> {
    fn deref_mut(&mut self) -> &mut Request {
        &mut self.request
    }
}

#[cfg(test)]
mod tests {
    /// What the `verify_` methods returned and the alternative that passed are what the request gives.
    #[test]
    fn a_request_gives_what_verification_returned() {
        let request = crate::message::new_request("GET", "/".to_owned(), vec![]).unwrap();
        let matched = crate::server::serve::MatchedOperation {
            satisfied: crate::server::auth::PresentedCredentials::default(),
            body_limit: 0,
            uri: http::Uri::from_static("/"),
            spans: crate::server::route::Spans::default(),
            event: crate::server::event::Event::new(None, &http::Method::GET),
        };
        let passed = Some(crate::server::auth::SecurityRequirement { alternative: 0, values: vec![7] });
        let req = super::OperationRequest { request, operation: (), passed, matched };
        assert_eq!(req.verified(), [7]);
        assert_eq!(req.security().map(|passed| passed.alternative), Some(0));
    }
}
