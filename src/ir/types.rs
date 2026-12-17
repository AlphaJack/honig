//! Schema to type graph.
//!
//! Works on the bundled 3.2 document as a JSON value. Every named type is
//! a `TypeDef`; field and parameter types are `Ty` expressions over them.

mod build;
mod cycles;
mod rewrite;

use build::kind_in;
pub(crate) use build::{Builder, doc_of, literal_default, text_of, with_external_docs};
pub(crate) use build::{binary_media, is_annotation_only, string_format};

pub(crate) use cycles::{all_refs, def_types, inline, on_cycle, scc};
use cycles::{direction, map_kind, map_named};

use std::collections::BTreeSet;

use serde_json::Value;

use super::names::{Name, unique};
use crate::json::Pointer;

/// `$ref` and alias chains followed before giving up: a chain may loop.
pub(crate) const MAX_ALIAS_HOPS: usize = 32;

/// Index of a named type in a `TypeSpace`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct TypeId(usize);

impl TypeId {
    /// Returns the position of the type in [`TypeSpace::defs`], for a table with one entry per type.
    pub(crate) const fn index(self) -> usize {
        self.0
    }
}

/// An integer type by its width and sign.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Int {
    /// A signed 8-bit integer (`format: int8`).
    I8,
    /// A signed 16-bit integer (`format: int16`).
    I16,
    /// A signed 32-bit integer (`format: int32`).
    I32,
    /// A signed 64-bit integer: any other `integer`.
    I64,
    /// An unsigned 8-bit integer (`format: uint8`).
    U8,
    /// An unsigned 16-bit integer (`format: uint16`).
    U16,
    /// An unsigned 32-bit integer (`format: uint32`).
    U32,
    /// An unsigned 64-bit integer (`format: uint64`).
    U64,
}

impl Int {
    /// Returns the least and the greatest value.
    pub(crate) fn range(self) -> (i128, i128) {
        match self {
            Self::I8 => (i8::MIN.into(), i8::MAX.into()),
            Self::I16 => (i16::MIN.into(), i16::MAX.into()),
            Self::I32 => (i32::MIN.into(), i32::MAX.into()),
            Self::I64 => (i64::MIN.into(), i64::MAX.into()),
            Self::U8 => (0, u8::MAX.into()),
            Self::U16 => (0, u16::MAX.into()),
            Self::U32 => (0, u32::MAX.into()),
            Self::U64 => (0, u64::MAX.into()),
        }
    }
}

/// A type that contains no other type: a scalar, bytes, any JSON value or `null`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Leaf {
    /// A boolean.
    Bool,
    /// An integer of a fixed width.
    Int(Int),
    /// A 32-bit float (`format: float`).
    F32,
    /// A 64-bit float: any other `number`.
    F64,
    /// A number with `format: decimal` that keeps every digit.
    Decimal,
    /// A number with `format: decimal128`: every digit, within the limits of IEEE 754 decimal128.
    Decimal128,
    /// A string.
    String,
    /// Raw bytes (non-JSON bodies).
    Bytes,
    /// Binary data inside a structure (`format: binary` or `contentEncoding:
    /// base64`). Raw in multipart parts and base64 in JSON.
    Binary,
    /// A string with a well-known `format` (`uuid`, `date-time`, `date`). The emitter maps it to a library
    /// type that the target has or to a string.
    Format(Format),
    /// Any JSON value.
    Any,
    /// JSON `null` only.
    Unit,
}

/// A type expression. It is what a value of a schema contains in terms that every target language can spell.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Ty {
    /// A type that contains no other type.
    Leaf(Leaf),
    /// A generated type.
    Named(TypeId),
    /// A list.
    Vec(Box<Self>),
    /// A list of exactly N items: `items` with `minItems == maxItems == N` (1 to 32).
    Array(Box<Self>, usize),
    /// A fixed sequence of types: closed `prefixItems` (`items: false` with every position required).
    Tuple(Vec<Self>),
    /// A map from string keys in key order.
    Map(Box<Self>),
    /// Nullable or optional.
    Option(Box<Self>),
    /// Held by reference where a type would contain itself by value (Rust `Box<T>` or Go `*T`).
    Indirect(Box<Self>),
}

impl Ty {
    /// Returns the type where `step` stops along the chain from `self`. `Err` with the last type reached when the chain
    /// is longer than [`MAX_ALIAS_HOPS`]: a chain of references may loop.
    pub(crate) fn follow<'t>(
        &'t self,
        mut step: impl FnMut(&'t Self) -> Option<&'t Self>,
    ) -> Result<&'t Self, &'t Self> {
        let mut ty = self;
        for _ in 0..MAX_ALIAS_HOPS {
            match step(ty) {
                Some(next) => ty = next,
                None => return Ok(ty),
            }
        }
        Err(ty)
    }

    /// Wraps in `Option` unless the type already accepts `null`.
    #[must_use]
    pub(crate) fn option(self) -> Self {
        if matches!(self, Self::Option(_) | Self::Leaf(Leaf::Any | Leaf::Unit)) {
            self
        } else {
            Self::Option(Box::new(self))
        }
    }

    /// Returns the types that this one contains directly. That is its item, value or positions or the type that it
    /// references by reference.
    pub(crate) fn children(&self) -> &[Self] {
        match self {
            Self::Vec(t) | Self::Array(t, _) | Self::Map(t) | Self::Option(t) | Self::Indirect(t) => {
                std::slice::from_ref(t)
            }
            Self::Tuple(ts) => ts,
            Self::Leaf(_) | Self::Named(_) => &[],
        }
    }

