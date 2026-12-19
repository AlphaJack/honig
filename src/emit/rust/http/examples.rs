//! `tests.rs`: the own examples of the description. They are decoded into the generated types and sent
//! the way that the client sends them.

use proc_macro2::TokenStream;
use quote::quote;

use super::codec::xml_root;
use super::shared::{param_enc, query_media};
use crate::asyncapi::read::Kind as MessageKind;
use crate::emit::rust::asyncapi::ws::channels::schema_type;
use crate::emit::rust::space::Space;
use crate::emit::rust::syntax::type_ident;
use crate::emit::rust::syntax::{lit, ty};
use crate::ir::Api;
use crate::ir::http::{HeaderCodec, Location, Operation, Param};
use crate::ir::media::MediaKind;
use crate::ir::types::{Kind, Leaf, Ty};
use crate::json::Pointer;

/// Returns every parameter's `serializedValue` check.
pub(crate) fn wire_checks(api: &Api, space: &Space<'_>) -> Vec<TokenStream> {
    let mut out = vec![];
    for p in api.http.operations.iter().flat_map(|op| &op.params) {
        let inner = p.ty.non_null();
        let t = ty(space, inner, true);
        for (at, v, want) in &p.serialized {
            out.extend(wire_check(p, &t, at, v, want));
        }
    }
    out
}

/// Returns `wire`: compares a parameter as sent with its documented `serializedValue`.
pub(crate) fn wire_fn() -> TokenStream {
    quote! {
        fn wire(mismatches: &mut Vec<String>, at: &str, got: Result<String, ::honig::ClientError>, want: &str) {
            match got {
                Ok(got) if got == want || ::honig::__private::pct_decode(&got).is_some_and(|g| g == want) => {}
                Ok(got) => mismatches.push(format!("{at}: sent `{got}`, documented `{want}`")),
                Err(e) => mismatches.push(format!("{at}: {e}")),
            }
        }
    }
}

