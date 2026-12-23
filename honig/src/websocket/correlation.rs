//! Correlation IDs of JSON messages: a reply carries the ID of its request (AsyncAPI `correlationId`).

use std::convert::Infallible;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::capture::{self, member};
use super::pointer::pointer;
use super::{CloseCode, CloseFrame, Message};
use crate::json_pointer::unescape_token;
use crate::value::member::WithMember;

/// Decodes a JSON message and returns it with its correlation ID: the value at the first pointer of `at` that it has.
///
/// # Errors
/// `1007`: the message is not JSON of type `T`.
#[doc(hidden)]
pub fn decode_correlated<T: DeserializeOwned>(
    message: &Message,
    at: &[&str],
) -> Result<(T, Option<Value>), CloseFrame> {
    let bytes: &[u8] = match message {
        Message::Text(text) => text.as_bytes(),
        Message::Binary(bytes) => bytes,
    };
    if at.iter().all(|at| member(at).is_some())
        && let Some((decoded, id)) = capture::decode(bytes, at)
    {
        return Ok((decoded, id.and_then(|id| Value::deserialize(&id).ok())));
    }
    let invalid = |e: &dyn std::fmt::Display| CloseFrame::new(CloseCode::INVALID_FRAME_PAYLOAD_DATA, e.to_string());
    let decoded = crate::value::json::from_slice(bytes).map_err(|e| invalid(&e))?;
    Ok((decoded, at.iter().find_map(|at| pointer(bytes, at))))
}

/// Encodes `reply` as JSON in a text message, with `id` at the pointer `at` when the request carried one.
///
/// # Errors
/// `1011`: `reply` does not encode.
#[doc(hidden)]
pub fn encode_correlated<T: Serialize>(reply: &T, at: &str, id: Option<Value>) -> Result<Message, CloseFrame> {
    let internal = |e: &dyn std::fmt::Display| CloseFrame::new(CloseCode::INTERNAL_ERROR, e.to_string());
    let text = match (id, member(at)) {
        (Some(id), Some(name)) => {
            crate::value::json::to_string(&WithMember { value: reply, name: &unescape_token(name), member: &id })
        }
        (Some(id), None) => {
            let mut value = crate::value::json::to_value(reply, false).map_err(|e| internal(&e))?;
            set(&mut value, at, id);
            crate::value::json::to_string(&value)
        }
        (None, _) => crate::value::json::to_string(reply),
    };
    text.map(Message::Text).map_err(|e| internal(&e))
}

/// Decodes a JSON message.
///
/// # Errors
/// `1007`: the message is not JSON of type `T`.
#[doc(hidden)]
#[expect(clippy::needless_pass_by_value, reason = "the shape of the functions that decode text and binary messages")]
pub fn decode_json<T: DeserializeOwned>(message: Message) -> Result<T, CloseFrame> {
    let bytes = match &message {
        Message::Text(text) => text.as_bytes(),
        Message::Binary(bytes) => bytes,
    };
    let decoded = crate::value::json::from_slice(bytes);
    decoded.map_err(|e| CloseFrame::new(CloseCode::INVALID_FRAME_PAYLOAD_DATA, e.to_string()))
}

/// Refuses every message: the decode of a server that only replies, whose replies a request waits for.
///
/// # Errors
/// `1007`: always.
#[doc(hidden)]
pub fn decode_none(_message: Message) -> Result<Infallible, CloseFrame> {
    Err(CloseFrame::new(
        CloseCode::INVALID_FRAME_PAYLOAD_DATA,
        "the server sends this message only as the reply to a request",
    ))
}

/// Encodes a message as JSON in a text message.
///
/// # Errors
/// `1011`: `message` does not encode.
#[doc(hidden)]
pub fn encode_json<T: Serialize>(message: T) -> Result<Message, CloseFrame> {
    crate::value::json::to_string(&message)
        .map(Message::Text)
        .map_err(|e| CloseFrame::new(CloseCode::INTERNAL_ERROR, e))
}

/// Puts `id` at the pointer `at` of `value`, when the object the pointer ends in is there.
fn set(value: &mut Value, at: &str, id: Value) {
    if let Some(slot) = value.pointer_mut(at) {
        *slot = id;
        return;
    }
    let Some((parent, key)) = at.rsplit_once('/') else { return };
    if let Some(Value::Object(object)) = value.pointer_mut(parent) {
        object.insert(unescape_token(key).into_owned(), id);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{Message, decode_correlated, decode_json, encode_correlated, pointer};

    /// A message decodes as a body does: `3.0` is the integer `3`, as JSON Schema says.
    #[test]
    fn an_integral_float_is_an_integer() {
        #[derive(serde::Deserialize, Debug, PartialEq)]
        struct Restock {
            quantity: u32,
        }
        let message = Message::Text(r#"{"quantity":3.0}"#.to_owned());
        assert_eq!(decode_json::<Restock>(message).unwrap(), Restock { quantity: 3 });
        let message = Message::Text(r#"{"quantity":3.5}"#.to_owned());
        assert!(decode_json::<Restock>(message).is_err());
    }

    /// One pass finds the ID that the pointer finds: escaped, the first of a repeated member, a field of the message
    /// too, the first pointer of several, nested, absent. A message that fails decodes with the same error.
    #[test]
    fn the_id_is_the_value_at_the_first_pointer() {
        #[derive(serde::Deserialize, Debug, PartialEq)]
        struct Subscribe {
            #[serde(rename = "requestId")]
            request_id: Option<u32>,
            sku: String,
        }
        let cases: [(&str, &[&str]); 6] = [
            (r#"{"sku":"MUG-1","requestId":7.0}"#, &["/requestId"]),
            (r#"{"sku":"MUG-1","request/id~":"r-1","requestId":7}"#, &["/request~1id~0", "/requestId"]),
            (r#"{"requestId":7,"sku":"MUG-1","id":[8]}"#, &["/id", "/requestId"]),
            (r#"{"sku":"MUG-1","meta":{"id":3}}"#, &["/meta/id"]),
            (r#"{"sku":"MUG-1"}"#, &["/requestId"]),
            (r#"[{"sku":"MUG-1"}]"#, &["/0"]),
        ];
        for (text, at) in cases {
            let message = Message::Text(text.to_owned());
            let expected = at.iter().find_map(|at| pointer(text.as_bytes(), at));
            match crate::value::json::from_str::<Subscribe>(text) {
                Ok(decoded) => assert_eq!(decode_correlated(&message, at).unwrap(), (decoded, expected), "{text}"),
                Err(_) => assert_eq!(
                    decode_correlated::<Subscribe>(&message, at).unwrap_err(),
                    decode_json::<Subscribe>(message).unwrap_err()
                ),
            }
        }
        let repeated = Message::Text(r#"{"id":1,"id":2}"#.to_owned());
        assert_eq!(decode_correlated::<Value>(&repeated, &["/id"]).unwrap().1, Some(json!(1)));
    }

    /// The ID of a request lands on its reply, whose own value it replaces or which lacked one.
    #[test]
    fn a_reply_gets_the_id_of_its_request() {
        let request = Message::Text(r#"{"type":"subscribe","id":7}"#.to_owned());
        let (_, id) = decode_correlated::<Value>(&request, &["/requestId", "/id"]).unwrap();
        assert_eq!(id, Some(json!(7)));
        for reply in [json!({"type": "result", "id": 0}), json!({"type": "result"})] {
            let Message::Text(text) = encode_correlated(&reply, "/id", id.clone()).unwrap() else { panic!("binary") };
            assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), json!({"type": "result", "id": 7}));
        }
    }
}
