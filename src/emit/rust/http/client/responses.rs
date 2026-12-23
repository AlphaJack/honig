//! Decoding a response on the client: its status, media type, headers and the conditions of the request.

use honig::http::StatusCode;
use proc_macro2::{TokenStream, TokenTree};
use quote::{format_ident, quote};

use crate::emit::rust::http::codec::{Decode, Held, decode_body, decode_contents, validated_map};
use crate::emit::rust::http::shared::{
    VariantShape, blob, collapses, explode_of, shape, status_check, status_code, status_enum, status_pattern,
    status_value, variant_shape, wrap,
};
use crate::emit::rust::names::pascal_with;
use crate::emit::rust::space::Space;
use crate::emit::rust::syntax::{lit, names_ident, pascal_ident, snake_ident};
use crate::ir::http::{Content, HeaderCodec, Operation, Param, Resp, ResponseHeader, Status};
use crate::ir::media::MediaKind;
use crate::ir::types::{JsonKind, Ty};

/// Emits the check that a body decodes as a type its status declares: the response must say it is one.
fn media_check(r: &Resp) -> Option<TokenStream> {
    let media = r.contents.iter().map(|c| lit(&c.media));
    (!r.contents.is_empty()).then(|| quote!(::honig::__private::check_media_of(&head, &body, &[#(#media),*])?;))
}

/// Matches the status and decode the documented response. The statuses in `skip` are left out: a streaming method
/// returned them already.
pub(crate) fn client_response(
    space: &Space<'_>,
    op: &Operation,
    op_mod: &TokenStream,
    bx: &[bool],
    skip: &[Status],
    guarded: bool,
) -> TokenStream {
    let guard = guarded.then(|| not_modified_guard(op)).flatten();
    let kept: Vec<(usize, &Resp)> =
        op.responses.iter().enumerate().filter(|(_, r)| !skip.contains(&r.status)).collect();
    // The response in parts: its head and its bytes. A body that a transport received whole is not copied. A binary
    // body keeps what is still to come: `<op>_stream` leaves it unread.
    let streams = kept.iter().any(|(_, r)| r.contents.iter().any(blob));
    let rest = if streams { quote!(stream) } else { quote!(_) };
    let parts = quote!(let (head, body, #rest) = ::honig::__private::response_parts(resp););
    let unexpected = quote!(::honig::__private::unexpected_status(head, body));
    if kept.is_empty() {
        return quote! { #parts #guard #unexpected };
    }
    let arms: Vec<(&Resp, TokenStream, TokenStream)> = kept
        .iter()
        .map(|&(i, r)| {
            let (pat, e) = response_arm(space, op_mod, bx, i, r);
            (r, pat, e)
        })
        .collect();
    // The content type is read where a response chooses by it.
    let ct = arms
        .iter()
        .any(|(_, _, e)| names_ident(e, "ct"))
        .then(|| quote!(let ct = ::honig::__private::content_type_of(&head.headers);));
    // A lone `default` matches every status: no match.
    if let [(r, _, only)] = arms.as_slice()
        && r.status == Status::Default
    {
        // A response with neither a body nor headers decodes only its status, and only as the variant's field.
        return quote! { #parts #guard let status = head.status.as_u16(); #ct #only };
    }
    let dispatch = dispatch(&arms, ct.as_ref(), &unexpected);
    quote! { #parts #guard #dispatch }
}

/// Returns the match arm of response `i` with its status pattern and the expression that decodes it.
fn response_arm(
    space: &Space<'_>,
    op_mod: &TokenStream,
    bx: &[bool],
    i: usize,
    r: &Resp,
) -> (TokenStream, TokenStream) {
    let pat = status_pattern(r.status);
    let variant = pascal_ident(&r.variant);
    let enum_path = {
        let e = format_ident!("{}", pascal_with(&r.variant, "Body"));
        quote!(#op_mod::#e)
    };
    let decode = Decode {
        status: Some(quote!(status)),
        ct: quote!(ct),
        body: quote!(body),
        q: quote!(?),
        held: if r.headers.is_empty() { Held::Moved } else { Held::Borrowed },
        stream: r.contents.iter().any(blob).then(|| quote!(stream)),
    };
    // A body of one type in every media type decodes into it whichever arrived.
    let collapsed = collapses(space, r);
    let path = (!collapsed).then_some(&enum_path);
    // `json_decode` returns a boxed body as its `Box`: the functions that return it copy a pointer and not the body.
    let json = |c: &Content| c.kind == MediaKind::Json && validated_map(space, &c.ty).is_none();
    let boxes = bx[i] && !matches!(r.contents.as_slice(), [c] if json(c));
    let decoded = || wrap(boxes, decode_contents(space, &r.contents, path, &decode));
    let check = media_check(r);
    match variant_shape(r) {
        VariantShape::Unit => (pat, quote!(Ok(#op_mod::Response::#variant))),
        VariantShape::Tuple => {
            // One fallible body that needs no `Box::new` maps straight into its variant.
            if let ([c], false) = (r.contents.as_slice(), boxes)
                && let (e, true) = decode_body(space, c, &decode)
            {
                return (pat, quote!({ #check #e.map(#op_mod::Response::#variant) }));
            }
            let e = decoded();
            (pat, quote!({ #check Ok(#op_mod::Response::#variant(#e)) }))
        }
        VariantShape::Struct => {
            let typed = status_code(r).is_none().then(|| {
                let e = status_enum(r);
                quote! {
                    let Ok(typed) = #op_mod::#e::try_from(status) else {
                        return ::honig::__private::unexpected_status(head, body);
                    };
                }
            });
            let status = typed.is_some().then(|| quote!(status: typed,));
            let body = (!r.contents.is_empty()).then(|| {
                let e = decoded();
                quote!(body: #e,)
            });
            let headers = r.headers.iter().map(|h| header_field(space, h));
            (pat, quote!({ #typed #check Ok(#op_mod::Response::#variant { #status #body #(#headers)* }) }))
        }
    }
}

/// Returns the field of the response header `h` in the response that a client decodes, from `head` and `status`.
fn header_field(space: &Space<'_>, h: &ResponseHeader) -> TokenStream {
    let (n, wire, s) = (snake_ident(&h.name), lit(&h.wire), shape(space, &h.ty));
    let at = lit(&format!("/header/{}", crate::json::escape_token(&h.wire)));
    let failed = quote!(|e| ::honig::__private::header_error(head.status, &body, e));
    if crate::emit::rust::http::shared::set_cookie(space, h) {
        // A browser hides the header: then it is there, hidden, and only absent elsewhere.
        let lines = quote!(::honig::__private::set_cookie(&head.headers, &head.extensions));
        if matches!(h.ty, Ty::Option(_)) {
            return quote!(#n: #lines,);
        }
        let missing = lit(&format!("/header/{}: is required", &*h.wire));
        return quote! {
            #n: #lines.ok_or_else(|| ::honig::__private::header_error(head.status, &body, #missing))?,
        };
    }
    let raw = if h.wire == "set-cookie" {
        let shape =
            if matches!(space.kind_of(h.ty.non_null()), JsonKind::Array) { quote!(Array) } else { quote!(Primitive) };
        quote!(::honig::__private::header_lines(&head.headers, #wire, ::honig::__private::Shape::#shape))
    } else {
        match h.codec {
            HeaderCodec::Json => {
                quote!(::honig::__private::first_header(&head.headers, #wire).as_deref().map(::honig::__private::json_header))
            }
            HeaderCodec::Linkset => {
                quote!(::honig::__private::linkset_header(::honig::__private::joined_header(&head.headers, #wire).as_deref()))
            }
            HeaderCodec::Simple { explode } => {
                let explode = explode_of(explode);
                quote!(::honig::__private::decode_header(::honig::__private::joined_header(&head.headers, #wire).as_deref(), #at, ::honig::__private::Style::Simple, #s, #explode).map_err(#failed)?)
            }
        }
    };
    let checked = validated_map(space, &h.ty);
    let from = if h.codec == HeaderCodec::Json {
        quote!(::honig::__private::from_json_param)
    } else {
        quote!(::honig::__private::from_param)
    };
    quote! {
        #n: #from(#raw, #at) #checked
            .map_err(#failed)?,
    }
}

/// Returns the refusal of a `304` to a request that sent none of the conditions of `op`, after [`sent_condition`]:
/// only `If-None-Match` and `If-Modified-Since` ask for one (RFC 9110 section 15.4.5). `None` when `op` has none or
/// always sends one.
fn not_modified_guard(op: &Operation) -> Option<TokenStream> {
    let conditions: Vec<&Param> = op.params.iter().filter(|p| p.is_condition()).collect();
    if conditions.is_empty() || conditions.iter().any(|p| !matches!(p.ty, Ty::Option(_))) {
        return None;
    }
    let not_modified = status_value(StatusCode::NOT_MODIFIED.as_u16());
    Some(quote!(if head.status == #not_modified && !conditional {
        return ::honig::__private::unexpected_status(head, body);
    }))
}

/// Returns `let conditional = ...;`: whether `req` carries one of the conditions of `op`. `None` when `op` has no
/// optional condition, as [`not_modified_guard`].
pub(super) fn sent_condition(op: &Operation) -> Option<TokenStream> {
    not_modified_guard(op)?;
    let wires = op.params.iter().filter(|p| p.is_condition()).map(|p| lit(&p.wire));
    Some(quote!(let conditional = #(req.headers().contains_key(#wires))||*;))
}

/// Returns the error for a `304` to a request without a condition, after [`sent_condition`].
pub(super) fn sent_condition_guard(op: &Operation) -> Option<TokenStream> {
    not_modified_guard(op)?;
    let not_modified = status_value(StatusCode::NOT_MODIFIED.as_u16());
    Some(quote! {
        if !conditional && resp.status() == #not_modified {
            let (head, body) = resp.into_parts();
            return ::honig::__private::unexpected_status(head, body.into_parts().0);
        }
    })
}

/// Does `tokens` read the local `status`: the word, but not a field (`head.status`) nor a field name (`status: ..`)?
fn reads_status(tokens: &TokenStream) -> bool {
    let tokens: Vec<TokenTree> = tokens.clone().into_iter().collect();
    tokens.iter().enumerate().any(|(i, t)| match t {
        TokenTree::Ident(word) if word == "status" => {
            let field = i.checked_sub(1).and_then(|b| tokens.get(b)).is_some_and(|b| is_punct(b, '.'));
            let named = tokens.get(i + 1).is_some_and(|a| is_punct(a, ':'))
                && !tokens.get(i + 2).is_some_and(|a| is_punct(a, ':'));
            !field && !named
        }
        TokenTree::Group(g) => reads_status(&g.stream()),
        TokenTree::Ident(_) | TokenTree::Punct(_) | TokenTree::Literal(_) => false,
    })
}

/// Is `t` the punctuation `c`?
fn is_punct(t: &TokenTree, c: char) -> bool {
    matches!(t, TokenTree::Punct(p) if p.as_char() == c)
}

/// Returns the status match: an `if` for one status and the rest unexpected (clippy `single_match_else`).
fn dispatch(
    arms: &[(&Resp, TokenStream, TokenStream)],
    ct: Option<&TokenStream>,
    unexpected: &TokenStream,
) -> TokenStream {
    // The one specific status and what every other status gets. That is the arm of `default` or else an error.
    let specific: Vec<&(&Resp, TokenStream, TokenStream)> =
        arms.iter().filter(|(r, ..)| r.status != Status::Default).collect();
    let otherwise = arms.iter().find(|(r, ..)| r.status == Status::Default).map(|(_, _, e)| e);
    let has_default = otherwise.is_some();
    let reads = arms.iter().any(|(_, _, e)| reads_status(e)) || reads_status(unexpected);
    let status = reads.then(|| quote!(let status = head.status.as_u16();));
    if let [(r, _, only)] = specific.as_slice() {
        let otherwise = otherwise.unwrap_or(unexpected);
        if let Some(cond) = status_check(r.status, &quote!(head.status)) {
            return quote! { #status #ct if #cond { #only } else { #otherwise } };
        }
    }
    let arms = arms.iter().map(|(_, pat, e)| quote!(#pat => #e,));
    let unexpected = (!has_default).then(|| quote!(_ => #unexpected,));
    quote! {
        #status
        #ct
        match head.status {
            #(#arms)*
            #unexpected
        }
    }
}

#[cfg(test)]
mod tests {
    use quote::quote;

    use super::reads_status;

    /// The local `status` is read as a word or a path, in a group too, but not as a field or a field name.
    #[test]
    fn status_is_read_as_a_word_and_not_as_a_field() {
        assert!(reads_status(&quote!(check(status))));
        assert!(reads_status(&quote!(total + status)));
        assert!(reads_status(&quote!(status::OK)));
        assert!(!reads_status(&quote!(head.status)));
        assert!(!reads_status(&quote!(Head { status: 1 })));
        assert!(!reads_status(&quote!(code status: 1)));
        assert!(!reads_status(&quote!(a::status: 1)));
    }
}
