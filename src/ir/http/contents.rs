//! The media types of a body: their types, encodings and multipart parts.

use std::collections::{BTreeMap, BTreeSet};

use honig::__private::media_essence;
use serde_json::Value;

use super::encoding::{positional_encoding, property_encoding};
use super::examples::{examples_of, serialized_of};
use super::params::form_styles;
use super::{Content, ItemLimits};
use crate::ir::media::{MediaKind, limits_text, sequence_kind, unchecked_keywords, xml_root, xml_ty};
use crate::ir::names::{Name, unique_sorted};
use crate::ir::refs::resolve_value;
use crate::ir::types::{Builder, Leaf, Ty};
use crate::json;
use crate::json::{Fields, Keyword, Member, Pointer, escape_token, join};

/// Returns the media type of each part of a content of `kind`: by position for `multipart/mixed`, by property
/// otherwise.
fn part_types(
    b: &Builder<'_>,
    kind: MediaKind,
    media_obj: &Value,
    schema: Option<&Value>,
    mptr: &Pointer,
    open_prefix: Option<usize>,
) -> Vec<(String, String)> {
    if kind == MediaKind::MultipartMixed {
        positional_encoding(media_obj, open_prefix)
    } else if kind == MediaKind::Multipart {
        schema_part_types(b, media_obj, schema, mptr)
    } else {
        property_encoding(media_obj)
    }
}

/// Returns [`property_encoding`] of a `multipart/form-data` media type, with the type that a property's schema gives
/// where `encoding` gives none: its `contentMediaType` (3.2 section 4.14.4.1).
fn schema_part_types(
    b: &Builder<'_>,
    media_obj: &Value,
    schema: Option<&Value>,
    mptr: &Pointer,
) -> Vec<(String, String)> {
    let mut out = property_encoding(media_obj);
    let props =
        schema.and_then(|sc| resolve_value(b, sc, mptr)).and_then(|(sc, _)| sc.keyword(Keyword::Properties).cloned());
    for (prop, ps) in props.as_ref().and_then(Value::as_object).into_iter().flatten() {
        let Some((ps, _)) = resolve_value(b, ps, mptr) else { continue };
        if let Some(media) = ps.keyword(Keyword::ContentMediaType).and_then(Value::as_str)
            && !out.iter().any(|(p, _)| p == prop)
        {
            out.push((prop.clone(), media.to_owned()));
        }
    }
    out
}

/// Returns the variant name of each media type of `content`. They are numbered in the sorted order of the media types: a
/// reorder of `content` changes no name.
fn media_variants(content: &serde_json::Map<String, Value>) -> BTreeMap<&str, Name> {
    let names = unique_sorted(
        content.keys().map(|m| (Name::new(&media_variant(m)), m.as_str())).collect(),
        &mut BTreeSet::new(),
    );
    content.keys().map(String::as_str).zip(names).collect()
}

/// Returns the Media Type Object of `media` in the `content` at `ptr`, with its pointer, through its `$ref`. A key that is
/// no `type/subtype` (RFC 9110 section 8.3.1) is no media type: `None`, with a warning.
fn media_object(b: &mut Builder<'_>, media: &str, object: &Value, ptr: &Pointer) -> Option<(Value, Pointer)> {
    let at = join(&join(ptr, Member::Content.as_str()), media);
    if media.split_once('/').is_none_or(|(kind, subtype)| kind.is_empty() || subtype.is_empty()) {
        b.diags.warning(at, "left out: its key is not a media type. Write one, such as `application/json`");
        return None;
    }
    resolve_value(b, object, &at)
}