    /// Returns [`Ty::children`] as mutable.
    pub(crate) fn children_mut(&mut self) -> &mut [Self] {
        match self {
            Self::Vec(t) | Self::Array(t, _) | Self::Map(t) | Self::Option(t) | Self::Indirect(t) => {
                std::slice::from_mut(t)
            }
            Self::Tuple(ts) => ts,
            Self::Leaf(_) | Self::Named(_) => &mut [],
        }
    }

    /// Does this store its children on the heap? A `Vec`, a map and a type behind a reference do. An `Option`, an
    /// array and a tuple store theirs by value. So a type inside one of those that contains it again needs a box.
    pub(crate) const fn allocates(&self) -> bool {
        matches!(self, Self::Vec(_) | Self::Map(_) | Self::Indirect(_))
    }

    /// Is this an `Option`?
    pub(crate) fn is_option(&self) -> bool {
        matches!(self, Self::Option(_))
    }

    /// Returns the type with any outer `Option` removed.
    pub(crate) fn non_null(&self) -> &Self {
        if let Self::Option(t) = self { t } else { self }
    }
}

/// A named type.
#[derive(Debug, Clone)]
pub(crate) struct TypeDef {
    /// Type name that is unique in the API.
    pub name: Name,
    /// The pointer of the schema it was built from. `None` for a type that Honig derives from another one.
    pub pointer: Option<Pointer>,
    /// Title and description.
    pub doc: Option<String>,
    /// What kind of type it is.
    pub kind: Kind,
    /// The `xml` object of the schema: element name, namespace and prefix.
    pub xml: XmlHint,
    /// `x-rust-type`: your own type replaces the generated one (a Rust path).
    pub rust_type: Option<String>,
    /// The documented examples of the schema as (JSON pointer, value).
    pub examples: Vec<(Pointer, Value)>,
    /// `deprecated: true` on the schema.
    pub deprecated: bool,
    /// A schema of `components/schemas`: one the description declares. An identical one keeps its own type.
    pub component: bool,
    /// The keywords of the schema itself, as a value of the type meets them: with `$ref`s and `allOf` members
    /// followed. Keywords that no type carries (`if`, `not`, `oneOf`'s one match) make it a checked type.
    pub own: Constraints,
    /// A response type of a lenient client (`client = { allow_unknown_values = true }`): an enum accepts a value that it does not
    /// list as `Other`, a closed struct accepts a property that it does not declare, and a tagged union accepts a tag
    /// that matches no variant as `Other`. Its request copy is strict.
    pub lenient: bool,
}

/// A branch of a `oneOf` that a check counts.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Branch {
    /// A schema: an index into [`TypeSpace::subschemas`]. A value matches it when it decodes as its type.
    Schema(usize),
    /// A schema of `required` alone: a value matches it when it is no object, or has each of these names.
    Required(Vec<String>),
}

