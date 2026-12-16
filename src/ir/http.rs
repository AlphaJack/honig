//! HTTP operations. There is one per (path, method) with typed params, bodies and responses.

use std::collections::{BTreeMap, BTreeSet};

use honig::__private::{class, reason};
use honig::http::{Method, StatusCode};
use serde_json::Value;

use super::media::{MediaKind, XmlRoot, limits_text, sequence_kind, unchecked_keywords, xml_root, xml_ty};
use super::names::{Name, reserved, unique, unique_sorted};
use super::refs::resolve_value;
use super::security::{SecurityScheme, requirements};
use super::types::{Builder, Leaf, Ty, TypeId, TypeSpace, doc_of};
use crate::json;
use crate::json::pointer;
use crate::json::{escape_token, join};
use crate::requirement::Requirement;

mod encoding;
use encoding::{positional_encoding, property_encoding};
mod header_name;
pub(crate) use header_name::HeaderName;
mod links;
mod not_modified;
pub(crate) mod servers;

/// Parameter location.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Location {
    /// `in: path`.
    Path,
    /// `in: query`.
    Query,
    /// 3.2: the whole query string as one value.
    QueryString,
    /// `in: header`.
    Header,
    /// `in: cookie`.
    Cookie,
    /// A header of one `multipart/form-data` part (`encoding.<property>.headers`).
    Part,
}

impl Location {
    /// Returns the location that the `in` value `name` refers to.
    pub(crate) fn of(name: &str) -> Option<Self> {
        match name {
            "path" => Some(Self::Path),
            "query" => Some(Self::Query),
            "querystring" => Some(Self::QueryString),
            "header" => Some(Self::Header),
            "cookie" => Some(Self::Cookie),
            _ => None,
        }
    }

    /// Do `a` and `b` name one parameter here? A header name ignores ASCII case (RFC 9110 section 5.1, OAS 3.2
    /// section 3.2). Any other name does not.
    pub(crate) fn same_name(self, a: &str, b: &str) -> bool {
        if self == Self::Header { a.eq_ignore_ascii_case(b) } else { a == b }
    }
}

/// Parameter encoding style.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Style {
    /// `simple`: `a,b`.
    Simple,
    /// `label`: `.a.b`.
    Label,
    /// `matrix`: `;id=a`.
    Matrix,
    /// `form`: `id=a,b` or `id=a&id=b`.
    Form,
    /// `spaceDelimited`: `id=a%20b`.
    SpaceDelimited,
    /// `pipeDelimited`: `id=a|b`.
    PipeDelimited,
    /// `deepObject`: `id[key]=value`.
    DeepObject,
    /// `cookie` (3.2): RFC 6265 with no percent-encoding.
    Cookie,
    /// Swagger 2.0 `collectionFormat: tsv` (kept as `x-collection-format`): `id=a%09b`.
    TabDelimited,
}

/// One parameter of an operation.
#[derive(Debug, Clone)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "`explode`, `allowReserved`, `allowEmptyValue` and `deprecated` are independent OpenAPI fields"
)]
pub(crate) struct Param {
    /// Field name.
    pub name: Name,
    /// Name on the wire.
    pub wire: String,
    /// Where it travels.
    pub location: Location,
    /// Type, already `Option` when not required.
    pub ty: Ty,
    /// Effective style (defaults applied).
    pub style: Style,
    /// Effective `explode`.
    pub explode: bool,
    /// `allowReserved`: reserved characters are sent unencoded.
    pub allow_reserved: bool,
    /// Parameter declared with `content`: the value is encoded with that media type.
    pub content: Option<MediaKind>,
    /// `description`.
    pub doc: Option<String>,
    /// Validation keywords of the parameter's schema.
    pub constraints: crate::ir::types::Constraints,
    /// Documented examples: (JSON pointer, value).
    pub examples: Vec<(Pointer, Value)>,
    /// `allowEmptyValue` (2.0/3.x query): `?flag` with no value is meaningful.
    pub allow_empty: bool,
    /// `deprecated: true`.
    pub deprecated: bool,
    /// `default` (literal) of an optional parameter: `ty` is a plain `T` and
    /// the server fills it in when the request leaves it out.
    pub default: Option<Value>,
    /// [`Location::Part`]: the multipart property whose part carries the header.
    pub part: Option<String>,
    /// Examples with both `dataValue` and `serializedValue` (3.2) as
    /// (JSON pointer, value, the value as sent on the wire).
    pub serialized: Vec<(Pointer, Value, String)>,
}

/// The keywords of a sequential body as a whole. It may arrive an item at a time: they are checked as it does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ItemLimits {
    /// `minItems`.
    pub min: Option<u64>,
    /// `maxItems`.
    pub max: Option<u64>,
    /// `uniqueItems`.
    pub unique: bool,
}

impl ItemLimits {
    /// Is there anything to check?
    pub(crate) fn is_empty(self) -> bool {
        self == Self::default()
    }
}

/// One media type of a body.
#[derive(Debug, Clone)]
pub(crate) struct Content {
    /// The declared media type (may be a range like `image/*`).
    pub media: String,
    /// The Media Type Object's `description` (3.2).
    pub doc: Option<String>,
    /// How the body is encoded.
    pub kind: MediaKind,
    /// The type of the body (for sequences: a list of items).
    pub ty: Ty,
    /// The root element of an XML body that is a list or a value.
    pub xml: Option<XmlRoot>,
    /// Variant name when several media types are declared.
    pub variant: Name,
    /// Multipart / form: `encoding.<property>.contentType` per property.
    /// Positional multipart: `("0", ..)` per `prefixEncoding` entry and `("*", ..)`
    /// for `itemEncoding`. Also `("prefix", n)` when the body is `(P0, .., Vec<Item>)`.
    pub encoding: Vec<(String, String)>,
    /// A response body: sequential ones may be streamed by the server.
    pub response: bool,
    /// Positional multipart `(P0, .., Vec<Item>)`: the number of fixed parts.
    pub positional_prefix: Option<usize>,
    /// Documented examples of this media type as (JSON pointer, value).
    pub examples: Vec<(Pointer, Value)>,
    /// Form fields with an `encoding` `style`/`explode`/`allowReserved` as
    /// (property, style, explode, allowReserved, shape: `Array`/`Object`/`Prim`).
    pub form_styles: Vec<(String, Style, bool, bool, &'static str)>,
    /// The examples of an XML media type with both a `dataValue` and its encoded form (`serializedValue` or an
    /// `externalValue` file) as (JSON pointer, value, XML text). A generated test decodes one into the other.
    pub serialized: Vec<(Pointer, Value, String)>,
    /// `multipart/form-data` properties whose schema says `contentEncoding: base64`: each part goes out base64
    /// with `Content-Transfer-Encoding: base64` (3.2: the two are equivalent).
    pub transfer: Vec<String>,
    /// A sequence (JSON Lines, JSON text sequences, SSE): `minItems`, `maxItems` and `uniqueItems` of its `schema`.
    pub item_limits: ItemLimits,
}

impl Content {
    /// Returns a sequential body typed `runtime::Items<T>`. Items are streamed out. For a request they are decoded as
    /// they arrive.
    pub(crate) fn streams(&self) -> bool {
        self.kind.is_sequence() && matches!(self.ty, Ty::Vec(_))
    }
}

/// A request body.
#[derive(Debug, Clone)]
pub(crate) struct Body {
    /// `requestBody.required`.
    pub required: bool,
    /// One entry per declared media type.
    pub contents: Vec<Content>,
    /// `requestBody.description`.
    pub doc: Option<String>,
}

/// The status codes a response covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Status {
    /// One status code.
    Code(u16),
    /// `2XX` to `Range(2)`
    Range(u16),
    /// Any status not otherwise listed.
    Default,
}

