//! HTTP operations. There is one per (path, method) with typed params, bodies and responses.

use std::collections::{BTreeMap, BTreeSet};

use honig::http::{Method, StatusCode};
use serde_json::Value;

use super::media::{MediaKind, XmlRoot};
use super::names::{Name, unique_sorted};
use super::refs::resolve_value;
use super::security::{SecurityScheme, requirements};
use super::types::{Builder, Ty, TypeId, TypeSpace};
use crate::json;
use crate::json::pointer;
use crate::json::{Fields, Member, join};
use crate::requirement::Requirement;

mod contents;
mod encoding;
mod examples;
mod header_name;
pub(crate) use header_name::HeaderName;
mod links;
mod not_modified;
mod params;
mod responses;
pub(crate) mod servers;
use contents::contents;
use params::{name_params, params, part_headers};
use responses::{responses, status_name};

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

    /// Is it a multipart body some of whose parts list several media types (`contentType: "image/png, image/jpeg"`)?
    pub(crate) fn lists_part_types(&self) -> bool {
        self.kind.is_multipart() && self.encoding.iter().any(|(_, ct)| ct.contains(','))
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
    /// Declared with `application/linkset` `content`: `runtime::linkset_header` decodes it.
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

    /// Returns the media types of the success responses in the order of the description as (media type, variant name).
    /// `Accept` chooses among them.
    pub(crate) fn produces(&self) -> Vec<(&str, &Name)> {
        let mut out: Vec<(&str, &Name)> = vec![];
        for c in self.responses.iter().filter(|r| r.is_success()).flat_map(|r| &r.contents) {
            if !out.iter().any(|(m, _)| *m == c.media) {
                out.push((&c.media, &c.variant));
            }
        }
        out
    }

    /// Does `Params` carry the response media type (`media_type`)? Only with two or more to choose from.
    pub(crate) fn chooses_media(&self) -> bool {
        self.produces().len() > 1
    }

    /// Does `Params` carry `part_types`: a request body that [`lists_part_types`](Content::lists_part_types)?
    pub(crate) fn chooses_part_types(&self) -> bool {
        self.body.as_ref().is_some_and(|b| b.contents.iter().any(Content::lists_part_types))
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
    /// [`HANDSHAKE`](crate::ir::messaging::HANDSHAKE) marks.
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

    /// Calls [`inline`](super::types::inline) on the type of every body, header and parameter.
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
    let global_security = root.keyword(Member::Security).cloned();
    let mut ops = vec![];
    let mut taken = b.reserved_operations.clone();
    let mut owners = BTreeMap::new();
    let mut found = vec![];
    if let Some(Value::Object(paths)) = root.keyword(Member::Paths) {
        for (path, _) in paths.iter().filter(|(k, _)| !k.starts_with("x-")) {
            found.extend(methods_of(b, path, &join(&Pointer::from_escaped("/paths"), path), &OpKind::Path, false));
        }
    }
    // Webhooks: path items keyed by name. The API sends them to subscribers.
    if let Some(Value::Object(hooks)) = root.keyword(Member::Webhooks) {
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

/// Returns the `GET` of each path item of `components/pathItems` that [`HANDSHAKE`](crate::ir::messaging::HANDSHAKE)
/// marks, named after its key and `socket`. An address parameter keeps the `default` of its schema.
fn handshakes(b: &mut Builder<'_>) -> Vec<Operation> {
    let root = b.doc.root.clone();
    let items = root.pointer("/components/pathItems").and_then(Value::as_object).into_iter().flatten();
    items
        .filter_map(|(key, item)| {
            let path = item.get(crate::ir::messaging::HANDSHAKE)?.as_str()?;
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
                let declared = json::array(op, Member::Parameters)
                    .find(|d| d.keyword(Member::Name) == Some(&wire) && d.keyword(Member::In) == Some(&path));
                p.default =
                    declared.and_then(|d| d.keyword(Member::Schema)).and_then(crate::ir::types::literal_default);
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
    let extra = item.keyword(Member::AdditionalOperations).and_then(Value::as_object).into_iter().flat_map(|extra| {
        extra.keys().map(|k| (k.clone(), join(&join(&item_ptr, Member::AdditionalOperations.as_str()), k)))
    });
    // A fixed field is the method in uppercase. A key that is no method the validator refused at its pointer.
    let methods: Vec<(Method, Pointer)> =
        fixed.chain(extra).filter_map(|(m, ptr)| Some((Method::from_bytes(m.as_bytes()).ok()?, ptr))).collect();
    let one_method = methods.len() == 1;
    let shared = item.keyword(Member::Parameters).cloned();
    methods
        .into_iter()
        .map(|(method, op_ptr)| {
            let id =
                pointer(&b.doc.root, &op_ptr).and_then(|op| op.keyword(Member::OperationId)).and_then(Value::as_str);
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

/// Builds each found operation. Each name that [`unique_sorted`] numbers warns at its operation.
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
        let security = op.keyword(Member::Security).or(global_security);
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
        let Some(Value::Object(cbs)) = pointer(root, &op.pointer).and_then(|o| o.keyword(Member::Callbacks)).cloned()
        else {
            continue;
        };
        for (cb_name, _) in cbs.iter().filter(|(k, _)| !k.starts_with("x-")) {
            let cb_ptr = join(&join(&op.pointer, Member::Callbacks.as_str()), cb_name);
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
                if Member::of(k) != Some(Member::Ref) {
                    t.insert(k.clone(), val.clone());
                }
            }
        }
    })
}

/// Returns the `summary` and `description` of an operation's path item.
fn path_item_doc(b: &Builder<'_>, site: &Site<'_>) -> Option<String> {
    let item = resolve_obj(b, site.item_ptr).map(|(v, _)| v)?;
    let text = |k| item.keyword(k).and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty()).map(String::from);
    match (text(Member::Summary), text(Member::Description)) {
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
    let parts = part_headers(b, site, &prefix);
    params.extend(parts);
    let mut servers: Vec<crate::ir::Server> = op
        .keyword(Member::Servers)
        .or_else(|| pointer(&b.doc.root, site.item_ptr).and_then(|i| i.keyword(Member::Servers)))
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(servers::server).collect())
        .unwrap_or_default();
    if servers.len() > 1 {
        servers::name_servers(b, &mut servers, &join(site.op_ptr, Member::Servers.as_str()));
    }
    let mut operation = Operation {
        name: site.name.clone(),
        method: site.method.clone(),
        path: site.path.to_owned(),
        doc: crate::ir::types::with_external_docs(
            crate::ir::types::text_of(op)
                .or_else(|| op.keyword(Member::Summary).and_then(Value::as_str).map(String::from))
                // The path item's summary and description apply to all its operations.
                .or_else(|| path_item_doc(b, site)),
            op,
        ),
        deprecated: op.keyword(Member::Deprecated) == Some(&Value::Bool(true)),
        body: body(b, site, &prefix),
        responses: not_modified::with_not_modified(
            &params,
            responses(b, site, &prefix),
            status_name(StatusCode::NOT_MODIFIED.as_u16()),
        ),
        params,
        security: requirements(security, schemes),
        kind: OpKind::Path,
        operation_id: op.keyword(Member::OperationId).and_then(Value::as_str).map(String::from),
        tags: json::array(op, Member::Tags).filter_map(Value::as_str).map(String::from).collect(),
        servers,
        pointer: site.op_ptr.to_owned(),
    };
    name_params(&mut operation);
    operation
}

fn body(b: &mut Builder<'_>, site: &Site<'_>, prefix: &Name) -> Option<Body> {
    let rb = site.op.keyword(Member::RequestBody)?;
    let (rb, rbptr) = resolve_value(b, rb, &join(site.op_ptr, Member::RequestBody.as_str()))?;
    let contents = contents(b, &rb, &rbptr, &prefix.and(&Name::new("Body")));
    if contents.is_empty() {
        return None;
    }
    Some(Body { required: json::flag(&rb, Member::Required), contents, doc: json::string(&rb, Member::Description) })
}

#[cfg(test)]
mod tests;
