//! Security Requirement Object (3.2): keys are component names or URIs.
//!
//! Security Requirement Object (3.1+): "For other security scheme types, the array MAY contain a list of role names
//! which are required for the execution". Several requirements are alternatives (OR).

use serde_json::{Value, json};

use super::{bearer, client_only, doc, is_public, operations_of, secured_op, security_consts, server_of};
use crate::emit::Options;
use crate::tests::common;

#[test]
fn security_scheme_named_by_local_uri_is_enforced() {
    for key in ["#/components/securitySchemes/local", "https://example.com/api#/components/securitySchemes/local"] {
        let mut d = doc(&secured_op(&json!([{key: []}])), &bearer());
        d["$self"] = json!("https://example.com/api");
        let consts = security_consts(&common::generate(&d, &[], &Options::default()).unwrap().files);
        assert_eq!(consts, [r#"&[&[(Scheme::Bearer("local"),&[])]]"#], "{key}");
    }
}

/// A requirement that lists a scheme by its name and by its URI has one entry too many: renaming one would replace the
/// scopes of the other.
#[test]
fn a_scheme_listed_by_name_and_by_uri_fails_generation() {
    let components = json!({"securitySchemes": {"oauth": {"type": "oauth2", "flows": {"implicit": {
        "authorizationUrl": "https://example.com/auth", "scopes": {"read": "r", "write": "w"}}}}}});
    let uri = "#/components/securitySchemes/oauth";
    for security in [json!([{"oauth": ["write"], uri: []}]), json!([{uri: [], "oauth": ["write"]}])] {
        let err = common::generate(&doc(&secured_op(&security), &components), &[], &Options::default())
            .expect_err("must refuse");
        let at: Vec<&str> = err.iter().map(|d| d.message.as_str()).collect();
        assert_eq!(at.len(), 1, "one error and no unresolved key left behind: {security}: {:#?}", err.0);
        assert!(at[0].contains("one scheme with different scopes"), "{security}: {:#?}", err.0);
    }
}

#[test]
fn security_scheme_named_by_external_uri_is_bundled_and_enforced() {
    let other =
        json!({"components": {"securitySchemes": {"partner": {"type": "apiKey", "in": "header", "name": "X-Key"}}}});
    let d = doc(&secured_op(&json!([{"other.json#/components/securitySchemes/partner": []}])), &json!({}));
    let files = common::generate(&d, &[("other.json", &other)], &Options::default()).expect("generates").files;
    let consts = security_consts(&files);
    assert_eq!(consts, [r#"&[&[(Scheme::ApiKey("partner",KeyIn::Header,"X-Key"),&[])]]"#]);
}

#[test]
fn unresolvable_security_scheme_fails_generation() {
    let d = doc(&secured_op(&json!([{"missing.json#/components/securitySchemes/x": []}])), &bearer());
    let err = common::generate(&d, &[], &Options::default()).expect_err("must refuse");
    assert!(err.iter().any(|d| d.message.contains("does not resolve")), "{:#?}", err.0);
    common::generate(&d, &[], &client_only()).expect_err("a client would not send the credential");
}

/// Every combination of known names, URIs, unknown names, AND, OR and
/// `{}`. An operation is public only when the description makes it public.
#[test]
fn no_security_shape_turns_a_secured_operation_public() {
    let names = ["local", "#/components/securitySchemes/local", "ghost", "#/components/securitySchemes/ghost"];
    let mut shapes: Vec<Value> = vec![];
    for a in names {
        shapes.push(json!([{a: []}]));
        shapes.push(json!([{a: []}, {}]));
        for b in names {
            shapes.push(json!([{a: [], b: []}]));
            shapes.push(json!([{a: []}, {b: []}]));
        }
    }
    for security in &shapes {
        let d = doc(&secured_op(security), &bearer());
        let optional = security.as_array().unwrap().iter().any(|r| r.as_object().unwrap().is_empty());
        match common::generate(&d, &[], &Options::default()) {
            Ok(g) => {
                let consts = security_consts(&g.files);
                assert_eq!(consts.len(), 1);
                assert_eq!(is_public(&consts[0]), optional, "{security} generated {}", consts[0]);
            }
            Err(e) => assert!(security.to_string().contains("ghost"), "{security} refused: {:#?}", e.0),
        }
    }
}

/// A `security` that is not a list cannot be told apart from a missing one: a bare `security:` in YAML would make an
/// operation public under a root requirement.
#[test]
fn a_security_that_is_not_a_list_fails_generation() {
    let op =
        json!({"/a": {"get": {"operationId": "a", "security": null, "responses": {"204": {"description": "ok"}}}}});
    let mut v32 = doc(&op, &bearer());
    v32["security"] = json!([{"local": []}]);
    let v20 = json!({"swagger": "2.0", "info": {"title": "t", "version": "1"}, "paths": op,
        "securityDefinitions": {"local": {"type": "apiKey", "in": "header", "name": "K"}}, "security": [{"local": []}]});
    for (name, d) in [("sec-null-32", v32), ("sec-null-20", v20)] {
        let err = common::generate(&d, &[], &Options::default()).expect_err(name);
        assert!(err.iter().any(|d| d.pointer.as_str() == "/paths/~1a/get/security"), "{name}: {:#?}", err.0);
    }
}

fn fine_grained() -> Value {
    doc(
        &json!({"/issues": {
            "get": {
                "operationId": "listIssues",
                "security": [{"pat": ["issues:read"]}, {"pat": ["issues:write"]}],
                "responses": {"204": {"description": "ok"}}
            },
            "post": {
                "operationId": "createIssue",
                "security": [{"oauth": ["repo"]}],
                "responses": {"204": {"description": "ok"}}
            }
        }}),
        &json!({"securitySchemes": {
            "pat": {"type": "http", "scheme": "bearer"},
            "oauth": {"type": "oauth2", "flows": {"clientCredentials": {
                "tokenUrl": "https://example.com/token",
                "scopes": {"repo": "Full control of repositories", "read:org": "Read org membership"}
            }}}
        }}),
    )
}

/// Returns the variants of the enum `name` in the squashed server.
fn variants_of<'a>(server: &'a str, name: &str) -> Vec<&'a str> {
    let Some((decl, _)) = server.split(&format!("pubenum{name}{{")).nth(1).and_then(|r| r.split_once('}')) else {
        panic!("no {name}");
    };
    decl.split(',').filter(|v| !v.is_empty()).map(|v| v.rsplit("*/").next().unwrap_or(v)).collect()
}

/// Each scheme has its own scope enum: a token of one scheme cannot grant a scope of another.
#[test]
fn every_scope_and_role_is_a_variant_of_its_schemes_enum() {
    let server = common::squash(&server_of(&fine_grained()));
    let ops = common::squash(&operations_of(&fine_grained()));
    let pat = variants_of(&ops, "PatScope");
    let oauth = variants_of(&ops, "OauthScope");
    assert!(pat.iter().any(|v| v.ends_with("IssuesRead")) && pat.iter().any(|v| v.ends_with("IssuesWrite")), "{pat:?}");
    assert!(!pat.iter().any(|v| v.ends_with("Repo")), "no scope of `oauth` in `PatScope`: {pat:?}");
    assert!(oauth.iter().any(|v| v.ends_with("Repo")) && oauth.iter().any(|v| v.ends_with("ReadOrg")), "{oauth:?}");
    assert!(!oauth.iter().any(|v| v.ends_with("IssuesRead")), "{oauth:?}");
    assert!(ops.contains("///Fullcontrolofrepositories"), "OAuth2 descriptions become docs");
    for (name, v) in [("issues:read", "IssuesRead"), ("issues:write", "IssuesWrite"), ("read:org", "ReadOrg")] {
        assert!(ops.contains(&format!("Self::{v}=>\"{name}\"")), "{v} as_str");
        assert!(ops.contains(&format!("\"{name}\"=>Some(Self::{v})")), "{v} from_name");
    }
    assert!(!ops.contains("pubenumScope{"), "no enum that merges the schemes");
    assert!(server.contains("Option<::honig::Granted<Self::Pat,PatScope>>"), "verify_pat grants `PatScope`");
    assert!(server.contains("Option<::honig::Granted<Self::Oauth,OauthScope>>"), "verify_oauth grants `OauthScope`");
}

#[test]
fn or_of_roles_on_one_scheme_keeps_both_alternatives() {
    let consts = security_consts(&common::generate(&fine_grained(), &[], &Options::default()).unwrap().files);
    assert!(
        consts.contains(
            &r#"&[&[(Scheme::Bearer("pat"),&["issues:read"])],&[(Scheme::Bearer("pat"),&["issues:write"])]]"#
                .to_owned()
        ),
        "{consts:#?}"
    );
}

#[test]
fn no_scopes_means_no_scope_enum() {
    let server = common::squash(&server_of(&doc(&secured_op(&json!([{"local": []}])), &bearer())));
    assert!(!server.contains("pubenumLocalScope"), "an empty enum would be uninhabited noise");
    assert!(server.contains("Option<Self::Local>"), "a scheme without scopes returns its value alone");
}
