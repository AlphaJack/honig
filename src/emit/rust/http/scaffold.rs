//! The code around a generated module that the playground writes as yours: `main.rs` runs `server.rs`, which serves
//! the API, and `client.rs`, which calls one operation. Each fact comes from the IR; [`Scaffold::files`] writes them.

use proc_macro2::{Ident, TokenStream};
use quote::quote;
use syn::Item;

use super::client::auth::setter_name;
use super::operations::{new_args, new_body, params_new_is_safe};
use super::server::{default_fits, takes_nothing, typed_error, used_schemes, verify_name};
use super::shared::{blob, is_path};
use crate::emit::rust::space::Space;
use crate::emit::rust::syntax::{converts, ident, lit, snake_ident, ty_with, type_ident};
use crate::ir::Api;
use crate::ir::http::{Operation, Resp};
use crate::ir::security::SchemeKind;
use crate::ir::types::TypeId;

/// What the files around the module need: the base path of the routes, the items of the server's `impl` and the
/// operation that the client calls.
#[derive(Debug, Clone, Default)]
pub struct Scaffold {
    /// The path of the first server, which the routes start with: `/v1` of `https://shop.example.com/v1`.
    base: String,
    /// The items of `impl api::Api` by group: a type per scheme, the checks, `error_response`, the handlers and the
    /// channels. `None` without a server.
    server: Option<[Vec<TokenStream>; 5]>,
    /// The type of the connections of each channel, after the `impl`.
    connections: Vec<TokenStream>,
    /// The operation that the client calls. `None` without a client or an operation that it can call.
    client: Option<Example>,
}

/// The operation that a client calls as an example: the first that needs no argument, else the first that
/// `Params::new` makes.
#[derive(Debug, Clone)]
struct Example {
    op: Ident,
    /// Each argument of `Params::new`: `todo!("name")`, cast to `T` where it accepts `impl Into<T>`.
    args: Vec<TokenStream>,
    /// Whether its `Response` has `into_result`: only an operation with a success response.
    into_result: bool,
    /// The client's setter of the credential of its first scheme.
    credential: Option<Ident>,
}

/// Returns what the scaffold of `ops`, the path operations that the module generates, needs.
pub(crate) fn scaffold(
    api: &Api,
    space: &Space<'_>,
    aliases: &std::collections::BTreeMap<TypeId, TypeId>,
    ops: &[&Operation],
    server: bool,
    client: bool,
) -> Scaffold {
    let ops: Vec<&Operation> = ops.iter().copied().filter(|op| is_path(op)).collect();
    let (sockets, connections) = crate::emit::rust::asyncapi::ws::server::scaffold(api, space);
    let server = server.then(|| {
        let [types, checks, error_response, handlers] = server_items(api, space, aliases, &ops);
        [types, checks, error_response, handlers, sockets]
    });
    Scaffold { base: base_path(api), server, connections, client: client.then(|| example(api, space, &ops)).flatten() }
}

/// The path of the first server's URL, without a variable: empty for a relative one.
fn base_path(api: &Api) -> String {
    let url = api.servers.first().map(|s| s.url.as_str()).unwrap_or_default();
    url.split_once("://")
        .and_then(|(_, rest)| rest.find('/').and_then(|i| rest.get(i..)))
        .map(|p| p.trim_end_matches('/').to_owned())
        .filter(|p| !p.contains(['{', '}']))
        .unwrap_or_default()
}

