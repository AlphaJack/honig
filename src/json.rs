//! JSON documents: the lookups that every pass shares, pointers (RFC 6901) and the index of `$anchor`s and `$id`s
//! that resolves local refs. It is a leaf and uses no other module of the generator.

use std::collections::{BTreeMap, BTreeSet};

use honig::__private::pct_decode;
use serde_json::{Map, Value};

mod keyword;
pub(crate) use keyword::{Category, Keyword, Member, MemberName};

/// A JSON object stored as a value or as its map.
pub(crate) trait Fields {
    /// Returns the member named `key`.
    fn field(&self, key: &str) -> Option<&Value>;

    /// Returns the value of the member `k`.
    fn keyword(&self, k: impl MemberName) -> Option<&Value> {
        self.field(k.as_ref())
    }

    /// Does the object have the member `k`?
    fn has(&self, k: impl MemberName) -> bool {
        self.keyword(k).is_some()
    }
}

impl Fields for Value {
    fn field(&self, key: &str) -> Option<&Value> {
        self.get(key)
    }
}

impl Fields for Map<String, Value> {
    fn field(&self, key: &str) -> Option<&Value> {
        self.get(key)
    }
}

/// Returns the items of an array with their index. None when `v` is not an array.
pub(crate) fn items(v: Option<&Value>) -> impl Iterator<Item = (usize, &Value)> {
    v.and_then(Value::as_array).into_iter().flatten().enumerate()
}

/// Returns the items of the array at `key`. None when it is not an array.
pub(crate) fn array(v: &(impl Fields + ?Sized), key: impl AsRef<str>) -> impl Iterator<Item = &Value> {
    v.field(key.as_ref()).and_then(Value::as_array).into_iter().flatten()
}

/// Returns the members of the object at `key`. None when it is not an object.
pub(crate) fn members(v: &(impl Fields + ?Sized), key: impl AsRef<str>) -> impl Iterator<Item = (&String, &Value)> {
    object(v, key).into_iter().flatten()
}

/// Returns the object at `key`.
pub(crate) fn object(v: &(impl Fields + ?Sized), key: impl AsRef<str>) -> Option<&Map<String, Value>> {
    v.field(key.as_ref()).and_then(Value::as_object)
}

/// Returns the string at `key`.
pub(crate) fn string(v: &(impl Fields + ?Sized), key: impl AsRef<str>) -> Option<String> {
    v.field(key.as_ref()).and_then(Value::as_str).map(String::from)
}

/// Returns the boolean at `key` or `false` when absent.
pub(crate) fn flag(v: &(impl Fields + ?Sized), key: impl AsRef<str>) -> bool {
    v.field(key.as_ref()).and_then(Value::as_bool).unwrap_or(false)
}

/// Returns the `schema` of a parameter, header or media type. Any value when absent.
pub(crate) fn schema(v: &(impl Fields + ?Sized)) -> Value {
    v.field(Member::Schema.as_str()).cloned().unwrap_or(Value::Bool(true))
}

/// Returns the strings among `values`.
pub(crate) fn strs(values: &[Value]) -> impl Iterator<Item = &str> {
    values.iter().filter_map(Value::as_str)
}

/// Returns the owned strings among `values`.
pub(crate) fn strings(values: &[Value]) -> Vec<String> {
    strs(values).map(String::from).collect()
}

/// Returns the owned string that `v` contains.
pub(crate) fn owned_str(v: &Value) -> Option<String> {
    v.as_str().map(String::from)
}

/// Does `v` contain an object with the key `key`, itself or anywhere inside?
pub(crate) fn mentions(v: &Value, key: &str) -> bool {
    match v {
        Value::Object(o) => o.contains_key(key) || o.values().any(|x| mentions(x, key)),
        Value::Array(a) => a.iter().any(|x| mentions(x, key)),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => false,
    }
}

/// Returns whether `v` is a string, number or bool.
pub(crate) fn is_scalar(v: &Value) -> bool {
    v.is_string() || v.is_number() || v.is_boolean()
}

/// A JSON pointer (RFC 6901) into a document, without the leading `#`: `/paths/~1orders/get`. It is built from the
/// root with `join`, which escapes each token, or parsed from the fragment of a reference.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Pointer(String);