/// Validation keywords of a schema (JSON Schema 2020-12 validation vocabulary).
#[derive(Debug, Clone, Default, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "`uniqueItems`, the `false` schema, `decimal128` and a closing pattern are independent"
)]
pub(crate) struct Constraints {
    /// `minLength` (characters).
    pub min_length: Option<u64>,
    /// `maxLength` (characters).
    pub max_length: Option<u64>,
    /// `pattern` (ECMA-262).
    pub pattern: Option<String>,
    /// `minimum`.
    pub minimum: Option<serde_json::Number>,
    /// `maximum`.
    pub maximum: Option<serde_json::Number>,
    /// `exclusiveMinimum`.
    pub exclusive_minimum: Option<serde_json::Number>,
    /// `exclusiveMaximum`.
    pub exclusive_maximum: Option<serde_json::Number>,
    /// `multipleOf`.
    pub multiple_of: Option<serde_json::Number>,
    /// `minItems`.
    pub min_items: Option<u64>,
    /// `maxItems`.
    pub max_items: Option<u64>,
    /// `uniqueItems`.
    pub unique_items: bool,
    /// The schema is `false`: no value is valid.
    pub never: bool,
    /// `minProperties`.
    pub min_properties: Option<u64>,
    /// `maxProperties`.
    pub max_properties: Option<u64>,
    /// `{type: number, format: decimal128}`: the number is one that IEEE 754 decimal128 represents exactly.
    pub decimal128: bool,
    /// Constraints of an array's items.
    pub items: Option<Box<Self>>,
    /// `propertyNames` that a map or a struct carries: the string checks (`pattern`, `minLength`, `maxLength`) of each
    /// name that the object has.
    pub property_names: Option<Box<Self>>,
    /// The `pattern` of these names is the one key of `patternProperties` under `additionalProperties: false`: a name
    /// that it refuses breaks `additionalProperties`.
    pub closes: bool,
    /// `dependentRequired` that the struct carries: each property, by its name on the wire, with the properties that
    /// must be present when it is. Every name is a field whose absence shows: required, or optional without a default.
    pub dependent_required: Vec<(String, Vec<String>)>,
    /// `required` of a value without `type`: the names that it must have when it is an object. A struct carries its
    /// own.
    pub required: Vec<String>,
    /// `format` of a value without `type`: what it must be when it is a string. A typed string carries its own.
    pub format: Option<String>,
    /// `not` schemas that the value must fail to decode as: each an index into [`TypeSpace::subschemas`].
    pub not: Vec<usize>,
    /// `dependentSchemas` that the struct carries: when a property is present, the value decodes as the type of its
    /// schema, an index into [`TypeSpace::subschemas`]. Each name is a field whose absence shows.
    pub dependent_schemas: Vec<(String, usize)>,
    /// `enum` whose values no Rust type represents: the value equals one of them, as JSON Schema compares values.
    pub enum_values: Option<Vec<Value>>,
    /// `const` whose value no Rust type represents.
    pub const_value: Option<Value>,
    /// `unevaluatedProperties`: what the schema evaluates of an object's names, and what the other names accept.
    pub unevaluated: Option<(Evaluated, Leftover)>,
    /// `unevaluatedItems`: what the schema evaluates of a list's items, and what the other items accept.
    pub unevaluated_items: Option<(EvaluatedItems, Leftover)>,
    /// `propertyNames` of any other schema than text checks: each name, as a JSON string, decodes as its type, an index
    /// into [`TypeSpace::subschemas`].
    pub names_schema: Option<usize>,
    /// Each `if` with its `then` and `else`, as indices into [`TypeSpace::subschemas`]: a value that decodes as the
    /// type of `if` decodes as that of `then`, any other as that of `else`.
    pub conditions: Vec<(usize, Option<usize>, Option<usize>)>,
    /// `contains` of an array: the schema that items match, an index into [`TypeSpace::subschemas`], with
    /// `minContains` (1 unless set) and `maxContains`.
    pub contains: Option<(usize, u64, Option<u64>)>,
    /// `contains` of a schema without `type`, as [`Self::contains`]: checked on the JSON array, whatever type the value
    /// has (any value, or the union of an implied shape).
    pub json_contains: Option<(usize, u64, Option<u64>)>,
    /// `dependentRequired` of a schema without `type`: checked on the JSON object, whatever type the value has.
    pub json_dependents: Vec<(String, Vec<String>)>,
    /// The branches of a `oneOf` that a value must match exactly one of: a discriminator picks one branch, and two
    /// share a type.
    pub one_of: Vec<Branch>,
    /// The branches of an `anyOf` that its union type cannot judge alone: a value must match one of them at least.
    pub any_of: Vec<Branch>,
    /// `patternProperties` that generated code checks: each pattern with its schema, an index into
    /// [`TypeSpace::subschemas`]. A value of a name that the pattern matches decodes as the type of the schema.
    pub pattern_properties: Vec<(String, usize)>,
    /// `additionalProperties` beside `patternProperties`: the declared names, and the schema that any other name that
    /// no pattern matches decodes as, an index into [`TypeSpace::subschemas`]. `None` for `false`: such a name is
    /// refused.
    pub closed_to: Option<(Vec<String>, Option<usize>)>,
    /// `prefixItems` and `items` of a list that no Rust tuple represents: the schema of each leading item, as an index
    /// into [`TypeSpace::subschemas`], then what the rest accept.
    pub tuple: Option<(Vec<usize>, Rest)>,
    /// Schemas that the value also decodes as, as indices into [`TypeSpace::subschemas`]: the keywords beside a union,
    /// which apply to whichever branch matches, and the members of an `allOf` that one merged type cannot represent.
    pub also: Vec<usize>,
}

/// What the items after `prefixItems` accept: `items` beside them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rest {
    /// Any value: no `items`, or `items: true`.
    Any,
    /// None at all: `items: false`.
    Refused,
    /// A schema, as an index into [`TypeSpace::subschemas`].
    Schema(usize),
}

/// What a schema evaluates of an object's names (JSON Schema 2020-12 section 11.3): its own `properties`,
/// `patternProperties` and `additionalProperties`, those of what it applies in place (`$ref`, `allOf`), and those of a
/// branch that the value matches.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Evaluated {
    /// Names that it declares.
    pub names: Vec<String>,
    /// Patterns whose names it evaluates.
    pub patterns: Vec<String>,
    /// It evaluates every name (`additionalProperties`, or `unevaluatedProperties` further in).
    pub all: bool,
    /// What it evaluates only when the value decodes as a schema, an index into [`TypeSpace::subschemas`] (a branch of
    /// `anyOf` or `oneOf`, `if` with `then`), or when it does not (`if` with `else`): (the schema, whether the value
    /// must decode as it, what is evaluated then).
    pub branches: Vec<(usize, bool, Self)>,
}

/// What a schema evaluates of a list's items (JSON Schema 2020-12 section 11.2): the leading ones of `prefixItems`, all
/// of them for `items`, those that match `contains`, and those of a branch that the value matches.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct EvaluatedItems {
    /// How many leading items it evaluates.
    pub prefix: usize,
    /// It evaluates every item (`items`, or `unevaluatedItems` further in).
    pub all: bool,
    /// Schemas of `contains`, as indices into [`TypeSpace::subschemas`]: an item that decodes as one is evaluated.
    pub contains: Vec<usize>,
    /// What it evaluates only when the value decodes as a schema, or when it does not, as [`Evaluated::branches`].
    pub branches: Vec<(usize, bool, Self)>,
}

/// What the names that nothing evaluated accept (`unevaluatedProperties`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Leftover {
    /// None at all: `false`.
    Refused,
    /// A schema, as an index into [`TypeSpace::subschemas`].
    Schema(usize),
}

/// An `xml` object (XML Object of the specification).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct XmlHint {
    /// Element (or attribute) name instead of the property or schema name.
    pub name: Option<String>,
    /// Namespace URI.
    pub namespace: Option<String>,
    /// Namespace prefix.
    pub prefix: Option<String>,
    /// What the value becomes in XML. `None` is the default of its type: an element for a value, no wrapper for an array.
    pub node: Option<NodeType>,
    /// Arrays: element name of each item (`items.xml.name`).
    pub item: Option<String>,
}

