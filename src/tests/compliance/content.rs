//! `content` (3.2 Request Body / Response): "For requests that match multiple keys, only the most specific key is
//! applicable."

use serde_json::{Value, json};

use super::{doc, server_of};
use crate::tests::common;

/// Media types in the order the generated code checks them.
fn checked_media(code: &str, candidates: &[&str]) -> Vec<String> {
    let s = common::squash(code);
    let mut found: Vec<(usize, String)> = candidates
        .iter()
        .filter_map(|m| s.find(&format!("media_matches(req.content_type(),\"{m}\")")).map(|i| (i, (*m).to_owned())))
        .collect();
    found.sort();
    found.into_iter().map(|(_, m)| m).collect()
}

#[test]
fn most_specific_request_media_type_is_tried_first_in_any_order() {
    let keys = ["*/*", "text/*", "text/plain", "text/plain; charset=utf-8"];
    let orders = [[0, 1, 2, 3], [3, 2, 1, 0], [1, 0, 3, 2], [2, 0, 3, 1]];
    for order in orders {
        let content: serde_json::Map<String, Value> =
            order.iter().map(|&i| (keys[i].to_owned(), json!({"schema": {"type": "string"}}))).collect();
        let d = doc(
            &json!({"/u": {"post": {
                "operationId": "u",
                "requestBody": {"required": true, "content": content},
                "responses": {"204": {"description": "ok"}}
            }}}),
            &json!({}),
        );
        let seen = checked_media(&server_of(&d), &keys);
        let mut sorted = seen.clone();
        sorted.sort_by_key(|m| keys.iter().position(|k| k == m).map(std::cmp::Reverse));
        assert_eq!(seen, sorted, "document order {order:?}");
    }
}
