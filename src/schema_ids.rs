//! `$ref`s inside schemas resolve against the base URI that `$id` sets (JSON Schema 2020-12 section 8.2, which
//! `OpenAPI` 3.1 and 3.2 adopt for Schema Objects). `{"$id": "http://x/tree", "$defs": {...}, "$ref": "#/$defs/node"}`
//! means `http://x/tree#/$defs/node`, not the document's `#/$defs/node`. `list` beside it means `http://x/list`.
//!
//! Before bundling, each schema `$ref` is resolved against its base. One that refers to a resource of the document (a
//! schema with that `$id`, or an `$anchor` in one) becomes a local pointer to it. Any other becomes absolute, and the
//! bundler fetches or loads it. A `$ref` with no `$id` above it is left as written.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::json::{Fields, Keyword, Member, Pointer, join};
use crate::walk::{self, Obj, Visit};

/// The base of a document without `$self`: refs that resolve against it are left as written.
const DOCUMENT: &str = "honig-document:/";

/// What one schema declares, by its pointer.
#[derive(Default)]
struct Declared {
    id: Option<String>,
    anchors: Vec<String>,
    reference: Option<String>,
    dynamic_reference: Option<String>,
    dynamic_anchor: Option<String>,
}

/// The schema resources of a document and their dynamic anchors, for resolving `$dynamicRef` in a dynamic scope.
#[derive(Debug, Default, Clone)]
pub(crate) struct Dynamic {
    /// Pointers of the schemas with an `$id`.
    pub resources: Vec<Pointer>,
    /// (resource pointer, `$dynamicAnchor` name) to the pointer of the schema declaring it. The document is resource
    /// `""`.
    pub anchors: BTreeMap<(Pointer, String), Pointer>,
}

impl Dynamic {
    /// Returns the resource that contains the schema at `ptr`: the nearest schema with an `$id` at or above it, or the
    /// document.
    pub(crate) fn resource_of(&self, ptr: &Pointer) -> Pointer {
        self.resources
            .iter()
            .filter(|r| ptr.starts_with(r))
            .max_by_key(|r| r.as_str().len())
            .cloned()
            .unwrap_or_default()
    }
}

/// Returns the resources and dynamic anchors of `root` (an `OpenAPI` document).
pub(crate) fn dynamic(root: &Value) -> Dynamic {
    let mut found = Collect::default();
    walk::walk(&mut root.clone(), &mut found);
    let mut out = Dynamic {
        resources: found.schemas.iter().filter(|(_, d)| d.id.is_some()).map(|(p, _)| p.clone()).collect(),
        anchors: BTreeMap::new(),
    };
    for (ptr, d) in &found.schemas {
        if let Some(a) = &d.dynamic_anchor {
            let resource = out.resource_of(ptr);
            out.anchors.entry((resource, a.clone())).or_insert_with(|| ptr.clone());
        }
    }
    out
}

#[derive(Default)]
struct Collect {
    schemas: BTreeMap<Pointer, Declared>,
}

impl Visit for Collect {
    fn schema(&mut self, s: &mut Obj, ptr: &Pointer) {
        let text = |k: Keyword| s.keyword(k).and_then(Value::as_str).map(String::from);
        let anchors = [Keyword::Anchor, Keyword::DynamicAnchor].iter().filter_map(|&k| text(k)).collect();
        self.schemas.insert(
            ptr.clone(),
            Declared {
                id: text(Keyword::Id),
                anchors,
                reference: text(Keyword::Ref),
                dynamic_reference: text(Keyword::DynamicRef),
                dynamic_anchor: text(Keyword::DynamicAnchor),
            },
        );
    }
}

/// Rewrites the schema `$ref`s of `root` that `$id`s give another base, and records an error for each anchor that two
/// schemas of one resource declare. See the module.
pub(crate) fn rebase(root: &mut Value, diags: &mut crate::diag::Diagnostics) {
    let doc_base = root.keyword(Member::SelfUri).and_then(Value::as_str).map(String::from);
    for (ptr, message) in rebase_from(root, doc_base.as_deref()) {
        diags.error(ptr, message);
    }
}

