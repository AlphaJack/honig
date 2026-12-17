//! The parameters of an operation: path-level and operation-level ones merged, with their styles.

use std::collections::BTreeSet;

use serde_json::Value;

use super::examples::{examples_of, serialized_of};
use super::{Location, Param, Site, Style};
use crate::ir::media::MediaKind;
use crate::ir::names::{Name, reserved, unique_sorted};
use crate::ir::refs::resolve_value;
use crate::ir::types::{Builder, Ty};
use crate::json;
use crate::json::{Fields, Keyword, Member, Pointer, escape_token, join};

/// Returns the type, `content` media type and constraints of a parameter. They come from
/// the schema that describes the value. That is `schema` or the schema of the one media type
/// under `content`. Its `$ref` (3.2 `components.mediaTypes`) is followed.
fn param_value(
    b: &mut Builder<'_>,
    p: &Value,
    pptr: &Pointer,
    hint: &Name,
) -> (Ty, Option<MediaKind>, crate::ir::types::Constraints) {
    let media =
        p.keyword(Member::Content).and_then(Value::as_object).and_then(|c| c.iter().next()).and_then(|(media, m)| {
            let (m, mptr) = resolve_value(b, m, &join(&join(pptr, Member::Content.as_str()), media))?;
            Some((media.clone(), m, mptr))
        });
    let content_schema =
        media.as_ref().and_then(|(_, m, mptr)| Some((m.keyword(Member::Schema)?, join(mptr, Member::Schema.as_str()))));
    let constraints = (p.keyword(Member::Schema).map(|s| (s, join(pptr, Member::Schema.as_str()))).or(content_schema))
        .map(|(s, at)| b.constraints(s, &at))
        .unwrap_or_default();
    match &media {
        Some((media, m, mptr)) => {
            let s = json::schema(m);
            (b.ty(&s, &join(mptr, Member::Schema.as_str()), hint), Some(MediaKind::of(media)), constraints)
        }
        None => {
            let s = json::schema(p);
            (b.ty(&s, &join(pptr, Member::Schema.as_str()), hint), None, constraints)
        }
    }
}

/// Returns parameters: operation-level ones override path-level ones (name + in).
/// Is the header parameter one that OAS says "SHALL be ignored"? Honig manages `Content-Type`, `Accept` and
/// `Authorization`; for a required `Authorization` the warning points at security schemes.
fn ignored_header(b: &mut Builder<'_>, wire: &str, param: &Value, ptr: &Pointer) -> bool {
    if !["content-type", "accept", "authorization"].contains(&wire.to_ascii_lowercase().as_str()) {
        return false;
    }
    if wire.eq_ignore_ascii_case("authorization") && json::flag(param, Member::Required) {
        b.diags.warning(
            ptr,
            format!("a required `{wire}` header parameter is ignored. Describe authentication with a security scheme"),
        );
    } else {
        b.diags.warning(
            ptr,
            format!(
                "a `{wire}` header parameter is ignored (OAS 3.2 section 4.12.2): Honig sets the header itself. \
                 Remove the parameter"
            ),
        );
    }
    true
}

/// Do `first` and `second` describe one parameter: the same `in` and `name` (OAS 3.2 section 4.12)?
fn same_param(first: &Value, second: &Value) -> bool {
    fn name(param: &Value) -> Option<&str> {
        param.keyword(Member::Name).and_then(Value::as_str)
    }
    let location = second.keyword(Member::In).and_then(Value::as_str).and_then(Location::of);
    first.keyword(Member::In) == second.keyword(Member::In)
        && match (name(first), name(second), location) {
            (Some(first_name), Some(second_name), Some(location)) => location.same_name(first_name, second_name),
            _ => first.keyword(Member::Name) == second.keyword(Member::Name),
        }
}