impl Pointer {
    /// Returns the pointer of the whole document.
    pub(crate) fn root() -> Self {
        Self::default()
    }

    /// Returns the pointer that `text` spells, its tokens already escaped: the fragment of a reference or a literal
    /// such as `/components/schemas`.
    pub(crate) fn from_escaped(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    /// Returns the escaped text of the pointer.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Returns the tokens of the pointer, unescaped.
    pub(crate) fn tokens(&self) -> impl Iterator<Item = String> + '_ {
        self.0.split('/').skip(1).map(unescape_token)
    }

    /// Returns the last token of the pointer, unescaped. Empty for the whole document.
    pub(crate) fn last_token(&self) -> String {
        self.tokens().last().unwrap_or_default()
    }

    /// Returns the pointer without its last token. `None` for the whole document.
    pub(crate) fn parent(&self) -> Option<Self> {
        self.0.rsplit_once('/').map(|(parent, _)| Self(parent.to_owned()))
    }

    /// Returns whether `self` is `base` or under it.
    pub(crate) fn starts_with(&self, base: &Self) -> bool {
        self.0.strip_prefix(&base.0).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    }

    /// Returns `self` followed by `rest`, a pointer inside the value at `self`.
    pub(crate) fn concat(&self, rest: &Self) -> Self {
        Self(format!("{}{}", self.0, rest.0))
    }

    /// Returns the pointer of the entry `key` of `components.<section>`.
    pub(crate) fn component(section: Member, key: &str) -> Self {
        join(&join(&join(&Self::root(), Member::Components.as_str()), section.as_str()), key)
    }

    /// Returns the key of the entry of the map at `map` that the pointer is, unescaped. `None` for any other.
    pub(crate) fn key_in(&self, map: &Self) -> Option<String> {
        (self.parent()? == *map).then(|| self.last_token())
    }

    /// Returns the key of the entry of `components.<section>` that the pointer is, unescaped. `None` for any other.
    pub(crate) fn component_key(&self, section: Member) -> Option<String> {
        let mut tokens = self.tokens();
        let (Some(components), Some(s), Some(key), None) = (tokens.next(), tokens.next(), tokens.next(), tokens.next())
        else {
            return None;
        };
        (components == Member::Components.as_str() && s == section.as_str()).then_some(key)
    }

    /// Returns whether the pointer is the whole document.
    pub(crate) fn is_root(&self) -> bool {
        self.0.is_empty()
    }
}

impl std::fmt::Display for Pointer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&Self> for Pointer {
    fn from(p: &Self) -> Self {
        p.clone()
    }
}

/// Escapes one reference token per RFC 6901.
pub(crate) fn escape_token(token: &str) -> String {
    let mut out = String::with_capacity(token.len());
    push_token(&mut out, token);
    out
}

/// Appends `token` to `out`, escaped per RFC 6901, with `%` percent-encoded: [`pointer()`] decodes a pointer as a URI
/// fragment.
fn push_token(out: &mut String, token: &str) {
    for c in token.chars() {
        match c {
            '~' => out.push_str("~0"),
            '/' => out.push_str("~1"),
            '%' => out.push_str("%25"),
            c => out.push(c),
        }
    }
}

/// Unescapes one reference token per RFC 6901.
pub(crate) fn unescape_token(token: &str) -> String {
    token.replace("~1", "/").replace("~0", "~")
}

/// Returns the text of `pointer` with each token percent-decoded and escaped once: two texts of one pointer are equal.
pub(crate) fn canonical(pointer: &str) -> String {
    pointer.split('/').map(|t| escape_token(&unescape_token(&percent_decode(t)))).collect::<Vec<_>>().join("/")
}

/// Returns the key of the entry of `components.<section>` that the local reference `reference` refers to, unescaped.
pub(crate) fn referred_component(reference: &str, section: Member) -> Option<String> {
    Pointer::from_escaped(reference.strip_prefix('#')?).component_key(section)
}

/// Appends a token to a pointer.
pub(crate) fn join(pointer: &Pointer, token: &str) -> Pointer {
    let mut out = String::with_capacity(pointer.0.len() + 1 + token.len());
    out.push_str(&pointer.0);
    out.push('/');
    push_token(&mut out, token);
    Pointer(out)
}

