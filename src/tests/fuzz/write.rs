//! Writes a drawn API out as the description of one version: Swagger 2.0 or OpenAPI 3.0, 3.1 or 3.2.

use serde_json::{Map, Value, json};

use super::model::{Api, Body, Loc, Media, Op, Param, Prop, Resp, S, Scheme};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum V {
    V20,
    V30,
    V31,
    V32,
}

impl V {
    fn schemas_ptr(self) -> &'static str {
        if self == Self::V20 { "#/definitions/" } else { "#/components/schemas/" }
    }
}

/// Returns `values` without one equal to an earlier one: a `oneOf` whose every branch has a duplicate accepts no value.
fn distinct(values: impl Iterator<Item = Value>) -> Vec<Value> {
    values.fold(vec![], |mut kept, x| {
        if !kept.contains(&x) {
            kept.push(x);
        }
        kept
    })
}

fn schema(api: &Api, s: &S, v: V) -> Value {
    match s {
        S::Str { values, format } => {
            let mut o = json!({"type": "string"});
            if let Some(vs) = values {
                o["enum"] = json!(vs);
            }
            if let Some(f) = format {
                o["format"] = json!(f);
            }
            o
        }
        S::Int { format, min, exclusive } => {
            let mut o = json!({"type": "integer"});
            if let Some(f) = format {
                o["format"] = json!(f);
            }
            if let Some(m) = min {
                // 2.0 / 3.0: boolean exclusiveMinimum; 3.1+: numeric.
                match (exclusive, v) {
                    (true, V::V20 | V::V30) => {
                        o["minimum"] = json!(m);
                        o["exclusiveMinimum"] = json!(true);
                    }
                    (true, V::V31 | V::V32) => o["exclusiveMinimum"] = json!(m),
                    (false, _) => o["minimum"] = json!(m),
                }
            }
            o
        }
        S::Num => json!({"type": "number"}),
        S::Bool => json!({"type": "boolean"}),
        S::Arr(i) => json!({"type": "array", "items": schema(api, i, v)}),
        S::Map(i) => json!({"type": "object", "additionalProperties": schema(api, i, v)}),
        S::Obj(props) => object(api, props, v),
        S::Ref(i) => json!({"$ref": format!("{}{}", v.schemas_ptr(), api.schemas[*i].name)}),
        S::Extends(base, props) => {
            json!({"allOf": [{"$ref": format!("{}{}", v.schemas_ptr(), api.schemas[*base].name)}, object(api, props, v)]})
        }
        S::AnyOf(branches) => json!({"anyOf": branches.iter().map(|b| schema(api, b, v)).collect::<Vec<_>>()}),
        S::Union(branches) => json!({"oneOf": distinct(branches.iter().map(|b| schema(api, b, v)))}),
        S::Shared(first, second) => json!({"allOf": [object(api, first, v), object(api, second, v)]}),
        S::Unevaluated(branches) => json!({
            "anyOf": branches.iter().map(|b| schema(api, b, v)).collect::<Vec<_>>(),
            "unevaluatedProperties": false,
        }),
        S::Const(c) => json!({"const": c}),
        S::Bounded { items, min, max, unique } => {
            let mut o = json!({"type": "array", "items": schema(api, items, v)});
            if let Some(m) = min {
                o["minItems"] = json!(m);
            }
            if let Some(m) = max {
                o["maxItems"] = json!(m);
            }
            if *unique {
                o["uniqueItems"] = json!(true);
            }
            o
        }
        S::Decimal(format) => json!({"type": "number", "format": format}),
        S::OneOf { variants, default } => {
            let refs: Vec<Value> = variants
                .iter()
                .map(|i| json!({"$ref": format!("{}{}", v.schemas_ptr(), api.schemas[*i].name)}))
                .collect();
            let mapping: Map<String, Value> = variants
                .iter()
                .map(|i| {
                    let n = &api.schemas[*i];
                    (n.tag.clone().unwrap_or_default(), json!(format!("{}{}", v.schemas_ptr(), n.name)))
                })
                .collect();
            let mut d = json!({"propertyName": "kind", "mapping": mapping});
            if *default {
                d["defaultMapping"] = json!(format!("{}{}", v.schemas_ptr(), api.schemas[variants[0]].name));
            }
            json!({"oneOf": refs, "discriminator": d})
        }
    }
}

fn object(api: &Api, props: &[Prop], v: V) -> Value {
    let mut properties = Map::new();
    let mut required = vec![];
    for p in props {
        let mut s = schema(api, &p.s, v);
        if p.nullable {
            s = nullable(s, v);
        }
        properties.insert(p.name.clone(), s);
        if p.required {
            required.push(json!(p.name));
        }
    }
    let mut o = json!({"type": "object", "properties": properties});
    if !required.is_empty() {
        o["required"] = Value::Array(required);
    }
    o
}