/// Runs [`rebase`] for a document retrieved from `uri` (a fetched or loaded schema file): its root is a resource at
/// `uri`, so `#foo` in it finds its `$anchor`.
pub(crate) fn rebase_fetched(root: &mut Value, uri: &str) {
    rebase_from(root, Some(uri));
}

/// The pointer of the schema that declares each anchor, by its resource and name.
type Anchors = BTreeMap<(String, String), Pointer>;

/// Returns each anchor of `found` by its resource and name, with the pointer of its schema, and an error for each
/// schema that declares a name that another of its resource declares already, unless both declare it as a
/// `$dynamicAnchor`. `base` is the resource of a schema.
fn anchors_of(found: &Collect, base: impl Fn(&Pointer) -> String) -> (Anchors, Vec<(Pointer, String)>) {
    let (mut anchors, mut twice) = (BTreeMap::new(), vec![]);
    for (ptr, d) in &found.schemas {
        for a in &d.anchors {
            match anchors.get(&(base(ptr), a.clone())) {
                // A dynamic anchor in each of several schemas is a generic bound per site: `$dynamicRef` picks one.
                Some(first)
                    if !(d.dynamic_anchor.as_ref() == Some(a)
                        && found.schemas[first].dynamic_anchor.as_ref() == Some(a)) =>
                {
                    twice.push((
                        ptr.clone(),
                        format!(
                            "anchor `{a}` is declared at `{first}` too, in the same resource: give each its own name"
                        ),
                    ));
                }
                Some(_) => {}
                None => {
                    anchors.insert((base(ptr), a.clone()), ptr.clone());
                }
            }
        }
    }
    (anchors, twice)
}

/// Rewrites as [`rebase`] does and returns an error for each anchor declared twice in one resource.
fn rebase_from(root: &mut Value, retrieved: Option<&str>) -> Vec<(Pointer, String)> {
    let doc_base = retrieved.unwrap_or(DOCUMENT).to_owned();
    let mut found = Collect::default();
    // A schema file is no OpenAPI document: its root is the schema.
    if retrieved.is_none() || root.keyword(Member::OpenApi).is_some() || root.keyword(Member::Swagger).is_some() {
        walk::walk(root, &mut found);
    } else {
        walk::schema(root, &Pointer::root(), &mut found);
    }
    if retrieved.is_none() && found.schemas.values().all(|d| d.id.is_none()) {
        return anchors_of(&found, |_| doc_base.clone()).1;
    }
    // The base of each schema: its `$id` against the base of the nearest schema above it. Shorter pointers first.
    let mut bases: BTreeMap<&Pointer, String> = BTreeMap::new();
    let mut ptrs: Vec<&Pointer> = found.schemas.keys().collect();
    ptrs.sort_by_key(|p| p.as_str().len());
    for ptr in ptrs {
        let parent = bases
            .iter()
            .filter(|(p, _)| ptr.starts_with(p))
            .max_by_key(|(p, _)| p.as_str().len())
            .map_or(doc_base.as_str(), |(_, b)| b.as_str())
            .to_owned();
        let base = match &found.schemas[ptr].id {
            Some(id) => strip_fragment(&resolve(&parent, id)).to_owned(),
            None => parent,
        };
        bases.insert(ptr, base);
    }
    let mut resources: BTreeMap<String, Pointer> = BTreeMap::new();
    if retrieved.is_some() {
        resources.insert(doc_base.clone(), Pointer::root());
    }
    for ptr in found.schemas.iter().filter(|(_, d)| d.id.is_some()).map(|(p, _)| p) {
        resources.entry(bases[ptr].clone()).or_insert_with(|| ptr.clone());
    }
    let (anchors, mut errors) = anchors_of(&found, |ptr| bases[ptr].clone());
    let index = Index { bases: &bases, resources: &resources, anchors: &anchors };
    dynamic_refs(root, &found, &index);
    for (ptr, d) in &found.schemas {
        let Some(r) = &d.reference else { continue };
        let base = &bases[ptr];
        if base == &doc_base && retrieved.is_none() {
            continue;
        }
        let absolute = resolve(base, r);
        let (uri, fragment) = absolute.split_once('#').unwrap_or((absolute.as_str(), ""));
        let local = resources.get(uri).and_then(|at| match fragment {
            "" => Some(at.clone()),
            f if f.starts_with('/') => Some(at.concat(&Pointer::from_escaped(percent_decode(f)))),
            name => anchors.get(&(uri.to_owned(), name.to_owned())).cloned(),
        });
        if let (Some(at), Some(f)) = (&local, fragment.strip_prefix('/'))
            && crate::json::pointer(root, at).is_none()
        {
            let resource = resources.get(uri).cloned().unwrap_or_default();
            let id = found.schemas.get(&resource).and_then(|d| d.id.as_deref()).unwrap_or(uri);
            errors.push((
                join(ptr, Keyword::Ref.as_str()),
                format!(
                    "`{r}` resolves against the `$id` `{id}` of `{resource}` (JSON Schema 2020-12 section 8.2.1), \
                     which has no `/{f}`: remove the `$id`, or refer to a schema inside the one that declares it"
                ),
            ));
        }
        let rewritten = match local {
            Some(at) => format!("#{at}"),
            // No `$id` above it: the bundler resolves it against the document as written.
            None if base == &doc_base => continue,
            None => absolute.clone(),
        };
        if let Some(Value::Object(o)) = root.pointer_mut(ptr.as_str()) {
            o.insert(Keyword::Ref.as_str().to_owned(), Value::String(rewritten));
        }
    }
    errors
}

