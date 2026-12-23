//! Structure-aware traversal of an `OpenAPI` document stored as a `Value`. It covers 3.x and the 2.0 sections that
//! bundling sees.
//!
//! Upgrades need to visit "every schema" or "every parameter". Those live in a
//! dozen places. This walker knows them all. So each upgrade step only writes
//! the per-node transform.

use serde_json::{Map, Value};

use crate::json::{Category, Fields, Keyword, Member, Pointer, join};

/// A JSON object.
pub(crate) type Obj = Map<String, Value>;

/// Callbacks for node kinds. All default to no-ops. A callback runs before its
/// children are visited. So it may restructure them.
pub(crate) trait Visit {
    /// Called for every schema object and its subschemas.
    fn schema(&mut self, _schema: &mut Obj, _ptr: &Pointer) {}
    /// Called for every inline Parameter Object.
    fn parameter(&mut self, _param: &mut Obj, _ptr: &Pointer) {}
    /// Called for every inline Header Object.
    fn header(&mut self, _header: &mut Obj, _ptr: &Pointer) {}
    /// Called for every inline Media Type Object.
    fn media_type(&mut self, _media: &mut Obj, _ptr: &Pointer) {}
    /// Called for every inline Path Item Object (paths, webhooks, callbacks, `components.pathItems`).
    fn path_item(&mut self, _item: &mut Obj, _ptr: &Pointer) {}
    /// Called for every Encoding Object by name, by position and nested.
    fn encoding(&mut self, _encoding: &mut Obj, _ptr: &Pointer) {}
    /// Called for every inline Example Object (`examples` maps and `components.examples`).
    fn example(&mut self, _example: &mut Obj, _ptr: &Pointer) {}
    /// Called for every Server Object of the document, a path item or an operation.
    fn server(&mut self, _server: &mut Obj, _ptr: &Pointer) {}
    /// Called for every inline Response Object.
    fn response(&mut self, _response: &mut Obj, _ptr: &Pointer) {}
    /// Called for every inline Security Scheme Object.
    fn security_scheme(&mut self, _scheme: &mut Obj, _ptr: &Pointer) {}
}

use crate::spec::METHODS;

/// Visits every schema, parameter and media type of a 3.x document or of a 2.0 one before its upgrade.
pub(crate) fn walk(doc: &mut Value, v: &mut dyn Visit) {
    let Some(root) = doc.as_object_mut() else { return };
    servers(root, &Pointer::root(), v);
    if let Some(paths) = root.get_mut(Member::Paths.as_str()).and_then(Value::as_object_mut) {
        for (k, item) in paths.iter_mut() {
            if !k.starts_with("x-") {
                path_item(item, &join(&Pointer::from_escaped("/paths"), k), v);
            }
        }
    }
    if let Some(hooks) = root.get_mut(Member::Webhooks.as_str()).and_then(Value::as_object_mut) {
        for (k, item) in hooks.iter_mut() {
            path_item(item, &join(&Pointer::from_escaped("/webhooks"), k), v);
        }
    }
    if let Some(c) = root.get_mut(Member::Components.as_str()).and_then(Value::as_object_mut) {
        components(c, v);
    }
    // The sections of 2.0. Bundling sees them before the upgrade moves them under `components`.
    let root_ptr = Pointer::root();
    each_entry(root, Keyword::Definitions, &root_ptr, &mut |s, p| schema(s, p, v));
    each_entry(root, Member::Parameters, &root_ptr, &mut |s, p| parameter(s, p, v));
    each_entry(root, Member::Responses, &root_ptr, &mut |s, p| response(s, p, v));
}

fn each_entry(obj: &mut Obj, key: impl AsRef<str>, base: &Pointer, f: &mut dyn FnMut(&mut Value, &Pointer)) {
    let key = key.as_ref();
    if let Some(m) = obj.get_mut(key).and_then(Value::as_object_mut) {
        let base = join(base, key);
        for (k, val) in m.iter_mut() {
            if !k.starts_with("x-") {
                f(val, &join(&base, k));
            }
        }
    }
}