/// The `nodeType` of an `xml` object, or the `attribute: true` or `wrapped: true` that it replaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NodeType {
    /// `element`: an element of its own. An array gets one element that wraps its items (`wrapped: true`).
    Element,
    /// `attribute`: an attribute of the parent element (`attribute: true`).
    Attribute,
    /// `text`: the text of the parent element.
    Text,
    /// `cdata`: the text of the parent element, written as a CDATA section.
    Cdata,
    /// `none`: no element of its own. An object's fields sit in the parent.
    None,
}

impl XmlHint {
    /// Reads the `xml` object of a schema (and of its `items`).
    pub(crate) fn of(schema: &Value) -> Self {
        let x = schema.get("xml");
        let s = |k: &str| x.and_then(|x| x.get(k)).and_then(Value::as_str).map(String::from);
        let b = |k: &str| x.and_then(|x| x.get(k)).and_then(Value::as_bool).unwrap_or(false);
        // The validator refuses `nodeType` beside `attribute` or `wrapped`. Without it, `attribute` wins, as in the
        // upgrade from 3.1.
        let node = match s("nodeType").as_deref() {
            Some("element") => Some(NodeType::Element),
            Some("attribute") => Some(NodeType::Attribute),
            Some("text") => Some(NodeType::Text),
            Some("cdata") => Some(NodeType::Cdata),
            Some("none") => Some(NodeType::None),
            Some(_) | None if b("attribute") => Some(NodeType::Attribute),
            Some(_) | None if b("wrapped") => Some(NodeType::Element),
            Some(_) | None => None,
        };
        Self {
            name: s("name"),
            namespace: s("namespace"),
            prefix: s("prefix"),
            // `nodeType: element` on an array is its wrapper (3.2). The array may be reached through `allOf` or
            // `$ref` and have no `items` here: only lists use the wrapper.
            node,
            item: schema
                .get("items")
                .and_then(|i| i.get("xml"))
                .and_then(|x| x.get("name"))
                .and_then(Value::as_str)
                .map(String::from),
        }
    }
}

/// The shape of a named type.
#[derive(Debug, Clone)]
pub(crate) enum Kind {
    /// An object with known properties.
    Struct(Struct),
    /// String enum: its values. Closed, but the response type of a lenient client adds `Other(String)`.
    StrEnum(Vec<EnumValue>),
    /// Integer enum: (variant name, value). Closed, but the response type of a lenient client adds `Other(i64)`.
    IntEnum(Vec<(Name, i64)>),
    /// One of several types (`oneOf` / `anyOf`).
    Union(Union),
    /// `pub type Name = Ty;`
    Alias(Ty),
    /// `pub struct Name(pub Ty);` (used when an alias would be recursive).
    Newtype(Ty),
    /// A newtype of `Ty` carried as JSON text in a string (`contentMediaType: application/json` with
    /// `contentSchema`).
    JsonText(Ty),
    /// A single allowed value (`const` with a string, number or bool). It is a unit
    /// struct. So no other value can be built.
    Const(Value),
    /// A string, integer or number with validation keywords of its own (`pattern`, `maxLength`, `minimum`, ...). It is
    /// a newtype that only `TryFrom` (and decoding) build. They parse the value against the keywords.
    Checked(Box<Checked>),
    /// Placeholder while a component is being converted.
    Pending,
}

/// A scalar that accepts only the values its keywords allow.
#[derive(Debug, Clone)]
pub(crate) struct Checked {
    /// The type of the value: `String`, an integer, a float or `Decimal`.
    pub base: Ty,
    /// The keywords that every value meets.
    pub constraints: Constraints,
}

/// One value of a string enum.
#[derive(Debug, Clone)]
pub(crate) struct EnumValue {
    /// Variant name.
    pub name: Name,
    /// Value on the wire.
    pub wire: String,
    /// Description when the spec has one.
    pub doc: Option<String>,
}

/// An object type.
#[derive(Debug, Clone, Default)]
pub(crate) struct Struct {
    /// Declared properties in document order.
    pub fields: Vec<Field>,
    /// `additionalProperties` schema: flattened map of extra keys. Beside [`Self::patterns`], of the names that no
    /// pattern matches.
    pub additional: Option<Ty>,
    /// `additionalProperties: false`: decoding rejects undeclared properties. Beside [`Self::patterns`], those that no
    /// pattern matches.
    pub closed: bool,
    /// `patternProperties` that the struct carries: each pattern with the type of its schema and the keywords that the
    /// type does not carry, as a field has them. An undeclared name goes to the map of the first pattern that matches
    /// it, and decodes as every pattern that does.
    pub patterns: Vec<(String, Ty, Constraints)>,
    /// Beside [`Self::patterns`]: the keywords of `additionalProperties` that its type does not carry.
    pub additional_constraints: Box<Constraints>,
}

/// One property of a struct.
#[derive(Debug, Clone)]
pub(crate) struct Field {
    /// Field name.
    pub name: Name,
    /// Property name on the wire.
    pub wire: String,
    /// Type that is `Option` when nullable.
    pub ty: Ty,
    /// In `required` and neither `readOnly` nor `writeOnly`.
    pub required: bool,
    /// Title and description.
    pub doc: Option<String>,
    /// The property's `xml` object.
    pub xml: XmlHint,
    /// Validation keywords of the property's schema.
    pub constraints: Constraints,
    /// `deprecated: true` on the property.
    pub deprecated: bool,
    /// `default` of an optional property: the field is marked required (always present after decoding) and filled
    /// with it when absent.
    pub default: Option<Value>,
    /// `readOnly` / `writeOnly`: the direction the property travels in.
    pub access: Access,
    /// Whether the schema's `required` lists the property. [`TypeSpace::split_directions`] uses it to make a
    /// one-direction property required in the type of its direction.
    pub presence: Presence,
    /// The own `example` and `examples` of the property as (JSON pointer, value).
    pub examples: Vec<(Pointer, Value)>,
}

