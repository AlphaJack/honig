//! The channels of AsyncAPI descriptions and the WebSocket connections they open.

use serde_json::Value;

use crate::diag::Diagnostics;

/// The channels of a description.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Messaging {
    /// Every channel, whatever its protocol.
    pub channels: Vec<crate::asyncapi::Channel>,
    /// The WebSocket connections the channels open.
    pub sockets: Vec<crate::ws::Socket>,
}

impl Messaging {
    /// Adds the channels and sockets of `other`.
    pub(crate) fn extend(&mut self, other: Self) {
        self.channels.extend(other.channels);
        self.sockets.extend(other.sockets);
    }
}

/// Returns the AsyncAPI document `doc` as an `OpenAPI` 3.2 document and its channels. `None` when it cannot be read.
pub(crate) fn read(doc: &Value, diags: &mut Diagnostics) -> Option<(Value, Messaging)> {
    let (mut openapi, channels) = crate::asyncapi::read(doc, diags)?;
    let sockets = openapi
        .pointer_mut("/components/schemas")
        .and_then(Value::as_object_mut)
        .map(|schemas| crate::ws::read(&channels, schemas, diags))
        .unwrap_or_default();
    Some((openapi, Messaging { channels, sockets }))
}