/// Returns the codes of the range `n`XX: `2` gives 200 to 299.
pub(crate) const fn range_codes(n: u16) -> std::ops::Range<u16> {
    n * 100..n * 100 + 100
}

/// How a response header writes its value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HeaderCodec {
    /// Style `simple`, also for a `content` media type other than JSON and linkset (`text/plain`).
    Simple {
        /// `explode`: objects as `k=v,k2=v2` instead of `k,v,k2,v2`.
        explode: bool,
    },
    /// Declared with `content` (a JSON media type): the value is JSON text.
    Json,
    /// Declared with `application/linkset` `content` (a `Link` header, RFC 9264). The value is its linkset model.
    Linkset,
}

/// One documented response.
#[derive(Debug, Clone)]
pub(crate) struct ResponseHeader {
    /// Field name.
    pub name: Name,
    /// Header name.
    pub wire: HeaderName,
    /// Type, already `Option` when not required.
    pub ty: Ty,
    /// How the value is written in the header.
    pub codec: HeaderCodec,
    /// `description`.
    pub doc: Option<String>,
    /// `deprecated: true`.
    pub deprecated: bool,
    /// Documented examples: (JSON pointer, value).
    pub examples: Vec<(Pointer, Value)>,
}

/// One documented response.
#[derive(Debug, Clone)]
pub(crate) struct Resp {
    /// Which status codes select it.
    pub status: Status,
    /// Variant name in the operation's `Response` enum.
    pub variant: Name,
    /// One entry per declared media type.
    pub contents: Vec<Content>,
    /// Declared headers, `Content-Type` excluded.
    pub headers: Vec<ResponseHeader>,
    /// `description`.
    pub doc: Option<String>,
    /// `links`: follow-up operations fed from this exchange.
    pub links: Vec<Link>,
    /// The `components/responses` entry that it is by name. Every operation that uses it shares its body type.
    pub shared: Option<Name>,
}

/// The first status code that is a success.
const SUCCESS_FROM: u16 = 200;
/// The first status code past the successes.
const SUCCESS_TO: u16 = 300;

impl Resp {
    /// Is it a success: a code from 200 to 299 or the `2XX` range? `default` is not: it stands for every status not
    /// listed.
    pub(crate) fn is_success(&self) -> bool {
        matches!(self.status, Status::Code(c) if (SUCCESS_FROM..SUCCESS_TO).contains(&c))
            || self.status == Status::Range(2)
    }

    /// Returns where the response sorts: explicit codes, then ranges and then `default`.
    pub(crate) const fn order(&self) -> (u8, u16) {
        match self.status {
            Status::Code(c) => (0, c),
            Status::Range(n) => (1, n),
            Status::Default => (2, 0),
        }
    }
}

/// A response link: values for another operation's parameters.
#[derive(Debug, Clone)]
pub(crate) struct Link {
    /// Key in the response's `links`.
    pub name: String,
    /// `description`.
    pub doc: Option<String>,
    /// The linked operation.
    pub target: LinkTarget,
    /// (parameter name that may be `path.`-qualified, runtime expression or constant).
    pub params: Vec<(String, Value)>,
    /// `requestBody`: runtime expression or constant for the linked body.
    pub request_body: Option<Value>,
    /// `server.url`: where the linked operation is served if not on the servers of the API.
    pub server: Option<String>,
}

/// How a link refers to its operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LinkTarget {
    /// `operationId`.
    Id(String),
    /// `operationRef` as a pointer into the document.
    Pointer(Pointer),
}

/// One operation: a method on a path.
#[derive(Debug, Clone)]
#[expect(clippy::struct_field_names, reason = "`operation_id` is the OpenAPI field it stores")]
pub(crate) struct Operation {
    /// Name that is unique in the API.
    pub name: Name,
    /// HTTP method. It is uppercase for fixed fields and as written for `additionalOperations`.
    pub method: Method,
    /// Path template such as `/orders/{id}`.
    pub path: String,
    /// Description or summary.
    pub doc: Option<String>,
    /// `deprecated: true`.
    pub deprecated: bool,
    /// Parameters with the path-level ones merged in.
    pub params: Vec<Param>,
    /// The request body if there is one.
    pub body: Option<Body>,
    /// Responses: explicit codes, then ranges and then default.
    pub responses: Vec<Resp>,
    /// Alternatives (OR) of scheme sets (AND). Empty = no auth.
    pub security: Vec<Vec<Requirement>>,
    /// Where the operation comes from.
    pub kind: OpKind,
    /// `operationId`.
    pub operation_id: Option<String>,
    /// `tags` in order.
    pub tags: Vec<String>,
    /// The `servers` of the operation or else of its path item. Empty means the servers of the API.
    pub servers: Vec<crate::ir::Server>,
    /// Pointer to the operation object.
    pub pointer: Pointer,
}

/// Returns every requirement that `ops` declare.
pub(crate) fn declared<'a>(ops: impl Iterator<Item = &'a Operation>) -> impl Iterator<Item = &'a Requirement> {
    ops.flat_map(|o| o.security.iter().flatten())
}

impl Operation {
    /// Returns every media type of its request body and responses.
    pub(crate) fn contents(&self) -> impl Iterator<Item = &Content> {
        self.body.iter().flat_map(|b| &b.contents).chain(self.responses.iter().flat_map(|r| &r.contents))
    }
}

/// Where an operation is declared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OpKind {
    /// Under `paths`: the API serves it.
    Path,
    /// Under `webhooks`: the API sends it to a subscriber's URL.
    Webhook {
        /// Key in `webhooks`.
        name: String,
    },
    /// Under an operation's `callbacks`: the API sends it after that operation.
    Callback {
        /// The operation declaring the callback.
        parent: Name,
        /// Key in `callbacks`.
        name: String,
        /// Runtime expression of the target URL such as `{$request.body#/callbackUrl}`.
        expression: String,
    },
}

