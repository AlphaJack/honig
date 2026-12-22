//! The `Response` enum of an operation: its variants, constructors, status sets and conversion into a `Result`.

use std::collections::BTreeMap;

use honig::__private::{CLASS, FINAL};
use proc_macro2::TokenStream;
use quote::{format_ident, quote};

use super::fields::{header_ty, typed_arg};
use crate::emit::rust::http::shared::{
    Boxing, VariantShape, boxed, collapses, content_ty, eq_derive, resp_body_ty, status_code, status_enum,
    status_value, variant_codes, variant_shape,
};
use crate::emit::rust::names::{off_prelude, pascal_with};
use crate::emit::rust::space::Space;
use crate::emit::rust::syntax::{doc_opt, ident, lit, pascal_ident, snake_ident};
use crate::ir::Api;
use crate::ir::http::{Content, Operation, Resp, Status};
use crate::ir::media::MediaKind;
use crate::ir::types::Ty;

/// Returns `doc` and then the description of the only media type of a body. With several
/// each content enum variant carries its own.
pub(crate) fn with_media_doc(doc: Option<String>, contents: &[Content]) -> Option<String> {
    let [c] = contents else { return doc };
    let Some(media) = c.doc.as_deref().map(str::trim).filter(|d| !d.is_empty()) else { return doc };
    Some(match doc {
        Some(d) => format!("{d}\n\n{media}"),
        None => media.to_owned(),
    })
}

/// Returns `Eq,` when no body or header of `responses` contains a float.
fn responses_eq<'r>(space: &Space<'_>, responses: impl Iterator<Item = &'r Resp>) -> Option<TokenStream> {
    let tys: Vec<&Ty> =
        responses.flat_map(|r| r.contents.iter().map(|c| &c.ty).chain(r.headers.iter().map(|h| &h.ty))).collect();
    eq_derive(space, &tys)
}

/// The range and `default` responses that define a status enum, each with its operation, by the codes that they stand
/// for. Every other response with the same codes re-exports the enum.
pub(crate) struct StatusSets<'a>(BTreeMap<Vec<u16>, (&'a Operation, &'a Resp)>);

impl<'a> StatusSets<'a> {
    pub(crate) fn new(api: &'a Api) -> Self {
        let mut sets = BTreeMap::new();
        for op in &api.http.operations {
            for r in op.responses.iter().filter(|r| status_code(r).is_none()) {
                let first = sets.entry(variant_codes(op, r)).or_insert((op, r));
                // The operation with the first name defines it, whatever the order of the description.
                if op.name < first.0.name {
                    *first = (op, r);
                }
            }
        }
        Self(sets)
    }