/// Returns a check that the `dataValue` of a parameter encodes as its `serializedValue`. The value is decoded
/// into its type and sent the way that the client sends it: typed, so an object keeps the order of its fields.
pub(crate) fn wire_check(
    p: &Param,
    t: &TokenStream,
    at: &Pointer,
    v: &serde_json::Value,
    want: &str,
) -> Option<TokenStream> {
    // A parameter of a media type is sent as its media type, which only the whole query string checks.
    if p.content.is_some() && p.location != Location::QueryString {
        return None;
    }
    let (wire, e) = (lit(&p.wire), param_enc(p));
    let encode = match p.location {
        Location::Path => quote!(::honig::__private::encode_path(#wire, &v, #e).unwrap_or_else(|e| panic!("{e}"))),
        Location::Query => quote!({
            let mut q = Vec::new();
            ::honig::__private::encode_query(&mut q, #wire, &v, #e).unwrap_or_else(|e| panic!("{e}"));
            q.join("&")
        }),
        Location::QueryString => {
            let media = query_media(p);
            quote!({
                let v = ::honig::__private::to_value(&v).unwrap_or_else(|e| panic!("{e}"));
                let mut q = Vec::new();
                ::honig::__private::encode_querystring(&mut q, &v, #media);
                q.join("&")
            })
        }
        Location::Header | Location::Part => {
            quote!(::honig::__private::encode_header(&v, #e).unwrap_or_else(|e| panic!("{e}")).unwrap_or_default())
        }
        Location::Cookie => quote!({
            let mut c = Vec::new();
            ::honig::__private::encode_cookie(&mut c, #wire, &v, #e).unwrap_or_else(|e| panic!("{e}"));
            c.join("; ")
        }),
    };
    let (at, text, want) = (lit(at.as_str()), lit(&v.to_string()), lit(want));
    Some(quote! {
        let got = serde_json::from_str::<#t>(#text)
            .map_err(|e| ::honig::ClientError::Encode(e.to_string()))
            .map(|v| #encode);
        wire(&mut mismatches, #at, got, #want);
    })
}

/// Returns every documented example with the type that it must decode into as (JSON
/// pointer, type, value, decoded like a parameter).
pub(crate) fn documented_examples<'a>(
    api: &'a Api,
    space: &Space<'a>,
) -> Vec<(&'a Pointer, TokenStream, &'a serde_json::Value, bool)> {
    let mut out = vec![];
    for def in &space.types.defs {
        if matches!(
            def.kind,
            Kind::Struct(_)
                | Kind::StrEnum(_)
                | Kind::IntEnum(_)
                | Kind::Union(_)
                | Kind::Newtype(_)
                | Kind::JsonText(_)
        ) {
            let n = type_ident(&def.name);
            for (at, v) in &def.examples {
                out.push((at, quote!(types::#n), v, false));
            }
        }
        // The own examples of a property decode into the type of its field. Binary
        // properties are left out. Their examples refer to a file and not base64.
        if let Kind::Struct(s) = &def.kind {
            for f in s.fields.iter().filter(|f| !binary(&f.ty)) {
                let t = ty(space, &f.ty, true);
                for (at, v) in &f.examples {
                    out.push((at, t.clone(), v, false));
                }
            }
        }
    }
    for op in &api.http.operations {
        for p in &op.params {
            let inner = p.ty.non_null();
            let t = ty(space, inner, true);
            for (at, v) in &p.examples {
                out.push((at, t.clone(), v, p.content.is_none()));
            }
        }
        // Response headers: a header value decoded like a parameter, a JSON one like a parameter with `content`.
        for h in op.responses.iter().flat_map(|r| &r.headers).filter(|h| h.codec != HeaderCodec::Linkset) {
            let inner = h.ty.non_null();
            let t =
                if super::shared::set_cookie(space, h) { quote!(::honig::SetCookie) } else { ty(space, inner, true) };
            for (at, v) in &h.examples {
                out.push((at, t.clone(), v, h.codec != HeaderCodec::Json));
            }
        }
        let contents = op.body.iter().flat_map(|b| &b.contents).chain(op.responses.iter().flat_map(|r| &r.contents));
        for c in contents.filter(|c| c.kind == MediaKind::Json) {
            let t = ty(space, &c.ty, true);
            for (at, v) in &c.examples {
                out.push((at, t.clone(), v, false));
            }
        }
    }
    // The payload of a message example decodes into the type of its payload, each of its headers into the type of the
    // header of the request or response that carries the message.
    let mut seen = vec![];
    for m in api.messaging.messages() {
        if seen.contains(&&m.pointer) {
            continue;
        }
        seen.push(&m.pointer);
        if m.kind == MessageKind::Json
            && let Some(t) = schema_type(&m.schema, &quote!(types), space)
        {
            for (at, v) in &m.examples {
                out.push((at, t.clone(), v, false));
            }
        }
        for placed in &api.messaging.operations {
            let Some(op) = api.http.operations.iter().find(|o| o.pointer == placed.at) else { continue };
            for (at, name, v) in &m.header_examples {
                let param =
                    op.params.iter().find(|p| p.location == Location::Header && p.wire.eq_ignore_ascii_case(name));
                if let Some(p) = param.filter(|_| placed.requests.contains(&m.pointer)) {
                    out.push((at, ty(space, p.ty.non_null(), true), v, p.content.is_none()));
                }
                let header = op.responses.iter().flat_map(|r| &r.headers).find(|h| h.wire == name.as_str());
                if let Some(h) = header.filter(|_| placed.replies.contains(&m.pointer)) {
                    out.push((at, ty(space, h.ty.non_null(), true), v, h.codec != HeaderCodec::Json));
                }
            }
        }
    }
    out
}

/// Returns the generated `xml` checks. The XML of an example decodes to its `dataValue`. The value encoded decodes back
/// to it. `xml` decodes a type with its own element, `xml_root` a body with the root element of its description.
fn xml_check_fn(shaped: bool, rooted: bool) -> TokenStream {
    let shaped_fn = shaped.then(|| {
        quote! {
            type Xml = fn(&str, &str, &str) -> Vec<String>;

            fn xml<T>(at: &str, data: &str, text: &str) -> Vec<String>
            where
                T: serde::de::DeserializeOwned
                    + serde::Serialize
                    + ::honig::__private::XmlShape
                    + PartialEq
                    + std::fmt::Debug,
            {
                xml_codec::<T>(
                    at,
                    data,
                    text,
                    |b| ::honig::__private::xml_decode(None, b),
                    |v| ::honig::__private::xml_encode(v),
                )
            }
        }
    });
    let root_fn = rooted.then(|| {
        quote! {
            type XmlRoot = fn(&str, &str, &str, &'static ::honig::__private::XmlNode) -> Vec<String>;

            fn xml_root<T>(at: &str, data: &str, text: &str, root: &'static ::honig::__private::XmlNode) -> Vec<String>
            where
                T: serde::de::DeserializeOwned + serde::Serialize + PartialEq + std::fmt::Debug,
            {
                xml_codec::<T>(
                    at,
                    data,
                    text,
                    |b| ::honig::__private::xml_decode_root(None, b, root),
                    |v| ::honig::__private::xml_encode_root(v, root),
                )
            }
        }
    });
    quote! {
        #shaped_fn
        #root_fn

        fn xml_codec<T>(
            at: &str,
            data: &str,
            text: &str,
            decode: impl Fn(&[u8]) -> Result<T, ::honig::ClientError>,
            encode: impl Fn(&T) -> Result<Vec<u8>, ::honig::ClientError>,
        ) -> Vec<String>
        where
            T: serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
        {
            let want: T = match serde_json::from_str(data) {
                Ok(v) => v,
                Err(e) => return vec![format!("{at}: the dataValue does not fit: {e}")],
            };
            let mut mismatches = vec![];
            let decoded = decode(text.as_bytes());
            if decoded.as_ref().ok() != Some(&want) {
                mismatches.push(format!("{at}: the XML decodes to {decoded:?}, not {want:?}"));
            }
            let back = encode(&want).and_then(|b| decode(&b));
            if back.as_ref().ok() != Some(&want) {
                mismatches.push(format!("{at}: encoded and decoded, it is {back:?}"));
            }
            mismatches
        }
    }
}

/// Returns every XML media type example as a row of a table: `(at, dataValue, text, xml::<T>)` for a type with its own
/// element, `(at, dataValue, text, xml_root::<T>, root)` for a body with the root element of its description.
fn xml_rows(api: &Api, space: &Space<'_>) -> (Vec<TokenStream>, Vec<TokenStream>) {
    let (mut shaped, mut rooted) = (vec![], vec![]);
    let contents = api.http.operations.iter().flat_map(Operation::contents);
    for (c, (at, data, text)) in contents.flat_map(|c| c.serialized.iter().map(move |s| (c, s))) {
        let (t, at, data, text) = (ty(space, &c.ty, true), lit(at.as_str()), lit(&data.to_string()), lit(text));
        match xml_root(space, c) {
            Some(root) => rooted.push(quote!((#at, #data, #text, xml_root::<#t>, #root))),
            None => shaped.push(quote!((#at, #data, #text, xml::<#t>))),
        }
    }
    (shaped, rooted)
}

/// Returns `tests.rs`: one test that every example in the description (schemas, media types, parameters, messages)
/// decodes into its generated type. It also tests that every `serializedValue` is what the client sends. `None`
/// without examples.
pub(crate) fn tests(api: &Api, space: &Space<'_>) -> Option<TokenStream> {
    let mut rows = vec![];
    let (mut uses_value, mut uses_param) = (false, false);
    // `null` is a placeholder in many descriptions and not a sample of the type.
    for (at, t, v, param) in documented_examples(api, space).into_iter().filter(|(_, _, v, _)| !v.is_null()) {
        let check = if param {
            uses_param = true;
            quote!(param::<#t>)
        } else {
            uses_value = true;
            quote!(value::<#t>)
        };
        let (at, json) = (lit(at.as_str()), lit(&v.to_string()));
        rows.push(quote!((#at, #json, #check)));
    }
    let (xmls, rooted) = xml_rows(api, space);
    let wires = wire_checks(api, space);
    if rows.is_empty() && wires.is_empty() && xmls.is_empty() && rooted.is_empty() {
        return None;
    }
    let wire_fn = (!wires.is_empty()).then(wire_fn);
    let xml_fn = (!xmls.is_empty() || !rooted.is_empty()).then(|| xml_check_fn(!xmls.is_empty(), !rooted.is_empty()));
    let value_fn = uses_value.then(|| {
        quote! {
            fn value<T: serde::de::DeserializeOwned>(at: &'static str, text: &str) -> Option<String> {
                serde_json::from_str::<T>(text).err().map(|e| format!("{at}: {e}"))
            }
        }
    });
    let param_fn = uses_param.then(|| {
        quote! {
            fn param<T: serde::de::DeserializeOwned>(at: &'static str, text: &str) -> Option<String> {
                // A parameter is decoded as its style converts it: the documented value is parsed once for that. The
                // error points to `at`.
                ::honig::__private::from_param::<T>(serde_json::from_str(text).ok(), at).err().map(|e| e.to_string())
            }
        }
    });
    let values = (!rows.is_empty()).then(|| {
        quote! {
            let examples: &[(&'static str, &str, fn(&'static str, &str) -> Option<String>)] = &[#(#rows),*];
            mismatches.extend(examples.iter().filter_map(|&(at, text, check)| check(at, text)));
        }
    });
    let xmls = (!xmls.is_empty()).then(|| {
        quote! {
            let examples: &[(&str, &str, &str, Xml)] = &[#(#xmls),*];
            mismatches.extend(examples.iter().flat_map(|&(at, data, text, check)| check(at, data, text)));
        }
    });
    let rooted = (!rooted.is_empty()).then(|| {
        quote! {
            let examples: &[(&str, &str, &str, XmlRoot, &'static ::honig::__private::XmlNode)] = &[#(#rooted),*];
            mismatches.extend(examples.iter().flat_map(|&(at, data, text, check, root)| check(at, data, text, root)));
        }
    });
    Some(quote! {
        #![allow(unused_imports, reason = "which of them the examples need depends on the description")]
        use super::types;

        #value_fn
        #param_fn
        #wire_fn
        #xml_fn

        #[test]
        fn documented_examples_decode() {
            let mut mismatches = vec![];
            #values
            #(#wires)*
            #xmls
            #rooted
            assert!(mismatches.is_empty(), "examples that do not fit their schema:\n{}", mismatches.join("\n"));
        }
    })
}

/// Whether `t` is or contains `Leaf::Binary`.
fn binary(t: &Ty) -> bool {
    matches!(t, Ty::Leaf(Leaf::Binary)) || t.children().iter().any(binary)
}