/// Whether the schema's `required` lists a property.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Presence {
    /// In `required`.
    Required,
    /// Not in `required`.
    Optional,
    /// Not in `required`, and `null` decodes as absent. Every optional property of a Swagger 2.0 description is one.
    /// 2.0 has no `nullable` to say that a property may be `null`, and many 2.0 services send `null` for a property
    /// that they leave unset. Not tri-state, because 2.0 cannot tell `null` from absent.
    NullAsAbsent,
}

/// The direction a property travels in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Access {
    /// Both directions.
    ReadWrite,
    /// `readOnly`: responses only.
    ReadOnly,
    /// `writeOnly`: requests only.
    WriteOnly,
}

/// A `oneOf` / `anyOf` type.
#[derive(Debug, Clone)]
pub(crate) struct Union {
    /// Variants in document order.
    pub variants: Vec<Variant>,
    /// How a value picks its variant.
    pub mode: UnionMode,
    /// A branch accepts any value (`{}` or 3.0 `{nullable: true}`). `Other` stores such a value, so it is no violation.
    pub open: bool,
    /// A value of a kind that no variant covers is valid and `Other` stores it (a schema of `properties` without
    /// `type` accepts any non-object). A value of a covered kind must fit its variant.
    pub rest: bool,
    /// `oneOf`: exactly one branch accepts a value. An untagged union then decodes every branch and counts. `anyOf`
    /// accepts the first branch that decodes.
    pub exclusive: bool,
}

/// One variant of a union.
#[derive(Debug, Clone)]
pub(crate) struct Variant {
    /// Variant name.
    pub name: Name,
    /// The variant's payload type.
    pub ty: Ty,
    /// Discriminator values selecting this variant (Tagged mode).
    pub tags: Vec<String>,
    /// The validation keywords of an inline branch of a type without a name of its own (`{type: integer,
    /// maximum: 10}`). A named type carries its own.
    pub constraints: Constraints,
}

/// How a union picks its variant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum UnionMode {
    /// Select by the string value of a property.
    Tagged {
        /// The discriminating property.
        property: String,
        /// Variant for absent or unknown values (3.2 `defaultMapping`).
        default: Option<usize>,
    },
    /// Variants have distinct JSON kinds (string, number, object, ...).
    ByKind,
    /// Try each variant in order.
    Untagged,
    /// `anyOf` of objects that one value can match together: every variant that decodes is kept. The type is a
    /// struct of one `Option` per variant.
    Every,
}

/// Coarse JSON kind of a type. It tells unions and parameters apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum JsonKind {
    /// `null`.
    Null,
    /// A boolean.
    Bool,
    /// An integer.
    Integer,
    /// A number with a fraction.
    Number,
    /// A string.
    String,
    /// An array.
    Array,
    /// An object.
    Object,
    /// Other: any kind.
    Any,
}

impl JsonKind {
    /// Every kind that a JSON value has: all but `Any`.
    pub(crate) const VALUES: [Self; 7] =
        [Self::Null, Self::Bool, Self::Integer, Self::Number, Self::String, Self::Array, Self::Object];

    /// Returns the `type` keyword of JSON Schema for this kind. `Any` has none.
    pub(crate) const fn keyword(self) -> Option<&'static str> {
        Some(match self {
            Self::Null => "null",
            Self::Bool => "boolean",
            Self::Integer => "integer",
            Self::Number => "number",
            Self::String => "string",
            Self::Array => "array",
            Self::Object => "object",
            Self::Any => return None,
        })
    }
}

/// Every named type of an API.
#[derive(Debug, Clone)]
pub(crate) struct TypeSpace {
    /// Indexed by `TypeId`.
    pub defs: Vec<TypeDef>,
    /// The type of each schema that a typed check decodes the value as (`not`, `dependentSchemas`), with its
    /// constraints until `checked::wrap` makes it a type that checks them.
    pub subschemas: Vec<(Ty, Constraints)>,
    /// The name of each type of [`Self::subschemas`]: the type that holds the schema and the keywords that lead to it
    /// (`OrderNot`, `OrderAnyOf2`). The checked type that `checked::wrap` makes of it takes the same name.
    pub subschema_names: Vec<Name>,
    /// The request copy of each type that `readOnly` or `writeOnly` splits in two, by the `TypeId` of the response type.
    pub request_of: Vec<Option<TypeId>>,
}