fn components(c: &mut Obj, v: &mut dyn Visit) {
    let base = &Pointer::from_escaped("/components");
    each_entry(c, Member::Schemas, base, &mut |s, p| schema(s, p, v));
    each_entry(c, Member::Parameters, base, &mut |s, p| parameter(s, p, v));
    each_entry(c, Member::Headers, base, &mut |s, p| header(s, p, v));
    each_entry(c, Member::RequestBodies, base, &mut |s, p| body_like(s, p, v));
    each_entry(c, Member::Responses, base, &mut |s, p| response(s, p, v));
    each_entry(c, Member::MediaTypes, base, &mut |s, p| media_type(s, p, v));
    each_entry(c, Member::Callbacks, base, &mut |s, p| callback(s, p, v));
    each_entry(c, Member::PathItems, base, &mut |s, p| path_item(s, p, v));
    each_entry(c, Member::Examples, base, &mut |e, p| example(e, p, v));
    each_entry(c, Member::SecuritySchemes, base, &mut |s, p| {
        if let Some(obj) = unless_reference(s) {
            v.security_scheme(obj, p);
        }
    });
}

fn path_item(item: &mut Value, ptr: &Pointer, v: &mut dyn Visit) {
    let Some(obj) = item.as_object_mut() else { return };
    if !obj.has(Member::Ref) {
        v.path_item(obj, ptr);
    }
    servers(obj, ptr, v);
    params_array(obj, ptr, v);
    for m in METHODS {
        if let Some(op) = obj.get_mut(*m) {
            operation(op, &join(ptr, m), v);
        }
    }
    each_entry(obj, Member::AdditionalOperations, ptr, &mut |op, p| operation(op, p, v));
}

fn params_array(obj: &mut Obj, ptr: &Pointer, v: &mut dyn Visit) {
    if let Some(ps) = obj.get_mut(Member::Parameters.as_str()).and_then(Value::as_array_mut) {
        let base = join(ptr, Member::Parameters.as_str());
        for (i, p) in ps.iter_mut().enumerate() {
            parameter(p, &join(&base, &i.to_string()), v);
        }
    }
}

fn operation(op: &mut Value, ptr: &Pointer, v: &mut dyn Visit) {
    let Some(obj) = op.as_object_mut() else { return };
    servers(obj, ptr, v);
    params_array(obj, ptr, v);
    if let Some(body) = obj.get_mut(Member::RequestBody.as_str()) {
        body_like(body, &join(ptr, Member::RequestBody.as_str()), v);
    }
    each_entry(obj, Member::Responses, ptr, &mut |r, p| response(r, p, v));
    each_entry(obj, Member::Callbacks, ptr, &mut |cb, p| callback(cb, p, v));
}

fn callback(cb: &mut Value, ptr: &Pointer, v: &mut dyn Visit) {
    let Some(obj) = cb.as_object_mut() else { return };
    for (k, item) in obj.iter_mut() {
        if !k.starts_with("x-") && k != Member::Ref.as_str() {
            path_item(item, &join(ptr, k), v);
        }
    }
}

fn parameter(p: &mut Value, ptr: &Pointer, v: &mut dyn Visit) {
    let Some(obj) = p.as_object_mut() else { return };
    if obj.has(Member::Ref) {
        return;
    }
    v.parameter(obj, ptr);
    header_like(obj, ptr, v);
}

fn header(h: &mut Value, ptr: &Pointer, v: &mut dyn Visit) {
    let Some(obj) = h.as_object_mut() else { return };
    if obj.has(Member::Ref) {
        return;
    }
    v.header(obj, ptr);
    header_like(obj, ptr, v);
}

fn header_like(obj: &mut Obj, ptr: &Pointer, v: &mut dyn Visit) {
    if let Some(s) = obj.get_mut(Member::Schema.as_str()) {
        schema(s, &join(ptr, Member::Schema.as_str()), v);
    }
    each_entry(obj, Member::Examples, ptr, &mut |e, p| example(e, p, v));
    each_entry(obj, Member::Content, ptr, &mut |m, p| media_type(m, p, v));
}

