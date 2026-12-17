//! A security requirement, which an `OpenAPI` operation and an AsyncAPI WebSocket handshake make alike.

/// One scheme of a security requirement with the scopes that it must grant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Requirement {
    /// Key in `components.securitySchemes`.
    pub scheme: String,
    /// `OAuth2` / `OpenID` scopes (or roles for other schemes since 3.1).
    pub scopes: Vec<String>,
}