/// The items of `impl api::Api` by group. Each stub is `async fn` with a `todo!()` body.
fn server_items(
    api: &Api,
    space: &Space<'_>,
    aliases: &std::collections::BTreeMap<TypeId, TypeId>,
    ops: &[&Operation],
) -> [Vec<TokenStream>; 4] {
    let schemes = used_schemes(api, &super::server::requirements_of(api, ops, true));
    let types = schemes.iter().map(|(_, variant)| {
        let name = ident(variant);
        quote!(type #name = ();)
    });
    let checks = schemes.iter().map(|(scheme, variant)| {
        let (name, own) = (verify_name(variant), ident(variant));
        let found = match super::security::scope_enum(api, scheme) {
            None => quote!(Self::#own),
            Some(scope) => quote!(api::Granted<Self::#own, ops::#scope>),
        };
        let arg = match scheme.kind {
            SchemeKind::Basic => quote!(login: api::Basic<'_>,),
            SchemeKind::MutualTls => quote!(),
            SchemeKind::ApiKey { .. } | SchemeKind::Bearer | SchemeKind::OtherHttp(_) => quote!(credential: &str,),
        };
        quote! {
            async fn #name(&self, #arg request: &api::Request) -> Result<Option<#found>, api::ApiError> {
                todo!()
            }
        }
    });
    let filled = default_fits(api, space);
    let error_response =
        (!ops.is_empty() && !filled).then(|| match typed_error(ops, space, aliases, filled, &quote!(api::types)) {
            Some(body) => quote! {
                fn error_response(rejection: &api::RejectedRequest) -> #body {
                    todo!()
                }
            },
            None => quote! {
                fn error_response(rejection: api::RejectedRequest) -> api::Response {
                    todo!()
                }
            },
        });
    let handlers = ops.iter().map(|op| super::api_handler(op));
    [types.collect(), checks.collect(), error_response.into_iter().collect(), handlers.collect()]
}

/// The operation of `ops` that the client calls: of those that `Params::new` makes, the first without an argument, else
/// the first. `None` when `Params::new` makes none.
fn example(api: &Api, space: &Space<'_>, ops: &[&Operation]) -> Option<Example> {
    let callable: Vec<&&Operation> =
        ops.iter().filter(|op| !takes_nothing(op) && params_new_is_safe(space, op)).collect();
    let arguments = |op: &Operation| new_args(space, op).len() + usize::from(new_body(space, op).is_some());
    let op = callable.iter().find(|op| arguments(op) == 0).or_else(|| callable.first())?;
    let named = |id| {
        let n = type_ident(&space.types.get(id).name);
        quote!(api::types::#n)
    };
    let placeholder = |name: String, into: Option<TokenStream>| match into {
        Some(t) => quote!(todo!(#name) as #t),
        None => quote!(todo!(#name)),
    };
    let mut args: Vec<TokenStream> = new_args(space, op)
        .into_iter()
        .map(|p| {
            let into = converts(space, &p.ty).then(|| ty_with(space, &p.ty, &named));
            placeholder(snake_ident(&p.name).to_string(), into)
        })
        .collect();
    if let Some(b) = op.body.as_ref().filter(|b| b.required) {
        let into = match &b.contents[..] {
            [c] if blob(c) => Some(ty_with(space, &c.ty, &named)),
            _ => None,
        };
        args.push(placeholder("body".to_owned(), into));
    }
    let credential = api.schemes.iter().find(|s| s.kind != SchemeKind::MutualTls);
    Some(Example {
        op: snake_ident(&op.name),
        args,
        into_result: op.responses.iter().any(Resp::is_success),
        credential: credential.map(|s| setter_name(api, &s.name)),
    })
}

impl Scaffold {
    /// Returns `main.rs`, `server.rs` and `client.rs` by name: each that the module has a half for. `blocking`: the
    /// client sends through the blocking transport.
    #[must_use]
    pub fn files(&self, blocking: bool) -> Vec<(String, String)> {
        let server = self.server.as_ref().map(|groups| server_code(groups, &self.connections, &self.base));
        let client = self.client.as_ref().map(|example| client_code(example, &self.base, blocking));
        if server.is_none() && client.is_none() {
            return vec![];
        }
        let main = main_code(server.is_some(), client.is_some());
        [("main.rs", Some(main)), ("server.rs", server), ("client.rs", client)]
            .into_iter()
            .filter_map(|(name, code)| code.map(|c| (name.to_owned(), c)))
            .collect()
    }
}

/// Returns `server.rs`: `serve` serves the API, then a type for your state and its `impl api::Api` with every item
/// that the trait requires, each group led by a one-line doc.
fn server_code(groups: &[Vec<TokenStream>; 5], connections: &[TokenStream], base: &str) -> String {
    let docs = [
        " One type per security scheme: what its check finds in a valid credential, such as the caller.",
        " Checks a credential: `Some` lets the request in, `None` answers 401.",
        " Answers a request that the server refuses itself: no route, input that does not decode, a handler `Err`.",
        " One method per operation: it returns the operation's response.",
        " One type per WebSocket channel: the state of a connection, which its handshake starts or refuses.",
    ];
    // Over HTTP/1.1 a WebSocket leaves HTTP after `101`: hyper hands the connection to the socket.
    let upgrades = (!connections.is_empty()).then(
        || quote!(let service = ::honig::websocket::HyperUpgrades::new(service, hyper_util::rt::TokioExecutor::new());),
    );
    let items = groups.iter().zip(docs).flat_map(|(group, doc)| {
        group.iter().enumerate().map(move |(i, item)| if i == 0 { quote!(#[doc = #doc] #item) } else { item.clone() })
    });
    let serving = lit(&format!("serving on http://{{addr}}{base}"));
    let file = quote! {
        use crate::api::{self, operations as ops};

        /// Serves the API at `addr`.
        pub async fn serve(addr: &str) -> std::io::Result<()> {
            let listener = tokio::net::TcpListener::bind(addr).await?;
            println!(#serving);
            let service = api::Server::new(MyApi { db: Db }).into_service();
            #upgrades
            let router = axum::Router::new().fallback_service(service);
            axum::serve(listener, router).await
        }

        /// The state that the handlers share: each one reaches the database as `self.db`.
        struct MyApi {
            db: Db,
        }

        struct Db;

        impl api::Api for MyApi {
            #(#items)*
        }

        #(#connections)*
    };
    space_items(&unparse(file))
}

/// Returns `client.rs`: `call` connects and calls the example operation once. An argument `impl Into<T>` gets
/// `todo!() as T`: `!` itself is no `Into<T>`.
fn client_code(example: &Example, base: &str, blocking: bool) -> String {
    let Example { op, args, into_result, credential } = example;
    let (key_arg, key_param, with_key, key_doc) = match credential {
        Some(c) => (quote!(, "secret"), quote!(, key: &str), quote!(.#c(key)), " with the credential `key`"),
        None => (quote!(), quote!(), quote!(), ""),
    };
    // `ureq` without `reqwest`: a blocking transport. Its future completes in one poll, so the same `async` code runs.
    let transport = if blocking { quote!(honig::UreqTransport) } else { quote!(honig::ReqwestTransport) };
    let url = lit(&format!("http://{{addr}}{base}"));
    let connect_doc = format!(" Connects to the API at `addr`{key_doc}.");
    let call_doc =
        format!(" Calls `{op}`, an example operation, and prints its success: any other response is an error.");
    let into_result = into_result.then(|| quote!(.into_result()?));
    unparse(quote! {
        use crate::api::{self, operations as ops};

        /// Connects to the API at `addr` and calls one operation.
        pub async fn call(addr: &str) -> Result<(), api::ClientError> {
            let client = connect(addr #key_arg)?;
            #op(&client).await
        }

        #[doc = #connect_doc]
        fn connect(addr: &str #key_param) -> Result<api::Client, api::ClientError> {
            Ok(api::Client::new(format!(#url), #transport::new())? #with_key)
        }

        #[doc = #call_doc]
        async fn #op(client: &api::Client) -> Result<(), api::ClientError> {
            let success = client.#op(ops::#op::Params::new(#(#args),*)).await? #into_result;
            println!("{success:?}");
            Ok(())
        }
    })
}

/// Returns `main.rs`: it declares the modules, and with `serve` as its first argument it serves the API, else it calls
/// it once with the client.
fn main_code(served: bool, called: bool) -> String {
    let serve = quote!(server::serve("127.0.0.1:3000").await?;);
    let call = quote!(client::call("127.0.0.1:3000").await?;);
    let (modules, run, doc) = match (served, called) {
        (true, true) => (
            quote!(
                mod client;
                mod server;
            ),
            quote!(if std::env::args().nth(1).as_deref() == Some("serve") { #serve } else { #call }),
            " `cargo run -- serve` serves the API, then `cargo run` in another terminal calls it once.",
        ),
        (true, false) => (
            quote!(
                mod server;
            ),
            serve,
            " Serves the API on port 3000.",
        ),
        (false, _) => (
            quote!(
                mod client;
            ),
            call,
            " Calls the API on port 3000 once.",
        ),
    };
    unparse(quote! {
        mod api;
        #modules

        #[doc = #doc]
        #[tokio::main]
        async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
            #run
            Ok(())
        }
    })
}

/// Prints the items of `file` with a blank line between them, as prettyplease prints them one after the other. A run
/// of `mod x;` or of `use` items stays together.
#[expect(clippy::expect_used, reason = "each file of this module is built from items; the tests print each one")]
fn unparse(file: TokenStream) -> String {
    let mut file: syn::File = syn::parse2(file).expect("the items of a file");
    let kind = |i: &Item| match i {
        Item::Mod(_) => 1,
        Item::Use(_) => 2,
        Item::Const(_)
        | Item::Enum(_)
        | Item::ExternCrate(_)
        | Item::Fn(_)
        | Item::ForeignMod(_)
        | Item::Impl(_)
        | Item::Macro(_)
        | Item::Static(_)
        | Item::Struct(_)
        | Item::Trait(_)
        | Item::TraitAlias(_)
        | Item::Type(_)
        | Item::Union(_)
        | Item::Verbatim(_)
        | _ => 0,
    };
    let mut out = String::new();
    let mut last = None;
    for item in std::mem::take(&mut file.items) {
        let k = kind(&item);
        if last.is_some_and(|l| l != k || k == 0) {
            out.push('\n');
        }
        file.items = vec![item];
        out.push_str(&prettyplease::unparse(&file));
        last = Some(k);
    }
    out
}

/// Puts a blank line between the items of an `impl` block, as rustfmt keeps them. A run of `type` items stays together.
fn space_items(code: &str) -> String {
    let mut out = String::new();
    let mut last = "";
    let mut inside = false;
    for line in code.lines() {
        inside = line.starts_with("impl ") || inside && line != "}";
        let item = line.strip_prefix("    ").filter(|l| inside && !l.starts_with([' ', '}', ')']));
        let after = last.trim_start();
        let lead = after.starts_with("///") || after.starts_with("#[") || after.ends_with('{');
        let types = after.starts_with("type ") && item.is_some_and(|l| l.starts_with("type "));
        if item.is_some() && !last.is_empty() && !lead && !types {
            out.push('\n');
        }
        out.push_str(line);
        out.push('\n');
        last = line;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::space_items;

    #[test]
    fn a_blank_line_parts_the_items_of_an_impl() {
        let code = "fn serve() {
    let app = 1;
    run(app)
}
impl Api for MyApi {
    /// Types.
    type BasicAuth = ();
    type BearerAuth = ();
    /// Checks.
    async fn verify(&self) {
        todo!()
    }
    fn list(&self) {
        todo!()
    }
    async fn retrieve(
        &self,
        req: ops::retrieve::Request,
    ) -> Result<ops::retrieve::Response, api::ApiError> {
        todo!()
    }
}
";
        let spaced = "fn serve() {
    let app = 1;
    run(app)
}
impl Api for MyApi {
    /// Types.
    type BasicAuth = ();
    type BearerAuth = ();

    /// Checks.
    async fn verify(&self) {
        todo!()
    }

    fn list(&self) {
        todo!()
    }

    async fn retrieve(
        &self,
        req: ops::retrieve::Request,
    ) -> Result<ops::retrieve::Response, api::ApiError> {
        todo!()
    }
}
";
        assert_eq!(space_items(code), spaced);
    }
}