fn body_like(b: &mut Value, ptr: &Pointer, v: &mut dyn Visit) {
    if let Some(obj) = b.as_object_mut() {
        each_entry(obj, Member::Content, ptr, &mut |m, p| media_type(m, p, v));
    }
}

fn response(r: &mut Value, ptr: &Pointer, v: &mut dyn Visit) {
    let Some(obj) = r.as_object_mut() else { return };
    if !obj.has(Member::Ref) {
        v.response(obj, ptr);
    }
    // A 2.0 response contains its schema directly.
    if let Some(s) = obj.get_mut(Member::Schema.as_str()) {
        schema(s, &join(ptr, Member::Schema.as_str()), v);
    }
    each_entry(obj, Member::Headers, ptr, &mut |h, p| header(h, p, v));
    each_entry(obj, Member::Content, ptr, &mut |m, p| media_type(m, p, v));
}

fn media_type(m: &mut Value, ptr: &Pointer, v: &mut dyn Visit) {
    let Some(obj) = m.as_object_mut() else { return };
    if obj.has(Member::Ref) {
        return;
    }
    v.media_type(obj, ptr);
    for key in [Member::Schema.as_str(), Member::ItemSchema.as_str()] {
        if let Some(s) = obj.get_mut(key) {
            schema(s, &join(ptr, key), v);
        }
    }
    each_entry(obj, Member::Examples, ptr, &mut |e, p| example(e, p, v));
    positional_encodings(obj, ptr, v);
    each_entry(obj, Member::Encoding, ptr, &mut |e, p| encoding(e, p, v));
}

fn encoding(e: &mut Value, ptr: &Pointer, v: &mut dyn Visit) {
    let Some(obj) = e.as_object_mut() else { return };
    v.encoding(obj, ptr);
    each_entry(obj, Member::Headers, ptr, &mut |h, p| header(h, p, v));
    each_entry(obj, Member::Encoding, ptr, &mut |e, p| encoding(e, p, v));
    positional_encodings(obj, ptr, v);
}

/// Walks the `prefixEncoding` items and `itemEncoding` of a Media Type Object or a nested Encoding Object.
fn positional_encodings(obj: &mut Obj, ptr: &Pointer, v: &mut dyn Visit) {
    if let Some(arr) = obj.get_mut(Member::PrefixEncoding.as_str()).and_then(Value::as_array_mut) {
        let base = join(ptr, Member::PrefixEncoding.as_str());
        for (i, e) in arr.iter_mut().enumerate() {
            encoding(e, &join(&base, &i.to_string()), v);
        }
    }
    if let Some(e) = obj.get_mut(Member::ItemEncoding.as_str()) {
        encoding(e, &join(ptr, Member::ItemEncoding.as_str()), v);
    }
}

fn example(e: &mut Value, ptr: &Pointer, v: &mut dyn Visit) {
    if let Some(obj) = unless_reference(e) {
        v.example(obj, ptr);
    }
}

/// Returns the object of `v` unless it is a Reference Object.
fn unless_reference(v: &mut Value) -> Option<&mut Obj> {
    v.as_object_mut().filter(|o| !o.has(Member::Ref))
}

/// Walks the `servers` list of the document, a path item or an operation.
fn servers(obj: &mut Obj, ptr: &Pointer, v: &mut dyn Visit) {
    if let Some(arr) = obj.get_mut(Member::Servers.as_str()).and_then(Value::as_array_mut) {
        let base = join(ptr, Member::Servers.as_str());
        for (i, s) in arr.iter_mut().enumerate() {
            if let Some(s) = s.as_object_mut() {
                v.server(s, &join(&base, &i.to_string()));
            }
        }
    }
}