    /// Returns the re-export of the status enum that an earlier response with `codes` defines, `None` when `r` defines
    /// it.
    fn shared(&self, r: &Resp, codes: &[u16]) -> Option<TokenStream> {
        let (owner, first) = self.0.get(codes)?;
        if std::ptr::eq(*first, r) {
            return None;
        }
        let (module, defined, name) = (snake_ident(&owner.name), status_enum(first), status_enum(r));
        Some(if defined == name {
            quote!(pub use super::#module::#name;)
        } else {
            quote!(pub use super::#module::#defined as #name;)
        })
    }
}

/// Emits the `Response` enum of one operation and its per-status content enums.
pub(crate) fn response_enum(
    items: &mut Vec<TokenStream>,
    sets: &StatusSets<'_>,
    space: &Space<'_>,
    op: &Operation,
    bx: &Boxing,
) {
    responses(items, space, op, bx);
    for r in op.responses.iter().filter(|r| status_code(r).is_none()) {
        let name = status_enum(r);
        let codes = variant_codes(op, r);
        if let Some(shared) = sets.shared(r, &codes) {
            items.push(shared);
            continue;
        }
        items.push(status_set(op, r, &name));
    }
    for (i, r) in op.responses.iter().enumerate() {
        if r.contents.len() < 2 || collapses(space, r) {
            continue;
        }
        let name = format_ident!("{}", pascal_with(&r.variant, "Body"));
        if let Some(shared) = &r.shared {
            // The body of the response is declared once in `responses`.
            let shared = format_ident!("{}", off_prelude(shared, "Response"));
            items.push(quote!(pub type #name = super::responses::#shared;));
            continue;
        }
        items.push(content_enum(space, &name.to_string(), &r.contents, &bx.resp_enums[i]));
    }
}

/// Emits `Response` with its `Display`: with `ErrorResponse` and `into_result` when `op` declares a success and a
/// failure, with `into_result` and an uninhabited `ErrorResponse` when it declares no failure.
fn responses(items: &mut Vec<TokenStream>, space: &Space<'_>, op: &Operation, bx: &Boxing) {
    let eq = responses_eq(space, op.responses.iter());
    let variant = |numbered| response_variant(space, bx, numbered);
    let (successes, failures): (Vec<Numbered<'_>>, Vec<Numbered<'_>>) =
        op.responses.iter().enumerate().partition(|(_, r)| r.is_success());
    let into_result = into_result(space, &successes, &failures, bx);
    let (success, item) = into_result.unzip();
    items.extend(item.flatten());
    let constructors = constructors(space, op, bx);
    let variants = op.responses.iter().enumerate().map(variant);
    items.push(quote! {
        #[derive(Debug, Clone, PartialEq, #eq)]
        pub enum Response {
            #(#variants)*
        }
    });
    items.push(display(&quote!(Response), op.responses.iter()));
    if !successes.is_empty() && !failures.is_empty() {
        let failure_eq = responses_eq(space, failures.iter().map(|(_, r)| *r));
        let errs = failures.iter().copied().map(variant);
        items.push(quote! {
            #[derive(Debug, Clone, PartialEq, #failure_eq)]
            pub enum ErrorResponse {
                #(#errs)*
            }
        });
        items.push(display(&quote!(ErrorResponse), failures.iter().map(|(_, r)| *r)));
        items.push(error_status(failures.iter().map(|(_, r)| *r)));
    } else if success.is_some() {
        items.push(quote!(
            pub type ErrorResponse = std::convert::Infallible;
        ));
    }
    if success.is_some() || !constructors.is_empty() {
        items.push(quote!(impl Response { #success #(#constructors)* }));
    }
}

/// Returns `Display` and `Error` of the enum `name` of `responses`: `status 404 (NotFound)`, then the body when the
/// text [`shows_body`].
fn display<'r>(name: &TokenStream, responses: impl Iterator<Item = &'r Resp>) -> TokenStream {
    let arms = responses.map(|r| {
        let v = pascal_ident(&r.variant);
        let shown = shows_body(r);
        let (code, arg) = match status_code(r) {
            Some(c) => (c.to_string(), None),
            None => ("{}".to_owned(), Some(quote!(status.as_u16()))),
        };
        let body = shown.then(|| quote!(::honig::__private::JsonText(body)));
        let text = lit(&format!("status {code} ({v}){}", if shown { ": {}" } else { "" }));
        let pat = match (variant_shape(r), arg.is_some(), shown) {
            (VariantShape::Unit, ..) => quote!(Self::#v),
            (VariantShape::Tuple, _, true) => quote!(Self::#v(body)),
            (VariantShape::Tuple, _, false) => quote!(Self::#v(..)),
            (VariantShape::Struct, true, true) => quote!(Self::#v { status, body, .. }),
            (VariantShape::Struct, true, false) => quote!(Self::#v { status, .. }),
            (VariantShape::Struct, false, true) => quote!(Self::#v { body, .. }),
            (VariantShape::Struct, false, false) => quote!(Self::#v { .. }),
        };
        if arg.is_none() && body.is_none() {
            return quote!(#pat => f.write_str(#text),);
        }
        let args = arg.iter().chain(&body);
        quote!(#pat => write!(f, #text, #(#args),*),)
    });
    quote! {
        impl std::fmt::Display for #name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                match self {
                    #(#arms)*
                }
            }
        }
        impl std::error::Error for #name {}
    }
}

/// Returns `ErrorResponse::status` and the `ClientError` that a failure becomes.
fn error_status<'r>(failures: impl Iterator<Item = &'r Resp>) -> TokenStream {
    let arms = failures.map(|r| {
        let v = pascal_ident(&r.variant);
        match status_code(r) {
            Some(c) => {
                let (code, pat) = (status_value(c), any_of(r));
                quote!(#pat => #code,)
            }
            None => quote!(Self::#v { status, .. } => status.status_code(),),
        }
    });
    quote! {
        impl ErrorResponse {
            #[must_use]
            pub fn status(&self) -> ::honig::http::StatusCode {
                match self {
                    #(#arms)*
                }
            }
        }
        impl From<ErrorResponse> for ::honig::ClientError {
            fn from(e: ErrorResponse) -> Self {
                Self::ErrorResponse { status: e.status(), response: Box::new(e) }
            }
        }
    }
}

/// Returns the variant of response `r` with its doc.
fn response_variant(space: &Space<'_>, bx: &Boxing, (i, r): Numbered<'_>) -> TokenStream {
    let doc = doc_opt(with_media_doc(r.doc.clone(), &r.contents).as_deref());
    let v = pascal_ident(&r.variant);
    let body = || boxed(bx.resp[i], resp_body_ty(space, r, &pascal_with(&r.variant, "Body")));
    match variant_shape(r) {
        VariantShape::Unit => quote!(#doc #v,),
        VariantShape::Tuple => {
            let t = body();
            quote!(#doc #v(#t),)
        }
        VariantShape::Struct => {
            let status = status_code(r).is_none().then(|| {
                let e = status_enum(r);
                quote!(status: #e,)
            });
            let body_field = (!r.contents.is_empty()).then(|| {
                let t = body();
                quote!(body: #t,)
            });
            let headers = r.headers.iter().map(|h| {
                let (arg, d) = (typed_arg(space, h), doc_opt(h.doc.as_deref()));
                let dep = h.deprecated.then(|| quote!(#[deprecated]));
                quote!(#d #dep #arg,)
            });
            quote!(#doc #v { #status #body_field #(#headers)* },)
        }
    }
}

/// Returns the status of range or `default` response `r`, `name`: a [`honig::Undeclared`] of its class without the
/// codes and classes that the other responses of `op` declare.
fn status_set(op: &Operation, r: &Resp, name: &proc_macro2::Ident) -> TokenStream {
    let set = format_ident!("{name}Set");
    let class = match r.status {
        Status::Range(n) => {
            let n = proc_macro2::Literal::u16_unsuffixed(n);
            Some(quote!(const CLASS: Option<u16> = Some(#n);))
        }
        Status::Code(_) | Status::Default => None,
    };
    let in_set = |c: u16| match r.status {
        Status::Range(n) => c / CLASS == n,
        Status::Code(_) | Status::Default => FINAL.contains(&c),
    };
    let declared =
        (op.responses.iter()).filter_map(status_code).filter(|c| in_set(*c)).map(proc_macro2::Literal::u16_unsuffixed);
    let classes: Vec<proc_macro2::Literal> = (op.responses.iter())
        .filter(|_| r.status == Status::Default)
        .filter_map(
            |x| if let Status::Range(n) = x.status { Some(proc_macro2::Literal::u16_unsuffixed(n)) } else { None },
        )
        .collect();
    let classes = (!classes.is_empty()).then(|| quote!(const DECLARED_CLASSES: &'static [u16] = &[#(#classes),*];));
    quote! {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub struct #set;
        impl ::honig::__private::StatusSet for #set {
            #class
            const DECLARED: &'static [u16] = &[#(#declared),*];
            #classes
        }
        pub type #name = ::honig::Undeclared<#set>;
    }
}

/// Returns a constructor of `Response` per variant that carries anything: `Response::ok(body)`. It takes every value of
/// the variant in order: the status of a range, the body, then each header, an optional one as an `Option`, so leaving
/// one out is a `None` that the caller writes. A boxed body is boxed here. A variant with two values of one type, aliases
/// followed, gets none: a reorder of its headers in the description would swap them ([`Space::distinct`]).
fn constructors(space: &Space<'_>, op: &Operation, bx: &Boxing) -> Vec<TokenStream> {
    (op.responses.iter().enumerate())
        .filter(|(_, r)| variant_shape(r) != VariantShape::Unit)
        .filter(|(_, r)| {
            // The status has an enum of its own and a body of several media types too: neither can swap.
            let body = if let [one] = r.contents.as_slice() { Some(&one.ty) } else { None };
            space.distinct(&body.into_iter().chain(r.headers.iter().map(|h| &h.ty)).collect::<Vec<_>>())
        })
        .map(|(i, r)| {
            let (v, name) = (pascal_ident(&r.variant), snake_ident(&r.variant));
            let body_ty = resp_body_ty(space, r, &pascal_with(&r.variant, "Body"));
            let body = if bx.resp[i] { quote!(Box::new(body)) } else { quote!(body) };
            let has_body = !r.contents.is_empty();
            let status = status_code(r).is_none().then(|| status_enum(r));
            let mut args: Vec<TokenStream> = status.iter().map(|s| quote!(status: #s)).collect();
            args.extend(has_body.then(|| quote!(body: #body_ty)));
            args.extend(r.headers.iter().map(|h| typed_arg(space, h)));
            let value = if variant_shape(r) == VariantShape::Tuple {
                quote!(Self::#v(#body))
            } else {
                let status = status.is_some().then(|| quote!(status,));
                let body = has_body.then(|| if bx.resp[i] { quote!(body: #body,) } else { quote!(body,) });
                let headers = r.headers.iter().map(|h| snake_ident(&h.name));
                quote!(Self::#v { #status #body #(#headers,)* })
            };
            let many = crate::emit::rust::syntax::many_arguments(args.len(), "one argument per value of the response");
            let deprecated = (r.headers.iter().any(|h| h.deprecated)).then(
                || quote!(#![allow(deprecated, reason = "a deprecated header is still a field of the response")]),
            );
            let constness = (!bx.resp[i]).then(|| quote!(const));
            quote! {
                #[must_use]
                pub #constness fn #name(#(#args),*) -> Self {
                    #many
                    #deprecated
                    #value
                }
            }
        })
        .collect()
}

/// Returns the pattern that matches the variant of `r` whatever it contains.
fn any_of(r: &Resp) -> TokenStream {
    let variant = pascal_ident(&r.variant);
    match variant_shape(r) {
        VariantShape::Unit => quote!(Self::#variant),
        VariantShape::Tuple => quote!(Self::#variant(..)),
        VariantShape::Struct => quote!(Self::#variant { .. }),
    }
}

/// Returns one pattern that matches any of `patterns`: in parentheses when there are several, as `@` needs.
fn or_pattern(patterns: &[TokenStream]) -> TokenStream {
    if let [one] = patterns { one.clone() } else { quote!((#(#patterns)|*)) }
}

/// Does the text of `r` as an error end with its body: one media type that decodes from text.
fn shows_body(r: &Resp) -> bool {
    let [c] = r.contents.as_slice() else { return false };
    matches!(c.kind, MediaKind::Json | MediaKind::Text | MediaKind::Xml | MediaKind::Form)
}

/// A response of an operation and its index among the responses.
type Numbered<'a> = (usize, &'a Resp);

/// Returns `into_result` with the arms of the `successes`, and the `Success` it returns: `None` without a success.
/// Each failure gets an arm that returns it in `ErrorResponse`. One success gives what it carries: nothing,
/// its body, its one header, or `Success` with a field for each. Several successes, or the `2XX` range, give the
/// response itself.
fn into_result(
    space: &Space<'_>,
    successes: &[Numbered<'_>],
    failures: &[Numbered<'_>],
    bx: &Boxing,
) -> Option<(TokenStream, Option<TokenStream>)> {
    let infallible = failures.is_empty();
    let (success, arm, item) = match successes {
        [] => return None,
        [(index, resp)] if status_code(resp).is_some() => one_success(space, resp, bx.resp[*index]),
        _ => {
            let patterns = or_pattern(&successes.iter().map(|(_, r)| any_of(r)).collect::<Vec<_>>());
            (quote!(Self), quote!(success @ #patterns => Ok(success),), None)
        }
    };
    let failed = failures.iter().map(|(_, r)| {
        let v = pascal_ident(&r.variant);
        match variant_shape(r) {
            VariantShape::Unit => quote!(Self::#v => Err(ErrorResponse::#v),),
            VariantShape::Tuple => quote!(Self::#v(body) => Err(ErrorResponse::#v(body)),),
            VariantShape::Struct => {
                let status = status_code(r).is_none().then(|| format_ident!("status"));
                let body = (!r.contents.is_empty()).then(|| format_ident!("body"));
                let fields: Vec<proc_macro2::Ident> =
                    status.into_iter().chain(body).chain(r.headers.iter().map(|h| snake_ident(&h.name))).collect();
                quote!(Self::#v { #(#fields),* } => Err(ErrorResponse::#v { #(#fields),* }),)
            }
        }
    });
    // A `Result` whose `Err` is uninhabited is no `#[must_use]` type for clippy.
    let must_use = infallible.then(|| quote!(#[must_use]));
    let method = quote! {
        #must_use
        pub fn into_result(self) -> Result<#success, ErrorResponse> {
            match self { #arm #(#failed)* }
        }
    };
    Some((method, item))
}

/// Returns the type that the one success `resp` gives from `into_result`, the match arm that destructures it and the item
/// that `Success` is: nothing, its body, its one header, or a struct `Success` with a field for its body and each header.
/// Fields keep their names when the description adds or reorders headers.
fn one_success(space: &Space<'_>, resp: &Resp, boxed_body: bool) -> (TokenStream, TokenStream, Option<TokenStream>) {
    let variant = pascal_ident(&resp.variant);
    let body = || {
        let name = pascal_with(&resp.variant, "Body");
        boxed(boxed_body, resp_body_ty(space, resp, &name))
    };
    match variant_shape(resp) {
        VariantShape::Unit => (quote!(()), quote!(Self::#variant => Ok(()),), None),
        VariantShape::Tuple => (body(), quote!(Self::#variant(body) => Ok(body),), None),
        VariantShape::Struct => {
            let mut names = vec![];
            let mut types = vec![];
            if !resp.contents.is_empty() {
                names.push(format_ident!("body"));
                types.push(body());
            }
            for header in &resp.headers {
                names.push(snake_ident(&header.name));
                types.push(header_ty(space, header));
            }
            if let ([name], [single]) = (&names[..], &types[..]) {
                return (single.clone(), quote!(Self::#variant { #name, .. } => Ok(#name),), None);
            }
            let tys: Vec<&Ty> = resp.contents.iter().map(|c| &c.ty).chain(resp.headers.iter().map(|h| &h.ty)).collect();
            let eq = eq_derive(space, &tys);
            let item = quote! {
                #[derive(Debug, Clone, PartialEq, #eq)]
                pub struct Success { #(pub #names: #types),* }
            };
            (quote!(Success), quote!(Self::#variant { #(#names),* } => Ok(Success { #(#names),* }),), Some(item))
        }
    }
}

/// Returns the enum `name` of a body or a response that has several media types: one variant per media type, boxed
/// where `plan` says so.
pub(crate) fn content_enum(space: &Space<'_>, name: &str, contents: &[Content], plan: &[bool]) -> TokenStream {
    let tys: Vec<&Ty> = contents.iter().map(|c| &c.ty).collect();
    let eq = eq_derive(space, &tys);
    let n = ident(name);
    let variants = contents.iter().zip(plan).map(|(c, b)| {
        let d = doc_opt(c.doc.as_deref());
        let (v, t) = (pascal_ident(&c.variant), boxed(*b, content_ty(space, c)));
        quote!(#d #v(#t),)
    });
    quote! {
        #[derive(Debug, Clone, PartialEq, #eq)]
        pub enum #n { #(#variants)* }
    }
}
