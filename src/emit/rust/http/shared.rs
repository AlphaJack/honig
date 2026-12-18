//! What the generated operations, client, server and tests share: names, shapes and body plans.

use honig::__private::{FINAL, REGISTERED, reason};
use honig::http::StatusCode;
use proc_macro2::{Literal, TokenStream};
use quote::{format_ident, quote};

use crate::emit::rust::names::{pascal_with, snake, snake_with};
use crate::emit::rust::space::Space;
use crate::emit::rust::space::WORD;
use crate::emit::rust::syntax::{box_plan, has_float, ident, lit, ty};
use crate::emit::rust::syntax::{pascal_ident, snake_ident};
use crate::ir::Api;
use crate::ir::http::{Content, Location, OpKind, Operation, Param, Resp, Status, Style};
use crate::ir::media::MediaKind;
use crate::ir::names::Name;
use crate::ir::types::{JsonKind, Kind, Leaf, Ty};

/// Operations per router dispatch function (keeps each under `too_many_lines`).
pub(crate) const DISPATCH_CHUNK: usize = 25;

/// Returns whether the API serves the operation under `paths` (not a webhook or callback it sends).
pub(crate) fn is_path(op: &Operation) -> bool {
    op.kind == OpKind::Path
}

/// Returns the routing key of a webhook or callback: its name in the description.
pub(crate) fn hook_name(op: &Operation) -> String {
    match &op.kind {
        OpKind::Path => snake(&op.name),
        OpKind::Webhook { name } | OpKind::Callback { name, .. } => name.clone(),
    }
}

/// Does the API declare webhooks or callbacks?
pub(crate) fn has_hooks(api: &Api) -> bool {
    api.http.operations.iter().any(|o| !is_path(o))
}

pub(crate) fn num(n: usize) -> Literal {
    Literal::usize_unsuffixed(n)
}

pub(crate) fn code(c: u16) -> Literal {
    Literal::u16_unsuffixed(c)
}

