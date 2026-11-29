//! A description in several documents. Names used in a referenced document (security schemes, discriminator
//! mappings, link `operationId`s) resolve from the entry document as 3.2 RECOMMENDS ("Resolving Implicit
//! Connections"). This applies even when the referenced document declares the same names itself.

use assert_matches::assert_matches;

use super::common;

use crate::ir::http::LinkTarget;
use crate::ir::security::SchemeKind;
use crate::ir::types::{Kind, Ty};
use serde_json::json;

#[test]
fn implicit_names_in_a_referenced_document_resolve_from_the_entry_document() {
    let entry = json!({
        "openapi": "3.2.0",
        "info": {"title": "entry", "version": "1"},
        "paths": {
            "/products": {"$ref": "shared.json#/paths/~1products"},
            "/products/{id}": {"get": {
                "operationId": "getProduct",
                "parameters": [{"name": "id", "in": "path", "required": true, "schema": {"type": "string"}}],
                "responses": {"200": {"description": "ok"}}
            }}
        },
        "components": {
            "securitySchemes": {"key": {"type": "apiKey", "in": "header", "name": "X-Key"}},
            "schemas": {
                "Jar": {"type": "object", "required": ["kind"], "properties": {"kind": {"const": "jar"}, "raw": {"type": "boolean"}}},
                "Candle": {"type": "object", "required": ["kind"], "properties": {"kind": {"const": "candle"}, "scented": {"type": "boolean"}}}
            }
        }
    });
    // The referenced document is an OpenAPI document of its own with a `key` scheme and a `Jar` of its own.
    let shared = json!({
        "openapi": "3.2.0",
        "info": {"title": "shared", "version": "1"},
        "paths": {"/products": {"get": {
            "operationId": "listProducts",
            "security": [{"key": []}],
            "responses": {"200": {
                "description": "ok",
                "content": {"application/json": {"schema": {
                    "oneOf": [{"$ref": "openapi.json#/components/schemas/Jar"}, {"$ref": "openapi.json#/components/schemas/Candle"}],
                    "discriminator": {"propertyName": "kind", "mapping": {"jar": "Jar", "candle": "Candle"}}
                }}},
                "links": {"first": {"operationId": "getProduct", "parameters": {"id": "$response.body#/0/kind"}}}
            }}
        }}},
        "components": {
            "securitySchemes": {"key": {"type": "http", "scheme": "bearer"}},
            "schemas": {"Jar": {"type": "string"}}
        }
    });
    let (api, diags) = common::build("multi-document", &entry, &[("shared.json", &shared)]);
    assert!(diags.is_empty(), "{diags:#?}");
    let list = api
        .http
        .operations
        .iter()
        .find(|o| crate::emit::rust::names::snake(&o.name) == "list_products")
        .expect("listProducts from the referenced document");
    // `key` is the API key of the entry document and not the bearer scheme of the referenced document.
    assert_eq!(list.security, [vec![crate::ir::security::Requirement { scheme: "key".into(), scopes: vec![] }]]);
    let key = api.schemes.iter().find(|s| s.name == "key").expect("the scheme");
    assert_matches!(&key.kind, SchemeKind::ApiKey { location, param } if location == "header" && param == "X-Key");
    // `mapping: {jar: Jar}` refers to the `Jar` object of the entry document and not the string of the
    // referenced document.
    let Ty::Named(body) = &list.responses[0].contents[0].ty else { panic!("a named union") };
    let Kind::Union(u) = &api.types.get(*body).kind else { panic!("a union") };
    let jar = u.variants.iter().find(|v| v.tags == ["jar"]).expect("the `jar` tag");
    let Ty::Named(gadget_ty) = &jar.ty else { panic!("a named variant") };
    let Kind::Struct(s) = &api.types.get(*gadget_ty).kind else { panic!("the entry document's object") };
    assert!(s.fields.iter().any(|f| f.wire == "raw"), "{s:?}");
    // The link refers to an operation of the entry document.
    let link = &list.responses[0].links[0];
    assert_eq!(link.target, LinkTarget::Id("getProduct".into()));
    assert!(api.http.operations.iter().any(|o| crate::emit::rust::names::snake(&o.name) == "get_product"));
}
