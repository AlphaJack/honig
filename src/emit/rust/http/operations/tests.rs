/// A template splits at each `{$..}` into one more literal than expressions. Other braces stay literal.
#[test]
fn a_template_splits_at_each_expression() {
    let (literals, exprs) = super::links::split_template("/orders/{$request.path.id}/{lines}?at={$response.body#/at}");
    assert_eq!(literals, ["/orders/", "/{lines}?at=", ""]);
    assert_eq!(exprs, ["$request.path.id", "$response.body#/at"]);
    assert_eq!(super::links::split_template("{$open"), (vec!["{$open".to_owned()], vec![]), "an unclosed expression");
}

/// A chain of tags nests [`super::MAX_TAG_DEPTH`] modules deep under `tags`. A deeper tag is left out, even with an
/// operation.
#[test]
fn tags_nest_to_the_depth_bound() {
    let depth = super::MAX_TAG_DEPTH;
    let tags: Vec<_> = (0..=depth)
        .map(|i| match i {
            0 => serde_json::json!({"name": "t0"}),
            _ => serde_json::json!({"name": format!("t{i}"), "parent": format!("t{}", i - 1)}),
        })
        .collect();
    let doc = crate::json::Doc::new(serde_json::json!({
        "openapi": "3.2.0",
        "tags": tags,
        "paths": {"/orders": {"get": {"operationId": "listOrders", "tags": [format!("t{}", depth - 1), format!("t{depth}")],
            "responses": {"204": {"description": "Ok."}}}}},
    }));
    let mut d = crate::diag::Diagnostics::default();
    let api = crate::ir::build_with(&doc, &mut d, false, false, crate::ir::names::Reserved::default(), &[], false);
    let tags: syn::ItemMod = syn::parse2(super::tags_mod(&api).expect("a tags module")).unwrap();
    let mut nested = 0;
    let mut items = tags.content.expect("inline").1;
    while let Some(m) = items.iter().find_map(|i| if let syn::Item::Mod(m) = i { Some(m.clone()) } else { None }) {
        nested += 1;
        items = m.content.expect("inline").1;
    }
    assert_eq!(nested, depth);
}

/// A tag whose parent is no tag is a root.
#[test]
fn a_tag_under_an_unknown_parent_is_a_root() {
    let doc = crate::json::Doc::new(serde_json::json!({
        "openapi": "3.2.0",
        "tags": [{"name": "orders", "parent": "sales"}],
        "paths": {"/orders": {"get": {"operationId": "listOrders", "tags": ["orders"],
            "responses": {"204": {"description": "Ok."}}}}},
    }));
    let mut d = crate::diag::Diagnostics::default();
    let api = crate::ir::build_with(&doc, &mut d, false, false, crate::ir::names::Reserved::default(), &[], false);
    let tags: syn::ItemMod = syn::parse2(super::tags_mod(&api).expect("a tags module")).unwrap();
    assert!(matches!(&tags.content.expect("inline").1[..], [syn::Item::Mod(m)] if m.ident == "orders"));
}