/// Makes a schema nullable in the version's own idiom.
fn nullable(mut s: Value, v: V) -> Value {
    let is_ref = s.get("$ref").is_some();
    match v {
        V::V20 => {
            s["x-nullable"] = json!(true);
            s
        }
        V::V30 if is_ref => json!({"allOf": [s], "nullable": true}),
        V::V30 => {
            s["nullable"] = json!(true);
            if let Some(Value::Array(e)) = s.get_mut("enum") {
                e.push(Value::Null);
            }
            s
        }
        V::V31 | V::V32 if is_ref || s.get("type").is_none() => json!({"anyOf": [s, {"type": "null"}]}),
        V::V31 | V::V32 => {
            let t = s["type"].clone();
            s["type"] = json!([t, "null"]);
            if let Some(Value::Array(e)) = s.get_mut("enum") {
                e.push(Value::Null);
            }
            s
        }
    }
}

fn media_type(m: Media) -> &'static str {
    match m {
        Media::Json => "application/json",
        Media::Form => "application/x-www-form-urlencoded",
        Media::Multipart => "multipart/form-data",
        Media::Text => "text/plain",
        Media::Sse => "text/event-stream",
        Media::JsonLines => "application/jsonl",
    }
}

fn scheme_name(s: Scheme) -> &'static str {
    match s {
        Scheme::ApiKeyHeader => "keyHeader",
        Scheme::ApiKeyQuery => "keyQuery",
        Scheme::Basic => "basic",
        Scheme::OAuth => "oauth",
        Scheme::Bearer => "bearer",
    }
}

pub(super) fn write(api: &Api, v: V) -> Value {
    let mut doc = Map::new();
    match v {
        V::V20 => {
            doc.insert("swagger".into(), json!("2.0"));
            doc.insert("host".into(), json!("api.example.com"));
            doc.insert("basePath".into(), json!("/v1"));
            doc.insert("schemes".into(), json!(["https"]));
        }
        V::V30 | V::V31 | V::V32 => {
            let version = match v {
                V::V30 => "3.0.4",
                V::V31 => "3.1.2",
                V::V20 | V::V32 => "3.2.0",
            };
            doc.insert("openapi".into(), json!(version));
            doc.insert("servers".into(), json!([{"url": "https://api.example.com/v1"}]));
        }
    }
    doc.insert("info".into(), json!({"title": "Fuzz", "version": "1"}));
    let defs: Map<String, Value> = api
        .schemas
        .iter()
        .map(|n| {
            let mut s = schema(api, &n.s, v);
            if let Some(tag) = &n.tag {
                s["properties"]["kind"]["enum"] = json!([tag]);
            }
            (n.name.clone(), s)
        })
        .collect();
    let schemes: Map<String, Value> =
        api.schemes.iter().map(|s| (scheme_name(*s).to_owned(), security_scheme(*s, v))).collect();
    let mut paths = Map::new();
    for op in &api.ops {
        let item = paths.entry(op.path.clone()).or_insert_with(|| json!({}));
        let (key, value) = operation(api, op, v);
        if key == "additionalOperations" {
            item["additionalOperations"][op.method.as_str()] = value;
        } else {
            item[key.as_str()] = value;
        }
    }
    doc.insert("paths".into(), Value::Object(paths));
    if v == V::V20 {
        doc.insert("definitions".into(), Value::Object(defs));
        if !schemes.is_empty() {
            doc.insert("securityDefinitions".into(), Value::Object(schemes));
        }
    } else {
        let mut comps = json!({"schemas": defs});
        if !schemes.is_empty() {
            comps["securitySchemes"] = Value::Object(schemes);
        }
        doc.insert("components".into(), comps);
    }
    Value::Object(doc)
}

fn security_scheme(s: Scheme, v: V) -> Value {
    match (s, v) {
        (Scheme::ApiKeyHeader, _) => json!({"type": "apiKey", "in": "header", "name": "X-Key"}),
        (Scheme::ApiKeyQuery, _) => json!({"type": "apiKey", "in": "query", "name": "key"}),
        (Scheme::Basic, V::V20) => json!({"type": "basic"}),
        (Scheme::Basic, _) => json!({"type": "http", "scheme": "basic"}),
        (Scheme::Bearer, _) => json!({"type": "http", "scheme": "bearer"}),
        (Scheme::OAuth, V::V20) => {
            json!({"type": "oauth2", "flow": "accessCode", "authorizationUrl": "https://a.example.com", "tokenUrl": "https://t.example.com", "scopes": {"read": "r"}})
        }
        (Scheme::OAuth, _) => {
            json!({"type": "oauth2", "flows": {"authorizationCode": {"authorizationUrl": "https://a.example.com", "tokenUrl": "https://t.example.com", "scopes": {"read": "r"}}}})
        }
    }
}

