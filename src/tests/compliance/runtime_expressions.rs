//! Runtime expressions (3.2 "Runtime Expressions"): every form of the ABNF.

use serde_json::{Value, json};

use super::{doc, operations_of};
use crate::tests::common;

/// The grammar of the spec: `$url`, `$method`, `$statusCode` and `$request.` /
/// `$response.` with `header.`, `query.`, `path.` or `body`.
const EXPRESSIONS: &[&str] = &[
    "$url",
    "$method",
    "$statusCode",
    "$request.header.X-Trace",
    "$request.query.q",
    "$request.path.id",
    "$request.body",
    "$request.body#/user/uuid",
    "$response.header.Location",
    "$response.body",
    "$response.body#/id",
];

fn linked(params: &Value) -> Value {
    doc(
        &json!({
            "/things/{id}": {
                "post": {
                    "operationId": "make",
                    "parameters": [
                        {"name": "id", "in": "path", "required": true, "schema": {"type": "string"}},
                        {"name": "q", "in": "query", "schema": {"type": "string"}},
                        {"name": "X-Trace", "in": "header", "schema": {"type": "string"}}
                    ],
                    "requestBody": {"content": {"application/json": {"schema": {"type": "object"}}}},
                    "responses": {"201": {"description": "made", "links": {"Next": {"operationId": "take", "parameters": params}}}}
                }
            },
            "/take": {"get": {
                "operationId": "take",
                "parameters": [{"name": "v", "in": "query", "schema": {"type": "string"}}],
                "responses": {"204": {"description": "ok"}}
            }}
        }),
        &json!({}),
    )
}

#[test]
fn every_runtime_expression_form_reaches_a_value_source() {
    for e in EXPRESSIONS {
        let ops = common::squash(&operations_of(&linked(&json!({"v": e}))));
        let init = ops.split("take::Params{v:").nth(1).and_then(|r| r.split_once("}}}")).map_or("", |(head, _)| head);
        assert!(!init.is_empty() && !init.starts_with("None"), "{e} is never evaluated: {ops}");
        let static_source = e.starts_with("$request.path.")
            || e.starts_with("$request.query.")
            || e.starts_with("$request.header.")
            || e.starts_with("$response.body");
        if !static_source {
            assert!(init.contains(&format!("exchange.eval(\"{e}\")")), "{e}: {init}");
            assert!(ops.contains("exchange:&::honig::Exchange<'_>"), "{e} needs the exchange");
        }
    }
}

#[test]
fn a_declared_response_header_reaches_a_link_decoded() {
    let d = doc(
        &json!({"/pages": {"get": {
            "operationId": "page",
            "parameters": [{"name": "cursor", "in": "query", "schema": {"type": "string"}}],
            "responses": {"200": {
                "description": "a page",
                "headers": {
                    "Cursor": {"schema": {"type": "string"}},
                    "Size": {"required": true, "schema": {"type": "integer"}}
                },
                "links": {"Next": {"operationId": "range", "parameters": {"cursor": "$response.header.cursor", "from": "$response.header.Size"}}}
            }}
        }}, "/range": {"get": {
            "operationId": "range",
            "parameters": [
                {"name": "cursor", "in": "query", "required": true, "schema": {"type": "string"}},
                {"name": "from", "in": "query", "schema": {"type": "integer"}},
                {"name": "size", "in": "query", "required": true, "schema": {"type": "integer"}}
            ],
            "responses": {"204": {"description": "ok"}}
        }}}),
        &json!({}),
    );
    let ops = common::squash(&operations_of(&d));
    assert!(ops.contains("pubfnnext(cursor2:Option<String>,size2:i64,size:i64)->Option<"), "{ops}");
    assert!(ops.contains("cursor:cursor2?,from:Some(size2),size}"), "{ops}");
    assert!(!ops.contains("exchange"), "{ops}");
}

#[test]
fn embedded_expressions_in_a_template_are_each_evaluated() {
    let ops = common::squash(&operations_of(&linked(&json!({"v": "/x/{$request.path.id}?s={$statusCode}"}))));
    assert!(ops.contains(r#"template(&["/x/","?s=",""],vec!["#), "{ops}");
    assert!(ops.contains(r#"exchange.eval("$statusCode")"#), "{ops}");
}

#[test]
fn callback_url_expression_is_evaluated() {
    let d = doc(
        &json!({"/subscribe": {"post": {
            "operationId": "subscribe",
            "parameters": [{"name": "tenant", "in": "query", "schema": {"type": "string"}}],
            "requestBody": {"content": {"application/json": {"schema": {"type": "object"}}}},
            "responses": {"201": {"description": "ok"}},
            "callbacks": {"onEvent": {"{$request.body#/callbackUrl}/t/{$request.query.tenant}": {"post": {
                "operationId": "onEvent",
                "responses": {"204": {"description": "ok"}}
            }}}}
        }}}),
        &json!({}),
    );
    let ops = common::squash(&operations_of(&d));
    assert!(ops.contains("pubmodcallbacks{"), "{ops}");
    assert!(
        ops.contains("pubfnon_event_url(request:&super::Params,exchange:&::honig::Exchange<'_>)->Option<String>"),
        "{ops}"
    );
    assert!(ops.contains(r#"exchange.eval("$request.body#/callbackUrl")"#), "{ops}");
    assert!(ops.contains("request.tenant"), "{ops}");
}

#[test]
fn template_splitting_keeps_other_braces_literal() {
    // Through a link: the literal parts appear verbatim.
    let ops = common::squash(&operations_of(&linked(&json!({"v": "{a}{$method}{"}))));
    assert!(ops.contains(r#"template(&["{a}","{"],vec![exchange.eval("$method")])"#), "{ops}");
}