/// Returns whether `key` is a keyword of [`Category::Descriptive`] or an extension (`x-`).
pub(crate) fn describes(key: &str) -> bool {
    Keyword::of(key).is_some_and(|k| k.is(Category::Descriptive)) || key.starts_with("x-")
}

/// Does `key` (in an object found under `parent`) contain literal data?
///
/// Examples, enum values and schema defaults are data. `default` under
/// `responses` is the default response. That is structure. Under a map of
/// names (`properties`, `definitions`, ...) every key is a name: a property
/// called `default` contains a schema.
pub(crate) fn is_data(parent: &str, key: &str) -> bool {
    if Keyword::of(parent).is_some_and(|p| p.is(Category::SchemaMap)) || Member::of(parent) == Some(Member::Schemas) {
        return false;
    }
    match Keyword::of(key) {
        Some(Keyword::Default) => Member::of(parent) != Some(Member::Responses),
        Some(k) => k.is(Category::Data),
        None => false,
    }
}

/// Returns the text of `v` with the keys of each object in sorted order: two values that differ only in the order of
/// their keys have one text.
pub(crate) fn sorted_text(v: &Value) -> String {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<(&String, &Value)> = m.iter().collect();
            keys.sort_unstable_by_key(|(k, _)| *k);
            let entries: Vec<String> =
                keys.into_iter().map(|(k, v)| format!("{}:{}", Value::from(k.as_str()), sorted_text(v))).collect();
            format!("{{{}}}", entries.join(","))
        }
        Value::Array(items) => format!("[{}]", items.iter().map(sorted_text).collect::<Vec<_>>().join(",")),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => v.to_string(),
    }
}

/// Resolves a JSON pointer (without the leading `#`) inside a value.
pub(crate) fn pointer<'a>(root: &'a Value, ptr: &Pointer) -> Option<&'a Value> {
    if ptr.is_root() {
        return Some(root);
    }
    let ptr = ptr.0.strip_prefix('/')?;
    let mut cur = root;
    for raw in ptr.split('/') {
        let token = unescape_token(&percent_decode(raw));
        cur = match cur {
            Value::Object(m) => m.get(&token)?,
            Value::Array(a) => {
                let index = array_index(&token)?;
                a.get(index)?
            }
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => return None,
        };
    }
    Some(cur)
}

/// Returns an RFC 6901 array index: `0` or digits without a leading zero. `parse` alone would accept `+1` and `01`.
fn array_index(token: &str) -> Option<usize> {
    let digits = !token.is_empty() && token.bytes().all(|b| b.is_ascii_digit());
    (digits && (token == "0" || !token.starts_with('0'))).then(|| token.parse().ok()).flatten()
}

/// Percent-decodes `%XX` escapes of a URI fragment (`#/paths/~1a%7Bb%7D`) as Honig decodes paths and queries. A
/// fragment that does not decode to UTF-8 stays as written: it then refers to nothing, which is an error.
pub(crate) fn percent_decode(s: &str) -> String {
    pct_decode(s).unwrap_or_else(|| s.to_owned())
}

/// A bundled document with an index of anchors and `$id`s.
#[derive(Debug)]
pub(crate) struct Doc {
    /// The whole document.
    pub root: Value,
    /// `$anchor` / `$dynamicAnchor` name to pointer of the schema declaring it.
    anchors: BTreeMap<String, Pointer>,
    /// Absolute `$id` to pointer.
    ids: BTreeMap<String, Pointer>,
    self_uri: Option<String>,
    /// The text of each `externalValue` loaded at load time or why it could not be loaded.
    pub externals: Externals,
}

/// Each `externalValue` URI with its text or why it could not be loaded.
pub(crate) type Externals = BTreeMap<String, Result<String, String>>;

impl Doc {
    /// Indexes a bundled document's anchors and `$id`s.
    pub(crate) fn new(root: Value) -> Self {
        let mut anchors = BTreeMap::new();
        let mut ids = BTreeMap::new();
        // `$anchor`, `$dynamicAnchor` and `$id` outside data, each with the pointer of its object.
        each_object(&root, &Pointer::root(), "", &mut |o, ptr| {
            for key in [Keyword::Anchor.as_str(), Keyword::DynamicAnchor.as_str()] {
                if let Some(a) = o.get(key).and_then(Value::as_str) {
                    anchors.entry(a.to_owned()).or_insert_with(|| ptr.to_owned());
                }
            }
            if let Some(id) = o.keyword(Keyword::Id).and_then(Value::as_str) {
                ids.entry(id.trim_end_matches('#').to_owned()).or_insert_with(|| ptr.to_owned());
            }
        });
        let self_uri = root.keyword(Member::SelfUri).and_then(Value::as_str).map(String::from);
        Self { root, anchors, ids, self_uri, externals: Externals::new() }
    }