fn operation(api: &Api, op: &Op, v: V) -> (String, Value) {
    let mut o = json!({"operationId": op.id});
    let mut params: Vec<Value> = op.params.iter().map(|p| param(api, p, v)).collect();
    if let Some(qs) = &op.querystring {
        params.push(json!({"name": "qs", "in": "querystring", "content": {"application/x-www-form-urlencoded": {"schema": schema(api, qs, v)}}}));
    }
    if let Some(b) = &op.body {
        write_body(api, b, v, &mut o, &mut params);
    }
    if !params.is_empty() {
        o["parameters"] = Value::Array(params);
    }
    o["responses"] = Value::Object(write_responses(api, &op.responses, v, &mut o));
    if !op.security.is_empty() {
        let reqs: Vec<Value> = op
            .security
            .iter()
            .map(|alt| {
                let m: Map<String, Value> = alt
                    .iter()
                    .map(|i| {
                        let s = api.schemes[*i];
                        let scopes = if s == Scheme::OAuth { json!(["read"]) } else { json!([]) };
                        (scheme_name(s).to_owned(), scopes)
                    })
                    .collect();
                Value::Object(m)
            })
            .collect();
        o["security"] = Value::Array(reqs);
    }
    let key = match op.method.as_str() {
        "PURGE" => "additionalOperations".to_owned(),
        m => m.to_owned(),
    };
    (key, o)
}

fn write_body(api: &Api, b: &Body, v: V, o: &mut Value, params: &mut Vec<Value>) {
    if v == V::V20 {
        match b.media {
            Media::Json => {
                params.push(
                    json!({"name": "body", "in": "body", "required": b.required, "schema": schema(api, &b.s, v)}),
                );
                o["consumes"] = json!(["application/json"]);
            }
            Media::Form | Media::Multipart | Media::Text | Media::Sse | Media::JsonLines => {
                if let S::Obj(props) = &b.s {
                    for p in props {
                        let mut fp = prim_param(api, &p.s, v);
                        fp["name"] = json!(p.name);
                        fp["in"] = json!("formData");
                        // 2.0 has no body-level `required`: a body is required when a field is.
                        fp["required"] = json!(p.required && b.required);
                        params.push(fp);
                    }
                }
                o["consumes"] = json!([media_type(b.media)]);
            }
        }
    } else if let (Media::Form | Media::Multipart, S::Obj(props)) = (b.media, &b.s) {
        // Mirror 2.0, where each form field says if it is required. A field
        // counts as required only when the body is. The body is
        // required when one of its fields is.
        let fields: Vec<Prop> =
            props.iter().map(|p| Prop { required: p.required && b.required, ..p.clone() }).collect();
        let any_required = fields.iter().any(|p| p.required);
        o["requestBody"] =
            json!({"required": any_required, "content": {media_type(b.media): {"schema": object(api, &fields, v)}}});
    } else {
        o["requestBody"] =
            json!({"required": b.required, "content": {media_type(b.media): {"schema": schema(api, &b.s, v)}}});
    }
}

fn write_responses(api: &Api, responses: &[Resp], v: V, o: &mut Value) -> Map<String, Value> {
    let mut out = Map::new();
    for r in responses {
        let mut resp = json!({"description": "d"});
        if let Some((m, s)) = &r.body {
            if v == V::V20 {
                resp["schema"] = schema(api, s, v);
                o["produces"] = json!(["application/json"]);
            } else if matches!(m, Media::Sse | Media::JsonLines) {
                resp["content"] = json!({media_type(*m): {"itemSchema": schema(api, s, v)}});
            } else {
                resp["content"] = json!({media_type(*m): {"schema": schema(api, s, v)}});
            }
        }
        if !r.headers.is_empty() {
            let hs: Map<String, Value> = r
                .headers
                .iter()
                .map(|(n, s)| {
                    let h = if v == V::V20 { prim_param(api, s, v) } else { json!({"schema": schema(api, s, v)}) };
                    (n.clone(), h)
                })
                .collect();
            resp["headers"] = Value::Object(hs);
        }
        out.insert(r.code.clone(), resp);
    }
    out
}

/// A 2.0 non-body parameter (or header) carries its type inline.
fn prim_param(api: &Api, s: &S, v: V) -> Value {
    let mut p = schema(api, s, v);
    if let S::Arr(_) = s {
        p["collectionFormat"] = json!("csv");
    }
    p
}

fn param(api: &Api, p: &Param, v: V) -> Value {
    let loc = match p.loc {
        Loc::Path => "path",
        Loc::Query => "query",
        Loc::Header => "header",
        Loc::Cookie => "cookie",
    };
    let mut o = json!({"name": p.name, "in": loc});
    if p.required || p.loc == Loc::Path {
        o["required"] = json!(true);
    }
    if v == V::V20 {
        let inline = prim_param(api, &p.s, v);
        for (k, val) in inline.as_object().into_iter().flatten() {
            o[k.as_str()] = val.clone();
        }
        if let Some((style, explode)) = p.style {
            o["collectionFormat"] = json!(match (style, explode) {
                ("form", true) => "multi",
                ("pipeDelimited", _) => "pipes",
                ("spaceDelimited", _) => "ssv",
                _ => "csv",
            });
        }
    } else {
        o["schema"] = schema(api, &p.s, v);
        if let Some((style, explode)) = p.style {
            o["style"] = json!(style);
            o["explode"] = json!(explode);
        } else if p.loc == Loc::Query && matches!(p.s, S::Arr(_)) {
            o["style"] = json!("form");
            o["explode"] = json!(false);
        }
    }
    o
}
