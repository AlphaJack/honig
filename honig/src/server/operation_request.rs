//! The request that a layer inside the server gets.

use std::ops::{Deref, DerefMut};

use crate::server::serve::MatchedOperation;
use crate::{Request, SatisfiedSecurity};

/// A request inside [`Server::operation_layer`](super::service::Server::operation_layer): routed to its operation,
/// with its credentials verified. It dereferences to the [`Request`]. The generated `api::OperationRequest<A>` names
/// it for one API.
///
/// Its `Debug` shows the method, the path, the schemes of the credentials and the operation, and no header, query or
/// credential.
pub struct OperationRequest<Id, V> {
    pub(crate) request: Request,
    pub(crate) operation: Id,
    pub(crate) passed: Option<SatisfiedSecurity<V>>,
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

    /// Returns what the `verify_` method of each scheme of the alternative that passed returned, in its order. Empty
    /// for an anonymous request that an empty alternative (`{}`) let in.
    pub fn verified(&self) -> &[V] {
        self.passed.as_ref().map_or(&[], |p| &p.values)
    }

    /// Returns the alternative of the operation's `security` that passed. `None` for an anonymous request.
    pub fn security(&self) -> Option<&SatisfiedSecurity<V>> {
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