    /// Turns a `$ref` string into a local JSON pointer if it points into this document.
    pub(crate) fn local_pointer(&self, reference: &str) -> Option<Pointer> {
        let (base, frag) = match reference.split_once('#') {
            Some((b, f)) => (b, f),
            None => (reference, ""),
        };
        let prefix = if base.is_empty() || self.self_uri.as_deref().is_some_and(|s| s.trim_end_matches('#') == base) {
            Pointer::root()
        } else {
            let p = self.ids.get(base)?;
            p.clone()
        };
        if frag.is_empty() || frag.starts_with('/') {
            Some(Pointer(format!("{prefix}{frag}")))
        } else {
            self.anchors.get(&percent_decode(frag)).cloned()
        }
    }

    /// Returns what `v` at `ptr` refers to through its `$ref`s, and where it is. `hop` sees each object with a `$ref`
    /// and the target that it refers to, which it may change. `None` for a reference outside this document or a chain
    /// that loops.
    pub(crate) fn follow_refs(
        &self,
        mut v: Value,
        mut ptr: Pointer,
        mut hop: impl FnMut(&Value, &mut Value),
    ) -> Option<(Value, Pointer)> {
        let mut seen = BTreeSet::new();
        while let Some(r) = v.keyword(Keyword::Ref).and_then(Value::as_str) {
            ptr = self.local_pointer(r)?;
            if !seen.insert(ptr.clone()) {
                return None;
            }
            let mut target = pointer(&self.root, &ptr)?.clone();
            hop(&v, &mut target);
            v = target;
        }
        Some((v, ptr))
    }

    /// Returns the value that a `$ref` points at if it is in this document.
    pub(crate) fn get(&self, reference: &str) -> Option<&Value> {
        pointer(&self.root, &self.local_pointer(reference)?)
    }

    /// Returns the first `Some` of `find` on `s`, then on its `allOf` members, then on what its `$ref` refers to, depth
    /// first.
    pub(crate) fn find_in_all_of<'v, T>(
        &'v self,
        s: &'v Value,
        mut find: impl FnMut(&'v Value) -> Option<T>,
    ) -> Option<T> {
        self.find_on_path(s, &mut find, &mut vec![])
    }

    /// [`Doc::find_in_all_of`] below the `$ref`s in `seen`: one met again is a cycle, which finds nothing more.
    fn find_on_path<'v, T>(
        &'v self,
        s: &'v Value,
        find: &mut impl FnMut(&'v Value) -> Option<T>,
        seen: &mut Vec<&'v str>,
    ) -> Option<T> {
        if let Some(found) = find(s) {
            return Some(found);
        }
        let mut members = array(s, Keyword::AllOf);
        if let Some(found) = members.find_map(|m| self.find_on_path(m, find, seen)) {
            return Some(found);
        }
        let r = s.keyword(Keyword::Ref).and_then(Value::as_str).filter(|r| !seen.contains(r))?;
        seen.push(r);
        let found = self.find_on_path(self.get(r)?, find, seen);
        seen.pop();
        found
    }
}

