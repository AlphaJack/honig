//! The channels of AsyncAPI descriptions and the WebSocket connections they open.

pub(crate) mod read;
pub(crate) mod ws;

use serde_json::Value;

use crate::diag::Diagnostics;

/// The channels of a description.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Messaging {
    /// Every channel, whatever its protocol.
    pub channels: Vec<read::Channel>,
    /// The WebSocket connections the channels open.
    pub sockets: Vec<ws::Socket>,
}

impl Messaging {
    /// Adds the channels and sockets of `other`.
    pub(crate) fn extend(&mut self, other: Self) {
        self.channels.extend(other.channels);
        self.sockets.extend(other.sockets);
    }

    /// Prefixes where each moved payload is written with `file`, one of several descriptions.
    pub(crate) fn written_in(&mut self, file: &std::path::Path) {
        for message in self.channels.iter_mut().flat_map(|c| c.sends.iter_mut().chain(&mut c.receives)) {
            message.payload = message.payload.take().map(|at| format!("{}#{at}", file.display()));
        }
    }

    /// Points each diagnostic inside a payload that Honig moved under `components/schemas` at where the payload is
    /// written.
    pub(crate) fn locate(&self, diags: &mut Diagnostics) {
        let messages = self.channels.iter().flat_map(|c| c.sends.iter().chain(&c.receives));
        let moved: Vec<(String, &str)> = messages
            .filter_map(|m| Some((crate::json::join("/components/schemas", &m.schema), m.payload.as_deref()?)))
            .collect();
        for d in &mut diags.0 {
            let inside = moved.iter().find_map(|(at, written)| {
                let rest = d.pointer.strip_prefix(at.as_str())?;
                (rest.is_empty() || rest.starts_with('/')).then(|| format!("{written}{rest}"))
            });
            if let Some(pointer) = inside {
                d.pointer = pointer;
            }
        }
    }
}

/// Returns the AsyncAPI document `doc` as an `OpenAPI` 3.2 document and its channels. `None` when it cannot be read.
pub(crate) fn read(doc: &Value, diags: &mut Diagnostics) -> Option<(Value, Messaging)> {
    let (mut openapi, channels) = read::read(doc, diags)?;
    let sockets = openapi
        .pointer_mut("/components/schemas")
        .and_then(Value::as_object_mut)
        .map(|schemas| ws::read(&channels, schemas, diags))
        .unwrap_or_default();
    Some((openapi, Messaging { channels, sockets }))
}