/// The API's HTTP side.
#[derive(Debug, Clone)]
pub(crate) struct Http {
    /// Every operation in document order.
    pub operations: Vec<Operation>,
    /// The `GET` of each WebSocket handshake: the path items of `components/pathItems` that
    /// [`HANDSHAKE`](crate::asyncapi::ws::HANDSHAKE) marks.
    pub handshakes: Vec<Operation>,
}

impl Http {
    /// Builds every operation; `schemes` are the ones its `security` may refer to.
    pub(crate) fn build(b: &mut Builder<'_>, schemes: &[SecurityScheme]) -> Self {
        Self { operations: operations(b, schemes), handshakes: handshakes(b) }
    }

    /// Returns every operation and every handshake.
    pub(crate) fn all(&self) -> impl Iterator<Item = &Operation> {
        self.operations.iter().chain(&self.handshakes)
    }

    /// Returns every operation and every handshake, to change.
    pub(crate) fn all_mut(&mut self) -> impl Iterator<Item = &mut Operation> {
        self.operations.iter_mut().chain(&mut self.handshakes)
    }

    /// Writes each named type that has a type in `targets` as that type.
    pub(crate) fn inline(&mut self, targets: &[Option<Ty>]) {
        for op in self.all_mut() {
            let bodies = op.body.iter_mut().flat_map(|b| b.contents.iter_mut()).map(|c| &mut c.ty);
            let responses = op
                .responses
                .iter_mut()
                .flat_map(|r| r.contents.iter_mut().map(|c| &mut c.ty).chain(r.headers.iter_mut().map(|h| &mut h.ty)));
            for t in op.params.iter_mut().map(|p| &mut p.ty).chain(bodies).chain(responses) {
                crate::ir::types::inline(t, targets);
            }
        }
    }

    /// Returns the types that requests carry: each parameter and each body.
    pub(crate) fn request_types(&self) -> impl Iterator<Item = &Ty> {
        let params = self.all().flat_map(|op| &op.params).map(|p| &p.ty);
        params.chain(self.operations.iter().flat_map(|op| op.body.iter().flat_map(|b| &b.contents)).map(|c| &c.ty))
    }

    /// Requests carry the request types of `readOnly` / `writeOnly` schemas. `request_of` maps each type to its
    /// request type if it has one.
    pub(crate) fn use_request_types(&mut self, request_of: &[Option<TypeId>]) {
        for op in self.all_mut() {
            for p in &mut op.params {
                p.ty = TypeSpace::request_ty(&p.ty, request_of);
            }
            for c in op.body.iter_mut().flat_map(|b| b.contents.iter_mut()) {
                c.ty = TypeSpace::request_ty(&c.ty, request_of);
            }
        }
    }
}

use crate::json::Pointer;
use crate::spec::METHODS;

fn operations(b: &mut Builder<'_>, schemes: &[SecurityScheme]) -> Vec<Operation> {
    let root = b.doc.root.clone();
    let global_security = root.get("security").cloned();
    let mut ops = vec![];
    let mut taken = b.reserved_operations.clone();
    let mut owners = BTreeMap::new();
    let mut found = vec![];
    if let Some(Value::Object(paths)) = root.get("paths") {
        for (path, _) in paths.iter().filter(|(k, _)| !k.starts_with("x-")) {
            found.extend(methods_of(b, path, &join(&Pointer::from_escaped("/paths"), path), &OpKind::Path, false));
        }
    }
    // Webhooks: path items keyed by name. The API sends them to subscribers.
    if let Some(Value::Object(hooks)) = root.get("webhooks") {
        for (name, _) in hooks.iter().filter(|(k, _)| !k.starts_with("x-")) {
            let kind = OpKind::Webhook { name: name.clone() };
            found.extend(methods_of(b, "", &join(&Pointer::from_escaped("/webhooks"), name), &kind, false));
        }
    }
    build_all(b, found, &mut ops, &mut taken, &mut owners, global_security.as_ref(), schemes);
    let callbacks = callback_items(b, &root, &ops);
    let shared = shared_callbacks(callbacks.iter().map(|(_, kind)| kind));
    let mut found = vec![];
    for (ptr, kind) in &callbacks {
        let qualified = matches!(kind, OpKind::Callback { name, .. } if shared.contains(name.as_str()));
        found.extend(methods_of(b, "", ptr, kind, qualified));
    }
    build_all(b, found, &mut ops, &mut taken, &mut owners, global_security.as_ref(), schemes);
    one_operation_per_hook(b, &ops);
    links::links_name_parameters(b, &ops);
    ops
}

/// Returns the `GET` of each path item of `components/pathItems` that [`HANDSHAKE`](crate::asyncapi::ws::HANDSHAKE)
/// marks, named after its key and `socket`. An address parameter keeps the `default` of its schema.
fn handshakes(b: &mut Builder<'_>) -> Vec<Operation> {
    let root = b.doc.root.clone();
    let items = root.pointer("/components/pathItems").and_then(Value::as_object).into_iter().flatten();
    items
        .filter_map(|(key, item)| {
            let path = item.get(crate::asyncapi::ws::HANDSHAKE)?.as_str()?;
            let (op, name) = (item.get("get")?, Name::new(key).and(&Name::new("socket")));
            let item_ptr = join(&Pointer::from_escaped("/components/pathItems"), key);
            let op_ptr = join(&item_ptr, "get");
            let site = Site {
                name: &name,
                method: &Method::GET,
                path,
                op,
                op_ptr: &op_ptr,
                shared: None,
                item_ptr: &item_ptr,
            };
            let mut handshake = operation(b, &site, None, &[]);
            // A client may leave out an address parameter with a `default`: the address carries the default then.
            for p in handshake.params.iter_mut().filter(|p| p.location == Location::Path) {
                let (wire, path) = (Value::from(p.wire.as_str()), Value::from("path"));
                let declared =
                    json::array(op, "parameters").find(|d| d.get("name") == Some(&wire) && d.get("in") == Some(&path));
                p.default = declared.and_then(|d| d.get("schema")).and_then(crate::ir::types::literal_default);
            }
            Some(handshake)
        })
        .collect()
}

/// An operation found in the description, before it gets its Rust name.
struct Found {
    path: String,
    kind: OpKind,
    method: Method,
    op_ptr: Pointer,
    item_ptr: Pointer,
    shared: Option<Value>,
    base: Name,
    wire: (usize, String),
}

