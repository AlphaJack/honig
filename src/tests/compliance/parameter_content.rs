//! Parameter and Header Object `content` (3.2): "the media type ... and the schema" describe the value whatever
//! the media type.

use serde_json::json;

use super::doc;
use crate::ir::http::HeaderCodec;
use crate::ir::types::{Int, Leaf, Ty};
use crate::tests::common;

#[test]
fn a_text_plain_response_header_keeps_its_schema() {
    let (api, _) = common::build(
        &doc(
            &json!({"/a": {"get": {"operationId": "a", "responses": {"200": {
                "description": "ok",
                "headers": {
                    "X-Count": {"required": true, "content": {"text/plain": {"schema": {"type": "integer"}}}},
                    "X-Meta": {"content": {"application/json": {"schema": {"type": "object", "properties": {"n": {"type": "integer"}}}}}}
                }
            }}}}}),
            &json!({}),
        ),
        &[],
    );
    let headers = &api.http.operations[0].responses[0].headers;
    let count = headers.iter().find(|h| h.wire == "X-Count").expect("X-Count");
    assert_eq!(count.ty, Ty::Leaf(Leaf::Int(Int::I64)), "not untyped JSON");
    assert_eq!(count.codec, HeaderCodec::Simple { explode: false }, "text/plain carries the value's own text");
    assert_eq!(headers.iter().find(|h| h.wire == "X-Meta").expect("X-Meta").codec, HeaderCodec::Json);
}

/// 3.2 `components.mediaTypes`: a `content` entry may be a `$ref`.
#[test]
fn a_content_entry_may_reference_a_reusable_media_type() {
    let (api, w) = common::build(
        &doc(
            &json!({"/a": {"get": {
                "operationId": "a",
                "parameters": [{"name": "f", "in": "query", "content": {"application/json": {"$ref": "#/components/mediaTypes/Filter"}}}],
                "responses": {"200": {
                    "description": "ok",
                    "headers": {"X-N": {"required": true, "content": {"text/plain": {"$ref": "#/components/mediaTypes/Count"}}}}
                }}
            }}}),
            &json!({"mediaTypes": {
                "Filter": {"schema": {"type": "string", "maxLength": 4}},
                "Count": {"schema": {"type": "integer"}}
            }}),
        ),
        &[],
    );
    assert!(w.iter().all(|m| !m.contains("does not resolve")), "{w:#?}");
    let p = &api.http.operations[0].params[0];
    let Ty::Option(named) = &p.ty else { panic!("optional: {:?}", p.ty) };
    let Ty::Named(id) = named.as_ref() else { panic!("a checked type: {named:?}") };
    let crate::ir::types::Kind::Checked(c) = &api.types.get(*id).kind else { panic!("checked") };
    assert_eq!((&c.base, c.constraints.max_length), (&Ty::Leaf(Leaf::String), Some(4)));
    assert_eq!(api.http.operations[0].responses[0].headers[0].ty, Ty::Leaf(Leaf::Int(Int::I64)));
}

#[test]
fn a_content_parameter_is_validated_by_its_media_type_schema() {
    let (api, _) = common::build(
        &doc(
            &json!({"/a": {"get": {
                "operationId": "a",
                "parameters": [{"name": "filter", "in": "query", "content": {"application/json": {"schema": {"type": "string", "maxLength": 8}}}}],
                "responses": {"204": {"description": "ok"}}
            }}}),
            &json!({}),
        ),
        &[],
    );
    assert_eq!(api.http.operations[0].params[0].constraints.max_length, Some(8));
}