/// Visits a schema) and every subschema under it.
pub(crate) fn schema(s: &mut Value, ptr: &Pointer, v: &mut dyn Visit) {
    let Some(obj) = s.as_object_mut() else { return };
    v.schema(obj, ptr);
    for key in Keyword::all(Category::SchemaMap).map(Keyword::as_str) {
        each_entry_all(obj, key, ptr, &mut |s, p| schema(s, p, v));
    }
    for key in Keyword::all(Category::SchemaList).map(Keyword::as_str) {
        if let Some(arr) = obj.get_mut(key).and_then(Value::as_array_mut) {
            let base = join(ptr, key);
            for (i, s) in arr.iter_mut().enumerate() {
                schema(s, &join(&base, &i.to_string()), v);
            }
        }
    }
    for key in Keyword::all(Category::SchemaValue) {
        let key = key.as_str();
        match obj.get_mut(key) {
            // Draft-04 positional `items: [A, B]` still shows up in the wild.
            Some(Value::Array(arr)) if key == Keyword::Items.as_str() => {
                let base = join(ptr, key);
                for (i, s) in arr.iter_mut().enumerate() {
                    schema(s, &join(&base, &i.to_string()), v);
                }
            }
            Some(s) => schema(s, &join(ptr, key), v),
            None => {}
        }
    }
}

/// Walks each entry as `each_entry` does, but property names starting with `x-` are real schemas.
fn each_entry_all(obj: &mut Obj, key: &str, base: &Pointer, f: &mut dyn FnMut(&mut Value, &Pointer)) {
    if let Some(m) = obj.get_mut(key).and_then(Value::as_object_mut) {
        let base = join(base, key);
        for (k, val) in m.iter_mut() {
            f(val, &join(&base, k));
        }
    }
}

/// Runs `rule` on every schema of `root`. It pushes the pointer and the message for what is wrong with a schema.
pub(crate) fn findings(root: &Value, rule: fn(&Obj, &Pointer, &mut Vec<(Pointer, String)>)) -> Vec<(Pointer, String)> {
    struct Each(fn(&Obj, &Pointer, &mut Vec<(Pointer, String)>), Vec<(Pointer, String)>);
    impl Visit for Each {
        fn schema(&mut self, s: &mut Obj, ptr: &Pointer) {
            (self.0)(s, ptr, &mut self.1);
        }
    }
    let mut each = Each(rule, vec![]);
    walk(&mut root.clone(), &mut each);
    each.1
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Count(Vec<String>, Vec<String>);
    impl Visit for Count {
        fn schema(&mut self, _: &mut Obj, ptr: &Pointer) {
            self.0.push(ptr.to_string());
        }
        fn parameter(&mut self, _: &mut Obj, ptr: &Pointer) {
            self.1.push(ptr.to_string());
        }
    }

    /// Only `items` takes a list of positional schemas: a list under `not` is no schema.
    #[test]
    fn a_list_of_schemas_is_walked_only_under_items() {
        let mut doc =
            json!({"components": {"schemas": {"Line": {"items": [{"type": "string"}], "not": [{"type": "integer"}]}}}});
        let mut c = Count(vec![], vec![]);
        walk(&mut doc, &mut c);
        assert_eq!(c.0, ["/components/schemas/Line", "/components/schemas/Line/items/0"]);
    }

    #[test]
    fn finds_schemas_everywhere() {
        let mut doc = json!({
            "paths": {"/a": {
                "parameters": [{"name": "p", "in": "query", "schema": {"type": "string"}}],
                "get": {"responses": {"200": {"content": {"application/json": {"schema": {
                    "type": "object", "properties": {"x-y": {"items": {"type": "integer"}}}
                }}}}}}
            }},
            "components": {"schemas": {"A": {"allOf": [{"type": "object"}]}}}
        });
        let mut c = Count(vec![], vec![]);
        walk(&mut doc, &mut c);
        assert_eq!(c.1, ["/paths/~1a/parameters/0"]);
        assert!(c.0.contains(
            &"/paths/~1a/get/responses/200/content/application~1json/schema/properties/x-y/items".to_owned()
        ));
        assert!(c.0.contains(&"/components/schemas/A/allOf/0".to_owned()));
        assert_eq!(c.0.len(), 6);
    }
}
