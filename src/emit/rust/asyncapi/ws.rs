//! WebSocket: the AsyncAPI channels that `ws` and `wss` servers carry.

pub(crate) mod channels;
pub(crate) mod client;
pub(crate) mod server;

use crate::asyncapi::read::Server;

/// Returns a warning for each channel at a protocol that generates no code, at the channel.
pub(crate) fn ungenerated(api: &crate::ir::Api) -> Vec<(crate::json::Pointer, String)> {
    let mut warnings = vec![];
    for channel in &api.messaging.channels {
        let mut others: Vec<&str> = channel
            .servers
            .iter()
            .map(|s| s.protocol.as_str())
            .filter(|p| {
                !crate::asyncapi::read::PROTOCOLS.contains(p) && !crate::asyncapi::read::HTTP_PROTOCOLS.contains(p)
            })
            .collect();
        others.dedup();
        let generated = crate::asyncapi::ws::on_websocket(channel) || channel.servers.iter().any(Server::is_http);
        let message = match (others.as_slice(), generated) {
            ([], true) => continue,
            ([], false) => format!("channel `{}` runs on no server: Honig generates nothing for it", channel.key),
            (others, websocket) => format!(
                "channel `{}` runs on `{}`: Honig generates {} for that protocol yet",
                channel.key,
                others.join("`, `"),
                if websocket { "only its WebSocket and HTTP sides, nothing" } else { "nothing" }
            ),
        };
        warnings.push((channel.pointer.clone(), message));
    }
    warnings
}
