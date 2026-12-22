//! `$dynamicRef` generics become concrete types per binding site.

use e2e::v32_generics::api::{self, operations as ops, types};
use serde_json::json;

#[test]
fn bound_generics_are_monomorphized() {
    let page = types::ProductPage::new(vec![types::Product::new("Honey")]);
    let first: &types::Product = &page.items[0];
    assert_eq!(first.name, "Honey");
    let tree = types::builders::StringTree { value: "root" }.children(vec![types::StringTree::new("leaf")]).build();
    let leaf: &String = &tree.children.as_ref().expect("children")[0].value;
    assert_eq!(leaf, "leaf");
}

#[test]
fn unbound_generic_keeps_its_default() {
    let page: types::Page = serde_json::from_value(json!({"items":[1,"two",{"three":3}]})).expect("anything goes");
    assert_eq!(page.items.len(), 3);
}

/// Answers each operation with a value of its generic type that carries the name in the request.
struct Shop;

fn page(name: &str) -> types::ProductPage {
    types::builders::ProductPage { items: vec![types::Product::new(name)] }.next("2").build()
}

fn tree(name: &str) -> types::StringTree {
    let leaf = types::builders::StringTree { value: "leaf" }.children(vec![]).build();
    types::builders::StringTree { value: name }.children(vec![leaf]).build()
}

/// A page bound inline: its items are products.
fn orders(name: &str) -> types::OrderPageOk {
    types::builders::OrderPageOk {}.data(vec![types::Product::new(name)]).build()
}

fn any(name: &str) -> types::Page {
    serde_json::from_value(json!({"items": [1, name, {"three": 3}]})).expect("anything goes")
}

impl api::Api for Shop {
    async fn list_products(
        &self,
        req: ops::list_products::Request,
    ) -> Result<ops::list_products::Response, api::ApiError> {
        Ok(ops::list_products::Response::Ok(page(&req.params.name)))
    }

    async fn tag_tree(&self, req: ops::tag_tree::Request) -> Result<ops::tag_tree::Response, api::ApiError> {
        Ok(ops::tag_tree::Response::Ok(tree(&req.params.name)))
    }

    async fn any_page(&self, req: ops::any_page::Request) -> Result<ops::any_page::Response, api::ApiError> {
        Ok(ops::any_page::Response::Ok(any(&req.params.name)))
    }

    async fn order_page(&self, req: ops::order_page::Request) -> Result<ops::order_page::Response, api::ApiError> {
        Ok(ops::order_page::Response::Ok(orders(&req.params.name)))
    }
}

/// Each monomorphized type goes out from the server and comes back from the client as it was, with the name that
/// the request sent.
#[tokio::test]
async fn generic_bodies_round_trip() {
    let service = api::Server::new(Shop).into_service();
    let client = api::Client::new("", service).unwrap();
    let products = client.list_products(ops::list_products::builders::Params { name: "Honey" }).await.ok();
    assert_eq!(products, Some(ops::list_products::Response::Ok(page("Honey"))));
    let tags = client.tag_tree(ops::tag_tree::builders::Params { name: "root" }).await.ok();
    assert_eq!(tags, Some(ops::tag_tree::Response::Ok(tree("root"))));
    let anything = client.any_page(ops::any_page::builders::Params { name: "two" }).await.ok();
    assert_eq!(anything, Some(ops::any_page::Response::Ok(any("two"))));
    let orders_page = client.order_page(ops::order_page::builders::Params { name: "Wax" }).await.ok();
    assert_eq!(orders_page, Some(ops::order_page::Response::Ok(orders("Wax"))));
}