/// Returns the pointer of the schema in `root` (a schema document) that declares `$anchor` (or `$dynamicAnchor`)
/// `name`.
pub(crate) fn anchor(root: &Value, name: &str) -> Option<Pointer> {
    let mut found = Collect::default();
    walk::schema(&mut root.clone(), &Pointer::root(), &mut found);
    found.schemas.into_iter().find(|(_, d)| d.anchors.iter().any(|a| a == name)).map(|(p, _)| p)
}

/// Where each schema's base and the document's resources and anchors are.
struct Index<'a> {
    bases: &'a BTreeMap<&'a Pointer, String>,
    resources: &'a BTreeMap<String, Pointer>,
    anchors: &'a Anchors,
}

/// Resolves every `$dynamicRef` of `root` statically against its base.
fn dynamic_refs(root: &mut Value, found: &Collect, index: &Index<'_>) {
    for (ptr, d) in &found.schemas {
        let Some(r) = &d.dynamic_reference else { continue };
        let absolute = resolve(&index.bases[ptr], r);
        let (uri, fragment) = absolute.split_once('#').unwrap_or((absolute.as_str(), ""));
        let target = index.resources.get(uri).and_then(|at| match fragment {
            "" => Some(at.clone()),
            f if f.starts_with('/') => Some(at.concat(&Pointer::from_escaped(percent_decode(f)))),
            name => index.anchors.get(&(uri.to_owned(), name.to_owned())).cloned(),
        });
        let Some(target) = target else { continue };
        let bookended = !fragment.is_empty()
            && !fragment.starts_with('/')
            && found.schemas.get(&target).and_then(|t| t.dynamic_anchor.as_deref()) == Some(fragment);
        // Bookended: it stays dynamic, written as a pointer to its static target; the target's `$dynamicAnchor` names
        // the anchor. Without the bookend it is a `$ref` (2020-12 core section 8.2.3.2).
        if let Some(Value::Object(o)) = root.pointer_mut(ptr.as_str()) {
            let to = Value::String(format!("#{target}"));
            if bookended {
                o.insert(Keyword::DynamicRef.as_str().to_owned(), to);
            } else {
                o.remove(Keyword::DynamicRef.as_str());
                if o.has(Keyword::Ref) {
                    let member = serde_json::json!({ Keyword::Ref.as_str(): to });
                    match o.get_mut(Keyword::AllOf.as_str()) {
                        Some(Value::Array(members)) => members.push(member),
                        _ => {
                            o.insert(Keyword::AllOf.as_str().to_owned(), Value::Array(vec![member]));
                        }
                    }
                } else {
                    o.insert(Keyword::Ref.as_str().to_owned(), to);
                }
            }
        }
    }
}

