//! XML shaped by the `xml` objects of the schemas: the shapes, the encoder and the parser into elements.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use quick_xml::XmlVersion;
use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::ClientError;
use crate::json::push_multi;

mod encode;
pub(crate) mod name;
mod write;

use self::name::local;

/// How a type maps to XML: generated from the schemas' `xml` objects.
pub trait XmlShape {
    /// Returns the element description of the type.
    fn xml() -> &'static XmlNode;
}

/// An element: its name and how each property maps.
#[derive(Debug)]
pub struct XmlNode {
    /// Element name.
    pub name: &'static str,
    /// Namespace URI, or empty.
    pub namespace: &'static str,
    /// Namespace prefix, or empty.
    pub prefix: &'static str,
    /// One entry per property.
    pub fields: &'static [XmlField<Self>],
}

/// Where a property sits in the element of its parent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// A child element of its own.
    Element,
    /// An attribute of the parent element.
    Attribute,
    /// The text content of the parent element.
    Text,
    /// The text content of the parent element, written as a CDATA section (3.2 `nodeType: cdata`).
    Cdata,
    /// No element of its own: an object's fields sit in the parent (3.2 `nodeType: none`).
    Inline,
    /// An array: one element per item.
    List,
    /// An array inside one wrapping element.
    Wrapped,
}

/// How one property maps to XML. `N` is the [`XmlNode`] of an object value.
#[derive(Debug)]
pub struct XmlField<N: 'static> {
    /// Property name in the JSON model.
    pub wire: &'static str,
    /// Element or attribute name.
    pub name: &'static str,
    /// Namespace prefix, or empty.
    pub prefix: &'static str,
    /// Where the property sits in its parent.
    pub placement: Placement,
    /// The property is required: an absent unwrapped list is empty.
    pub required: bool,
    /// Element name of each array item.
    pub item: &'static str,
    /// The shape of an object (or object item) value.
    pub child: Option<fn() -> &'static N>,
    /// The property may be `null`: an omitted attribute decodes as `null` (3.2 "Handling `null` Values").
    pub nullable: bool,
    /// A free-form object (a map): an empty element decodes as `{}`.
    pub object: bool,
}

impl<N> XmlField<N> {
    /// Returns the property `wire` as an element of that name with every other choice off: the start of
    /// `XmlField { placement: Placement::Attribute, ..XmlField::new("id") }`.
    #[must_use]
    pub const fn new(wire: &'static str) -> Self {
        Self {
            wire,
            name: wire,
            prefix: "",
            placement: Placement::Element,
            required: false,
            item: wire,
            child: None,
            nullable: false,
            object: false,
        }
    }

    /// An attribute of the parent element.
    pub(crate) const fn attribute(&self) -> bool {
        matches!(self.placement, Placement::Attribute)
    }

    /// The text content of the parent element.
    pub(crate) const fn text(&self) -> bool {
        matches!(self.placement, Placement::Text | Placement::Cdata)
    }

    /// The text content of the parent element, written as a CDATA section.
    pub(crate) const fn cdata(&self) -> bool {
        matches!(self.placement, Placement::Cdata)
    }

    /// No element of its own: an object's fields sit in the parent.
    pub(crate) const fn inline(&self) -> bool {
        matches!(self.placement, Placement::Inline)
    }

    /// An array: one element per item, wrapped or not.
    pub(crate) const fn list(&self) -> bool {
        matches!(self.placement, Placement::List | Placement::Wrapped)
    }

    /// An array inside one wrapping element.
    pub(crate) const fn wrapped(&self) -> bool {
        matches!(self.placement, Placement::Wrapped)
    }

    /// Returns a child element of its own or the items of one. It is not an attribute and not the text of the parent.
    pub(crate) const fn is_element(&self) -> bool {
        !self.attribute() && !self.text()
    }
}

/// Returns whether `fields` lists the member `key`.
fn lists(fields: &[XmlField<XmlNode>], key: &str) -> bool {
    fields.iter().any(|f| f.wire == key)
}