pub(super) fn params(b: &mut Builder<'_>, site: &Site<'_>, prefix: &Name) -> Vec<Param> {
    let mut raw: Vec<(Value, Pointer)> = vec![];
    let lists = [
        (site.op.keyword(Member::Parameters), join(site.op_ptr, Member::Parameters.as_str())),
        (site.shared, join(site.item_ptr, Member::Parameters.as_str())),
    ];
    for (list, base) in lists {
        let Some(Value::Array(ps)) = list else { continue };
        for (i, p) in ps.iter().enumerate() {
            let Some((p, pptr)) = resolve_value(b, p, &join(&base, &i.to_string())) else { continue };
            if !raw.iter().any(|(q, _)| same_param(q, &p)) {
                raw.push((p, pptr));
            }
        }
    }
    let mut taken = reserved(&["body"]);
    let mut out = vec![];
    for (p, pptr) in raw {
        let wire = p.keyword(Member::Name).and_then(Value::as_str).unwrap_or("param").to_owned();
        let location = p.keyword(Member::In).and_then(Value::as_str).and_then(Location::of).unwrap_or(Location::Query);
        if location == Location::Header && ignored_header(b, &wire, &p, &pptr) {
            continue;
        }
        // A parameter of `components/parameters` gets its type name as a component schema does: after its key and not
        // after the first operation that uses it.
        let hint = match pptr.component_key(Member::Parameters) {
            Some(key) => Name::new(&key),
            None => prefix.and(&Name::new(&wire)),
        };
        let (ty, content, constraints) = param_value(b, &p, &pptr, &hint);
        let style = match p.get("x-collection-format").and_then(Value::as_str) {
            Some("tsv") => Style::TabDelimited,
            Some("ssv") => Style::SpaceDelimited,
            Some("pipes") => Style::PipeDelimited,
            _ => style_of(p.keyword(Member::Style).and_then(Value::as_str), location),
        };
        let explode =
            p.keyword(Member::Explode).and_then(Value::as_bool).unwrap_or(matches!(style, Style::Form | Style::Cookie));
        let required = location == Location::Path || json::flag(&p, Member::Required);
        let default = p
            .keyword(Member::Schema)
            .and_then(crate::ir::types::literal_default)
            .filter(|_| !required && b.literal_type(&ty));
        out.push(Param {
            name: Name::new(&wire),
            wire,
            location,
            ty: if required || default.is_some() { ty } else { ty.option() },
            style,
            explode,
            allow_reserved: p.keyword(Member::AllowReserved).and_then(Value::as_bool).unwrap_or(false),
            content,
            doc: json::string(&p, Member::Description),
            constraints,
            examples: param_examples(b, &p, &pptr),
            allow_empty: p.keyword(Member::AllowEmptyValue) == Some(&Value::Bool(true)),
            deprecated: p.keyword(Member::Deprecated) == Some(&Value::Bool(true)),
            default,
            part: None,
            serialized: serialized_of(b, &p, &pptr),
        });
    }
    let names = unique_sorted(
        out.iter().map(|x| (x.name.clone(), (x.wire.len(), x.wire.clone(), x.location))).collect(),
        &mut taken,
    );
    for (x, n) in out.iter_mut().zip(names) {
        x.name = n;
    }
    out
}

/// Returns `encoding.<property>.headers` of a `multipart/form-data` request body.
/// There is one parameter per header. The part of that property carries it.
pub(super) fn part_headers(b: &mut Builder<'_>, site: &Site<'_>, prefix: &Name, params: &[Param]) -> Vec<Param> {
    let mut out = vec![];
    let Some((rb, rbptr)) = site
        .op
        .keyword(Member::RequestBody)
        .and_then(|rb| resolve_value(b, rb, &join(site.op_ptr, Member::RequestBody.as_str())))
    else {
        return out;
    };
    let Some(Value::Object(content)) = rb.keyword(Member::Content) else { return out };
    let Some((media, m)) = content.iter().find(|(m, _)| MediaKind::of(m) == MediaKind::Multipart) else { return out };
    // With other media types the body may not be multipart: the headers may be absent.
    let only = content.len() == 1;
    let Some((m, mptr)) = resolve_value(b, m, &join(&join(&rbptr, Member::Content.as_str()), media)) else {
        return out;
    };
    let Some(Value::Object(encoding)) = m.keyword(Member::Encoding) else { return out };
    let mut taken: BTreeSet<String> = params.iter().map(|p| p.name.key()).chain([Name::new("body").key()]).collect();
    for (prop, e) in encoding {
        let Some(Value::Object(hs)) = e.keyword(Member::Headers) else { continue };
        let eptr = join(&join(&mptr, Member::Encoding.as_str()), prop);
        // `Content-Type` is `encoding.contentType`'s; `Content-Disposition` is Honig's.
        for (hname, h) in hs
            .iter()
            .filter(|(n, _)| !n.eq_ignore_ascii_case("content-type") && !n.eq_ignore_ascii_case("content-disposition"))
        {
            let Some((h, hptr)) = resolve_value(b, h, &join(&join(&eptr, Member::Headers.as_str()), hname)) else {
                continue;
            };
            let s = json::schema(&h);
            let ty =
                b.ty(&s, &join(&hptr, Member::Schema.as_str()), &prefix.and(&Name::new(prop)).and(&Name::new(hname)));
            let required = only && json::flag(&h, Member::Required);
            out.push(Param {
                name: Name::new(&format!("{prop}_{hname}")),
                wire: hname.clone(),
                location: Location::Part,
                ty: if required { ty } else { ty.option() },
                style: Style::Simple,
                explode: h.keyword(Member::Explode).and_then(Value::as_bool).unwrap_or(false),
                allow_reserved: false,
                content: None,
                doc: json::string(&h, Member::Description),
                constraints: h
                    .keyword(Member::Schema)
                    .map(|s| b.constraints(s, &join(&hptr, Member::Schema.as_str())))
                    .unwrap_or_default(),
                examples: examples_of(b, &h, &hptr, false),
                allow_empty: false,
                deprecated: h.keyword(Member::Deprecated) == Some(&Value::Bool(true)),
                default: None,
                part: Some(prop.clone()),
                serialized: serialized_of(b, &h, &hptr),
            });
        }
    }
    let names = unique_sorted(
        out.iter().map(|x| (x.name.clone(), (x.part.clone(), x.wire.len(), x.wire.clone()))).collect(),
        &mut taken,
    );
    for (x, n) in out.iter_mut().zip(names) {
        x.name = n;
    }
    out
}

