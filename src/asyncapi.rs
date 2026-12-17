//! The channels of AsyncAPI descriptions and the WebSocket connections they open.

mod http;
pub(crate) mod read;
mod upgrade;
pub(crate) mod ws;

use serde_json::Value;

use crate::diag::Diagnostics;
use crate::json::{Member, Pointer};

/// The channels of a description.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Messaging {
    /// Every channel, whatever its protocol.
    pub channels: Vec<read::Channel>,
    /// The WebSocket connections the channels open.
    pub sockets: Vec<ws::Socket>,
    /// The `OpenAPI` operations that the HTTP channels became.
    pub operations: Vec<Placed>,
    /// What changed the descriptions on their way to the `OpenAPI` document, in the order it happened.
    pub layers: Vec<Layer>,
}

/// A change of a description on its way to the `OpenAPI` document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Layer {
    /// An upgrade.
    Upgraded(Upgraded),
    /// An action of an overlay.
    #[cfg(feature = "overlays")]
    Overlaid(Overlaid),
}

/// The values that the upgrade of an AsyncAPI 1.x or 2.x or a Swagger 2.0 description moved, step by step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Upgraded {
    /// The moves of each step, the first step first.
    pub steps: Vec<Vec<crate::upgrade::Move>>,
    /// The description, when it is one of several.
    pub file: Option<Box<str>>,
}

#[cfg(feature = "overlays")]
/// The values that one action of an overlay put into the description: where each was and where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Overlaid {
    /// The overlay.
    pub file: Box<str>,
    /// Each value that the action added or moved.
    pub moves: Vec<crate::upgrade::Move>,
    /// Whether the values come from the overlay, as those of an `update` do. Those of a `copy`, and the items after
    /// a removed one, come from the description.
    pub from_overlay: bool,
}

/// An `OpenAPI` operation that an HTTP channel became, and the AsyncAPI operation that it comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Placed {
    /// The `OpenAPI` operation, under `paths`.
    pub at: Pointer,
    /// The AsyncAPI operation.
    pub source: Pointer,
    /// The messages that its request carries.
    pub requests: Vec<Pointer>,
    /// The messages that its `200` response carries.
    pub replies: Vec<Pointer>,
    /// The description the AsyncAPI operation is written in, when it is one of several.
    pub file: Option<Box<str>>,
}

impl Messaging {
    /// Returns the messages of every channel. Channels share a message.
    pub(crate) fn messages(&self) -> impl Iterator<Item = &read::Message> {
        self.channels.iter().flat_map(|c| c.sends.iter().chain(&c.receives))
    }

    /// Adds the channels and sockets of `other`.
    pub(crate) fn extend(&mut self, other: Self) {
        self.channels.extend(other.channels);
        self.sockets.extend(other.sockets);
        self.operations.extend(other.operations);
        self.layers.extend(other.layers);
    }

    /// Returns the values that the upgrade `steps` of an `OpenAPI` description moved, none when no step moved any.
    pub(crate) fn upgraded_by(steps: Vec<Vec<crate::upgrade::Move>>) -> Self {
        let layers = if steps.iter().all(Vec::is_empty) {
            vec![]
        } else {
            vec![Layer::Upgraded(Upgraded { steps, file: None })]
        };
        Self { layers, ..Self::default() }
    }

    /// Records `file`, one of several descriptions, as the one each message is written in.
    pub(crate) fn written_in(&mut self, file: &std::path::Path) {
        let file: Box<str> = file.display().to_string().into();
        for message in self.channels.iter_mut().flat_map(|c| c.sends.iter_mut().chain(&mut c.receives)) {
            message.file = Some(file.clone());
        }
        for placed in &mut self.operations {
            placed.file = Some(file.clone());
        }
        for layer in &mut self.layers {
            match layer {
                Layer::Upgraded(upgraded) => upgraded.file = Some(file.clone()),
                #[cfg(feature = "overlays")]
                Layer::Overlaid(_) => {}
            }
        }
    }

    /// Points each diagnostic at where its pointer is written, as [`Messaging::written`] finds it. A pointer into an
    /// upgraded description then points where the description is written.
    pub(crate) fn locate(&self, diags: &mut Diagnostics) {
        for d in &mut diags.0 {
            (d.pointer, d.file) = self.written(&d.pointer, d.file.take());
        }
    }