/// Returns the operations of the path item at `item_ptr`, in the order of `METHODS` and then `additionalOperations`.
fn methods_of(b: &Builder<'_>, path: &str, item_ptr: &Pointer, kind: &OpKind, qualified: bool) -> Vec<Found> {
    let Some((item, item_ptr)) = resolve_obj(b, item_ptr) else { return vec![] };
    let fixed =
        METHODS.iter().filter(|m| item.get(**m).is_some()).map(|m| (m.to_ascii_uppercase(), join(&item_ptr, m)));
    let extra = item
        .get("additionalOperations")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|extra| extra.keys().map(|k| (k.clone(), join(&join(&item_ptr, "additionalOperations"), k))));
    // A fixed field is the method in uppercase. A key that is no method the validator refused at its pointer.
    let methods: Vec<(Method, Pointer)> =
        fixed.chain(extra).filter_map(|(m, ptr)| Some((Method::from_bytes(m.as_bytes()).ok()?, ptr))).collect();
    let one_method = methods.len() == 1;
    let shared = item.get("parameters").cloned();
    methods
        .into_iter()
        .map(|(method, op_ptr)| {
            let id = pointer(&b.doc.root, &op_ptr).and_then(|op| op.get("operationId")).and_then(Value::as_str);
            let wire = id.map_or_else(|| unnamed(kind, path, method.as_str(), one_method, qualified), str::to_owned);
            Found {
                path: path.to_owned(),
                kind: kind.clone(),
                base: Name::new(&wire),
                wire: (wire.len(), wire),
                method,
                op_ptr,
                item_ptr: item_ptr.clone(),
                shared: shared.clone(),
            }
        })
        .collect()
}

/// Builds each found operation. Names that clash are numbered in the sorted order of their wire names, so a reorder
/// of the description changes no name, and each numbered name warns at its operation.
fn build_all(
    b: &mut Builder<'_>,
    found: Vec<Found>,
    ops: &mut Vec<Operation>,
    taken: &mut BTreeSet<String>,
    owners: &mut BTreeMap<String, Pointer>,
    global_security: Option<&Value>,
    schemes: &[SecurityScheme],
) {
    let group = found.iter().map(|f| (f.base.clone(), (f.wire.clone(), f.op_ptr.clone()))).collect();
    let names = unique_sorted(group, taken);
    for (f, name) in found.iter().zip(&names) {
        if name.key() == f.base.key() {
            owners.insert(f.base.key(), f.op_ptr.clone());
        }
    }
    for (f, name) in found.into_iter().zip(names) {
        if let Some(other) = owners.get(&f.base.key()).filter(|_| name.key() != f.base.key()) {
            b.diags.warning(
                &f.op_ptr,
                format!(
                    "this operation and `{other}` map to the same item in Rust: it is `{}` and the other keeps `{}`. \
                     Give one a distinct `operationId`",
                    name.snake(),
                    f.base.snake()
                ),
            );
        }
        let op = pointer(&b.doc.root, &f.op_ptr).cloned().unwrap_or_default();
        let security = op.get("security").or(global_security);
        let site = Site {
            name: &name,
            method: &f.method,
            path: &f.path,
            op: &op,
            op_ptr: &f.op_ptr,
            shared: f.shared.as_ref(),
            item_ptr: &f.item_ptr,
        };
        let mut built = operation(b, &site, security, schemes);
        built.kind = f.kind;
        ops.push(built);
    }
}

/// Returns the name of an operation without an `operationId`. A path operation is named after its method and path. A
/// webhook or callback is named after itself, and its method joins only when it has two. A callback that another
/// operation declares under the same name (`qualified`) starts with its operation.
fn unnamed(kind: &OpKind, path: &str, method: &str, one_method: bool, qualified: bool) -> String {
    let method = method.to_lowercase();
    let verb = if one_method { "" } else { method.as_str() };
    match kind {
        OpKind::Path => format!("{method} {path}"),
        OpKind::Callback { parent, name, .. } if qualified => format!("{} {name} {verb}", parent.words().join(" ")),
        OpKind::Webhook { name } | OpKind::Callback { name, .. } => format!("{name} {verb}"),
    }
}

/// Returns the names of the callbacks that two or more operations declare. Such a callback is named after its
/// operation too.
pub(crate) fn shared_callbacks<'a>(kinds: impl IntoIterator<Item = &'a OpKind>) -> BTreeSet<&'a str> {
    let mut parents: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for kind in kinds {
        if let OpKind::Callback { parent, name, .. } = kind {
            parents.entry(name.as_str()).or_default().insert(parent.key());
        }
    }
    parents.into_iter().filter(|(_, p)| p.len() > 1).map(|(name, _)| name).collect()
}

/// Reports a webhook, or a callback of one operation, with the name and the method of an earlier one: a server routes
/// them by both. Callbacks of two operations may share a name.
fn one_operation_per_hook(b: &mut Builder<'_>, ops: &[Operation]) {
    let mut seen: BTreeMap<(Option<String>, &str, &str), &str> = BTreeMap::new();
    for op in ops {
        let (parent, name) = match &op.kind {
            OpKind::Path => continue,
            OpKind::Webhook { name } => (None, name.as_str()),
            OpKind::Callback { parent, name, .. } => (Some(parent.key()), name.as_str()),
        };
        if let Some(first) = seen.insert((parent, name, op.method.as_str()), op.pointer.as_str()) {
            b.diags.error(
                &op.pointer,
                format!("`{} {name}` is also described by `{first}`: a server answers with the first", op.method),
            );
        }
    }
}

/// Returns callbacks: per path operation a map of runtime expressions to path
/// items. Returns (path item pointer, kind) for each.
fn callback_items(b: &Builder<'_>, root: &Value, ops: &[Operation]) -> Vec<(Pointer, OpKind)> {
    let mut callbacks = vec![];
    for op in ops.iter().filter(|op| matches!(op.kind, OpKind::Path)) {
        let Some(Value::Object(cbs)) = pointer(root, &op.pointer).and_then(|o| o.get("callbacks")).cloned() else {
            continue;
        };
        for (cb_name, _) in cbs.iter().filter(|(k, _)| !k.starts_with("x-")) {
            let cb_ptr = join(&join(&op.pointer, "callbacks"), cb_name);
            let Some((Value::Object(exprs), cb_ptr)) = resolve_obj(b, &cb_ptr) else { continue };
            for expression in exprs.keys().filter(|k| !k.starts_with("x-")) {
                let kind =
                    OpKind::Callback { parent: op.name.clone(), name: cb_name.clone(), expression: expression.clone() };
                callbacks.push((join(&cb_ptr, expression), kind));
            }
        }
    }
    callbacks
}

fn resolve_obj(b: &Builder<'_>, ptr: &Pointer) -> Option<(Value, Pointer)> {
    let v = pointer(&b.doc.root, ptr)?.clone();
    // Path items merge sibling fields over the referenced item.
    b.doc.follow_refs(v, ptr.clone(), |own, target| {
        if let (Value::Object(t), Value::Object(own)) = (target, own) {
            for (k, val) in own {
                if k != "$ref" {
                    t.insert(k.clone(), val.clone());
                }
            }
        }
    })
}

