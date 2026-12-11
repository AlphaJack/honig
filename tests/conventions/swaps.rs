//! A function of generated code never takes two values of one type by position: where the description orders the
//! arguments, a reorder of it would move a value to the other argument, and the code would still compile. Aliases count
//! as the type that they name. Two kinds are the exception, as nothing in a description can reorder them: the client's
//! credential methods, whose order the generator fixes (`user`, then `password`), and the methods of a trait impl,
//! whose signatures the trait fixes.

use std::collections::BTreeMap;
use std::fs;

use quote::ToTokens;
use syn::visit::Visit;
use syn::visit_mut::VisitMut;

use super::support::root;

/// The OAuth flow functions, whose argument order the generator fixes. So does the setter `with_<scheme>`.
const FIXED_ORDER: [&str; 8] = [
    "exchange_client_credentials",
    "exchange_password",
    "exchange_refresh_token",
    "exchange_code",
    "authorization_url",
    "implicit_url",
    "exchange_device_code",
    "exchange_device_access_token",
];

/// Aliases that a generated module declares, by name: `Sku` to `String`.
type Aliases = BTreeMap<String, syn::Type>;

/// Replaces each alias in a type by the type that it names, as deep as the aliases go.
struct Expand<'a>(&'a Aliases, usize);

impl VisitMut for Expand<'_> {
    fn visit_type_mut(&mut self, ty: &mut syn::Type) {
        const MAX_DEPTH: usize = 32;
        if let syn::Type::Path(p) = ty
            && let Some(last) = p.path.segments.last()
            && last.arguments.is_none()
            && let Some(named) = self.0.get(&last.ident.to_string())
            && self.1 < MAX_DEPTH
        {
            *ty = named.clone();
            self.1 += 1;
            self.visit_type_mut(ty);
            self.1 -= 1;
            return;
        }
        syn::visit_mut::visit_type_mut(self, ty);
    }
}

/// Returns `ty` with its aliases expanded, as text without the module that it comes from.
fn expanded(ty: &syn::Type, aliases: &Aliases) -> String {
    let mut ty = ty.clone();
    Expand(aliases, 0).visit_type_mut(&mut ty);
    ty.to_token_stream().to_string().replace("super :: ", "").replace("types :: ", "")
}

/// Collects the aliases of a file and the functions with two arguments or more.
#[derive(Default)]
struct Found {
    aliases: Aliases,
    functions: Vec<(String, Vec<syn::Type>)>,
}

impl<'ast> Visit<'ast> for Found {
    fn visit_item_type(&mut self, item: &'ast syn::ItemType) {
        self.aliases.insert(item.ident.to_string(), (*item.ty).clone());
    }

    fn visit_item_impl(&mut self, item: &'ast syn::ItemImpl) {
        // A trait fixes the signatures of its impl: `route` of Honig's `Operations`, the methods of a user's `Api`.
        if item.trait_.is_none() {
            syn::visit::visit_item_impl(self, item);
        }
    }

    fn visit_signature(&mut self, sig: &'ast syn::Signature) {
        let args: Vec<syn::Type> = (sig.inputs.iter())
            .filter_map(|a| if let syn::FnArg::Typed(t) = a { Some((*t.ty).clone()) } else { None })
            .collect();
        if args.len() > 1 {
            self.functions.push((sig.ident.to_string(), args));
        }
    }
}

/// The functions of a generated module, given as the text of its files, that take two values of one type by position.
fn swaps(files: &[String]) -> Vec<String> {
    let mut found = Found::default();
    for text in files {
        found.visit_file(&syn::parse_file(text).unwrap());
    }
    let fixed = |name: &str| name.starts_with("with_") || FIXED_ORDER.contains(&name);
    let mut swaps = vec![];
    for (name, args) in found.functions.iter().filter(|(name, _)| !fixed(name)) {
        let mut types: Vec<String> = args.iter().map(|t| expanded(t, &found.aliases)).collect();
        types.sort();
        if types.windows(2).any(|w| w.first() == w.get(1)) {
            swaps.push(format!("fn {name}({})", types.join(", ")));
        }
    }
    swaps
}

#[test]
fn no_description_order_swaps_two_values_of_one_type() {
    let mut modules = vec![root().join("examples").join("shop").join("src").join("api")];
    for entry in fs::read_dir(root().join("tests").join("e2e").join("src")).unwrap() {
        let api = entry.unwrap().path().join("api");
        if api.is_dir() {
            modules.push(api);
        }
    }
    let mut found = vec![];
    for api in &modules {
        let files: Vec<String> = ["types.rs", "operations.rs", "client.rs", "server.rs"]
            .iter()
            .filter_map(|name| fs::read_to_string(api.join(name)).ok())
            .collect();
        found.extend(swaps(&files).into_iter().map(|swap| format!("{}: {swap}", api.display())));
    }
    assert!(found.is_empty(), "functions that take two values of one type by position:\n{}", found.join("\n"));
}

#[test]
fn two_values_of_one_type_are_found_through_an_alias() {
    let types = "pub type Sku = String;".to_owned();
    let client = "fn restock(sku: Sku, note: String) {} fn price(sku: Sku, cents: i64) {}".to_owned();
    assert_eq!(swaps(&[types, client]), ["fn restock(String, String)"]);
}

#[test]
fn a_fixed_order_and_a_trait_impl_are_no_swap() {
    let client =
        "fn with_basic(user: String, password: String) {} fn exchange_password(user: String, secret: String) {} \
                  impl Api for Shop { fn route(method: &str, path: &str) {} }"
            .to_owned();
    assert_eq!(swaps(&[client]), Vec::<String>::new());
}