    /// Returns where `pointer` of the `OpenAPI` document, of `file` when there are several, is written, and its file:
    /// in the AsyncAPI description, where an upgraded description is written, or in the overlay that put it there.
    pub(crate) fn written(&self, pointer: &Pointer, file: Option<Box<str>>) -> (Pointer, Option<Box<str>>) {
        let (mut pointer, mut file) = (pointer.clone(), file);
        // An AsyncAPI description is read after its upgrade and before any overlay.
        let mut read = false;
        for layer in self.layers.iter().rev() {
            match layer {
                #[cfg(feature = "overlays")]
                Layer::Overlaid(action) => {
                    let back = action.moves.iter().map(|(from, to)| (to, from));
                    match crate::upgrade::moved(&pointer, back) {
                        Some(at) if action.from_overlay => return (at, Some(action.file.clone())),
                        Some(at) => pointer = at,
                        None => {}
                    }
                }
                Layer::Upgraded(upgraded) => {
                    if !read {
                        read = true;
                        (pointer, file) = self.placed(&pointer).unwrap_or((pointer, file));
                    }
                    if upgraded.file == file
                        && let Some(at) = crate::upgrade::written(&pointer, &upgraded.steps)
                    {
                        pointer = at;
                    }
                }
            }
        }
        if read { (pointer, file) } else { self.placed(&pointer).unwrap_or((pointer, file)) }
    }

    /// Returns whether `file` is an overlay.
    #[cfg(feature = "overlays")]
    pub(crate) fn is_overlay(&self, file: Option<&str>) -> bool {
        self.layers.iter().any(|l| matches!(l, Layer::Overlaid(a) if Some(&*a.file) == file))
    }

    /// Returns where `pointer` of the `OpenAPI` document is in the 3.0 form of the AsyncAPI description, and its file
    /// when there are several: inside a payload that Honig moved under `components/schemas` it is inside the payload,
    /// the union of a socket's messages is its channel, and inside an `OpenAPI` operation of an HTTP channel it is its
    /// AsyncAPI operation. `None` for any other pointer.
    fn placed(&self, pointer: &Pointer) -> Option<(Pointer, Option<Box<str>>)> {
        let moved = self.messages().find_map(|m| {
            let written = m.payload.as_ref()?;
            let at = crate::json::join(&Pointer::from_escaped("/components/schemas"), &m.schema);
            let rest = pointer.as_str().strip_prefix(at.as_str())?;
            (rest.is_empty() || rest.starts_with('/'))
                .then(|| (written.concat(&Pointer::from_escaped(rest)), m.file.clone()))
        });
        let union = || {
            let name = crate::json::unescape_token(pointer.as_str().strip_prefix("/components/schemas/")?);
            let socket =
                self.sockets.iter().find(|s| ws::MESSAGE_UNIONS.iter().any(|u| name == format!("{}{u}", s.key)))?;
            Some((socket.pointer.clone(), None))
        };
        moved.or_else(union).or_else(|| {
            let placed = self.operations.iter().find(|p| pointer.starts_with(&p.at))?;
            Some((placed.source.clone(), placed.file.clone()))
        })
    }
}

/// Returns the AsyncAPI document `doc` as an `OpenAPI` 3.2 document and its channels. `None` when it cannot be read.
pub(crate) fn read(doc: &Value, diags: &mut Diagnostics) -> Option<(Value, Messaging)> {
    let (mut openapi, channels, steps) = read::read(doc, diags)?;
    // The servers of the HTTP and WebSocket channels are the servers of the API: a client adds each path to the base URL
    // it is given, and the server answers under the `pathname` of each.
    let mut carried: Vec<&read::Server> = vec![];
    for s in channels.iter().flat_map(|c| &c.servers).filter(|s| s.is_http() || s.is_websocket()) {
        if !carried.contains(&s) {
            carried.push(s);
        }
    }
    if !carried.is_empty() {
        openapi[Member::Servers.as_str()] = http::servers(carried);
    }
    let role = ws::role(&channels, diags);
    let sockets = ws::read(&channels, role, &mut openapi, diags);
    // An HTTP operation is the server's: the channels of a client's document are read as the server sees them.
    let operations = match role {
        ws::Role::Server => http::read(&channels, &mut openapi, diags),
        ws::Role::Client => http::read(&channels.iter().map(http::as_server).collect::<Vec<_>>(), &mut openapi, diags),
    };
    let layers = if steps.is_empty() { vec![] } else { vec![Layer::Upgraded(Upgraded { steps, file: None })] };
    Some((openapi, Messaging { channels, sockets, operations, layers }))
}