pub(super) fn contents(b: &mut Builder<'_>, holder: &Value, ptr: &Pointer, hint: &Name) -> Vec<Content> {
    let Some(Value::Object(content)) = holder.keyword(Member::Content) else { return vec![] };
    let mut out = vec![];
    let variants = media_variants(content);
    for (media, media_obj) in content {
        let Some((media_obj, mptr)) = media_object(b, media, media_obj, ptr) else { continue };
        let item_schema = media_obj.keyword(Member::ItemSchema);
        let schema = media_obj.keyword(Member::Schema);
        let mut kind = sequence_kind(b, MediaKind::of(media), item_schema.is_some(), &mptr, media);
        unchecked_keywords(b, kind, schema, &join(&mptr, Member::Schema.as_str()), media);
        let schema_ty = |b: &mut Builder<'_>| {
            schema.map_or(Ty::Leaf(Leaf::Any), |s| b.ty(s, &join(&mptr, Member::Schema.as_str()), hint))
        };
        let item_hint = hint.and(&Name::new("Item"));
        let mut open_prefix = None;
        let ty = match kind {
            MediaKind::Text if limits_text(schema) => schema_ty(b),
            MediaKind::Text => Ty::Leaf(Leaf::String),
            MediaKind::Bytes => Ty::Leaf(Leaf::Bytes),
            MediaKind::JsonLines | MediaKind::JsonSeq | MediaKind::Sse => {
                let item_ty = match (item_schema, schema.and_then(|s| s.keyword(Keyword::Items))) {
                    (Some(item), _) => b.ty(item, &join(&mptr, Member::ItemSchema.as_str()), &item_hint),
                    (None, Some(items)) => {
                        b.ty(items, &join(&join(&mptr, Member::Schema.as_str()), Keyword::Items.as_str()), &item_hint)
                    }
                    // Before 3.2 (no `itemSchema`) the item type is in `schema`. A non-array schema describes one item.
                    (None, None) => match schema.map(|s| b.ty(s, &join(&mptr, Member::Schema.as_str()), &item_hint)) {
                        Some(Ty::Vec(item)) => *item,
                        Some(item) => item,
                        None => Ty::Leaf(Leaf::Any),
                    },
                };
                Ty::Vec(Box::new(if kind == MediaKind::Sse { fields_if_any(item_ty) } else { item_ty }))
            }
            MediaKind::Json | MediaKind::Linkset => schema_ty(b),
            MediaKind::Multipart => match schema.and_then(|s| binary_parts(s, &media_obj)) {
                Some(s) => fields_if_any(b.ty(&s, &join(&mptr, Member::Schema.as_str()), hint)),
                None => fields_if_any(schema_ty(b)),
            },
            MediaKind::Form => fields_if_any(schema_ty(b)),
            MediaKind::MultipartMixed => {
                let (ty, prefix) = mixed_ty(b, &media_obj, &mptr, hint);
                open_prefix = prefix;
                ty.unwrap_or_else(|| {
                    kind = MediaKind::Bytes;
                    Ty::Leaf(Leaf::Bytes)
                })
            }
            MediaKind::Xml => {
                let ty = schema_ty(b);
                xml_ty(b, ty, &mptr, media).unwrap_or_else(|| {
                    kind = MediaKind::Text;
                    Ty::Leaf(Leaf::String)
                })
            }
        };
        let variant = variants.get(media.as_str()).cloned().unwrap_or_else(|| Name::new(&media_variant(media)));
        let encoding = part_types(b, kind, &media_obj, schema, &mptr, open_prefix);
        let examples = examples_of(b, &media_obj, &mptr, kind == MediaKind::Json);
        let form_styles = if kind == MediaKind::Form { form_styles(b, &media_obj, schema, &mptr) } else { vec![] };
        out.push(Content {
            doc: json::string(&media_obj, Member::Description),
            media: media.clone(),
            kind,
            xml: if kind == MediaKind::Xml { xml_root(b, &ty, schema, &mptr, hint) } else { None },
            ty,
            variant,
            encoding,
            response: false,
            positional_prefix: open_prefix,
            examples,
            form_styles,
            serialized: if kind == MediaKind::Xml { serialized_of(b, &media_obj, &mptr) } else { vec![] },
            transfer: if kind == MediaKind::Multipart { base64_parts(b, &media_obj, &mptr) } else { vec![] },
            item_limits: item_limits(b, kind, schema, &join(&mptr, Member::Schema.as_str())),
        });
    }
    out
}

/// Returns `minItems`, `maxItems` and `uniqueItems` of the `schema` of a sequence. None for any other kind of body.
fn item_limits(b: &Builder<'_>, kind: MediaKind, schema: Option<&Value>, at: &Pointer) -> ItemLimits {
    let Some(c) = schema.filter(|_| kind.is_sequence()).map(|s| b.constraints(s, at)) else {
        return ItemLimits::default();
    };
    ItemLimits { min: c.min_items, max: c.max_items, unique: c.unique_items }
}

/// Returns the properties of a multipart object whose schema says `contentEncoding: base64`.
fn base64_parts(b: &Builder<'_>, media_obj: &Value, mptr: &Pointer) -> Vec<String> {
    let Some((schema, _)) =
        media_obj.keyword(Member::Schema).and_then(|s| resolve_value(b, s, &join(mptr, Member::Schema.as_str())))
    else {
        return vec![];
    };
    schema
        .keyword(Keyword::Properties)
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(_, p)| {
            let p = resolve_value(b, p, &Pointer::root()).map_or_else(|| (*p).clone(), |(v, _)| v);
            p.keyword(Keyword::ContentEncoding).and_then(Value::as_str) == Some("base64")
        })
        .map(|(k, _)| k.clone())
        .collect()
}

/// Returns whether every media type of an `encoding.contentType` list is binary (not JSON, text or XML).
fn all_binary(ct: &str) -> bool {
    ct.split(',').all(|m| crate::ir::types::binary_media(m.trim()))
}

/// Returns an empty schema (`{}`, `true` or annotations only). It allows any instance.
fn is_empty_schema(s: &Value) -> bool {
    *s == Value::Bool(true) || crate::ir::types::is_annotation_only(s)
}