/// The `StatusCode` of `c`: its `http` constant, or the code checked when the response is sent when no constant names it.
pub(crate) fn status_value(c: u16) -> TokenStream {
    match REGISTERED.iter().find(|(registered, _)| *registered == c) {
        Some((_, name)) => {
            let name = format_ident!("{name}");
            quote!(::honig::http::StatusCode::#name)
        }
        None => {
            let c = code(c);
            quote!(::honig::__private::status_of(#c))
        }
    }
}

/// The `StatusCode` methods of the classes `1XX` to `5XX`.
const CLASS_METHODS: [&str; 5] =
    ["is_informational", "is_success", "is_redirection", "is_client_error", "is_server_error"];

/// Returns the check that the `StatusCode` `subject` is `status`: its constant, its class method for a range, `None` for
/// `default`, which every status matches.
pub(crate) fn status_check(status: Status, subject: &TokenStream) -> Option<TokenStream> {
    match status {
        Status::Code(c) => {
            let value = status_value(c);
            Some(quote!(#subject == #value))
        }
        Status::Range(n) => Some(match usize::from(n).checked_sub(1).and_then(|i| CLASS_METHODS.get(i)) {
            Some(method) => {
                let method = format_ident!("{method}");
                quote!(#subject.#method())
            }
            None => {
                let codes = crate::ir::http::range_codes(n);
                let (lo, hi) = (code(codes.start), code(codes.end));
                quote!((#lo..#hi).contains(&#subject.as_u16()))
            }
        }),
        Status::Default => None,
    }
}

/// Returns the pattern of `status` in a `match` on a `StatusCode`: the constant of a registered code, else a guard.
pub(crate) fn status_pattern(status: Status) -> TokenStream {
    match (status, status_check(status, &quote!(s))) {
        (Status::Code(c), _) if REGISTERED.iter().any(|(registered, _)| *registered == c) => status_value(c),
        (_, Some(check)) => quote!(s if #check),
        (_, None) => quote!(_),
    }
}

/// The variant of the generated `Operation` (or `WebhookOperation`) for `op`.
pub(crate) fn operation_variant(op: &Operation) -> proc_macro2::Ident {
    pascal_ident(&op.name)
}

pub(crate) fn op_static(op: &Operation) -> proc_macro2::Ident {
    format_ident!("{}", snake_with(&op.name, "op").to_uppercase())
}

/// Returns `ops::<operation>`.
pub(crate) fn op_path(op: &Operation) -> TokenStream {
    let n = snake_ident(&op.name);
    quote!(ops::#n)
}

pub(crate) fn shape(space: &Space<'_>, t: &Ty) -> TokenStream {
    match space.kind_of(t.non_null()) {
        JsonKind::Array => quote!(::honig::__private::Shape::Array),
        JsonKind::Object => quote!(::honig::__private::Shape::Object),
        JsonKind::Null | JsonKind::Bool | JsonKind::Integer | JsonKind::Number | JsonKind::String | JsonKind::Any => {
            quote!(::honig::__private::Shape::Primitive)
        }
    }
}

/// Returns the `QueryMedia` of an `in: querystring` parameter: a form, text, JSON, or another media type as is.
pub(crate) fn query_media(p: &Param) -> TokenStream {
    match p.content {
        Some(MediaKind::Form) => quote!(::honig::__private::QueryMedia::Form),
        Some(MediaKind::Text) => quote!(::honig::__private::QueryMedia::Text),
        Some(MediaKind::Bytes) => quote!(::honig::__private::QueryMedia::AsIs),
        Some(
            MediaKind::Json
            | MediaKind::Multipart
            | MediaKind::MultipartMixed
            | MediaKind::JsonLines
            | MediaKind::JsonSeq
            | MediaKind::Sse
            | MediaKind::Xml
            | MediaKind::Linkset,
        )
        | None => quote!(::honig::__private::QueryMedia::Json),
    }
}

pub(crate) fn style(p: &Param) -> TokenStream {
    style_variant(p.style)
}

/// Returns Honig's `Style` variant for a parameter style.
pub(crate) fn style_variant(style: Style) -> TokenStream {
    let name = match style {
        Style::Simple => "Simple",
        Style::Label => "Label",
        Style::Matrix => "Matrix",
        Style::Form => "Form",
        Style::SpaceDelimited => "SpaceDelimited",
        Style::PipeDelimited => "PipeDelimited",
        Style::DeepObject => "DeepObject",
        Style::Cookie => "Cookie",
        Style::TabDelimited => "TabDelimited",
    };
    let s = ident(name);
    quote!(::honig::__private::Style::#s)
}

/// Returns `explode` as the decoders of the runtime accept it.
pub(crate) fn explode_of(explode: bool) -> TokenStream {
    quote!(::honig::__private::Explode(#explode))
}

/// Returns `::honig::__private::Serialization` for a style. A named constant for the common defaults. Otherwise
/// a struct literal whose field names say what each flag means.
pub(crate) fn enc(style: Style, explode: bool, allow_reserved: bool) -> TokenStream {
    match (style, explode, allow_reserved) {
        (Style::Form, true, false) => quote!(::honig::__private::Serialization::FORM),
        (Style::Simple, false, false) => quote!(::honig::__private::Serialization::SIMPLE),
        _ => {
            let s = style_variant(style);
            quote!(::honig::__private::Serialization { style: #s, explode: #explode, allow_reserved: #allow_reserved })
        }
    }
}

pub(crate) fn param_enc(p: &Param) -> TokenStream {
    enc(p.style, p.explode, p.allow_reserved)
}

pub(crate) fn status_code(r: &Resp) -> Option<u16> {
    if let Status::Code(c) = r.status { Some(c) } else { None }
}

/// Returns the name of the status enum of range or `default` response `r`.
pub(crate) fn status_enum(r: &Resp) -> proc_macro2::Ident {
    format_ident!("{}", pascal_with(&r.variant, "Status"))
}

/// Returns the registered codes that range or `default` response `r` stands for: those of its class, or every final
/// status for `default`, that no other response of `op` declares.
pub(crate) fn variant_codes(op: &Operation, r: &Resp) -> Vec<u16> {
    let taken = |c: u16| {
        op.responses.iter().any(|x| match x.status {
            Status::Code(d) => d == c,
            Status::Range(n) => r.status == Status::Default && c / 100 == n,
            Status::Default => false,
        })
    };
    let codes = match r.status {
        Status::Range(n) => crate::ir::http::range_codes(n),
        Status::Code(_) | Status::Default => FINAL,
    };
    codes.filter(|c| reason(*c).is_some() && !taken(*c)).collect()
}

/// How a response variant carries its data.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum VariantShape {
    /// `NoContent`: fixed status with no body and no headers.
    Unit,
    /// `Ok(Order)`: fixed status and a body with no headers.
    Tuple,
    /// `Ok { body, x_next }`: anything else.
    Struct,
}

pub(crate) fn variant_shape(r: &Resp) -> VariantShape {
    match (status_code(r).is_some(), r.contents.is_empty(), r.headers.is_empty()) {
        (true, true, true) => VariantShape::Unit,
        (true, false, true) => VariantShape::Tuple,
        _ => VariantShape::Struct,
    }
}

/// Returns the media type to put in `Content-Type` when sending this content.
pub(crate) fn send_media(c: &Content) -> String {
    if c.media.contains('*') { "application/octet-stream".into() } else { c.media.clone() }
}

pub(crate) fn boxed(b: bool, t: TokenStream) -> TokenStream {
    if b { quote!(Box<#t>) } else { t }
}

pub(crate) fn wrap(b: bool, e: TokenStream) -> TokenStream {
    if b { quote!(Box::new(#e)) } else { e }
}

/// Which variants of the per-operation enums contain a `Box`.
pub(crate) struct Boxing {
    /// Per response: is the body boxed.
    pub(crate) resp: Vec<bool>,
    /// Per request body content: is the `Body` variant boxed.
    pub(crate) body_enum: Vec<bool>,
    /// Per response and per content: is the `<Status>Body` variant boxed.
    pub(crate) resp_enums: Vec<Vec<bool>>,
}

pub(crate) fn content_plan(space: &Space<'_>, contents: &[Content]) -> Vec<bool> {
    box_plan(
        &contents
            .iter()
            .map(|c| {
                let s = space.approx_size(&c.ty);
                (s, Some(s))
            })
            .collect::<Vec<_>>(),
    )
}

pub(crate) fn body_size(space: &Space<'_>, contents: &[Content], plan: &[bool]) -> usize {
    if let [c] = contents {
        return space.approx_size(&c.ty);
    }
    contents.iter().zip(plan).map(|(c, b)| if *b { WORD } else { space.approx_size(&c.ty) }).max().unwrap_or(0) + WORD
}

pub(crate) fn boxing(space: &Space<'_>, op: &Operation) -> Boxing {
    let body_enum = op.body.as_ref().map_or_else(Vec::new, |b| content_plan(space, &b.contents));
    let resp_enums: Vec<Vec<bool>> = op.responses.iter().map(|r| content_plan(space, &r.contents)).collect();
    let sizes: Vec<(usize, Option<usize>)> = op
        .responses
        .iter()
        .zip(&resp_enums)
        .map(|(r, plan)| {
            let body = if r.contents.is_empty() { 0 } else { body_size(space, &r.contents, plan) };
            let headers: usize = r.headers.iter().map(|h| space.approx_size(&h.ty)).sum();
            let status = if status_code(r).is_none() { 2 } else { 0 };
            (body + headers + status, (!r.contents.is_empty()).then_some(body))
        })
        .collect();
    Boxing { resp: box_plan(&sizes), body_enum, resp_enums }
}

/// Is `c` a binary body typed `::honig::Blob`? It is in memory, streamed out or (for a request) still arriving.
pub(crate) fn blob(c: &Content) -> bool {
    c.kind == MediaKind::Bytes
}

/// Returns the Rust type of one content: `::honig::Items<T>` for sequential bodies, `::honig::Blob` for binary bodies.
pub(crate) fn content_ty(space: &Space<'_>, c: &Content) -> TokenStream {
    if blob(c) {
        return quote!(::honig::Blob);
    }
    if let Ty::Vec(item) = &c.ty
        && c.streams()
    {
        let t = ty(space, item, true);
        return quote!(::honig::Items<#t>);
    }
    ty(space, &c.ty, true)
}

/// Returns the Rust type of a body made of `contents`: one type or an enum per operation.
pub(crate) fn body_ty(space: &Space<'_>, contents: &[Content], enum_name: &str) -> TokenStream {
    if let [c] = contents {
        content_ty(space, c)
    } else {
        let e = ident(enum_name);
        quote!(#e)
    }
}

/// Does a response carry one Rust type in every media type that it declares? Then it is that type, also when it is
/// declared once in `components/responses`. The server encodes it in the media type that `Accept` chose, or in its
/// first one when `Accept` chose a media type of the success that it does not declare. Streamed and binary bodies keep
/// a variant each.
pub(crate) fn collapses(space: &Space<'_>, r: &Resp) -> bool {
    let structured =
        |c: &Content| matches!(c.kind, MediaKind::Json | MediaKind::Xml | MediaKind::Form | MediaKind::Text);
    let first = r.contents.first().map(|c| content_ty(space, c).to_string());
    r.contents.len() > 1 && r.contents.iter().all(|c| structured(c) && Some(content_ty(space, c).to_string()) == first)
}

/// Returns the type of the body of a response. Its one type when it [`collapses`]. Otherwise as [`body_ty`] says.
pub(crate) fn resp_body_ty(space: &Space<'_>, r: &Resp, enum_name: &str) -> TokenStream {
    if collapses(space, r) { content_ty(space, &r.contents[0]) } else { body_ty(space, &r.contents, enum_name) }
}

pub(crate) fn eq_derive(space: &Space<'_>, tys: &[&Ty]) -> Option<TokenStream> {
    (!tys.iter().any(|t| has_float(space, t))).then(|| quote!(Eq,))
}

/// Returns the spec `default` of parameter `p` as an expression when it gives a usable one.
pub(crate) fn spec_default(space: &Space<'_>, p: &Param) -> Option<TokenStream> {
    p.default.as_ref().and_then(|d| crate::emit::rust::types::default_expr(space, &p.ty, d, true))
}

/// Returns a field initializer for parameter `p` named `n`. Its spec `default` or else `None` or `Default::default()`.
pub(crate) fn param_init(space: &Space<'_>, p: &Param, n: &proc_macro2::Ident) -> TokenStream {
    let start = param_start(space, p);
    quote!(#n: #start,)
}

/// Returns the value an optional parameter starts at: its spec `default`, the one value of a `const`, else `None`. A
/// parameter without either is required: it has no start.
pub(crate) fn param_start(space: &Space<'_>, p: &Param) -> TokenStream {
    spec_default(space, p).unwrap_or_else(|| {
        if is_const(space, &p.ty) {
            // The unit struct itself: an alias of it is no value.
            ty(space, space.types.unalias(&p.ty), true)
        } else {
            quote!(None)
        }
    })
}

/// Returns whether `t` allows one value only: the caller never chooses it.
pub(crate) fn is_const(space: &Space<'_>, t: &Ty) -> bool {
    matches!(space.types.unalias(t), Ty::Named(id) if matches!(space.types.get(*id).kind, Kind::Const(_)))
}

/// Returns `use super::operations as ops;` when `api` has an operation or a security scheme: the client and the server
/// refer to `ops` only through one, or to a scope enum.
pub(crate) fn ops_import(api: &Api) -> Option<TokenStream> {
    let handshakes = api.http.handshakes.iter().any(|op| !op.params.is_empty());
    (!api.http.operations.is_empty() || !api.schemes.is_empty() || handshakes).then(|| {
        quote!(
            use super::operations as ops;
        )
    })
}

/// Returns `use super::types;` when `needed`: a module of `api` that refers to a generated type.
pub(crate) fn types_import(needed: bool) -> Option<TokenStream> {
    needed.then(|| {
        quote!(
            use super::types;
        )
    })
}

/// Returns `server` as a `::honig::ServerUrl`.
pub(crate) fn server_url(server: &crate::ir::Server) -> TokenStream {
    let (template, vars) = (lit(&server.url), server_variables(server));
    let name = server.name.as_deref().map_or_else(
        || quote!(None),
        |n| {
            let n = lit(n);
            quote!(Some(#n))
        },
    );
    quote!(::honig::ServerUrl::new(#template, #name, #vars))
}

fn server_variables(server: &crate::ir::Server) -> TokenStream {
    let v = server.variables.iter().map(|(n, d, allowed)| {
        let (n, d) = (lit(n), lit(d));
        let a = allowed.iter().map(|x| lit(x));
        quote!((#n, #d, &[#(#a),*]))
    });
    quote!(&[#(#v),*])
}

/// Returns a multipart body some of whose parts list several media types (`contentType: "image/png, image/jpeg"`).
pub(crate) fn lists_part_types(c: &Content) -> bool {
    c.kind.is_multipart() && c.encoding.iter().any(|(_, ct)| ct.contains(','))
}

/// Returns whether the operation's `Params` carry `part_types`: a request body that [`lists_part_types`].
pub(crate) fn chooses_part_types(op: &Operation) -> bool {
    op.body.as_ref().is_some_and(|b| b.contents.iter().any(lists_part_types))
}

/// Returns the `part_types` field of `Params` where [`chooses_part_types`].
pub(crate) fn part_types_field(op: &Operation) -> Option<TokenStream> {
    chooses_part_types(op).then(|| {
        quote! {
            pub part_types: ::honig::PartTypes,
        }
    })
}

/// Returns `part_types: ::honig::PartTypes::new(),` where [`chooses_part_types`]. No choice, so every part goes as its
/// first listed type.
pub(crate) fn part_types_init(op: &Operation) -> Option<TokenStream> {
    chooses_part_types(op).then(|| quote!(part_types: ::honig::PartTypes::new(),))
}

/// Returns the media types of the success responses of an operation in the order of the description as (media type,
/// variant name). `Accept` chooses among them.
pub(crate) fn produces(op: &Operation) -> Vec<(&str, &Name)> {
    let mut out: Vec<(&str, &Name)> = vec![];
    for c in op.responses.iter().filter(|r| r.is_success()).flat_map(|r| &r.contents) {
        if !out.iter().any(|(m, _)| *m == c.media) {
            out.push((&c.media, &c.variant));
        }
    }
    out
}

/// Does `Params` carry the response media type? Only with two or more to choose from.
pub(crate) fn chooses_media(op: &Operation) -> bool {
    produces(op).len() > 1
}

/// Returns `MediaType`: one variant per media type of the success responses where [`chooses_media`].
pub(crate) fn media_enum(op: &Operation) -> Option<TokenStream> {
    if !chooses_media(op) {
        return None;
    }
    let media = produces(op);
    let n = num(media.len());
    let variants: Vec<proc_macro2::Ident> = media.iter().map(|(_, v)| pascal_ident(v)).collect();
    let names = media.iter().map(|(m, _)| lit(m));
    let (first, rest) = variants.split_first()?;
    let at = (1..media.len()).map(num);
    Some(quote! {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum MediaType {
            #(#variants,)*
        }

        impl MediaType {
            pub const ALL: [Self; #n] = [#(Self::#variants),*];

            #[must_use]
            pub const fn from_index(index: usize) -> Self {
                match index {
                    #(#at => Self::#rest,)*
                    _ => Self::#first,
                }
            }

            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self {
                    #(Self::#variants => #names,)*
                }
            }
        }
    })
}

/// Returns `media_type` where [`chooses_media`]. The response media type that the server answers in.
pub(crate) fn media_field(op: &Operation) -> Option<TokenStream> {
    chooses_media(op).then(|| {
        quote! {
            pub media_type: MediaType,
        }
    })
}

/// Returns `media_type: MediaType::ALL[0],` where [`chooses_media`].
pub(crate) fn media_init(op: &Operation) -> Option<TokenStream> {
    chooses_media(op).then(|| quote!(media_type: MediaType::ALL[0],))
}

/// Returns `#[deprecated]` on what a deprecated security scheme generates.
pub(crate) fn deprecated_scheme(deprecated: bool) -> Option<TokenStream> {
    deprecated.then(|| quote!(#[deprecated = "the security scheme is deprecated"]))
}

/// Is the `operationId` of `op` one of `names`? An operation without one is never listed.
pub(crate) fn listed(names: &[String], op: &Operation) -> bool {
    op.operation_id.as_ref().is_some_and(|id| names.contains(id))
}

/// The class of the first error status: `4XX`.
const ERROR_CLASS: u16 = 4;

impl Resp {
    /// Is it an error: a code of 400 or more, the `4XX` or `5XX` range, or `default`? `1XX` and `3XX` are neither.
    pub(crate) fn is_error(&self) -> bool {
        matches!(self.status, Status::Code(c) if c >= StatusCode::BAD_REQUEST.as_u16())
            || matches!(self.status, Status::Range(r) if r >= ERROR_CLASS)
            || self.status == Status::Default
    }
}

/// Returns whether `h` is a `Set-Cookie` of text: its field is a `::honig::SetCookie`, one cookie per header line.
pub(crate) fn set_cookie(space: &Space<'_>, h: &crate::ir::http::ResponseHeader) -> bool {
    let t = space.types.unalias(h.ty.non_null());
    h.wire == "set-cookie"
        && (matches!(t, Ty::Leaf(Leaf::String))
            || matches!(t, Ty::Vec(item) if matches!(space.types.unalias(item), Ty::Leaf(Leaf::String))))
}

/// Is `p` an argument of `Params::new` and a required value of its builder? A `const` is not: it has one value.
pub(crate) fn is_required_param(space: &Space<'_>, p: &Param) -> bool {
    (p.location == Location::Path && p.default.is_none())
        || (!p.ty.is_option() && spec_default(space, p).is_none() && !is_const(space, &p.ty))
}

#[cfg(test)]
mod tests {
    use crate::emit::rust::space::{Space, WORD};
    use crate::settings::FormatLibs;

    /// A body of two media types is an enum: its larger content and a word for the tag.
    #[test]
    fn a_body_of_two_media_types_adds_a_tag() {
        let doc = crate::json::Doc::new(serde_json::json!({
            "openapi": "3.2.0",
            "paths": {"/receipts": {"get": {"operationId": "getReceipt", "responses": {"200": {"description": "Ok.",
                "content": {
                    "application/json": {"schema": {"type": "string"}},
                    "text/plain": {"schema": {"type": "string"}}
                }}}}}},
        }));
        let mut d = crate::diag::Diagnostics::default();
        let api = crate::ir::build_with(&doc, &mut d, &crate::ir::BuildOptions::default());
        let libs = FormatLibs::default();
        let space = Space::new(&api.types, &libs);
        let contents = &api.http.operations[0].responses[0].contents;
        let largest = contents.iter().map(|c| space.approx_size(&c.ty)).max().unwrap();
        assert_eq!(super::body_size(&space, contents, &[false, false]), largest + WORD);
    }

    /// The headers of a response count toward its size: a response with a small body and many headers keeps a larger
    /// body of another response out of a box.
    #[test]
    fn the_headers_of_a_response_count_toward_its_size() {
        let fields = ["sku", "name", "brand", "color", "size", "origin", "barcode", "supplier"];
        let text = serde_json::json!({"type": "string"});
        let properties: serde_json::Map<String, serde_json::Value> =
            fields.iter().map(|f| ((*f).to_owned(), text.clone())).collect();
        let headers: serde_json::Map<String, serde_json::Value> =
            fields.iter().map(|f| (format!("X-{f}"), serde_json::json!({"required": true, "schema": text}))).collect();
        let doc = crate::json::Doc::new(serde_json::json!({
            "openapi": "3.2.0",
            "paths": {"/products": {"post": {"operationId": "createProduct", "responses": {
                "200": {"description": "Ok.", "content": {"application/json": {"schema": {
                    "type": "object", "required": fields, "properties": properties}}}},
                "201": {"description": "Created.", "headers": headers,
                    "content": {"text/plain": {"schema": {"type": "string"}}}}
            }}}},
        }));
        let mut d = crate::diag::Diagnostics::default();
        let api = crate::ir::build_with(&doc, &mut d, &crate::ir::BuildOptions::default());
        let libs = FormatLibs::default();
        let space = Space::new(&api.types, &libs);
        assert_eq!(super::boxing(&space, &api.http.operations[0]).resp, [false, false]);
    }
}