/// Returns `uri` without its fragment.
fn strip_fragment(uri: &str) -> &str {
    uri.split_once('#').map_or(uri, |(u, _)| u)
}

/// Returns the scheme of `r`, when it has one (`http`, `urn`): letters, digits, `+`, `-` or `.` before a `:`.
pub(crate) fn scheme(r: &str) -> Option<&str> {
    let (s, _) = r.split_once(':')?;
    let mut chars = s.chars();
    let first = chars.next()?;
    (first.is_ascii_alphabetic() && chars.all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))).then_some(s)
}

/// Returns `r` resolved against `base` (RFC 3986 section 5.2, without query handling).
pub(crate) fn resolve(base: &str, r: &str) -> String {
    if scheme(r).is_some() {
        return r.to_owned();
    }
    let base = strip_fragment(base);
    if r.is_empty() {
        return base.to_owned();
    }
    if r.starts_with('#') {
        return format!("{base}{r}");
    }
    let Some(s) = scheme(base) else { return r.to_owned() };
    let rest = base.split_once(':').map_or("", |(_, rest)| rest);
    // A base without a hierarchy (`urn:uuid:...`) accepts only fragments.
    let Some(after) = rest.strip_prefix("//") else {
        return if rest.starts_with('/') { format!("{s}:{}", remove_dots(&merge("", rest, r))) } else { r.to_owned() };
    };
    if let Some(net) = r.strip_prefix("//") {
        return format!("{s}://{net}");
    }
    let (authority, path) = after.find('/').map_or((after, ""), |i| after.split_at(i));
    let (r_path, r_fragment) = r.split_once('#').map_or((r, None), |(p, f)| (p, Some(f)));
    let joined =
        if r_path.starts_with('/') { remove_dots(r_path) } else { remove_dots(&merge(authority, path, r_path)) };
    let fragment = r_fragment.map_or_else(String::new, |f| format!("#{f}"));
    format!("{s}://{authority}{joined}{fragment}")
}

/// Returns RFC 3986 section 5.2.3: the base path up to its last `/`, then `r`.
fn merge(authority: &str, path: &str, r: &str) -> String {
    if !authority.is_empty() && path.is_empty() {
        return format!("/{r}");
    }
    match path.rfind('/') {
        Some(i) => format!("{}{r}", path.split_at(i + 1).0),
        None => r.to_owned(),
    }
}

/// Returns RFC 3986 section 5.2.4: `.` and `..` segments removed.
fn remove_dots(path: &str) -> String {
    let mut out: Vec<&str> = vec![];
    let segments: Vec<&str> = path.split('/').collect();
    for (i, seg) in segments.iter().enumerate() {
        match *seg {
            "." => {}
            ".." => {
                if out.len() > 1 {
                    out.pop();
                }
            }
            s => out.push(s),
        }
        // A trailing `.` or `..` leaves a directory.
        if i == segments.len() - 1 && (*seg == "." || *seg == "..") {
            out.push("");
        }
    }
    out.join("/")
}

/// The length of a `%XX` escape.
const ESCAPE: usize = 3;

/// The radix of the digits of an escape.
const HEX: u32 = 16;