/// Calls `f` with every object of `v` that is not data (examples, enums, defaults) and its pointer, an object before
/// what it contains. `ptr` is the pointer of `v`, and `parent` the key that `v` is under.
pub(crate) fn each_object(v: &Value, ptr: &Pointer, parent: &str, f: &mut dyn FnMut(&Map<String, Value>, &Pointer)) {
    fn go(v: &Value, ptr: &mut Pointer, parent: &str, f: &mut dyn FnMut(&Map<String, Value>, &Pointer)) {
        let len = ptr.0.len();
        match v {
            Value::Object(o) => {
                f(o, ptr);
                for (k, c) in o.iter().filter(|(k, _)| !is_data(parent, k)) {
                    ptr.0.push('/');
                    push_token(&mut ptr.0, k);
                    go(c, ptr, k, f);
                    ptr.0.truncate(len);
                }
            }
            Value::Array(a) => {
                for (i, c) in a.iter().enumerate() {
                    ptr.0.push('/');
                    ptr.0.push_str(&i.to_string());
                    go(c, ptr, parent, f);
                    ptr.0.truncate(len);
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
    }
    go(v, &mut ptr.clone(), parent, f);
}

/// Calls `f` as [`each_object`] does, with each object to change. `f` changes an object before its children are
/// visited.
pub(crate) fn each_object_mut(
    v: &mut Value,
    ptr: &Pointer,
    parent: &str,
    f: &mut dyn FnMut(&mut Map<String, Value>, &Pointer),
) {
    fn go(v: &mut Value, ptr: &mut Pointer, parent: &str, f: &mut dyn FnMut(&mut Map<String, Value>, &Pointer)) {
        let len = ptr.0.len();
        match v {
            Value::Object(o) => {
                f(o, ptr);
                for (k, c) in o.iter_mut().filter(|(k, _)| !is_data(parent, k)) {
                    ptr.0.push('/');
                    push_token(&mut ptr.0, k);
                    go(c, ptr, k, f);
                    ptr.0.truncate(len);
                }
            }
            Value::Array(a) => {
                for (i, c) in a.iter_mut().enumerate() {
                    ptr.0.push('/');
                    ptr.0.push_str(&i.to_string());
                    go(c, ptr, parent, f);
                    ptr.0.truncate(len);
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
    }
    go(v, &mut ptr.clone(), parent, f);
}

/// Returns a keyword's non-negative integer. `2.0` counts as `2` (2020-12: a number with a zero fraction is an
/// integer).
pub(crate) fn count(v: &Value) -> Option<u64> {
    /// 2^53: every whole float below it converts exactly.
    const MAX_EXACT: f64 = 9_007_199_254_740_992.0;
    v.as_u64().or_else(|| {
        let f = v.as_f64()?;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "whole, non-negative and below 2^53"
        )]
        (f >= 0.0 && f.fract() == 0.0 && f < MAX_EXACT).then_some(f as u64)
    })
}

/// Does schema `s` allow exactly one value: a `const` or a one-value `enum`? A discriminated branch that fixes its
/// tag this way cannot match another branch's tag.
pub(crate) fn fixes_one_value(s: &Value) -> bool {
    s.keyword(Keyword::Const).is_some()
        || s.keyword(Keyword::Enum).and_then(Value::as_array).is_some_and(|e| e.len() == 1)
}

/// Returns a JSON number as the digits of its decimal text and the power of ten they scale by: `2.5` is `(25, -1)`
/// and `1e3` is `(1, 3)`. `None` for a negative number or more digits than a `u128` fits.
pub(crate) fn decimal_parts(n: &serde_json::Number) -> Option<(u128, i32)> {
    let text = n.to_string();
    let (mantissa, exponent) = text.split_once(['e', 'E']).unwrap_or((&text, "0"));
    let exponent: i32 = exponent.parse().ok()?;
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    if whole.starts_with('-') {
        return None;
    }
    let digits: u128 = format!("{whole}{fraction}").parse().ok()?;
    let fraction_digits = i32::try_from(fraction.len()).ok()?;
    Some((digits, exponent.checked_sub(fraction_digits)?))
}

/// Does schema `s` contain only string keywords (`pattern`, `minLength`, `maxLength`, `type: string`)?
pub(crate) fn text_only(s: &Map<String, Value>) -> bool {
    s.iter().all(|(k, v)| match Keyword::of(k) {
        Some(Keyword::Pattern | Keyword::MinLength | Keyword::MaxLength) => true,
        Some(Keyword::Type) => v == "string",
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// Only an entry of the asked section of `components` has a component key.
    #[test]
    fn a_component_key_is_an_entry_of_its_section() {
        let key = |p: &str| Pointer::from_escaped(p).component_key(Member::Schemas);
        assert_eq!(key("/components/schemas/Order~1Line").as_deref(), Some("Order/Line"));
        assert_eq!(key("/components/responses/Order"), None);
        assert_eq!(key("/paths/schemas/Order"), None);
        assert_eq!(key("/components/schemas/Order/properties"), None);
    }

    /// A key anywhere inside counts, a value of that text does not. A `default` is data except in `responses`, and a
    /// string schema is text only.
    #[test]
    fn mentions_data_and_text_only() {
        let doc = json!({"allOf": [{"properties": {"sku": {"type": "string"}}}], "title": "discriminator"});
        assert!(mentions(&doc, "type"));
        assert!(!mentions(&doc, "discriminator"));
        assert!(is_data("schema", "default"));
        assert!(!is_data("responses", "default"));
        let text = |v: Value| text_only(v.as_object().unwrap());
        assert!(text(json!({"type": "string", "pattern": "^[A-Z]+$"})));
        assert!(!text(json!({"type": "integer"})));
    }

    /// A descriptive keyword or an extension describes. Any other keyword does not.
    #[test]
    fn a_descriptive_keyword_or_an_extension_describes() {
        assert!(describes("title") && describes("example") && describes("x-internal"));
        assert!(!describes("format") && !describes("x"));
    }

    /// Each object outside data, with its escaped pointer, an object before its children. An example is data, but a
    /// property named `example` is a schema.
    #[test]
    fn each_object_skips_data() {
        let doc = json!({
            "a/b": {"example": {"inside": {}}, "items": [{}]},
            "properties": {"example": {}},
        });
        let mut seen = vec![];
        each_object(&doc, &Pointer::root(), "", &mut |_, ptr| seen.push(ptr.to_string()));
        assert_eq!(seen, ["", "/a~1b", "/a~1b/items/0", "/properties", "/properties/example"]);
    }

    #[test]
    fn a_count_is_a_whole_non_negative_number() {
        assert_eq!((count(&json!(2)), count(&json!(2.0))), (Some(2), Some(2)));
        assert_eq!((count(&json!(2.5)), count(&json!(-1.0))), (None, None));
        assert_eq!(count(&json!(9_007_199_254_740_992.0)), None, "2^53 is past the exact floats");
    }

    #[test]
    fn pointer_escaping_roundtrips() {
        assert_eq!(join(&Pointer::from_escaped(""), "/orders/{id}"), Pointer::from_escaped("/~1orders~1{id}"));
        assert_eq!(join(&Pointer::from_escaped("/a"), "x~y"), Pointer::from_escaped("/a/x~0y"));
        assert_eq!(unescape_token("~1orders~0x"), "/orders~x");
    }

    #[test]
    fn pointers_and_anchors() {
        let doc = Doc::new(json!({
            "openapi": "3.2.0",
            "$self": "https://x.com/api.yaml",
            "paths": {"/a{b}": {"get": {"responses": {}}}},
            "components": {"schemas": {
                "A": {"$anchor": "aa", "type": "string"},
                "B": {"$id": "https://x.com/b", "$defs": {"C": {"type": "integer"}}}
            }}
        }));
        assert_eq!(doc.get("#/components/schemas/A").unwrap()["type"], "string");
        assert_eq!(doc.get("#aa").unwrap()["type"], "string");
        assert_eq!(doc.get("https://x.com/api.yaml#/components/schemas/A").unwrap()["type"], "string");
        assert_eq!(doc.get("https://x.com/b#/$defs/C").unwrap()["type"], "integer");
        assert!(doc.get("#/paths/~1a%7Bb%7D/get").is_some());
        assert!(doc.get("#/nope").is_none());
    }

    /// RFC 6901 section 4: an array index is `0` or digits without a leading zero.
    #[test]
    fn an_array_index_is_only_its_plain_digits() {
        let doc = json!({"a": [10, 11]});
        assert_eq!(pointer(&doc, &Pointer::from_escaped("/a/0")), Some(&json!(10)));
        assert_eq!(pointer(&doc, &Pointer::from_escaped("/a/1")), Some(&json!(11)));
        for index in ["01", "+1", "00", "-0", " 1", "1 "] {
            assert_eq!(pointer(&doc, &Pointer::from_escaped(format!("/a/{index}"))), None, "{index}");
        }
    }

    #[test]
    fn anchors_in_examples_are_not_indexed() {
        let doc =
            Doc::new(json!({"components": {"schemas": {"A": {"type": "object", "examples": [{"$anchor": "x"}]}}}}));
        assert!(doc.get("#x").is_none());
    }
}
