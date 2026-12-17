//! The path of a client request: the server it goes to and the path template with its parameters filled in.

use proc_macro2::{Literal, TokenStream};
use quote::quote;

use crate::emit::rust::http::paths::{path_param, template, value_expr};
use crate::emit::rust::http::shared::{is_path, param_enc};
use crate::emit::rust::syntax::lit;
use crate::ir::http::Operation;

/// Returns `server: <op>::Server,`: the argument that picks one of several servers of an operation.
pub(super) fn server_arg(op: &Operation, m: &TokenStream) -> Option<TokenStream> {
    (op.servers.len() > 1).then(|| quote!(server: #m::Server,))
}

pub(crate) fn client_path(op: &Operation, m: &TokenStream) -> (Option<TokenStream>, TokenStream) {
    let hook = !is_path(op);
    let mut pieces = template(&op.path).into_iter().peekable();
    // Without servers of its own the operation goes to `base_url`: the path starts with it, so `new_request` parses
    // the whole target once. A leading literal otherwise starts the string, and not an empty `String` plus `push_str`.
    let start = if op.servers.is_empty() && !hook {
        quote!(String::from(base_url))
    } else {
        match pieces.next_if(Result::is_ok) {
            Some(Ok(l)) => {
                let l = lit(&l);
                quote!(String::from(#l))
            }
            _ => quote!(String::new()),
        }
    };
    let path: Vec<TokenStream> = pieces
        .map(|piece| match piece {
            Ok(l) if l.chars().count() == 1 => {
                let c = Literal::character(l.chars().next().unwrap_or('/'));
                quote!(path.push(#c);)
            }
            Ok(l) => {
                let l = lit(&l);
                quote!(path.push_str(#l);)
            }
            Err(name) => match path_param(op, &name) {
                Some(p) => {
                    let (wire, v, e) = (lit(&p.wire), value_expr(p), param_enc(p));
                    quote!(path.push_str(&::honig::__private::encode_path(#wire, &#v, #e)?);)
                }
                None => {
                    let l = lit(&format!("{{{name}}}"));
                    quote!(path.push_str(#l);)
                }
            },
        })
        .collect();
    if hook {
        (Some(quote!(url: &str,)), quote!(let path = url.to_owned();))
    } else {
        // Operation or path-level `servers`: this operation goes there. Of several, the caller picks one.
        let init = if path.is_empty() { quote!(let path = #start;) } else { quote!(let mut path = #start;) };
        match op.servers.len() {
            0 => (None, quote!(#init #(#path)*)),
            1 => (
                None,
                quote!(#init #(#path)* let (path, climb) = ::honig::__private::operation_path(#m::SERVERS, path);),
            ),
            _ => (
                server_arg(op, m),
                quote!(#init #(#path)* let (path, climb) = ::honig::__private::operation_path(&[server.url()], path);),
            ),
        }
    }
}