/// Returns the parts of a multipart object with an empty schema. 3.2 sends them as `application/octet-stream`
/// (Encoding Object `contentType` defaults and "Multipart Form with Multiple Files": `items: {}`).
/// They are rewritten as binary strings so that they type as bytes. A part whose `encoding.contentType` is
/// JSON or text keeps its empty schema. Only an inline object is rewritten. A `$ref`'d one may be JSON elsewhere.
fn binary_parts(schema: &Value, media_obj: &Value) -> Option<Value> {
    let props = schema.keyword(Keyword::Properties)?.as_object()?;
    let binary = |prop: &str| {
        let ct = media_obj.pointer(&format!("/encoding/{}/contentType", escape_token(prop))).and_then(Value::as_str);
        ct.is_none_or(all_binary)
    };
    let bytes = || serde_json::json!({Keyword::Type.as_str(): "string", Keyword::ContentMediaType.as_str(): "application/octet-stream"});
    let mut out = schema.clone();
    let mut changed = false;
    for (name, p) in props {
        if !binary(name) {
            continue;
        }
        let at = format!("/properties/{}", escape_token(name));
        if is_empty_schema(p) {
            *out.pointer_mut(&at)? = bytes();
            changed = true;
        } else if p.keyword(Keyword::Type).and_then(Value::as_str) == Some("array")
            && p.keyword(Keyword::Items).is_some_and(is_empty_schema)
        {
            *out.pointer_mut(&format!("{at}/items"))? = bytes();
            changed = true;
        }
    }
    changed.then_some(out)
}

/// Returns the type of form fields, multipart parts and SSE events, which are always named values on the wire. Without
/// a schema (`{}` or none) they are a map: a bare JSON value cannot round-trip through them.
fn fields_if_any(ty: Ty) -> Ty {
    if ty == Ty::Leaf(Leaf::Any) { Ty::Map(Box::new(Ty::Leaf(Leaf::Any))) } else { ty }
}

/// Returns the type of a positional multipart body. It is `Vec<Item>` for `itemSchema` or
/// `items` and a tuple for closed `prefixItems`. It is `(P0, .., Vec<Item>)` for
/// `prefixItems` followed by `items` (with the prefix length). `None` means not an array.
fn mixed_ty(b: &mut Builder<'_>, media_obj: &Value, mptr: &Pointer, hint: &Name) -> (Option<Ty>, Option<usize>) {
    let (item_schema, schema) = (media_obj.keyword(Member::ItemSchema), media_obj.keyword(Member::Schema));
    // A part with an empty schema is `application/octet-stream` (Encoding Object defaults) unless its encoding
    // says JSON or text. So it is bytes, as the streaming and byte-range examples of 3.2 send images and video.
    let part = |b: &mut Builder<'_>, s: &Value, at: &Pointer, name: &Name, enc: Option<&Value>| {
        let ct = enc.and_then(|e| e.keyword(Member::ContentType)).and_then(Value::as_str);
        let binary = ct.is_none_or(all_binary);
        if binary && is_empty_schema(s) { Ty::Leaf(Leaf::Binary) } else { b.ty(s, at, name) }
    };
    if let Some(item) = item_schema {
        let ty = part(
            b,
            item,
            &join(mptr, Member::ItemSchema.as_str()),
            &hint.and(&Name::new("Item")),
            media_obj.keyword(Member::ItemEncoding),
        );
        return (Some(Ty::Vec(Box::new(ty))), None);
    }
    let Some(s) = schema else { return (None, None) };
    let Some((sv, sptr)) = resolve_value(b, s, &join(mptr, Member::Schema.as_str())) else { return (None, None) };
    if let (Some(Value::Array(prefix)), Some(items)) = (sv.keyword(Keyword::PrefixItems), sv.keyword(Keyword::Items))
        && *items != Value::Bool(false)
    {
        let encodings = media_obj.keyword(Member::PrefixEncoding).and_then(Value::as_array);
        let mut tys: Vec<Ty> = prefix
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let at = join(&join(&sptr, Keyword::PrefixItems.as_str()), &i.to_string());
                part(b, p, &at, &hint.and(&Name::new(&format!("Part{i}"))), encodings.and_then(|e| e.get(i)))
            })
            .collect();
        let item = part(
            b,
            items,
            &join(&sptr, Keyword::Items.as_str()),
            &hint.and(&Name::new("Item")),
            media_obj.keyword(Member::ItemEncoding),
        );
        tys.push(Ty::Vec(Box::new(item)));
        return (Some(Ty::Tuple(tys)), Some(prefix.len()));
    }
    let ty = b.ty(s, &join(mptr, Member::Schema.as_str()), hint);
    (matches!(ty, Ty::Vec(_) | Ty::Tuple(_)).then_some(ty), None)
}

fn media_variant(media: &str) -> String {
    let m = media_essence(media);
    match m {
        "*/*" => "Any".into(),
        _ => m.rsplit('/').next().unwrap_or(m).replace(['+', '.', '-', '*'], " "),
    }
}