/// Encodes an XML body. `null` is written as `xsi:nil="true"`.
/// Errors: the value does not encode.
pub fn xml_encode<T: Serialize + XmlShape>(v: &T) -> Result<Vec<u8>, ClientError> {
    Ok(encode::body(v, T::xml())?.into_bytes())
}

/// Encodes an XML body that is a list or a value.
///
/// The one field of `root`, `value`, is the items or the text of the root element.
/// Errors: the value does not encode.
pub fn xml_encode_root<T: Serialize + ?Sized>(v: &T, root: &'static XmlNode) -> Result<Vec<u8>, ClientError> {
    Ok(encode::body(&Root { value: v }, root)?.into_bytes())
}

/// A body that is a list or a value as the one field, `value`, of its root element.
#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct Root<T> {
    /// The items or the text.
    pub(crate) value: T,
}

/// Returns a form field sent as `application/xml`. In 3.2 "Parsing and Serializing" `extra: {info: abc}` becomes
/// `extra=<info>abc</info>`. The properties of an object are elements. The field itself gets no element. Its name is
/// the form key. Any other value is its escaped text.
pub(crate) fn xml_fields(v: &Value) -> Result<String, ClientError> {
    encode::fields(v)
}

/// Returns a multipart part declared `application/xml` that contains an object or a list. An example is `addresses` as
/// `application/xml; charset=utf-8` in 3.2 "Multipart Form with Encoding Objects". It is one document. Its root has
/// the name of the part.
#[cfg(feature = "base64")]
pub(crate) fn xml_document(root: &str, v: &Value) -> Result<Vec<u8>, ClientError> {
    encode::document(root, v).map(String::into_bytes)
}

/// Returns the reverse of [`xml_document`]. The children of the root become an object whatever the name of the root is.
#[cfg(feature = "base64")]
pub(crate) fn xml_document_value(bytes: &[u8]) -> Result<Value, String> {
    parse(std::str::from_utf8(bytes).map_err(|e| e.to_string())?, Role::Unshaped).map(Xml::into_value)
}

/// Returns the reverse of [`xml_fields`]. Elements become the properties of an object. Plain text becomes a string.
pub(crate) fn xml_fields_value(text: &str) -> Result<Value, String> {
    parse(&format!("<fields>{text}</fields>"), Role::Unshaped).map(Xml::into_value)
}