/// Returns the `summary` and `description` of an operation's path item.
fn path_item_doc(b: &Builder<'_>, site: &Site<'_>) -> Option<String> {
    let item = resolve_obj(b, site.item_ptr).map(|(v, _)| v)?;
    let text = |k: &str| item.get(k).and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty()).map(String::from);
    match (text("summary"), text("description")) {
        (Some(s), Some(d)) => Some(format!("{s}\n\n{d}")),
        (s, d) => s.or(d),
    }
}

/// Where an operation lives in the document.
struct Site<'a> {
    name: &'a Name,
    method: &'a Method,
    path: &'a str,
    op: &'a Value,
    op_ptr: &'a Pointer,
    shared: Option<&'a Value>,
    item_ptr: &'a Pointer,
}

fn operation(b: &mut Builder<'_>, site: &Site<'_>, security: Option<&Value>, schemes: &[SecurityScheme]) -> Operation {
    let prefix = site.name.clone();
    let op = site.op;
    let mut params = params(b, site, &prefix);
    let parts = part_headers(b, site, &prefix, &params);
    params.extend(parts);
    let mut servers: Vec<crate::ir::Server> = op
        .get("servers")
        .or_else(|| pointer(&b.doc.root, site.item_ptr).and_then(|i| i.get("servers")))
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(servers::server).collect())
        .unwrap_or_default();
    if servers.len() > 1 {
        servers::name_servers(b, &mut servers, &join(site.op_ptr, "servers"));
    }
    Operation {
        name: site.name.clone(),
        method: site.method.clone(),
        path: site.path.to_owned(),
        doc: crate::ir::types::with_external_docs(
            crate::ir::types::text_of(op)
                .or_else(|| op.get("summary").and_then(Value::as_str).map(String::from))
                // The path item's summary and description apply to all its operations.
                .or_else(|| path_item_doc(b, site)),
            op,
        ),
        deprecated: op.get("deprecated") == Some(&Value::Bool(true)),
        body: body(b, site, &prefix),
        responses: not_modified::with_not_modified(
            &params,
            responses(b, site, &prefix),
            status_name(StatusCode::NOT_MODIFIED.as_u16()),
        ),
        params,
        security: requirements(security, schemes),
        kind: OpKind::Path,
        operation_id: op.get("operationId").and_then(Value::as_str).map(String::from),
        tags: json::array(op, "tags").filter_map(Value::as_str).map(String::from).collect(),
        servers,
        pointer: site.op_ptr.to_owned(),
    }
}