/// A string `format` with a well-known type of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Format {
    /// `format: uuid`.
    Uuid,
    /// `format: date-time` (RFC 3339).
    DateTime,
    /// `format: date` (`YYYY-MM-DD`).
    Date,
    /// `format: ipv4`: `std::net::Ipv4Addr`.
    Ipv4,
    /// `format: ipv6`: `std::net::Ipv6Addr`.
    Ipv6,
    /// `format: time` (RFC 3339 `full-time`).
    Time,
    /// `contentEncoding: base64url`: bytes sent in the URL-safe alphabet.
    Base64Url,
    /// `format: char`: one character.
    Char,
    /// `format: date-time-local` (RFC 3339 without an offset).
    DateTimeLocal,
    /// `format: time-local` (RFC 3339 time without an offset).
    TimeLocal,
    /// `format: uri` (absolute).
    Uri,
    /// `format: ipv4-cidr`.
    Ipv4Cidr,
    /// `format: ipv6-cidr`.
    Ipv6Cidr,
    /// `{type: string, format: decimal}`: a `String` that keeps every digit and is checked as a decimal.
    /// `rust_decimal` stores 28 significant digits and `decimal` has no limit. So no library type fits it.
    Decimal,
    /// `{type: string, format: decimal128}`: text checked as a decimal that IEEE 754 decimal128 represents exactly.
    /// That is at most 34 significant digits within its exponent range.
    Decimal128,
    /// `format: email` (RFC 5321 Mailbox): `runtime::EmailStr` (Honig's `idn` feature).
    Email,
    /// `format: idn-email` (RFC 6531 with UTF-8 allowed): `runtime::IdnEmailStr`.
    IdnEmail,
    /// `format: hostname` (RFC 1123; punycode labels must decode): `runtime::HostnameStr`.
    Hostname,
    /// `format: idn-hostname` (IDNA2008): `runtime::IdnHostnameStr`.
    IdnHostname,
    /// `format: http-date` (RFC 9110 section 5.6.7): a `String` checked as one of the three forms.
    HttpDate,
    /// `format: duration` (RFC 3339 Appendix A): a `String` checked as an ISO 8601 duration.
    Duration,
    /// `format: uri-reference` (RFC 3986): a URI or a relative reference.
    UriReference,
    /// `format: iri` (RFC 3987): a URI that may contain non-ASCII characters.
    Iri,
    /// `format: iri-reference` (RFC 3987).
    IriReference,
    /// `format: json-pointer` (RFC 6901).
    JsonPointer,
    /// `format: relative-json-pointer`.
    RelativeJsonPointer,
    /// `format: regex`: an ECMA-262 regular expression (Honig's `pattern` feature).
    Regex,
    /// `format: uri-template` (RFC 6570).
    UriTemplate,
}

impl Format {
    /// Every format to look one up by its name.
    pub(crate) const ALL: [Self; 28] = [
        Self::Uuid,
        Self::DateTime,
        Self::Date,
        Self::Ipv4,
        Self::Ipv6,
        Self::Time,
        Self::Base64Url,
        Self::Decimal,
        Self::Char,
        Self::DateTimeLocal,
        Self::TimeLocal,
        Self::Uri,
        Self::Ipv4Cidr,
        Self::Ipv6Cidr,
        Self::Email,
        Self::IdnEmail,
        Self::Hostname,
        Self::IdnHostname,
        Self::HttpDate,
        Self::Duration,
        Self::UriReference,
        Self::Iri,
        Self::IriReference,
        Self::JsonPointer,
        Self::RelativeJsonPointer,
        Self::Regex,
        Self::UriTemplate,
        Self::Decimal128,
    ];

    /// Returns the marker in `runtime::formats::format` that checks its text. `None` for a format whose type accepts
    /// only valid values: the standard library's addresses, a character, base64url bytes and `runtime::FullTime`.
    #[must_use]
    pub(crate) const fn marker(self) -> Option<&'static str> {
        Some(match self {
            Self::Uuid => "Uuid",
            Self::DateTime => "DateTime",
            Self::Date => "Date",
            Self::DateTimeLocal => "DateTimeLocal",
            Self::TimeLocal => "TimeLocal",
            Self::Uri => "Uri",
            Self::Ipv4Cidr => "Ipv4Cidr",
            Self::Ipv6Cidr => "Ipv6Cidr",
            Self::Decimal => "Decimal",
            Self::Decimal128 => "Decimal128",
            Self::Email => "Email",
            Self::IdnEmail => "IdnEmail",
            Self::Hostname => "Hostname",
            Self::IdnHostname => "IdnHostname",
            Self::HttpDate => "HttpDate",
            Self::Duration => "Duration",
            Self::UriReference => "UriReference",
            Self::Iri => "Iri",
            Self::IriReference => "IriReference",
            Self::JsonPointer => "JsonPointer",
            Self::RelativeJsonPointer => "RelativeJsonPointer",
            Self::Regex => "Regex",
            Self::UriTemplate => "UriTemplate",
            Self::Ipv4 | Self::Ipv6 | Self::Time | Self::Base64Url | Self::Char => return None,
        })
    }

    /// Returns the `format` (or `contentEncoding`) a description writes for it.
    #[must_use]
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Uuid => "uuid",
            Self::DateTime => "date-time",
            Self::Date => "date",
            Self::Ipv4 => "ipv4",
            Self::Ipv6 => "ipv6",
            Self::Time => "time",
            Self::Base64Url => "base64url",
            Self::Decimal => "decimal",
            Self::Decimal128 => "decimal128",
            Self::Char => "char",
            Self::DateTimeLocal => "date-time-local",
            Self::TimeLocal => "time-local",
            Self::Uri => "uri",
            Self::Ipv4Cidr => "ipv4-cidr",
            Self::Ipv6Cidr => "ipv6-cidr",
            Self::Email => "email",
            Self::IdnEmail => "idn-email",
            Self::Hostname => "hostname",
            Self::IdnHostname => "idn-hostname",
            Self::HttpDate => "http-date",
            Self::Duration => "duration",
            Self::UriReference => "uri-reference",
            Self::Iri => "iri",
            Self::IriReference => "iri-reference",
            Self::JsonPointer => "json-pointer",
            Self::RelativeJsonPointer => "relative-json-pointer",
            Self::Regex => "regex",
            Self::UriTemplate => "uri-template",
        }
    }
}