/// What an element becomes once it closes. The shape of its parent tells this when it opens. The decoder converts
/// each element as it closes. So the body is never stored as a tree of raw elements and as its value too.
#[derive(Clone, Copy)]
pub(crate) enum Role {
    /// An element its schema describes.
    Shaped(&'static XmlNode),
    /// An element that no schema describes. Its text or its attributes and children by name.
    Unshaped,
    /// The wrapping element of a `wrapped` list: its `item` children are the list.
    Wrapper(&'static XmlField<XmlNode>),
}

/// An element still open: what it has parsed so far. Names are local (prefixes dropped).
struct Open {
    name: String,
    role: Role,
    attrs: Vec<(String, String)>,
    /// Its children. Each one is already converted.
    children: Vec<(String, Xml)>,
    /// The names of its children: whether a field already has its element, without a scan of them.
    held: BTreeSet<String>,
    elements: Elements,
    text: String,
    /// The CDATA sections alone for a `nodeType: cdata` field. The text around them is not kept. That text is the
    /// formatting whitespace of a pretty-printed document.
    cdata: Option<String>,
    nil: bool,
}

/// Finds the field of the shape that a child element is: the first one in the order of the shape. An element scans
/// the fields for its first [`SCAN`] children. Past them a shape of more fields, each of its own element name, builds
/// an index once.
pub(crate) enum Elements {
    /// The children looked up so far.
    Scan(usize),
    /// The first field of each element name, and whether a `nodeType: none` field inlines elements.
    Index(BTreeMap<&'static str, usize>, bool),
    /// Two fields share an element name: they take its elements in the order of the shape.
    Shared,
}

impl Elements {
    pub(crate) const NEW: Self = Self::Scan(0);

    pub(crate) fn find(&mut self, node: &'static XmlNode, name: &str) -> Option<usize> {
        self.count(node);
        match self {
            Self::Index(index, _) => index.get(name).copied(),
            Self::Scan(_) | Self::Shared => node.fields.iter().position(|f| f.is_element() && element_name(f) == name),
        }
    }

    /// Returns the index when it alone says which field a child is, after one more lookup.
    fn indexed(&mut self, node: &'static XmlNode) -> Option<&BTreeMap<&'static str, usize>> {
        self.count(node);
        if let Self::Index(index, false) = self { Some(index) } else { None }
    }

    /// Counts one more lookup. Past [`SCAN`] of them a wide shape builds its index.
    fn count(&mut self, node: &'static XmlNode) {
        if let Self::Scan(looked) = self {
            *looked += 1;
            if *looked > SCAN && node.fields.len() > SCAN {
                *self = Self::index(node);
            }
        }
    }

    fn index(node: &'static XmlNode) -> Self {
        let mut index = BTreeMap::new();
        for (i, f) in node.fields.iter().enumerate().filter(|(_, f)| f.is_element()) {
            if index.insert(element_name(f), i).is_some() {
                return Self::Shared;
            }
        }
        Self::Index(index, node.fields.iter().any(XmlField::inline))
    }

    /// Whether the index alone says which field a child is: no `nodeType: none` field inlines elements.
    pub(crate) const fn inlined_none(&self) -> bool {
        matches!(self, Self::Index(_, false))
    }
}

/// Returns the name of the child elements of a field: the item of an unwrapped list, otherwise its own.
const fn element_name(f: &XmlField<XmlNode>) -> &'static str {
    if f.list() && !f.wrapped() { f.item } else { f.name }
}

/// Returns the role of a child named `name`. It comes from the shape of its parent and the children that it already
/// contains. A field gets the first element of its name because fields go in document order. A second one is an element
/// that no schema describes.
fn role_in(node: &'static XmlNode, name: &str, held: &BTreeSet<String>) -> Role {
    for f in node.fields {
        if f.attribute() || f.text() {
            continue;
        }
        if f.inline() {
            // `nodeType: none`: the object's fields are this element's children.
            if let Some(inner) = f.child.map(|c| c())
                && inner.fields.iter().any(|g| [g.name, g.item].contains(&name))
            {
                return role_in(inner, name, held);
            }
            continue;
        }
        if element_name(f) == name {
            return field_role(f, name, held);
        }
    }
    Role::Unshaped
}

/// Returns the role of a child named `name` that is the element of the field `f`. A field that is no unwrapped list
/// gets the first element of its name.
fn field_role(f: &'static XmlField<XmlNode>, name: &str, held: &BTreeSet<String>) -> Role {
    let shaped = f.child.map_or(Role::Unshaped, |c| Role::Shaped(c()));
    match (f.list(), f.wrapped()) {
        (true, false) => shaped,
        _ if held.contains(name) => Role::Unshaped,
        (true, true) => Role::Wrapper(f),
        (false, _) => shaped,
    }
}

/// Returns the role of a child named `name` of an open element.
fn child_role(parent: &mut Open, name: &str) -> Role {
    match parent.role {
        Role::Shaped(node) => match parent.elements.indexed(node) {
            Some(index) => {
                let f = index.get(name).and_then(|i| node.fields.get(*i));
                f.map_or(Role::Unshaped, |f| field_role(f, name, &parent.held))
            }
            None => role_in(node, name, &parent.held),
        },
        Role::Unshaped => Role::Unshaped,
        Role::Wrapper(f) => f.child.map_or(Role::Unshaped, |c| Role::Shaped(c())),
    }
}

/// Returns the value of an element that just closed.
fn close(e: Open) -> Xml {
    let Open { role, attrs, children, text, cdata, nil, elements, .. } = e;
    if nil {
        return Xml::Null;
    }
    match role {
        Role::Shaped(node) => {
            let claims = match &elements {
                Elements::Index(index, false) => Some(Claims::of(node, index, &children)),
                Elements::Scan(_) | Elements::Index(_, true) | Elements::Shared => None,
            };
            shaped(node, attrs, children.into_iter().map(Some).collect(), text, cdata.as_deref(), claims)
        }
        Role::Unshaped => unshaped(attrs, children, text),
        Role::Wrapper(f) => Xml::List(children.into_iter().filter(|(n, _)| n == f.item).map(|(_, v)| v).collect()),
    }
}

/// Returns an element that no schema describes. Its text or an object of its attributes and children by name.
fn unshaped(attrs: Vec<(String, String)>, children: Vec<(String, Xml)>, text: String) -> Xml {
    if children.is_empty() && attrs.is_empty() {
        return Xml::Text(text);
    }
    let mut o = Vec::with_capacity(attrs.len() + children.len());
    let attrs = attrs.into_iter().map(|(k, v)| (Cow::Owned(k), Xml::Text(v)));
    push_named(&mut o, attrs.chain(children.into_iter().map(|(name, v)| (Cow::Owned(name), v))));
    Xml::Obj(o)
}

/// Returns the value of an attribute field from the attributes of the element. In 3.2 "Handling `null` Values" an
/// omitted attribute is `null` where the schema allows it.
fn attribute_value(attrs: &mut [(String, String)], f: &XmlField<XmlNode>) -> Option<Xml> {
    match attrs.iter_mut().find(|(k, _)| k == f.name) {
        Some((_, v)) => Some(Xml::Text(std::mem::take(v))),
        None => f.nullable.then_some(Xml::Null),
    }
}

/// Returns the value of a child element for its field. `<related></related>` for a free-form object is `{}` and not
/// `""`.
fn element_value(v: Xml, f: &XmlField<XmlNode>) -> Xml {
    if f.object && matches!(&v, Xml::Text(s) if s.trim().is_empty()) { Xml::Obj(Vec::new()) } else { v }
}

/// The children that each field of an indexed shape claims, found in one walk over them: pairs of a field and a child
/// in the order of the fields, then of the children. A field that is no unwrapped list claims the first child of its
/// name.
struct Claims {
    pairs: Vec<(usize, usize)>,
    at: usize,
}

impl Claims {
    fn of(node: &XmlNode, index: &BTreeMap<&'static str, usize>, children: &[(String, Xml)]) -> Self {
        let mut claimed = vec![false; node.fields.len()];
        let mut pairs = vec![];
        for (j, (name, _)) in children.iter().enumerate() {
            let Some(&i) = index.get(name.as_str()) else { continue };
            let list = node.fields.get(i).is_some_and(|f| f.list() && !f.wrapped());
            if let Some(taken) = claimed.get_mut(i)
                && (list || !*taken)
            {
                *taken = true;
                pairs.push((i, j));
            }
        }
        pairs.sort_by_key(|(i, _)| *i);
        Self { pairs, at: 0 }
    }

    /// Takes the children that the field `i` claims. Every element field asks once, in the order of the fields: the
    /// pairs of the fields before `i` are already taken.
    fn take<'c>(
        &'c mut self,
        i: usize,
        children: &'c mut [Option<(String, Xml)>],
    ) -> impl Iterator<Item = (String, Xml)> + 'c {
        let rest = self.pairs.get(self.at..).unwrap_or_default();
        let claimed = rest.get(..rest.iter().take_while(|(f, _)| *f == i).count()).unwrap_or_default();
        self.at += claimed.len();
        claimed.iter().filter_map(|(_, j)| children.get_mut(*j)?.take())
    }
}

/// Returns the JSON model of an element that its schema describes. It comes from its converted children. A child leaves
/// the list when a field claims it. The ones left over are kept by name.
fn shaped(
    node: &XmlNode,
    mut attrs: Vec<(String, String)>,
    mut children: Vec<Option<(String, Xml)>>,
    text: String,
    cdata: Option<&str>,
    mut claims: Option<Claims>,
) -> Xml {
    let mut text = Some(text);
    let mut o: Vec<(Cow<'static, str>, Xml)> = Vec::with_capacity(node.fields.len());
    let named = |c: &Option<(String, Xml)>, own: &str| c.as_ref().is_some_and(|(n, _)| n == own);
    for (i, f) in node.fields.iter().enumerate() {
        if f.attribute() {
            if let Some(v) = attribute_value(&mut attrs, f) {
                o.push((Cow::Borrowed(f.wire), v));
            }
            continue;
        }
        if f.text() {
            // No text. An optional text field stays absent. A required one is empty.
            // A CDATA field is the content of its sections without the formatting around them.
            let t = text.take().map(|t| if f.cdata() { cdata.map_or(t, str::to_owned) } else { t }).unwrap_or_default();
            if f.required || !t.is_empty() {
                o.push((Cow::Borrowed(f.wire), Xml::Text(t)));
            }
            continue;
        }
        // `nodeType: none`: the object's fields are this element's children.
        if f.inline()
            && let Some(inner) = f.child.map(|c| c())
        {
            let belongs = |c: &Option<(String, Xml)>| {
                c.as_ref().is_some_and(|(n, _)| inner.fields.iter().any(|g| [g.name, g.item].contains(&n.as_str())))
            };
            let taken: Vec<Option<(String, Xml)>> =
                children.iter_mut().filter(|c| belongs(c)).map(Option::take).collect();
            // An inline object exists only through its fields.
            if !taken.is_empty() {
                let all = shaped(inner, attrs.clone(), taken, text.clone().unwrap_or_default(), cdata, None);
                let own = match all {
                    Xml::Obj(all) => all.into_iter().filter(|(k, _)| lists(inner.fields, k)).collect(),
                    Xml::Null | Xml::Text(_) | Xml::List(_) => Vec::new(),
                };
                o.push((Cow::Borrowed(f.wire), Xml::Obj(own)));
            }
            continue;
        }
        if f.list() && !f.wrapped() {
            let items: Vec<Xml> = match &mut claims {
                Some(claims) => claims.take(i, &mut children).map(|(_, v)| v).collect(),
                None => {
                    let named = children.iter_mut().filter(|c| named(c, f.item));
                    named.filter_map(Option::take).map(|(_, v)| v).collect()
                }
            };
            // An unwrapped empty list writes nothing. Absent means empty
            // when the property is required. Otherwise it means not given.
            if !items.is_empty() || f.required {
                o.push((Cow::Borrowed(f.wire), Xml::List(items)));
            }
        } else if let Some((_, v)) = match &mut claims {
            Some(claims) => claims.take(i, &mut children).next(),
            None => children.iter_mut().find(|c| named(c, f.name)).and_then(Option::take),
        } {
            // A wrapped list's wrapper already closed into its items.
            o.push((Cow::Borrowed(f.wire), if f.list() { v } else { element_value(v, f) }));
        }
    }
    push_named(&mut o, children.into_iter().flatten().map(|(name, v)| (Cow::Owned(name), v)));
    Xml::Obj(o)
}

/// Elements nested deeper than this make a body malformed.
pub(crate) const MAX_DEPTH: usize = 256;

/// Returns an element's local name (prefix dropped) and its attributes. `xmlns` declarations are left out and
/// `xsi:nil="true"` marks the element nil.
fn open(start: &BytesStart<'_>, role: Role) -> Result<Open, String> {
    let name = local(start.name());
    let mut e = Open {
        name,
        role,
        elements: Elements::NEW,
        attrs: vec![],
        children: vec![],
        held: BTreeSet::new(),
        text: String::new(),
        cdata: None,
        nil: false,
    };
    for a in start.attributes() {
        let a = a.map_err(|err| err.to_string())?;
        let key = a.key.as_ref();
        let value = a.normalized_value(XmlVersion::Implicit1_0).map_err(|err| err.to_string())?;
        if key.starts_with("xmlns") {
            continue;
        }
        if a.key.local_name().as_ref() == "nil" && value == "true" {
            e.nil = true;
        } else {
            e.attrs.push((local(a.key), value.into_owned()));
        }
    }
    Ok(e)
}

/// Returns the value of the root element of a document in the role `root`. It is converted element by element as each
/// one closes. Prologs, comments, processing instructions and DOCTYPEs are skipped.
pub(crate) fn parse(text: &str, root: Role) -> Result<Xml, String> {
    let mut reader = Reader::from_str(text);
    let mut stack: Vec<Open> = vec![];
    // A closed element goes to its parent or is the value of the document.
    let deliver = |stack: &mut Vec<Open>, mut e: Open| -> Option<Xml> {
        let name = std::mem::take(&mut e.name);
        let v = close(e);
        match stack.last_mut() {
            Some(parent) => {
                // Only the shape of a parent asks which names it holds.
                if matches!(parent.role, Role::Shaped(_)) && !parent.held.contains(&name) {
                    parent.held.insert(name.clone());
                }
                parent.children.push((name, v));
                None
            }
            None => Some(v),
        }
    };
    let role_of = |stack: &mut [Open], s: &BytesStart<'_>| match stack.last_mut() {
        Some(parent) => child_role(parent, s.local_name().as_ref()),
        None => root,
    };
    loop {
        let event = reader.read_event().map_err(|e| format!("at byte {}: {e}", reader.error_position()))?;
        let text_of = |stack: &mut Vec<Open>, s: &str| {
            if let Some(e) = stack.last_mut() {
                e.text.push_str(s);
            }
        };
        match event {
            Event::Start(s) => {
                if stack.len() >= MAX_DEPTH {
                    return Err(format!("elements nest deeper than {MAX_DEPTH}"));
                }
                let e = open(&s, role_of(&mut stack, &s))?;
                stack.push(e);
            }
            Event::Empty(s) => {
                let e = open(&s, role_of(&mut stack, &s))?;
                if let Some(root) = deliver(&mut stack, e) {
                    return Ok(root);
                }
            }
            Event::End(_) => {
                let e = stack.pop().ok_or("an end tag without a start")?;
                if let Some(root) = deliver(&mut stack, e) {
                    return Ok(root);
                }
            }
            Event::Text(t) => text_of(&mut stack, &t.xml_content(XmlVersion::Implicit1_0)),
            Event::CData(c) => {
                let s = c.xml_content(XmlVersion::Implicit1_0);
                if let Some(e) = stack.last_mut() {
                    e.cdata.get_or_insert_default().push_str(&s);
                }
                text_of(&mut stack, &s);
            }
            Event::GeneralRef(r) => {
                let name = r.xml_content(XmlVersion::Implicit1_0);
                // An entity a DTD would define stays as it is written.
                let resolved = match r.resolve_char_ref().map_err(|e| e.to_string())? {
                    Some(c) => c.to_string(),
                    None => resolve_predefined_entity(&name).map_or_else(|| format!("&{name};"), str::to_owned),
                };
                text_of(&mut stack, &resolved);
            }
            Event::Eof => {
                return Err(match stack.last() {
                    Some(e) => format!("`{}` is not closed", e.name),
                    None => "expected an element".to_owned(),
                });
            }
            Event::Comment(_) | Event::Decl(_) | Event::PI(_) | Event::DocType(_) => {}
        }
    }
}

/// A decoded XML element before it becomes its type. It is much smaller than a `serde_json::Value`, where each object
/// contains a map and every key is an allocation. Here the property names of a schema are borrowed and an object is a
/// list of its properties.
#[derive(Debug)]
pub(crate) enum Xml {
    Null,
    Text(String),
    List(Vec<Self>),
    Obj(Vec<(Cow<'static, str>, Self)>),
}

impl Xml {
    /// Returns the same value as a `serde_json::Value`: what a deserializer decodes where `Xml` has no shortcut.
    pub(crate) fn into_value(self) -> Value {
        match self {
            Self::Null => Value::Null,
            Self::Text(s) => Value::String(s),
            Self::List(items) => Value::Array(items.into_iter().map(Self::into_value).collect()),
            Self::Obj(props) => {
                let mut o = Map::new();
                for (k, v) in props {
                    push_multi(&mut o, k.into_owned(), v.into_value());
                }
                Value::Object(o)
            }
        }
    }
}

/// Names an object this small are scanned for; past it an index finds them.
const SCAN: usize = 8;

/// Adds properties to an object. A name that it already has gets one more value and its values become a list. This
/// is what [`push_multi`] does for a `Value`. An index finds the names once the object is past [`SCAN`]. So an element
/// with many attributes or children of its own costs linear time, and a small one no index.
fn push_named(o: &mut Vec<(Cow<'static, str>, Xml)>, props: impl IntoIterator<Item = (Cow<'static, str>, Xml)>) {
    let mut at: Option<BTreeMap<Cow<'static, str>, usize>> = None;
    for (key, v) in props {
        if at.is_none() && o.len() >= SCAN {
            at = Some(o.iter().enumerate().map(|(i, (k, _))| (k.clone(), i)).collect());
        }
        let found = match &at {
            Some(index) => index.get(&key).copied(),
            None => o.iter().position(|(k, _)| *k == key),
        };
        match found {
            Some(i) => match &mut o[i].1 {
                Xml::List(items) => items.push(v),
                existing @ (Xml::Null | Xml::Text(_) | Xml::Obj(_)) => {
                    let prev = std::mem::replace(existing, Xml::Null);
                    *existing = Xml::List(vec![prev, v]);
                }
            },
            None => {
                if let Some(index) = &mut at {
                    index.insert(key.clone(), o.len());
                }
                o.push((key, v));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// A form field sent as XML: each property is an element, a list repeats its element, and the field decodes back
    /// with its text as text. A field of plain text is its escaped text.
    #[test]
    fn xml_fields_decode_back_as_text() {
        let text = super::xml_fields(&json!({"info": "a & b", "n": 3, "tags": ["x", "y"]})).unwrap();
        assert_eq!(text, "<info>a &amp; b</info><n>3</n><tags>x</tags><tags>y</tags>");
        let back = super::xml_fields_value(&text).unwrap();
        assert_eq!(back, json!({"info": "a & b", "n": "3", "tags": ["x", "y"]}), "XML has no numbers");
        assert_eq!(super::xml_fields_value("a &amp; b").unwrap(), json!("a & b"));
    }

    /// A document that no schema describes: attributes and children by name, a repeated child as a list, the prolog
    /// and comments skipped. Whatever the root is called.
    #[cfg(feature = "base64")]
    #[test]
    fn an_unshaped_document_is_an_object_of_its_root() {
        let text = br#"<?xml version="1.0"?><!-- c --><any id="7"><name>Acacia</name><tag>x</tag><tag>y</tag></any>"#;
        let value = super::xml_document_value(text).unwrap();
        assert_eq!(value, json!({"id": "7", "name": "Acacia", "tag": ["x", "y"]}));
        let error = super::xml_document_value(b"<a><b></a>").unwrap_err();
        assert!(error.starts_with("at byte 6:"), "{error}");
    }

    /// A multipart part sent as XML is one document whose root has the name of the part.
    #[cfg(feature = "base64")]
    #[test]
    fn a_part_is_a_document_named_after_it() {
        let doc = super::xml_document("address", &json!({"city": "Bern", "lines": ["a", "b"]})).unwrap();
        let text = String::from_utf8(doc).unwrap();
        assert!(text.ends_with("<address><city>Bern</city><lines>a</lines><lines>b</lines></address>"), "{text}");
        assert_eq!(super::xml_document_value(text.as_bytes()).unwrap(), json!({"city": "Bern", "lines": ["a", "b"]}));
    }

    use super::{Placement, XmlField, XmlNode};

    fn leak(name: String) -> &'static str {
        Box::leak(name.into_boxed_str())
    }

    /// The element `k` with `fields`, for as long as the test runs.
    fn node(fields: Vec<XmlField<XmlNode>>) -> &'static XmlNode {
        Box::leak(Box::new(XmlNode { name: "k", namespace: "", prefix: "", fields: fields.leak() }))
    }

    fn decoded(node: &'static XmlNode, text: &str) -> serde_json::Value {
        super::parse(text, super::Role::Shaped(node)).unwrap().into_value()
    }

    /// A shape wider than `SCAN` fields builds its index after `SCAN` lookups, not before. A shape of `SCAN` fields
    /// always scans.
    #[test]
    fn only_a_wide_shape_indexes_and_only_after_scan_lookups() {
        use super::{Elements, SCAN};
        let indexed = |width: usize, lookups: usize| {
            let node = node((0..width).map(|i| XmlField::new(leak(format!("f{i}")))).collect());
            let mut elements = Elements::NEW;
            for _ in 0..lookups {
                elements.find(node, "f0");
            }
            matches!(elements, Elements::Index(..))
        };
        assert!(!indexed(SCAN + 1, SCAN));
        assert!(indexed(SCAN + 1, SCAN + 1));
        assert!(!indexed(SCAN, SCAN + 1));
    }

    static CHILD: XmlNode = XmlNode {
        name: "id",
        namespace: "",
        prefix: "",
        fields: &[XmlField { placement: Placement::List, item: "tag", ..XmlField::new("tags") }],
    };

    static INNER: XmlNode = XmlNode {
        name: "inner",
        namespace: "",
        prefix: "",
        fields: &[XmlField { name: "a", ..XmlField::new("alpha") }],
    };

    /// A small shape scans its fields. An attribute is no element of its name. A second element of a field is no
    /// field. An empty element is empty text. An inline object keeps only its own fields.
    #[test]
    fn a_scanned_shape_gives_each_field_its_element() {
        let node = node(vec![
            XmlField { placement: Placement::Attribute, ..XmlField::new("id") },
            XmlField { name: "id", child: Some(|| &CHILD), ..XmlField::new("ref") },
            XmlField { placement: Placement::Wrapped, item: "i", ..XmlField::new("w") },
            XmlField::new("n"),
            XmlField { placement: Placement::Inline, child: Some(|| &INNER), ..XmlField::new("held") },
        ]);
        let text = r#"<k id="7"><id><tag>x</tag></id><w><i>1</i></w><w><i>2</i></w><n></n><a>1</a><a>2</a></k>"#;
        assert_eq!(
            decoded(node, text),
            json!({"id": "7", "ref": {"tags": ["x"]}, "w": ["1", {"i": "2"}], "n": "", "held": {"alpha": "1"}})
        );
    }

    /// A wide shape finds the elements of its fields in its index, as a scan does: a list takes all of its items, any
    /// other field its first element, and a field without elements none.
    #[test]
    fn an_indexed_shape_gives_each_field_its_elements() {
        let mut fields: Vec<XmlField<XmlNode>> = (0..9).map(|i| XmlField::new(leak(format!("f{i}")))).collect();
        fields.push(XmlField { placement: Placement::List, item: "tag", ..XmlField::new("tags") });
        fields.push(XmlField { name: "a", ..XmlField::new("alpha") });
        let text = concat!(
            "<k><f1>1</f1><tag>x</tag><tag>y</tag><a>1</a><a>2</a>",
            "<f2>2</f2><f3>3</f3><f4>4</f4><f5>5</f5><f6>6</f6></k>"
        );
        assert_eq!(
            decoded(node(fields), text),
            json!({
                "f1": "1", "tags": ["x", "y"], "alpha": "1", "a": "2",
                "f2": "2", "f3": "3", "f4": "4", "f5": "5", "f6": "6"
            })
        );
    }
}