/// Returns the type, `content` media type and constraints of a parameter. They come from
/// the schema that describes the value. That is `schema` or the schema of the one media type
/// under `content`. Its `$ref` (3.2 `components.mediaTypes`) is followed.
fn param_value(
    b: &mut Builder<'_>,
    p: &Value,
    pptr: &Pointer,
    hint: &Name,
) -> (Ty, Option<MediaKind>, crate::ir::types::Constraints) {
    let media = p.get("content").and_then(Value::as_object).and_then(|c| c.iter().next()).and_then(|(media, m)| {
        let (m, mptr) = resolve_value(b, m, &join(&join(pptr, "content"), media))?;
        Some((media.clone(), m, mptr))
    });
    let content_schema = media.as_ref().and_then(|(_, m, mptr)| Some((m.get("schema")?, join(mptr, "schema"))));
    let constraints = (p.get("schema").map(|s| (s, join(pptr, "schema"))).or(content_schema))
        .map(|(s, at)| b.constraints(s, &at))
        .unwrap_or_default();
    match &media {
        Some((media, m, mptr)) => {
            let s = json::schema(m);
            (b.ty(&s, &join(mptr, "schema"), hint), Some(MediaKind::of(media)), constraints)
        }
        None => {
            let s = json::schema(p);
            (b.ty(&s, &join(pptr, "schema"), hint), None, constraints)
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
    if wire.eq_ignore_ascii_case("authorization") && json::flag(param, "required") {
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
        param.get("name").and_then(Value::as_str)
    }
    let location = second.get("in").and_then(Value::as_str).and_then(Location::of);
    first.get("in") == second.get("in")
        && match (name(first), name(second), location) {
            (Some(first_name), Some(second_name), Some(location)) => location.same_name(first_name, second_name),
            _ => first.get("name") == second.get("name"),
        }
}

fn params(b: &mut Builder<'_>, site: &Site<'_>, prefix: &Name) -> Vec<Param> {
    let mut raw: Vec<(Value, Pointer)> = vec![];
    let lists = [
        (site.op.get("parameters"), join(site.op_ptr, "parameters")),
        (site.shared, join(site.item_ptr, "parameters")),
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
        let wire = p.get("name").and_then(Value::as_str).unwrap_or("param").to_owned();
        let location = p.get("in").and_then(Value::as_str).and_then(Location::of).unwrap_or(Location::Query);
        if location == Location::Header && ignored_header(b, &wire, &p, &pptr) {
            continue;
        }
        // A parameter of `components/parameters` gets its type name as a component schema does: after its key and not
        // after the first operation that uses it.
        let hint = match pptr.component_key("parameters") {
            Some(key) => Name::new(&key),
            None => prefix.and(&Name::new(&wire)),
        };
        let (ty, content, constraints) = param_value(b, &p, &pptr, &hint);
        let style = match p.get("x-collection-format").and_then(Value::as_str) {
            Some("tsv") => Style::TabDelimited,
            Some("ssv") => Style::SpaceDelimited,
            Some("pipes") => Style::PipeDelimited,
            _ => style_of(p.get("style").and_then(Value::as_str), location),
        };
        let explode = p.get("explode").and_then(Value::as_bool).unwrap_or(matches!(style, Style::Form | Style::Cookie));
        let required = location == Location::Path || json::flag(&p, "required");
        let default =
            p.get("schema").and_then(crate::ir::types::literal_default).filter(|_| !required && b.literal_type(&ty));
        out.push(Param {
            name: Name::new(&wire),
            wire,
            location,
            ty: if required || default.is_some() { ty } else { ty.option() },
            style,
            explode,
            allow_reserved: p.get("allowReserved").and_then(Value::as_bool).unwrap_or(false),
            content,
            doc: json::string(&p, "description"),
            constraints,
            examples: param_examples(b, &p, &pptr),
            allow_empty: p.get("allowEmptyValue") == Some(&Value::Bool(true)),
            deprecated: p.get("deprecated") == Some(&Value::Bool(true)),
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
fn part_headers(b: &mut Builder<'_>, site: &Site<'_>, prefix: &Name, params: &[Param]) -> Vec<Param> {
    let mut out = vec![];
    let Some((rb, rbptr)) =
        site.op.get("requestBody").and_then(|rb| resolve_value(b, rb, &join(site.op_ptr, "requestBody")))
    else {
        return out;
    };
    let Some(Value::Object(content)) = rb.get("content") else { return out };
    let Some((media, m)) = content.iter().find(|(m, _)| MediaKind::of(m) == MediaKind::Multipart) else { return out };
    // With other media types the body may not be multipart: the headers may be absent.
    let only = content.len() == 1;
    let Some((m, mptr)) = resolve_value(b, m, &join(&join(&rbptr, "content"), media)) else { return out };
    let Some(Value::Object(encoding)) = m.get("encoding") else { return out };
    let mut taken: BTreeSet<String> = params.iter().map(|p| p.name.key()).chain([Name::new("body").key()]).collect();
    for (prop, e) in encoding {
        let Some(Value::Object(hs)) = e.get("headers") else { continue };
        let eptr = join(&join(&mptr, "encoding"), prop);
        // `Content-Type` is `encoding.contentType`'s; `Content-Disposition` is Honig's.
        for (hname, h) in hs
            .iter()
            .filter(|(n, _)| !n.eq_ignore_ascii_case("content-type") && !n.eq_ignore_ascii_case("content-disposition"))
        {
            let Some((h, hptr)) = resolve_value(b, h, &join(&join(&eptr, "headers"), hname)) else { continue };
            let s = json::schema(&h);
            let ty = b.ty(&s, &join(&hptr, "schema"), &prefix.and(&Name::new(prop)).and(&Name::new(hname)));
            let required = only && json::flag(&h, "required");
            out.push(Param {
                name: Name::new(&format!("{prop}_{hname}")),
                wire: hname.clone(),
                location: Location::Part,
                ty: if required { ty } else { ty.option() },
                style: Style::Simple,
                explode: h.get("explode").and_then(Value::as_bool).unwrap_or(false),
                allow_reserved: false,
                content: None,
                doc: json::string(&h, "description"),
                constraints: h.get("schema").map(|s| b.constraints(s, &join(&hptr, "schema"))).unwrap_or_default(),
                examples: examples_of(b, &h, &hptr, false),
                allow_empty: false,
                deprecated: h.get("deprecated") == Some(&Value::Bool(true)),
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
    if let Some(d) = p.get("schema").and_then(|s| s.get("default")) {
        out.push((join(&join(ptr, "schema"), "default"), d.clone()));
    }
    out
}

/// Returns the documented examples of a parameter or media type as (JSON pointer, value).
///
/// Reads `example` and `examples` (Example Objects with `$ref`s followed). 3.2
/// `dataValue` wins over `value`. For a JSON media type (`json: true`)
/// `serializedValue` and an `externalValue` file (relative to the
/// description) are parsed as JSON.
pub(crate) fn examples_of(b: &mut Builder<'_>, obj: &Value, ptr: &Pointer, json: bool) -> Vec<(Pointer, Value)> {
    let mut out = vec![];
    if let Some(v) = obj.get("example") {
        out.push((join(ptr, "example"), v.clone()));
    }
    if let Some(Value::Object(m)) = obj.get("examples") {
        for (k, e) in m {
            let at = join(&join(ptr, "examples"), k);
            let Some((e, _)) = resolve_value(b, e, &at) else { continue };
            if let Some(v) = e.get("dataValue").or_else(|| e.get("value")) {
                out.push((at, v.clone()));
            } else if let Some(text) = e.get("serializedValue").and_then(Value::as_str).filter(|_| json) {
                match serde_json::from_str(text) {
                    Ok(v) => out.push((join(&at, "serializedValue"), v)),
                    Err(err) => b.diags.warning(
                        join(&at, "serializedValue"),
                        format!("`serializedValue` is not JSON: {err}. Fix the value"),
                    ),
                }
            } else if let Some(uri) = e.get("externalValue").and_then(Value::as_str).filter(|_| json) {
                let at = join(&at, "externalValue");
                let read = b.doc.externals.get(uri).cloned().unwrap_or_else(|| Err(format!("`{uri}` was not loaded")));
                let parsed =
                    read.and_then(|t| serde_json::from_str(&t).map_err(|err| format!("`{uri}` is not JSON: {err}")));
                match parsed {
                    Ok(v) => out.push((at, v)),
                    Err(err) => b.diags.warning(&at, format!("example not checked: {err}. Fix `externalValue`")),
                }
            }
        }
    }
    out
}

/// Examples of a parameter or header that give both `dataValue` and
/// `serializedValue` as (JSON pointer, value, encoded form).
fn serialized_of(b: &Builder<'_>, obj: &Value, ptr: &Pointer) -> Vec<(Pointer, Value, String)> {
    let Some(Value::Object(m)) = obj.get("examples") else { return vec![] };
    m.iter()
        .filter_map(|(k, e)| {
            let at = join(&join(ptr, "examples"), k);
            let (e, _) = resolve_value(b, e, &at)?;
            let data = e.get("dataValue")?.clone();
            if let Some(wire) = e.get("serializedValue").and_then(Value::as_str) {
                return Some((join(&at, "serializedValue"), data, wire.to_owned()));
            }
            // The encoded form in a file of its own (`./examples/orders.xml`). It was loaded with the document.
            let uri = e.get("externalValue")?.as_str()?;
            let text = b.doc.externals.get(uri)?.as_ref().ok()?.clone();
            Some((join(&at, "externalValue"), data, text))
        })
        .collect()
}

/// Returns form fields whose `encoding` sets `style`, `explode` or `allowReserved`
/// with the shape of their property schema.
fn form_styles(
    b: &Builder<'_>,
    media_obj: &Value,
    schema: Option<&Value>,
    mptr: &Pointer,
) -> Vec<(String, Style, bool, bool, &'static str)> {
    media_obj
        .get("encoding")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(_, e)| e.get("style").is_some() || e.get("explode").is_some() || e.get("allowReserved").is_some())
        .map(|(prop, e)| {
            let style = if e.get("x-collection-format").and_then(Value::as_str) == Some("tsv") {
                Style::TabDelimited
            } else {
                style_of(e.get("style").and_then(Value::as_str), Location::Query)
            };
            let explode = e.get("explode").and_then(Value::as_bool).unwrap_or(style == Style::Form);
            let ps = schema
                .and_then(|sc| resolve_value(b, sc, mptr))
                .and_then(|(sc, _)| sc.pointer(&format!("/properties/{}", escape_token(prop))).cloned())
                .and_then(|ps| resolve_value(b, &ps, mptr))
                .map(|(ps, _)| ps);
            let shape = match ps.as_ref().and_then(|ps| ps.get("type")).and_then(Value::as_str) {
                Some("array") => "Array",
                Some("object") => "Object",
                _ => "Primitive",
            };
            (prop.clone(), style, explode, e.get("allowReserved").and_then(Value::as_bool).unwrap_or(false), shape)
        })
        .collect()
}

fn style_of(style: Option<&str>, location: Location) -> Style {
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

fn body(b: &mut Builder<'_>, site: &Site<'_>, prefix: &Name) -> Option<Body> {
    let rb = site.op.get("requestBody")?;
    let (rb, rbptr) = resolve_value(b, rb, &join(site.op_ptr, "requestBody"))?;
    let contents = contents(b, &rb, &rbptr, &prefix.and(&Name::new("Body")));
    if contents.is_empty() {
        return None;
    }
    Some(Body { required: json::flag(&rb, "required"), contents, doc: json::string(&rb, "description") })
}

/// Returns `default`, `2XX` or `404`. Anything else is not a response key.
fn status_of(code: &str) -> Option<Status> {
    if code == "default" {
        return Some(Status::Default);
    }
    if let Ok(c) = code.parse::<u16>() {
        return Some(Status::Code(c));
    }
    let digit = code.strip_suffix("XX").or_else(|| code.strip_suffix("xx"))?;
    (digit.len() == 1).then(|| digit.parse().ok().map(Status::Range)).flatten()
}

/// Returns the `links` of a response with `$ref`s followed. Links without a local target are dropped.
fn links(b: &Builder<'_>, r: &Value, rptr: &Pointer) -> Vec<Link> {
    let Some(Value::Object(ls)) = r.get("links") else { return vec![] };
    ls.iter()
        .filter(|(k, _)| !k.starts_with("x-"))
        .filter_map(|(name, l)| {
            let (l, _) = resolve_value(b, l, &join(&join(rptr, "links"), name))?;
            let target = if let Some(id) = l.get("operationId").and_then(Value::as_str) {
                LinkTarget::Id(id.to_owned())
            } else {
                let r = l.get("operationRef").and_then(Value::as_str)?;
                LinkTarget::Pointer(Pointer::from_escaped(json::percent_decode(b.doc.local_pointer(r)?.as_str())))
            };
            let params = match l.get("parameters") {
                Some(Value::Object(ps)) => ps.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
                _ => vec![],
            };
            Some(Link {
                name: name.clone(),
                doc: doc_of(&l),
                target,
                params,
                request_body: l.get("requestBody").cloned(),
                server: l.pointer("/server/url").and_then(Value::as_str).map(String::from),
            })
        })
        .collect()
}

/// Returns responses: explicit codes, then ranges and then default. `responses` is optional since 3.1. Without any
/// there is one `default` without a body. The handler then picks the status.
fn responses(b: &mut Builder<'_>, site: &Site<'_>, prefix: &Name) -> Vec<Resp> {
    let mut out = vec![];
    let rs = site.op.get("responses").and_then(Value::as_object);
    let mut taken = BTreeSet::new();
    for (code, r) in rs.into_iter().flatten().filter(|(k, _)| !k.starts_with("x-")) {
        let Some(status) = status_of(code) else { continue };
        let Some((r, rptr)) = resolve_value(b, r, &join(&join(site.op_ptr, "responses"), code)) else { continue };
        let variant = match status {
            Status::Code(c) => status_name(c),
            Status::Range(n) => range_name(n),
            Status::Default => Name::new("Default"),
        };
        let variant = unique(variant, &mut taken);
        let mut contents = contents(b, &r, &rptr, &prefix.and(&variant));
        for c in &mut contents {
            c.response = true;
        }
        let headers = response_headers(b, &r, &rptr, &prefix.and(&variant));
        // 3.2 `summary` leads; `description` follows as the body of the doc.
        let text = |k: &str| json::string(&r, k);
        let doc = match (text("summary"), text("description")) {
            (Some(s), Some(d)) if !d.is_empty() && d != s => Some(format!("{s}\n\n{d}")),
            (Some(s), _) => Some(s),
            (None, d) => d,
        };
        let links = links(b, &r, &rptr);
        let shared = rptr.component_key("responses").map(|n| Name::new(&n));
        out.push(Resp { status, variant, contents, headers, doc, links, shared });
    }
    if out.is_empty() {
        let variant = Name::new("Default");
        out.push(Resp {
            status: Status::Default,
            variant,
            contents: vec![],
            headers: vec![],
            doc: None,
            links: vec![],
            shared: None,
        });
    }
    out.sort_by_key(Resp::order);
    out
}

fn response_headers(b: &mut Builder<'_>, r: &Value, rptr: &Pointer, prefix: &Name) -> Vec<ResponseHeader> {
    let mut taken = reserved(&["status", "body"]);
    let mut out = vec![];
    let Some(Value::Object(hs)) = r.get("headers") else { return out };
    for (hname, h) in hs.iter().filter(|(n, _)| !n.eq_ignore_ascii_case("content-type")) {
        let Some((h, hptr)) = resolve_value(b, h, &join(&join(rptr, "headers"), hname)) else { continue };
        // `content` (one media type) instead of `schema`. The header carries
        // the encoding of that media type typed by its schema. JSON is
        // written as JSON text. Other media types (`text/plain`) carry the
        // text of the value itself as the `simple` style does.
        let media = h.get("content").and_then(Value::as_object).and_then(|m| m.iter().next()).and_then(|(m, mo)| {
            let (mo, mptr) = resolve_value(b, mo, &join(&join(&hptr, "content"), m))?;
            Some((m.clone(), mo, mptr))
        });
        let codec = match media.as_ref().map(|(m, ..)| MediaKind::of(m)) {
            Some(MediaKind::Json) => HeaderCodec::Json,
            Some(MediaKind::Linkset) => HeaderCodec::Linkset,
            Some(_) | None => {
                HeaderCodec::Simple { explode: h.get("explode").and_then(Value::as_bool).unwrap_or(false) }
            }
        };
        let (s, sptr) = match &media {
            Some((_, mo, mptr)) => (json::schema(mo), join(mptr, "schema")),
            None => (json::schema(&h), join(&hptr, "schema")),
        };
        let required = json::flag(&h, "required");
        let ty = b.ty(&s, &sptr, &prefix.and(&Name::new(hname)));
        out.push(ResponseHeader {
            name: Name::new(hname),
            wire: HeaderName::new(hname),
            ty: if required { ty } else { ty.option() },
            codec,
            doc: json::string(&h, "description"),
            deprecated: h.get("deprecated") == Some(&Value::Bool(true)),
            examples: examples_of(b, &h, &hptr, false),
        });
    }
    let names =
        unique_sorted(out.iter().map(|x| (x.name.clone(), (x.wire.len(), x.wire.to_string()))).collect(), &mut taken);
    for (x, n) in out.iter_mut().zip(names) {
        x.name = n;
    }
    out
}

/// Returns the variant name of a status code: its RFC 9110 reason phrase (`NotFound`), or `Status{code}` for a code
/// without one.
fn status_name(c: u16) -> Name {
    Name::new(&reason(c).map_or_else(|| format!("Status{c}"), str::to_owned))
}

/// Returns the variant name of a `nXX` range: its class (`ClientError`).
fn range_name(n: u16) -> Name {
    Name::new(&class(n).map_or_else(|| format!("Status{n}XX"), str::to_owned))
}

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
    let props = schema.and_then(|sc| resolve_value(b, sc, mptr)).and_then(|(sc, _)| sc.get("properties").cloned());
    for (prop, ps) in props.as_ref().and_then(Value::as_object).into_iter().flatten() {
        let Some((ps, _)) = resolve_value(b, ps, mptr) else { continue };
        if let Some(media) = ps.get("contentMediaType").and_then(Value::as_str)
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

fn contents(b: &mut Builder<'_>, holder: &Value, ptr: &Pointer, hint: &Name) -> Vec<Content> {
    let Some(Value::Object(content)) = holder.get("content") else { return vec![] };
    let mut out = vec![];
    let variants = media_variants(content);
    for (media, media_obj) in content {
        let Some((media_obj, mptr)) = resolve_value(b, media_obj, &join(&join(ptr, "content"), media)) else {
            continue;
        };
        let item_schema = media_obj.get("itemSchema");
        let schema = media_obj.get("schema");
        let mut kind = sequence_kind(b, MediaKind::of(media), item_schema.is_some(), &mptr, media);
        unchecked_keywords(b, kind, schema, &join(&mptr, "schema"), media);
        let schema_ty =
            |b: &mut Builder<'_>| schema.map_or(Ty::Leaf(Leaf::Any), |s| b.ty(s, &join(&mptr, "schema"), hint));
        let item_hint = hint.and(&Name::new("Item"));
        let mut open_prefix = None;
        let ty = match kind {
            MediaKind::Text if limits_text(schema) => schema_ty(b),
            MediaKind::Text => Ty::Leaf(Leaf::String),
            MediaKind::Bytes => Ty::Leaf(Leaf::Bytes),
            MediaKind::JsonLines | MediaKind::JsonSeq | MediaKind::Sse => {
                let item_ty = match (item_schema, schema.and_then(|s| s.get("items"))) {
                    (Some(item), _) => b.ty(item, &join(&mptr, "itemSchema"), &item_hint),
                    (None, Some(items)) => b.ty(items, &join(&join(&mptr, "schema"), "items"), &item_hint),
                    // Before 3.2 (no `itemSchema`) the item type is in `schema`. A non-array schema describes one item.
                    (None, None) => match schema.map(|s| b.ty(s, &join(&mptr, "schema"), &item_hint)) {
                        Some(Ty::Vec(item)) => *item,
                        Some(item) => item,
                        None => Ty::Leaf(Leaf::Any),
                    },
                };
                Ty::Vec(Box::new(if kind == MediaKind::Sse { fields_if_any(item_ty) } else { item_ty }))
            }
            MediaKind::Json | MediaKind::Linkset => schema_ty(b),
            MediaKind::Multipart => match schema.and_then(|s| binary_parts(s, &media_obj)) {
                Some(s) => fields_if_any(b.ty(&s, &join(&mptr, "schema"), hint)),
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
            doc: json::string(&media_obj, "description"),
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
            item_limits: item_limits(b, kind, schema, &join(&mptr, "schema")),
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
    let Some((schema, _)) = media_obj.get("schema").and_then(|s| resolve_value(b, s, &join(mptr, "schema"))) else {
        return vec![];
    };
    schema
        .get("properties")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(_, p)| {
            let p = resolve_value(b, p, &Pointer::root()).map_or_else(|| (*p).clone(), |(v, _)| v);
            p.get("contentEncoding").and_then(Value::as_str) == Some("base64")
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
    let props = schema.get("properties")?.as_object()?;
    let binary = |prop: &str| {
        let ct = media_obj.pointer(&format!("/encoding/{}/contentType", escape_token(prop))).and_then(Value::as_str);
        ct.is_none_or(all_binary)
    };
    let bytes = || serde_json::json!({"type": "string", "contentMediaType": "application/octet-stream"});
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
        } else if p.get("type").and_then(Value::as_str) == Some("array") && p.get("items").is_some_and(is_empty_schema)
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
    let (item_schema, schema) = (media_obj.get("itemSchema"), media_obj.get("schema"));
    // A part with an empty schema is `application/octet-stream` (Encoding Object defaults) unless its encoding
    // says JSON or text. So it is bytes, as the streaming and byte-range examples of 3.2 send images and video.
    let part = |b: &mut Builder<'_>, s: &Value, at: &Pointer, name: &Name, enc: Option<&Value>| {
        let ct = enc.and_then(|e| e.get("contentType")).and_then(Value::as_str);
        let binary = ct.is_none_or(all_binary);
        if binary && is_empty_schema(s) { Ty::Leaf(Leaf::Binary) } else { b.ty(s, at, name) }
    };
    if let Some(item) = item_schema {
        let ty = part(b, item, &join(mptr, "itemSchema"), &hint.and(&Name::new("Item")), media_obj.get("itemEncoding"));
        return (Some(Ty::Vec(Box::new(ty))), None);
    }
    let Some(s) = schema else { return (None, None) };
    let Some((sv, sptr)) = resolve_value(b, s, &join(mptr, "schema")) else { return (None, None) };
    if let (Some(Value::Array(prefix)), Some(items)) = (sv.get("prefixItems"), sv.get("items"))
        && *items != Value::Bool(false)
    {
        let encodings = media_obj.get("prefixEncoding").and_then(Value::as_array);
        let mut tys: Vec<Ty> = prefix
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let at = join(&join(&sptr, "prefixItems"), &i.to_string());
                part(b, p, &at, &hint.and(&Name::new(&format!("Part{i}"))), encodings.and_then(|e| e.get(i)))
            })
            .collect();
        let item = part(b, items, &join(&sptr, "items"), &hint.and(&Name::new("Item")), media_obj.get("itemEncoding"));
        tys.push(Ty::Vec(Box::new(item)));
        return (Some(Ty::Tuple(tys)), Some(prefix.len()));
    }
    let ty = b.ty(s, &join(mptr, "schema"), hint);
    (matches!(ty, Ty::Vec(_) | Ty::Tuple(_)).then_some(ty), None)
}

fn media_variant(media: &str) -> String {
    let m = media.split(';').next().unwrap_or(media);
    match m {
        "*/*" => "Any".into(),
        _ => m.rsplit('/').next().unwrap_or(m).replace(['+', '.', '-', '*'], " "),
    }
}

#[cfg(test)]
mod tests;