impl TypeSpace {
    /// Splits request types for `readOnly` / `writeOnly` properties, and with `lenient` for what a response may contain
    /// past the description.
    ///
    /// Every struct with such a property and every type that reaches one
    /// gets a `<Name>Request` copy when a type in `requests` reaches it. The original keeps what responses carry.
    /// `writeOnly` properties are dropped and required `readOnly` ones stay
    /// required. The copy is the reverse. Returns the request type of each type.
    ///
    /// With `lenient` (`client = { allow_unknown_values = true }`) every enum, closed struct and tagged union splits too, and every
    /// original is [`TypeDef::lenient`]: a response accepts a value that the server added, and a request stays strict.
    pub(crate) fn split_directions<'t>(
        &mut self,
        lenient: bool,
        requests: impl IntoIterator<Item = &'t Ty>,
    ) -> Vec<Option<TypeId>> {
        let n = self.defs.len();
        let mut split = vec![false; n];
        for (i, d) in self.defs.iter().enumerate() {
            let open_in_responses = lenient
                && match &d.kind {
                    Kind::StrEnum(_) | Kind::IntEnum(_) => true,
                    Kind::Struct(s) => s.closed,
                    // A tag that matches no variant is a member that the server added. A union with a default variant
                    // decodes it already, and an untagged value that fits no branch may as well be broken.
                    Kind::Union(u) => matches!(u.mode, UnionMode::Tagged { default: None, .. }),
                    Kind::Alias(_)
                    | Kind::Newtype(_)
                    | Kind::JsonText(_)
                    | Kind::Const(_)
                    | Kind::Checked(_)
                    | Kind::Pending => false,
                };
            split[i] = d.rust_type.is_none()
                && (open_in_responses
                    || matches!(&d.kind, Kind::Struct(s) if s.fields.iter().any(|f| f.access != Access::ReadWrite)));
        }
        // Types reaching a split type split too (your own `x-rust-type`s stay as they are).
        loop {
            let mut changed = false;
            for i in 0..n {
                if split[i] || self.defs[i].rust_type.is_some() {
                    continue;
                }
                let mut refs = vec![];
                for t in def_types(&self.defs[i].kind) {
                    all_refs(t, &mut refs);
                }
                if refs.iter().any(|r| split[r.0]) {
                    split[i] = true;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        let requested = self.reached(requests);
        let mut names = self.name_keys();
        let mut request_of: Vec<Option<TypeId>> = vec![None; n];
        for i in (0..n).filter(|i| split[*i] && requested[*i]) {
            let name = unique(self.defs[i].name.and(&Name::new("Request")), &mut names);
            request_of[i] = Some(TypeId(self.defs.len()));
            let base = &self.defs[i];
            self.defs.push(TypeDef { name, examples: vec![], ..base.clone() });
        }
        for i in (0..n).filter(|i| split[*i]) {
            if let Some(req) = request_of[i] {
                let mut kind = self.defs[req.0].kind.clone();
                map_kind(&mut kind, &|t| map_named(t, &request_of));
                self.defs[req.0].kind = direction(kind, Access::WriteOnly);
            }
            let base = std::mem::replace(&mut self.defs[i].kind, Kind::Pending);
            self.defs[i].kind = direction(base, Access::ReadOnly);
            self.defs[i].lenient = lenient;
        }
        self.request_of.clone_from(&request_of);
        request_of
    }

    /// Returns which definitions `roots` reach through the types that each one refers to.
    fn reached<'t>(&self, roots: impl IntoIterator<Item = &'t Ty>) -> Vec<bool> {
        let mut reached = vec![false; self.defs.len()];
        let mut stack = vec![];
        for t in roots {
            all_refs(t, &mut stack);
        }
        while let Some(id) = stack.pop() {
            if !std::mem::replace(&mut reached[id.0], true) {
                for t in def_types(&self.defs[id.0].kind) {
                    all_refs(t, &mut stack);
                }
            }
        }
        reached
    }
    /// Writes each plain alias whose name is in `reserved` as the type it aliases, and keeps no type for it: a schema
    /// `String: {type: string}` is `String`. Returns that type by `TypeId`, for the references outside the types.
    pub(crate) fn inline_reserved_aliases(&mut self, reserved: &BTreeSet<String>) -> Vec<Option<Ty>> {
        let targets: Vec<Option<Ty>> = self
            .defs
            .iter()
            .enumerate()
            .map(|(i, d)| {
                let Kind::Alias(t) = &d.kind else { return None };
                let mut refs = vec![];
                all_refs(t, &mut refs);
                (d.rust_type.is_none() && reserved.contains(&d.name.key()) && !refs.contains(&TypeId(i)))
                    .then(|| t.clone())
            })
            .collect();
        for (d, target) in self.defs.iter_mut().zip(&targets) {
            if target.is_some() {
                d.kind = Kind::Pending;
            }
            map_kind(&mut d.kind, &|t| inline(t, &targets));
        }
        for (t, _) in &mut self.subschemas {
            inline(t, &targets);
        }
        targets
    }

    /// Returns the type a request carries for `t`.
    #[must_use]
    pub(crate) fn request_ty(t: &Ty, request_of: &[Option<TypeId>]) -> Ty {
        let mut t = t.clone();
        map_named(&mut t, request_of);
        t
    }

    /// Returns the key of every type's name: a new name must be none of them.
    pub(crate) fn name_keys(&self) -> BTreeSet<String> {
        self.defs.iter().map(|d| d.name.key()).collect()
    }

    /// Returns the definition of a named type.
    pub(crate) fn get(&self, id: TypeId) -> &TypeDef {
        &self.defs[id.0]
    }

    /// Returns every definition with its id.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (TypeId, &TypeDef)> {
        self.defs.iter().enumerate().map(|(i, d)| (TypeId(i), d))
    }

    /// Adds `def` and returns its id.
    pub(crate) fn push(&mut self, def: TypeDef) -> TypeId {
        self.defs.push(def);
        TypeId(self.defs.len() - 1)
    }

    /// Creates a space of these definitions.
    pub(crate) const fn new(defs: Vec<TypeDef>) -> Self {
        Self { defs, subschemas: vec![], subschema_names: vec![], request_of: vec![] }
    }

    /// Returns `ty` with its aliases followed.
    pub(crate) fn unalias<'t>(&'t self, ty: &'t Ty) -> &'t Ty {
        build::unalias(&self.defs, ty)
    }

    /// Returns the type without its `null` when it accepts one. Looks through aliases.
    pub(crate) fn nullable<'a>(&'a self, ty: &'a Ty) -> Option<&'a Ty> {
        if let Ty::Option(t) = self.unalias(ty) { Some(t) } else { None }
    }

    /// Resolves aliases and wrappers down to the JSON kind on the wire.
    pub(crate) fn kind_of(&self, ty: &Ty) -> JsonKind {
        kind_in(&self.defs, ty)
    }

    /// Returns [`TypeSpace::kind_of`] of every definition by `TypeId`, each found once. Asked one at a time, a chain of
    /// unions walks every union before it each time.
    pub(crate) fn kinds(&self) -> Vec<JsonKind> {
        let mut kinds = build::Kinds::new(&self.defs);
        (0..self.defs.len()).map(|i| kinds.of(&Ty::Named(TypeId(i)))).collect()
    }
}