/// Returns the documented examples of a parameter, with the `default` of its schema: the test of the examples checks
/// that too.
fn param_examples(b: &mut Builder<'_>, p: &Value, ptr: &Pointer) -> Vec<(Pointer, Value)> {
    let mut out = examples_of(b, p, ptr, false);
    if let Some(d) = p.keyword(Member::Schema).and_then(|s| s.keyword(Keyword::Default)) {
        out.push((join(&join(ptr, Member::Schema.as_str()), Keyword::Default.as_str()), d.clone()));
    }
    out
}

/// Returns form fields whose `encoding` sets `style`, `explode` or `allowReserved`
/// with the shape of their property schema.
pub(super) fn form_styles(
    b: &Builder<'_>,
    media_obj: &Value,
    schema: Option<&Value>,
    mptr: &Pointer,
) -> Vec<(String, Style, bool, bool, &'static str)> {
    media_obj
        .keyword(Member::Encoding)
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(_, e)| {
            e.keyword(Member::Style).is_some()
                || e.keyword(Member::Explode).is_some()
                || e.keyword(Member::AllowReserved).is_some()
        })
        .map(|(prop, e)| {
            let style = if e.get("x-collection-format").and_then(Value::as_str) == Some("tsv") {
                Style::TabDelimited
            } else {
                style_of(e.keyword(Member::Style).and_then(Value::as_str), Location::Query)
            };
            let explode = e.keyword(Member::Explode).and_then(Value::as_bool).unwrap_or(style == Style::Form);
            let ps = schema
                .and_then(|sc| resolve_value(b, sc, mptr))
                .and_then(|(sc, _)| sc.pointer(&format!("/properties/{}", escape_token(prop))).cloned())
                .and_then(|ps| resolve_value(b, &ps, mptr))
                .map(|(ps, _)| ps);
            let shape = match ps.as_ref().and_then(|ps| ps.keyword(Keyword::Type)).and_then(Value::as_str) {
                Some("array") => "Array",
                Some("object") => "Object",
                _ => "Primitive",
            };
            (
                prop.clone(),
                style,
                explode,
                e.keyword(Member::AllowReserved).and_then(Value::as_bool).unwrap_or(false),
                shape,
            )
        })
        .collect()
}

pub(super) fn style_of(style: Option<&str>, location: Location) -> Style {
    match style {
        Some("label") => Style::Label,
        Some("matrix") => Style::Matrix,
        Some("form") => Style::Form,
        Some("spaceDelimited") => Style::SpaceDelimited,
        Some("pipeDelimited") => Style::PipeDelimited,
        Some("deepObject") => Style::DeepObject,
        Some("cookie") => Style::Cookie,
        Some("simple") => Style::Simple,
        _ => match location {
            Location::Query | Location::QueryString | Location::Cookie => Style::Form,
            Location::Path | Location::Header | Location::Part => Style::Simple,
        },
    }
}
