//! A security requirement, which an `OpenAPI` operation and an AsyncAPI WebSocket handshake make alike.

/// One entry of a Security Requirement Object. Generated code passes it as `runtime::auth::Requirement`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Requirement {
    /// Key in `components.securitySchemes`.
    pub scheme: String,
    /// Its value: scopes or roles.
    pub scopes: Vec<String>,
}