/// Returns the schema that the values left unevaluated accept, an index into [`TypeSpace::subschemas`].
fn leftover_schema<E>(leftover: Option<&(E, Leftover)>) -> Option<usize> {
    match leftover {
        Some((_, Leftover::Schema(i))) => Some(*i),
        Some((_, Leftover::Refused)) | None => None,
    }
}

impl Constraints {
    /// Returns the limits of `self`: the bounds, lengths, `pattern`, item and property counts that a type of yours
    /// (`x-rust-type`) is checked on as JSON before your type parses it.
    pub(crate) fn limits(&self) -> Self {
        Self {
            min_length: self.min_length,
            max_length: self.max_length,
            pattern: self.pattern.clone(),
            minimum: self.minimum.clone(),
            maximum: self.maximum.clone(),
            exclusive_minimum: self.exclusive_minimum.clone(),
            exclusive_maximum: self.exclusive_maximum.clone(),
            multiple_of: self.multiple_of.clone(),
            min_items: self.min_items,
            max_items: self.max_items,
            unique_items: self.unique_items,
            min_properties: self.min_properties,
            max_properties: self.max_properties,
            ..Self::default()
        }
    }

    /// Returns the indices into [`TypeSpace::subschemas`] that these checks decode a value as, also those of `items`
    /// and `propertyNames`.
    pub(crate) fn subschemas(&self) -> Vec<usize> {
        let mut out: Vec<usize> = self.not.clone();
        out.extend(self.dependent_schemas.iter().map(|(_, i)| *i));
        out.extend(self.names_schema);
        for (cond, then, otherwise) in &self.conditions {
            out.push(*cond);
            out.extend(*then);
            out.extend(*otherwise);
        }
        out.extend(self.contains.map(|(i, ..)| i));
        out.extend(self.json_contains.map(|(i, ..)| i));
        let schema = |b: &Branch| if let Branch::Schema(i) = b { Some(*i) } else { None };
        out.extend(self.one_of.iter().chain(&self.any_of).filter_map(schema));
        out.extend(self.pattern_properties.iter().map(|(_, i)| *i));
        out.extend(self.closed_to.as_ref().and_then(|(_, i)| *i));
        if let Some((items, rest)) = &self.tuple {
            out.extend(items);
            if let Rest::Schema(i) = rest {
                out.push(*i);
            }
        }
        out.extend(&self.also);
        out.extend(leftover_schema(self.unevaluated.as_ref()));
        out.extend(leftover_schema(self.unevaluated_items.as_ref()));
        for inner in self.items.iter().chain(self.property_names.iter()) {
            out.extend(inner.subschemas());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_element_node_type_wraps_an_array_reached_through_a_reference() {
        // An upgraded `wrapped: true` beside `allOf: [{$ref: ...}]`: no `items` of its own.
        let hint = super::XmlHint::of(&serde_json::json!({"allOf": [{"$ref": "#/x"}], "xml": {"nodeType": "element"}}));
        assert_eq!(hint.node, Some(super::NodeType::Element));
    }

    /// The subschemas of checks are those that they decode a value as, the schema of the unevaluated names too.
    #[test]
    fn the_subschemas_of_checks_include_the_unevaluated_schema() {
        use super::{Constraints, Evaluated, EvaluatedItems, Leftover};
        let c = Constraints {
            not: vec![3],
            unevaluated: Some((Evaluated::default(), Leftover::Schema(4))),
            unevaluated_items: Some((EvaluatedItems::default(), Leftover::Refused)),
            ..Constraints::default()
        };
        assert_eq!(c.subschemas(), [3, 4]);
    }
}