/// Returns `%XX` escapes of a URI fragment decoded: a JSON pointer in a fragment is percent-encoded.
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + ESCAPE)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, HEX).ok());
        match (bytes[i], hex) {
            (b'%', Some(b)) => {
                out.push(b);
                i += ESCAPE;
            }
            (b, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn references_resolve_like_rfc_3986() {
        let base = "http://a/b/c/d";
        for (r, want) in [
            ("g", "http://a/b/c/g"),
            ("./g", "http://a/b/c/g"),
            ("../g", "http://a/b/g"),
            ("/g", "http://a/g"),
            ("#s", "http://a/b/c/d#s"),
            ("g#s", "http://a/b/c/g#s"),
            ("//h/x", "http://h/x"),
            ("urn:x", "urn:x"),
        ] {
            assert_eq!(resolve(base, r), want, "{r}");
        }
        assert_eq!(resolve("urn:uuid:1234", "#/$defs/a"), "urn:uuid:1234#/$defs/a");
    }

    /// RFC 3986 section 5.4, without the examples that have a query: `resolve` does not handle queries.
    #[test]
    fn the_examples_of_rfc_3986_resolve() {
        let base = "http://a/b/c/d;p";
        for (r, want) in [
            ("g:h", "g:h"),
            ("g/", "http://a/b/c/g/"),
            ("//g", "http://g"),
            (";x", "http://a/b/c/;x"),
            ("g;x", "http://a/b/c/g;x"),
            ("", "http://a/b/c/d;p"),
            (".", "http://a/b/c/"),
            ("./", "http://a/b/c/"),
            ("..", "http://a/b/"),
            ("../", "http://a/b/"),
            ("../..", "http://a/"),
            ("../../", "http://a/"),
            ("../../g", "http://a/g"),
            // Section 5.4.2: abnormal examples.
            ("../../../g", "http://a/g"),
            ("../../../../g", "http://a/g"),
            ("/./g", "http://a/g"),
            ("/../g", "http://a/g"),
            ("g.", "http://a/b/c/g."),
            (".g", "http://a/b/c/.g"),
            ("g..", "http://a/b/c/g.."),
            ("..g", "http://a/b/c/..g"),
            ("./../g", "http://a/b/g"),
            ("./g/.", "http://a/b/c/g/"),
            ("g/./h", "http://a/b/c/g/h"),
            ("g/../h", "http://a/b/c/h"),
            ("g;x=1/./y", "http://a/b/c/g;x=1/y"),
            ("g;x=1/../y", "http://a/b/c/y"),
        ] {
            assert_eq!(resolve(base, r), want, "{r}");
        }
    }

    #[test]
    fn escapes_in_a_fragment_are_decoded() {
        assert_eq!(percent_decode("%2Fa%7e%25"), "/a~%");
        assert_eq!(percent_decode("a%2"), "a%2", "too short");
        assert_eq!(percent_decode("%zz%"), "%zz%", "not hex");
    }

    #[test]
    fn an_anchor_names_the_schema_that_declares_it() {
        let doc = json!({"$defs": {"a": {"type": "string"}, "b": {"$anchor": "here", "type": "integer"}}});
        assert_eq!(anchor(&doc, "here"), Some(Pointer::from_escaped("/$defs/b")));
        assert_eq!(anchor(&doc, "elsewhere"), None);
    }

    #[test]
    fn a_ref_inside_an_id_resolves_against_that_id() {
        let mut doc = json!({"openapi": "3.2.0", "components": {"schemas": {
            "Tree": {"$id": "http://example.com/tree", "$ref": "#/$defs/node",
                     "$defs": {"node": {"properties": {"next": {"$ref": "list"}}}}},
            "List": {"$id": "http://example.com/list", "type": "array", "items": {"$ref": "#anchored"},
                     "$defs": {"a": {"$anchor": "anchored", "type": "string"}}},
            "Plain": {"$ref": "#/components/schemas/Tree"}
        }}});
        rebase(&mut doc, &mut crate::diag::Diagnostics::default());
        let s = &doc["components"]["schemas"];
        assert_eq!(s["Tree"]["$ref"], "#/components/schemas/Tree/$defs/node");
        assert_eq!(s["Tree"]["$defs"]["node"]["properties"]["next"]["$ref"], "#/components/schemas/List");
        assert_eq!(s["List"]["items"]["$ref"], "#/components/schemas/List/$defs/a");
        assert_eq!(s["Plain"]["$ref"], "#/components/schemas/Tree", "no `$id` above it: as written");
    }

    /// A reference under an `$id` back into the document's `$self` becomes a local pointer. One to another document
    /// resolves against the `$id`.
    #[test]
    fn a_reference_back_to_self_becomes_local() {
        let schema = |r: &str| json!({"$id": "https://x.test/s/a.json", "$ref": r});
        let mut doc = json!({"openapi": "3.2.0", "$self": "https://x.test/api.json", "components": {"schemas": {
            "A": schema("https://x.test/api.json#/components/schemas/B"),
            "C": schema("other.json#/x"),
            "B": {},
        }}});
        rebase(&mut doc, &mut crate::diag::Diagnostics::default());
        assert_eq!(doc["components"]["schemas"]["A"]["$ref"], "#/components/schemas/B");
        assert_eq!(doc["components"]["schemas"]["C"]["$ref"], "https://x.test/s/other.json#/x");
    }

    /// A scheme starts with a letter and has no space.
    #[test]
    fn a_scheme_is_a_letter_then_scheme_characters() {
        assert_eq!(scheme("urn+x.1:y"), Some("urn+x.1"));
        assert_eq!((scheme("9x:y"), scheme("ab c:d")), (None, None));
    }

    /// A reference against a base that is only an authority goes under its root.
    #[test]
    fn a_reference_against_a_bare_authority_goes_under_its_root() {
        assert_eq!(resolve("http://a", "g"), "http://a/g");
    }

    /// A schema is in the resource whose pointer is its own or a parent's, not in one that only starts like it.
    #[test]
    fn a_resource_holds_only_the_schemas_under_it() {
        let dynamic = Dynamic { resources: vec![Pointer::from_escaped("/components/schemas/A")], ..Dynamic::default() };
        assert_eq!(
            dynamic.resource_of(&Pointer::from_escaped("/components/schemas/A/items")),
            Pointer::from_escaped("/components/schemas/A")
        );
        assert_eq!(dynamic.resource_of(&Pointer::from_escaped("/components/schemas/Ab")), Pointer::from_escaped(""));
    }

    /// Two schemas of one resource may both declare a `$dynamicAnchor`: each site of a generic picks one. A plain
    /// `$anchor` of that name beside one is an error.
    #[test]
    fn two_dynamic_anchors_of_one_name_are_no_error() {
        let refused = |second: &str| {
            let mut doc = json!({"openapi": "3.2.0", "components": {"schemas": {
                "Page": {"$id": "https://shop.example.com/page", "$defs": {
                    "a": {"$dynamicAnchor": "item"}, "b": {second: "item"}}}
            }}});
            let mut diags = crate::diag::Diagnostics::default();
            rebase(&mut doc, &mut diags);
            diags.has_errors()
        };
        assert!(!refused("$dynamicAnchor"));
        assert!(refused("$anchor"));
    }

    /// A `$dynamicRef` to a pointer, or to a plain `$anchor`, is a `$ref`. One beside a `$ref` joins `allOf`.
    #[test]
    fn a_dynamic_ref_without_its_bookend_is_a_ref() {
        let at = "#/components/schemas/Page/$defs/sku";
        let mut doc = json!({"openapi": "3.2.0", "components": {"schemas": {
            "Page": {"$id": "https://shop.example.com/page",
                "$defs": {"sku": {"$anchor": "sku", "type": "string"}},
                "properties": {
                    "first": {"$dynamicRef": "#/$defs/sku"},
                    "last": {"$dynamicRef": "#sku"},
                    "next": {"$ref": "#sku", "allOf": [{"minLength": 1}], "$dynamicRef": "#sku"}
                }}
        }}});
        rebase(&mut doc, &mut crate::diag::Diagnostics::default());
        let props = &doc["components"]["schemas"]["Page"]["properties"];
        assert_eq!((&props["first"], &props["last"]), (&json!({"$ref": at}), &json!({"$ref": at})));
        assert_eq!(props["next"]["allOf"], json!([{"minLength": 1}, {"$ref": at}]));
    }

    /// The root of a schema file is a resource at its own address: `#id` in it finds its `$anchor`.
    #[test]
    fn an_anchor_of_a_read_schema_file_resolves() {
        let mut doc = json!({"$defs": {"b": {"$anchor": "id"}, "c": {"$ref": "#id"}}});
        rebase_fetched(&mut doc, "file:///d/defs.yaml");
        assert_eq!(doc["$defs"]["c"]["$ref"], "#/$defs/b");
    }
}
