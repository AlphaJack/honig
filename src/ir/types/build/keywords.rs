//! The schema keywords that the `Builder` understands: which constraints a schema has and of which kind.

use std::collections::BTreeSet;

use serde_json::Value;

use super::super::rewrite::conditional_union;
use super::super::{Constraints, Evaluated, EvaluatedItems, Format, Int, JsonKind, Kind, Leaf, Ty};
use crate::ir::media::MediaKind;
use crate::ir::names::{Name, reserved, unique_sorted};
use crate::json;
use crate::json::Pointer;
use crate::json::join;
use crate::json::{Category, Fields, Keyword};

/// The longest array `minItems == maxItems` makes a fixed `[T; N]`: std implements the traits up to 32.
pub(super) const MAX_FIXED_LEN: usize = 32;
pub(super) use crate::ir::types::MAX_ALIAS_HOPS;
/// Subschemas visited for constraints or inlined for run-time checks before the rest is left unchecked.
pub(super) const MAX_SCHEMA_DEPTH: usize = 8;

/// Nested schemas typed in one go: a deeper one becomes a named type filled later from no depth, so the stack stays
/// bounded and nothing goes untyped.
pub(super) const MAX_TYPE_DEPTH: usize = 48;
/// The most `prefixItems` a tuple accepts: std implements the traits up to 12.
pub(super) const MAX_TUPLE: usize = 12;

impl Constraints {
    /// Returns the constraints of an array's items: none when it states none.
    #[must_use]
    pub(crate) fn item_constraints(&self) -> Self {
        self.items.as_deref().cloned().unwrap_or_default()
    }

    /// Returns the constraints of a map's values: none when it states none.
    #[must_use]
    pub(crate) fn value_constraints(&self) -> Self {
        self.values.as_deref().cloned().unwrap_or_default()
    }

    /// Returns the checks that judge the value as JSON (`not`, `dependentSchemas`, `if`, a counted `oneOf`, keywords
    /// beside a union, a tuple), and no other.
    pub(crate) fn json_checks(&self) -> Self {
        self.split_json().0
    }

    /// Returns these constraints without the checks that judge the value as JSON ([`Self::json_checks`]).
    pub(crate) fn without_json(&self) -> Self {
        self.split_json().1
    }

    /// Returns [`Self::json_checks`] and [`Self::without_json`].
    fn split_json(&self) -> (Self, Self) {
        let mut rest = self.clone();
        let json = Self {
            not: std::mem::take(&mut rest.not),
            dependent_schemas: std::mem::take(&mut rest.dependent_schemas),
            conditions: std::mem::take(&mut rest.conditions),
            one_of: std::mem::take(&mut rest.one_of),
            any_of: std::mem::take(&mut rest.any_of),
            pattern_properties: std::mem::take(&mut rest.pattern_properties),
            closed_to: std::mem::take(&mut rest.closed_to),
            also: std::mem::take(&mut rest.also),
            enum_values: std::mem::take(&mut rest.enum_values),
            const_value: std::mem::take(&mut rest.const_value),
            unevaluated: std::mem::take(&mut rest.unevaluated),
            unevaluated_items: std::mem::take(&mut rest.unevaluated_items),
            names_schema: std::mem::take(&mut rest.names_schema),
            json_contains: std::mem::take(&mut rest.json_contains),
            json_dependents: std::mem::take(&mut rest.json_dependents),
            tuple: std::mem::take(&mut rest.tuple),
            ..Self::default()
        };
        (json, rest)
    }

    /// Is there anything to check?
    pub(crate) fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Keywords of one schema object without `$ref` and `allOf`.
    pub(super) fn own(s: &Value) -> Self {
        let u = |k: Keyword| count_of(s, k);
        let n = |k: Keyword| s.keyword(k).and_then(Value::as_number).cloned();
        Self {
            min_length: u(Keyword::MinLength),
            max_length: u(Keyword::MaxLength),
            pattern: s.keyword(Keyword::Pattern).and_then(Value::as_str).map(String::from),
            minimum: n(Keyword::Minimum),
            maximum: n(Keyword::Maximum),
            exclusive_minimum: n(Keyword::ExclusiveMinimum),
            exclusive_maximum: n(Keyword::ExclusiveMaximum),
            multiple_of: n(Keyword::MultipleOf),
            min_items: u(Keyword::MinItems),
            max_items: u(Keyword::MaxItems),
            unique_items: s.keyword(Keyword::UniqueItems) == Some(&Value::Bool(true)),
            never: *s == Value::Bool(false),
            min_properties: u(Keyword::MinProperties),
            max_properties: u(Keyword::MaxProperties),
            decimal128: s.keyword(Keyword::Format).and_then(Value::as_str) == Some("decimal128")
                && s.as_object().is_some_and(|o| type_set(o).0.iter().any(|t| t == "number")),
            items: None,
            values: None,
            property_names: None,
            closes: false,
            dependent_required: vec![],
            // A struct stores the names that it declares. A map has none: its names are checked.
            required: if json::object(s, Keyword::Properties).is_none_or(serde_json::Map::is_empty) {
                required_names(s).map(str::to_owned).collect()
            } else {
                vec![]
            },
            format: None,
            not: vec![],
            dependent_schemas: vec![],
            enum_values: None,
            const_value: None,
            unevaluated: None,
            unevaluated_items: None,
            names_schema: None,
            conditions: vec![],
            contains: None,
            json_contains: None,
            json_dependents: vec![],
            one_of: vec![],
            any_of: vec![],
            pattern_properties: vec![],
            closed_to: None,
            tuple: None,
            also: vec![],
        }
    }

    /// Fills keywords this one lacks from `other` (an `allOf` member or a `$ref` target).
    pub(super) fn merge(&mut self, other: Self) {
        macro_rules! take {
            ($($f:ident),*) => { $( if self.$f.is_none() { self.$f = other.$f; } )* };
        }
        take!(min_length, max_length, pattern, minimum, maximum, exclusive_minimum, exclusive_maximum, multiple_of);
        take!(enum_values, const_value, unevaluated, unevaluated_items, names_schema, json_contains);
        take!(min_items, max_items, min_properties, max_properties, items, values, property_names, contains, tuple);
        self.unique_items |= other.unique_items;
        self.never |= other.never;
        self.decimal128 |= other.decimal128;
        self.dependent_required.extend(other.dependent_required);
        self.json_dependents.extend(other.json_dependents);
        self.required.extend(other.required);
        if self.format.is_none() {
            self.format = other.format;
        }
        self.not.extend(other.not);
        self.dependent_schemas.extend(other.dependent_schemas);
        self.conditions.extend(other.conditions);
        if self.any_of.is_empty() {
            self.any_of = other.any_of;
        }
        if self.one_of.is_empty() {
            self.one_of = other.one_of;
        }
        self.pattern_properties.extend(other.pattern_properties);
        if self.closed_to.is_none() {
            self.closed_to = other.closed_to;
        }
        self.also.extend(other.also);
    }
}

/// Puts the keywords of an object that generated code checks into `c`: `dependentRequired` over properties that the
/// struct declares is a check of its fields, and `propertyNames` that checks only text is a check of each name.
/// Returns whether each was typed, so the run-time check of the whole schema can leave it out.
pub(super) fn typed_object_keywords(s: &Value, c: &mut Constraints) -> (bool, bool, bool) {
    let dependents = typed_dependents(s);
    let names = typed_property_names(s);
    let pattern = typed_pattern_map(s).filter(|_| names.is_none());
    let typed = (dependents.is_some(), names.is_some(), pattern.is_some());
    // Without `type` the value may be any, or the union of an implied shape: the JSON object is checked.
    match dependents {
        Some((d, undeclared)) if undeclared || s.keyword(Keyword::Type).is_none() => c.json_dependents = d,
        Some((d, _)) => c.dependent_required = d,
        None => {}
    }
    c.property_names = names.or_else(|| {
        pattern.map(|p| Box::new(Constraints { pattern: Some(p), closes: true, ..Constraints::default() }))
    });
    typed
}

/// Does `s` become the tagged union of its `if`/`then` on one property's constants (`conditional_union`)? Only a
/// schema of `type: object` without a union of its own does: on any other the conditions are checks of their schemas.
pub(super) fn typed_conditional(s: &Value) -> bool {
    s.as_object().is_some_and(|o| {
        is_object(o) && !o.has(Keyword::OneOf) && !o.has(Keyword::AnyOf) && conditional_union(o).is_some()
    })
}

/// Are the items of `s` checked one by one ([`Constraints::tuple`])? A tuple (`prefixItems`, maybe closed by
/// `items: false`) is, and so is `items` without `type`: the union of the implied shape stores the list, the check each
/// item.
pub(super) fn checked_items(s: &Value) -> bool {
    let typeless_items = s.keyword(Keyword::Type).is_none() && s.keyword(Keyword::Items).is_some_and(Value::is_object);
    s.keyword(Keyword::PrefixItems).is_some()
        || s.keyword(Keyword::Items) == Some(&Value::Bool(false))
        || typeless_items
}

/// Returns why no generated check covers `s`: its keywords that no type carries, and a `$dynamicRef` that varies
/// (`dynamic`). Empty when every keyword is typed.
pub(super) fn untyped(s: &Value, dynamic: bool, conditional_key: &dyn Fn(&str) -> bool) -> Vec<&'static str> {
    let reason = "a `$dynamicRef` whose anchor another resource that reaches it declares";
    (s.as_object().into_iter())
        .flat_map(|o| {
            Keyword::all(Category::Untyped).filter(|k| o.has(*k) && !conditional_key(k.as_str()) && applies(o, *k))
        })
        .map(Keyword::as_str)
        .chain(dynamic.then_some(reason))
        .collect()
}

/// Returns the schema of every value of the map that `o`, at `at`, describes, with its pointer: `additionalProperties`
/// where no property and no pattern has a schema of its own, or the one pattern that every name must match.
pub(super) fn map_values<'a>(o: &'a serde_json::Map<String, Value>, at: &Pointer) -> Option<(&'a Value, Pointer)> {
    let additional = o.keyword(Keyword::AdditionalProperties);
    let Some(patterns) = o.keyword(Keyword::PatternProperties) else {
        let declares = json::object(o, Keyword::Properties).is_some_and(|p| !p.is_empty());
        let values = additional.filter(|ap| !declares && ap.as_object().is_some_and(|m| !m.is_empty()))?;
        return Some((values, join(at, Keyword::AdditionalProperties.as_str())));
    };
    let mut patterns = patterns.as_object()?.iter();
    let (Some((pattern, values)), None) = (patterns.next(), patterns.next()) else { return None };
    (!o.has(Keyword::Properties) && additional == Some(&Value::Bool(false)))
        .then(|| (values, join(&join(at, Keyword::PatternProperties.as_str()), pattern)))
}

/// Can keyword `k` of `o` judge a value? A keyword of objects or arrays only (JSON Schema 2020-12 section 7.6) passes
/// every value of another kind, so beside a `type` that lists no such kind it is no assertion and needs no check.
fn applies(o: &serde_json::Map<String, Value>, k: Keyword) -> bool {
    if matches!(k, Keyword::If | Keyword::Then | Keyword::Else | Keyword::Not) {
        return true;
    }
    let array =
        matches!(k, Keyword::Contains | Keyword::MinContains | Keyword::MaxContains | Keyword::UnevaluatedItems);
    let kind = if array { "array" } else { "object" };
    let types: Vec<String> = match o.keyword(Keyword::Type) {
        Some(Value::String(t)) => vec![t.clone()],
        Some(Value::Array(ts)) => json::strings(ts),
        _ => return true,
    };
    types.iter().any(|t| t == kind)
}

/// Whether the schema `o` accepts an object: its `type` lists `object`.
pub(super) fn is_object(o: &serde_json::Map<String, Value>) -> bool {
    type_set(o).0.iter().any(|t| t == "object")
}

/// Whether the schema `o` may accept a value of kind `kind`: its `type` lists it, or it has no `type`. Without one, its
/// value is a `serde_json::Value`, whose checks apply a keyword to values of its kind only.
pub(super) fn may_be(o: &serde_json::Map<String, Value>, kind: &str) -> bool {
    !o.has(Keyword::Type) || type_set(o).0.iter().any(|t| t == kind)
}

/// Returns the pattern of `s` when it is a map that generated code represents whole: `type: object` with one
/// `patternProperties` entry, no `properties` and `additionalProperties: false`. Its type is a map of the pattern's
/// schema ([`super::Builder::scalar`]), so each value decodes as that schema, and every name must match the pattern.
pub(super) fn typed_pattern_map(s: &Value) -> Option<String> {
    let o = s.as_object().filter(|o| is_object(o))?;
    let patterns = o.keyword(Keyword::PatternProperties)?.as_object().filter(|p| p.len() == 1)?;
    let closed = o.keyword(Keyword::AdditionalProperties) == Some(&Value::Bool(false));
    (closed && !o.has(Keyword::Properties)).then(|| patterns.keys().next().cloned()).flatten()
}

/// Returns `patternProperties` of `s` when its struct stores them ([`crate::ir::types::Struct::patterns`]): an object,
/// with properties of its own or none, and `additionalProperties` absent, a bool or a schema. Every pattern compiles,
/// so the generator can tell which declared names it matches.
pub(super) fn struct_patterns(s: &Value) -> Option<&serde_json::Map<String, Value>> {
    let o = s.as_object().filter(|o| is_object(o))?;
    // A closed map of one pattern is a map of that pattern's type already ([`typed_pattern_map`]).
    if typed_pattern_map(s).is_some() {
        return None;
    }
    let typed_extra =
        matches!(o.keyword(Keyword::AdditionalProperties), None | Some(Value::Bool(_) | Value::Object(_)));
    let patterns = o.keyword(Keyword::PatternProperties)?.as_object().filter(|p| !p.is_empty())?;
    (typed_extra && patterns.keys().all(|p| regex(p).is_some())).then_some(patterns)
}

/// Returns `pattern` compiled as JSON Schema interprets it: ECMA-262 with Unicode semantics, or without them for a
/// pattern that only compiles so, as the run-time check does.
pub(super) fn regex(pattern: &str) -> Option<corvus_regex_ecma262::Regex> {
    corvus_regex_ecma262::Regex::new(pattern, "u").or_else(|_| corvus_regex_ecma262::Regex::new(pattern, "")).ok()
}

/// Returns `patternProperties` of `s` when generated code checks it: on an object whose `additionalProperties` is
/// absent, `true` or `false`. A schema there would type the names that patterns match too. `None` leaves it to the
/// run-time check of the whole schema.
pub(super) fn typed_patterns(s: &Value) -> Option<&serde_json::Map<String, Value>> {
    let o = s.as_object().filter(|o| may_be(o, "object"))?;
    let extra = o.keyword(Keyword::AdditionalProperties);
    o.keyword(Keyword::PatternProperties)?.as_object().filter(|_| extra.is_none_or(|e| e.is_boolean() || e.is_object()))
}

/// Returns `propertyNames` of `s` when generated code checks it: a schema of `pattern`, `minLength` and `maxLength`
/// only, maybe with `type: string`, on a schema of `type: object`. A name is a string, so that type asserts nothing.
/// `None` leaves any other schema to the run-time check of the whole schema.
pub(super) fn typed_property_names(s: &Value) -> Option<Box<Constraints>> {
    // Only an object has names to check: a schema without `type: object` may accept any value, which no map stores.
    s.as_object().filter(|o| is_object(o))?;
    let names = s.keyword(Keyword::PropertyNames)?.as_object()?;
    json::text_only(names).then(|| Box::new(Constraints::own(&Value::Object(names.clone()))))
}

/// `dependentRequired`: each name that triggers it, with the names that it requires then.
pub(super) type Dependents = Vec<(String, Vec<String>)>;

/// Returns `dependentRequired` of `s` when generated code checks it, and whether it refers to a property that `s` does
/// not declare. Its struct keeps such a name, which is checked on the JSON object then. A map or a value without `type`
/// keeps every name. `None` leaves it to the run-time check of the whole schema.
pub(super) fn typed_dependents(s: &Value) -> Option<(Dependents, bool)> {
    let deps = s.keyword(Keyword::DependentRequired)?.as_object()?;
    if !s.as_object().is_some_and(|o| may_be(o, "object")) {
        return None;
    }
    // Without properties the value is a map or a `serde_json::Value`, which keeps every name it was sent.
    let props = json::object(s, Keyword::Properties).filter(|p| !p.is_empty());
    let mut out = vec![];
    let mut undeclared = false;
    for (name, needs) in deps {
        let needs: Vec<String> =
            needs.as_array()?.iter().map(|n| n.as_str().map(String::from)).collect::<Option<_>>()?;
        undeclared |= props.is_some_and(|p| std::iter::once(name).chain(&needs).any(|n| !p.contains_key(n)));
        out.push((name.clone(), needs));
    }
    Some((out, undeclared))
}

/// Returns the names that `dependentRequired` or `dependentSchemas` of `o` uses: each that triggers one, and each
/// that one requires. Their struct fields fill in no default, so that their absence shows.
pub(super) fn dependent_names(o: &serde_json::Map<String, Value>) -> BTreeSet<&str> {
    let required = json::object(o, Keyword::DependentRequired).into_iter().flatten();
    let needs = required.clone().flat_map(|(_, v)| json::strs(v.as_array().map_or(&[][..], Vec::as_slice)));
    let triggers =
        required.chain(json::object(o, Keyword::DependentSchemas).into_iter().flatten()).map(|(k, _)| k.as_str());
    triggers.chain(needs).collect()
}

/// Returns `dependentSchemas` of `s`: generated code checks each.
pub(super) fn typed_dependent_schemas(s: &Value) -> Option<&serde_json::Map<String, Value>> {
    s.keyword(Keyword::DependentSchemas)?.as_object()
}

/// Returns a property schema's `example` and `examples` (an array in JSON Schema).
pub(crate) fn property_examples(prop: &Value, ptr: &Pointer) -> Vec<(Pointer, Value)> {
    // A default is a value of the schema too: the test of the documented examples checks it with them.
    let mut out: Vec<(Pointer, Value)> = ([Keyword::Example, Keyword::Default].iter())
        .filter_map(|k| prop.keyword(*k).map(|v| (join(ptr, k.as_str()), v.clone())))
        .collect();
    for (i, v) in json::items(prop.keyword(Keyword::Examples)) {
        out.push((join(&join(ptr, Keyword::Examples.as_str()), &i.to_string()), v.clone()));
    }
    out
}

/// Returns the JSON kind of a literal value.
pub(crate) fn value_kind(v: &Value) -> JsonKind {
    match v {
        Value::Null => JsonKind::Null,
        Value::Bool(_) => JsonKind::Bool,
        Value::Number(n) if n.is_i64() || n.is_u64() => JsonKind::Integer,
        Value::Number(_) => JsonKind::Number,
        Value::String(_) => JsonKind::String,
        Value::Array(_) => JsonKind::Array,
        Value::Object(_) => JsonKind::Object,
    }
}

/// Returns `minItems == maxItems == N` for N from 1 to 32. It is an array of exactly N items.
pub(crate) fn fixed_len(o: &serde_json::Map<String, Value>) -> Option<usize> {
    let min = o.keyword(Keyword::MinItems).and_then(json::count)?;
    let n = usize::try_from(min).ok().filter(|n| (1..=MAX_FIXED_LEN).contains(n))?;
    (o.keyword(Keyword::MaxItems).and_then(Value::as_u64) == Some(min)).then_some(n)
}

/// Returns a string `format` with a type of its own.
pub(crate) fn string_format(format: &str) -> Option<Format> {
    Format::ALL.into_iter().find(|f| f.name() == format)
}

/// Returns the integer of a registered integer `format` (<https://spec.openapis.org/registry/format/>).
pub(super) fn int_format(format: &str) -> Option<Ty> {
    Some(match format {
        "int8" => Ty::Leaf(Leaf::Int(Int::I8)),
        "int16" => Ty::Leaf(Leaf::Int(Int::I16)),
        "int32" => Ty::Leaf(Leaf::Int(Int::I32)),
        "int64" | "double-int" => Ty::Leaf(Leaf::Int(Int::I64)),
        "uint8" => Ty::Leaf(Leaf::Int(Int::U8)),
        "uint16" => Ty::Leaf(Leaf::Int(Int::U16)),
        "uint32" => Ty::Leaf(Leaf::Int(Int::U32)),
        "uint64" | "uint" => Ty::Leaf(Leaf::Int(Int::U64)),
        _ => return None,
    })
}

/// Returns whether the string schema `o` is binary data. 3.0 `format: byte` is base64 like 3.1 `contentEncoding: base64`;
/// 3.1 writes 3.0's `format: binary` as a `contentMediaType` that is not text.
pub(crate) fn binary_string(o: &serde_json::Map<String, Value>) -> bool {
    let text = |k: Keyword| o.keyword(k).and_then(Value::as_str);
    matches!(text(Keyword::Format), Some("binary" | "byte"))
        || text(Keyword::ContentEncoding) == Some("base64")
        || text(Keyword::ContentMediaType).is_some_and(binary_media)
}

/// Returns a string, integer or number schema with keywords of its own for its type (`pattern`, `maxLength`,
/// `minimum`, `multipleOf`, ...) and no other typing (`enum`, `const`, a typed `format`, composition). Its type
/// accepts only the values that they allow.
pub(crate) fn checked_scalar(o: &serde_json::Map<String, Value>) -> bool {
    let (types, _) = type_set(o);
    let mut non_null = types.iter().filter(|t| *t != "null");
    let (Some(t), None) = (non_null.next(), non_null.next()) else { return false };
    let shaped =
        [Keyword::OneOf, Keyword::AnyOf, Keyword::AllOf, Keyword::Enum, Keyword::Const, Keyword::If, Keyword::Not]
            .iter()
            .any(|k| o.has(*k));
    let content = !binary_string(o) && (o.has(Keyword::ContentEncoding) || o.has(Keyword::ContentMediaType));
    if shaped || content {
        return false;
    }
    let format = o.keyword(Keyword::Format).and_then(Value::as_str);
    match t.as_str() {
        "string" => {
            format.and_then(string_format).is_none()
                && (o.keyword(Keyword::Pattern).is_some_and(Value::is_string)
                    || [Keyword::MinLength, Keyword::MaxLength]
                        .iter()
                        .any(|k| o.keyword(*k).and_then(json::count).is_some()))
        }
        "integer" | "number" => [
            Keyword::Minimum,
            Keyword::Maximum,
            Keyword::ExclusiveMinimum,
            Keyword::ExclusiveMaximum,
            Keyword::MultipleOf,
        ]
        .iter()
        .any(|k| o.keyword(*k).is_some_and(Value::is_number)),
        _ => false,
    }
}

/// Returns a `const` with a type of its own: a unit struct that decodes only its value. That is any value but `null`.
pub(super) fn typed_const(o: &serde_json::Map<String, Value>) -> Option<&Value> {
    // `enum` with one value says what `const` does: `enum: [true]` is a flag that may only be `true`.
    let one_value = || match o.keyword(Keyword::Enum)?.as_array()?.as_slice() {
        [v] => Some(v),
        _ => None,
    };
    let c = o.keyword(Keyword::Const).or_else(one_value).filter(|c| !c.is_null())?;
    // Composition, conditions and object shapes keep their own typing. A `const` beside an `enum` is both.
    let shaped = [Keyword::OneOf, Keyword::AnyOf, Keyword::AllOf, Keyword::Properties, Keyword::If, Keyword::Not]
        .iter()
        .any(|k| o.has(*k))
        || (o.has(Keyword::Const) && o.has(Keyword::Enum));
    (!shaped).then_some(c)
}

/// Returns an `enum` of objects, lists or values of several kinds as the `anyOf` of one `const` per value: each is a
/// unit struct that decodes only its value, so the union decodes only a listed value. `null` is `{type: null}`. `None`
/// when a `type` beside it would refuse a listed value, or another keyword beside it shapes the value.
pub(super) fn values_union(o: &serde_json::Map<String, Value>) -> Option<serde_json::Map<String, Value>> {
    let values = o.keyword(Keyword::Enum)?.as_array().filter(|v| !v.is_empty())?;
    let (types, _) = type_set(o);
    let allowed = |v: &Value| {
        let kind = value_kind(v).keyword().unwrap_or_default();
        types.is_empty() || types.iter().any(|t| t == kind || (t == "number" && kind == "integer"))
    };
    let kept = |k: &str| matches!(Keyword::of(k), Some(Keyword::Enum | Keyword::Type)) || annotation(k);
    if !values.iter().all(allowed) || !o.keys().all(|k| kept(k)) {
        return None;
    }
    let branches = values.iter().map(|v| {
        if v.is_null() {
            serde_json::json!({Keyword::Type.as_str(): "null"})
        } else {
            serde_json::json!({Keyword::Const.as_str(): v})
        }
    });
    let mut u: serde_json::Map<String, Value> = o
        .iter()
        .filter(|(k, _)| !matches!(Keyword::of(k), Some(Keyword::Enum | Keyword::Type)))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    u.insert(Keyword::AnyOf.as_str().into(), Value::Array(branches.collect()));
    Some(u)
}

/// Does `o` list values that no Rust type represents: an `enum` that is empty or of `null` alone, one of other than
/// strings or integers, or a `const` of other than a string? A constant is a unit type that decodes its one value, and a
/// union of them a list of values ([`values_union`]), so each carries its keyword.
pub(super) fn untyped_values(o: &serde_json::Map<String, Value>) -> bool {
    let untyped = |v: &Value| !v.is_string() && !v.is_null();
    typed_const(o).is_none()
        && values_union(o).is_none()
        && ((o
            .keyword(Keyword::Enum)
            .and_then(Value::as_array)
            .is_some_and(|e| e.iter().all(Value::is_null) || e.iter().any(untyped))
            && int_enum_values(o).is_none())
            || o.keyword(Keyword::Const).is_some_and(untyped))
}

/// Adds property `name` of schema `schema` to `props`. A property that another `allOf` member declared already must
/// meet both schemas: it becomes their `allOf`, which its field types and checks as one. The same schema twice is one.
pub(super) fn both(props: &mut serde_json::Map<String, Value>, name: &str, schema: &Value) {
    match props.get_mut(name) {
        Some(existing) if existing == schema || implied(schema, existing) => {}
        Some(existing) if implied(existing, schema) => *existing = schema.clone(),
        Some(existing) => *existing = serde_json::json!({Keyword::AllOf.as_str(): [existing.take(), schema.clone()]}),
        None => {
            props.insert(name.to_owned(), schema.clone());
        }
    }
}

/// Does `narrow` imply all that `wide` says? `wide` says only its `type` (and annotations), and every value of
/// `narrow` is of one of those types: its own `type`s are among them, or its `const` or `enum` values are.
/// `{const: image}` implies `{type: string}`, and `{type: string, maxLength: 5}` implies `{type: [string, null]}`.
pub(super) fn implied(wide: &Value, narrow: &Value) -> bool {
    let (Some(w), Some(n)) = (wide.as_object(), narrow.as_object()) else { return false };
    if w.keys().any(|k| Keyword::of(k) != Some(Keyword::Type) && !annotation(k)) {
        return false;
    }
    let (wide_types, _) = type_set(w);
    if wide_types.is_empty() {
        return false;
    }
    let of_type = |v: &Value| {
        wide_types.iter().any(|t| match t.as_str() {
            "string" => v.is_string(),
            "integer" => v.is_i64() || v.is_u64(),
            "number" => v.is_number(),
            "boolean" => v.is_boolean(),
            "null" => v.is_null(),
            _ => false,
        })
    };
    let (narrow_types, _) = type_set(n);
    (!narrow_types.is_empty() && narrow_types.iter().all(|t| wide_types.contains(t)))
        || n.keyword(Keyword::Const).is_some_and(of_type)
        || n.keyword(Keyword::Enum).and_then(Value::as_array).is_some_and(|e| !e.is_empty() && e.iter().all(of_type))
}

/// Returns whether a schema without `type` still asserts something: `{minimum: 1.1}`, `{enum: []}` or `false`. Its
/// value is `serde_json::Value`, whose type checks nothing. So the whole schema is checked at run time. A keyword such
/// as `minimum` applies to numbers only there, as JSON Schema says. `oneOf` and `anyOf` are left to `loose_union`: a
/// union of distinct types judges itself.
pub(super) fn typeless_assertions(s: &Value) -> bool {
    // `false` refuses every value: [`Constraints::never`].
    let Value::Object(o) = s else { return false };
    // The union of an implied shape carries its own keywords (an `Array` or `Object` variant and `Other`), and checks
    // the others beside them by kind.
    !o.has(Keyword::Type)
        && inferred_kind(o).is_none()
        && json::object(o, Keyword::Properties).is_none_or(serde_json::Map::is_empty)
        && Keyword::all(Category::Asserts).any(|k| o.has(k))
}

/// Returns the count that keyword `k` of `s` sets (`minLength`, `maxContains`, ...).
pub(super) fn count_of(s: &Value, k: Keyword) -> Option<u64> {
    s.keyword(k).and_then(json::count)
}

/// Does schema `s` accept every value: `true`, or an object of annotations only (`{}`, `{$comment: ...}`)?
pub(super) fn asserts_nothing(s: &Value) -> bool {
    match s {
        Value::Bool(b) => *b,
        Value::Object(o) => o.keys().all(|k| json::describes(k)),
        Value::Null | Value::Number(_) | Value::String(_) | Value::Array(_) => false,
    }
}

/// Puts the keywords of a schema without `type` that a typed value's type would carry into `c`: `required` for an
/// object and `format` for a string, each checked by its kind.
pub(super) fn scoped_keywords(s: &Value, c: &mut Constraints) {
    c.required = required_names(s).map(str::to_owned).collect();
    c.format = s.keyword(Keyword::Format).and_then(Value::as_str).map(str::to_owned);
}

/// Returns the names in `required` of `s`.
pub(super) fn required_names(s: &Value) -> impl Iterator<Item = &str> {
    json::strs(s.keyword(Keyword::Required).and_then(Value::as_array).map_or(&[][..], Vec::as_slice))
}

/// Returns the keywords beside a `oneOf` or `anyOf` as a schema of their own: they apply to whichever branch matches,
/// so the value also decodes as its type. `None` without such keywords.
pub(super) fn beside_union(s: &Value) -> Option<Value> {
    let o = s.as_object()?;
    let union = union_keyword(o).is_some();
    let quiet = |k: &str| {
        use Keyword::{
            AnyOf, Default, Deprecated, Description, Discriminator, Example, Examples, Nullable, OneOf, Title,
        };
        use Keyword::{UnevaluatedItems, UnevaluatedProperties};
        // `unevaluatedProperties` and `unevaluatedItems` see what the branches evaluate: the schema with the union
        // checks them.
        matches!(
            Keyword::of(k),
            Some(
                OneOf
                    | AnyOf
                    | Discriminator
                    | Description
                    | Title
                    | Example
                    | Examples
                    | Deprecated
                    | Default
                    | Nullable
                    | UnevaluatedProperties
                    | UnevaluatedItems
            )
        ) || k.starts_with("x-")
    };
    let beside: serde_json::Map<String, Value> =
        o.iter().filter(|(k, _)| !quiet(k)).map(|(k, v)| (k.clone(), v.clone())).collect();
    (union && !beside.is_empty()).then_some(Value::Object(beside))
}

/// Returns the keyword of the union that `o` contains: `oneOf` or `anyOf` with a list of branches.
pub(super) fn union_keyword(o: &serde_json::Map<String, Value>) -> Option<Keyword> {
    [Keyword::OneOf, Keyword::AnyOf].into_iter().find(|k| o.keyword(*k).is_some_and(Value::is_array))
}

/// Puts the `enum` and `const` of `s` into `c` when no Rust type represents their values: the value is compared as
/// JSON.
pub(super) fn untyped_value_checks(s: &Value, c: &mut Constraints) {
    if let Some(o) = s.as_object().filter(|o| untyped_values(o)) {
        c.enum_values = o.keyword(Keyword::Enum).and_then(Value::as_array).cloned();
        c.const_value = o.keyword(Keyword::Const).cloned();
    }
}

/// What [`super::Builder::evaluation`] works out: the names ([`Evaluated`]) or the items ([`EvaluatedItems`]) that a
/// schema evaluates.
pub(super) trait Evaluation: Default {
    /// What schema object `o` evaluates by its own keywords. `index` gives the type of a schema that it decodes as.
    fn own(o: &serde_json::Map<String, Value>, depth: usize, index: &dyn Fn(&Value) -> usize) -> Self;
    /// Adds what `other` evaluates.
    fn merge(&mut self, other: Self);
    /// Returns [`Evaluated::branches`] or [`EvaluatedItems::branches`].
    fn branches(&mut self) -> &mut Vec<(usize, bool, Self)>;
}

impl Evaluation for Evaluated {
    fn own(o: &serde_json::Map<String, Value>, depth: usize, _: &dyn Fn(&Value) -> usize) -> Self {
        let keys =
            |k: Keyword| o.keyword(k).and_then(Value::as_object).into_iter().flat_map(serde_json::Map::keys).cloned();
        Self {
            names: keys(Keyword::Properties).collect(),
            patterns: keys(Keyword::PatternProperties).collect(),
            // `unevaluatedProperties` further in evaluates every name that its own schema leaves.
            all: o.has(Keyword::AdditionalProperties) || (depth > 0 && o.has(Keyword::UnevaluatedProperties)),
            branches: vec![],
        }
    }

    fn merge(&mut self, other: Self) {
        self.names.extend(other.names);
        self.patterns.extend(other.patterns);
        self.all |= other.all;
        self.branches.extend(other.branches);
    }

    fn branches(&mut self) -> &mut Vec<(usize, bool, Self)> {
        &mut self.branches
    }
}

impl Evaluation for EvaluatedItems {
    fn own(o: &serde_json::Map<String, Value>, depth: usize, index: &dyn Fn(&Value) -> usize) -> Self {
        Self {
            prefix: o.keyword(Keyword::PrefixItems).and_then(Value::as_array).map_or(0, Vec::len),
            all: o.has(Keyword::Items) || (depth > 0 && o.has(Keyword::UnevaluatedItems)),
            contains: o.keyword(Keyword::Contains).map(index).into_iter().collect(),
            branches: vec![],
        }
    }

    fn merge(&mut self, other: Self) {
        self.prefix = self.prefix.max(other.prefix);
        self.all |= other.all;
        self.contains.extend(other.contains);
        self.branches.extend(other.branches);
    }

    fn branches(&mut self) -> &mut Vec<(usize, bool, Self)> {
        &mut self.branches
    }
}

/// Collects each reference under one of `keys` (`$ref`, `$dynamicRef`) of `s` and the subschemas that apply to its
/// value into `out`. Data such as `enum` contains none. `$defs` applies only where a reference reaches it, and that
/// reference is collected.
pub(super) fn references<'s>(s: &'s Value, keys: &[Keyword], out: &mut Vec<&'s str>) {
    match s {
        Value::Object(o) => {
            out.extend(keys.iter().filter_map(|k| o.keyword(*k).and_then(Value::as_str)));
            for (k, v) in o {
                match Keyword::of(k) {
                    Some(k) if k.is(Category::Data) || matches!(k, Keyword::Defs | Keyword::Definitions) => {}
                    Some(k) if k.is(Category::SchemaMap) => {
                        v.as_object()
                            .into_iter()
                            .flat_map(serde_json::Map::values)
                            .for_each(|x| references(x, keys, out));
                    }
                    Some(_) | None => references(v, keys, out),
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|x| references(x, keys, out)),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

/// Returns the kind that object or array keywords imply on a schema without `type`: `object` for `properties`,
/// `additionalProperties` or `patternProperties`, `array` for `items` or `prefixItems`. `None` with a `type`, or when
/// a composition (`allOf`, `oneOf`, `anyOf`, `$ref`) or a value list (`enum`, `const`) decides the type instead.
pub(super) fn inferred_kind(o: &serde_json::Map<String, Value>) -> Option<&'static str> {
    let decided =
        [Keyword::Type, Keyword::AllOf, Keyword::OneOf, Keyword::AnyOf, Keyword::Ref, Keyword::Enum, Keyword::Const];
    if decided.iter().any(|k| o.has(*k)) {
        return None;
    }
    if [Keyword::Properties, Keyword::AdditionalProperties, Keyword::PatternProperties].iter().any(|k| o.has(*k)) {
        return Some("object");
    }
    [Keyword::Items, Keyword::PrefixItems].iter().any(|k| o.has(*k)).then_some("array")
}

/// Returns the `default` of a parameter's schema when it is a plain literal (string, number or bool). It is written into
/// the code as it is: one of the wrong type does not compile, and one that breaks a keyword of its schema fails the test
/// of the documented examples, where it is checked as one ([`property_examples`]).
pub(crate) fn literal_default(s: &Value) -> Option<Value> {
    s.keyword(Keyword::Default).filter(|d| json::is_scalar(d)).cloned()
}

/// Returns a media type whose content is bytes and not text. It is not `text/*`, JSON or XML.
pub(crate) fn binary_media(media: &str) -> bool {
    MediaKind::of(media) == MediaKind::Bytes
}

/// Returns `{type: string, contentMediaType: <json>, contentSchema: S}`: S carried as JSON text.
pub(crate) fn json_string_schema(o: &serde_json::Map<String, Value>) -> Option<&Value> {
    let json = MediaKind::of(o.keyword(Keyword::ContentMediaType)?.as_str()?) == MediaKind::Json;
    (json
        && o.keyword(Keyword::ContentEncoding).is_none()
        && o.keyword(Keyword::Type).and_then(Value::as_str).is_none_or(|t| t == "string"))
    .then(|| o.keyword(Keyword::ContentSchema))
    .flatten()
}

/// Returns the values of an `enum` that becomes an integer enum type. Every non-null value is an `i64`. The only `type`
/// is `integer` (and `null`).
pub(crate) fn int_enum_values(o: &serde_json::Map<String, Value>) -> Option<Vec<i64>> {
    let (types, _) = type_set(o);
    if !types.iter().all(|t| t == "integer" || t == "null") {
        return None;
    }
    let ints = o
        .keyword(Keyword::Enum)?
        .as_array()?
        .iter()
        .filter(|v| !v.is_null())
        .map(Value::as_i64)
        .collect::<Option<Vec<i64>>>()?;
    (!ints.is_empty()).then_some(ints)
}

/// The extension keywords that name the values of an integer enum: an object from value to name, or a list by position.
pub(crate) const ENUM_NAMES: &[&str] = &["x-enum-varnames", "x-enumNames", "x-enum-names"];

/// Returns an integer enum. `x-enum-varnames`, `x-enumNames` or `x-enum-names` give the names of its variants when
/// they name every value. Otherwise they are `N0`, `N1` and `Minus1`.
pub(crate) fn int_enum(o: &serde_json::Map<String, Value>, values: &[i64]) -> Kind {
    let names: Option<Vec<&str>> = ENUM_NAMES.iter().find_map(|k| o.get(*k)).and_then(|names| match names {
        Value::Array(a) => a.iter().map(Value::as_str).collect::<Option<Vec<_>>>().filter(|n| n.len() == values.len()),
        Value::Object(m) => values.iter().map(|v| m.get(&v.to_string()).and_then(Value::as_str)).collect(),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => None,
    });
    let mut taken = reserved(&["Other"]);
    let bases = values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let base = names.as_ref().map_or_else(
                || Name::new(&if *v < 0 { format!("Minus{}", v.unsigned_abs()) } else { format!("N{v}") }),
                |n| Name::new(n[i]),
            );
            (base, *v)
        })
        .collect();
    Kind::IntEnum(unique_sorted(bases, &mut taken).into_iter().zip(values.iter().copied()).collect())
}

/// Does `key` never change the type: it describes the schema or is of [`Category::TypeNeutral`]?
pub(crate) fn annotation(key: &str) -> bool {
    json::describes(key) || Keyword::of(key).is_some_and(|k| k.is(Category::TypeNeutral))
}

pub(crate) fn type_set(o: &serde_json::Map<String, Value>) -> (Vec<String>, bool) {
    let mut types: Vec<String> = match o.keyword(Keyword::Type) {
        Some(Value::String(t)) => vec![t.clone()],
        Some(Value::Array(ts)) => json::strings(ts),
        _ => vec![],
    };
    if types.is_empty() {
        if o.has(Keyword::Properties) || o.has(Keyword::AdditionalProperties) {
            types.push("object".into());
        } else if o.has(Keyword::Items) || o.has(Keyword::PrefixItems) {
            types.push("array".into());
        } else if let Some(Value::Array(values)) = o.keyword(Keyword::Enum) {
            // Each value's own type, once, in the order of the values. `null` is `nullable` below.
            for v in values {
                let Some(t) = value_kind(v).keyword().filter(|_| !v.is_null()) else { continue };
                if !types.iter().any(|x| x == t) {
                    types.push(t.to_owned());
                }
            }
        }
    }
    // `enum: [null]` allows `null` alone, whatever else `type` lists beside `null`: OpenAPI 3.0 writes "only null" as
    // `nullable: true` with `enum: [null]`.
    let null_only = json::array(o, Keyword::Enum).next().is_some() && json::array(o, Keyword::Enum).all(Value::is_null);
    if null_only && (types.is_empty() || types.iter().any(|t| t == "null")) {
        types = vec!["null".to_owned()];
    }
    let nullable = types.iter().any(|t| t == "null")
        || json::array(o, Keyword::Enum).any(Value::is_null)
        || o.keyword(Keyword::OneOf)
            .or_else(|| o.keyword(Keyword::AnyOf))
            .and_then(Value::as_array)
            .is_some_and(|bs| bs.iter().any(|b| b.keyword(Keyword::Type).and_then(Value::as_str) == Some("null")));
    (types, nullable)
}

/// Returns the names of a [`Branch::Required`](crate::ir::types::Branch::Required): `required` and annotations alone.
pub(super) fn required_only(s: &Value) -> Option<Vec<String>> {
    let o = s.as_object()?;
    let names = o.keyword(Keyword::Required)?.as_array()?;
    o.keys().all(|k| Keyword::of(k) == Some(Keyword::Required) || annotation(k)).then(|| json::strings(names))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A JSON `contentMediaType` is matched as every other media type: without case and parameters, `text/json` too.
    #[test]
    fn any_json_content_media_type_carries_its_schema_as_text() {
        for media in ["application/json", "Application/JSON", "application/json; charset=utf-8", "text/json"] {
            let schema = json!({"type": "string", "contentMediaType": media, "contentSchema": {"type": "integer"}});
            assert!(json_string_schema(schema.as_object().unwrap()).is_some(), "{media}");
        }
        let schema = json!({"type": "string", "contentMediaType": "application/json-seq", "contentSchema": {}});
        assert!(json_string_schema(schema.as_object().unwrap()).is_none());
    }

    /// Returns `v` as the object of a schema.
    fn obj(v: &Value) -> &serde_json::Map<String, Value> {
        v.as_object().expect("an object")
    }

    #[test]
    fn decimal128_is_a_format_of_numbers_only() {
        assert!(Constraints::own(&json!({"type": "number", "format": "decimal128"})).decimal128);
        assert!(!Constraints::own(&json!({"type": "string", "format": "decimal128"})).decimal128);
    }

    /// A flag that either side sets stays set.
    #[test]
    fn merged_flags_keep_either_side() {
        let mut c = Constraints::default();
        c.merge(Constraints { unique_items: true, never: true, decimal128: true, ..Constraints::default() });
        assert!(c.unique_items && c.never && c.decimal128);
    }

    /// A keyword of objects or arrays judges a value only beside a `type` that lists its kind. `if` always judges.
    #[test]
    fn a_keyword_of_one_kind_applies_beside_a_type_of_that_kind() {
        let text = json!({"type": "string"});
        assert!(applies(obj(&text), Keyword::If));
        assert!(!applies(obj(&text), Keyword::Properties));
        assert!(!applies(obj(&json!({"type": ["string", "integer"]})), Keyword::Properties));
        assert!(applies(obj(&json!({"type": ["string", "object"]})), Keyword::Properties));
        assert!(applies(obj(&json!({"type": ["string", "array"]})), Keyword::Contains));
        assert!(applies(obj(&json!({"minLength": 1})), Keyword::Properties));
    }

    #[test]
    fn patterns_are_typed_beside_a_boolean_or_a_schema_of_other_names() {
        for extra in [json!(false), json!(true), json!({"type": "string"})] {
            let s = json!({"type": "object", "patternProperties": {"^x-": {}}, "additionalProperties": extra});
            assert!(typed_patterns(&s).is_some(), "{extra}");
        }
        let s = json!({"type": "object", "patternProperties": {"^x-": {}}, "additionalProperties": 1});
        assert!(typed_patterns(&s).is_none());
    }

    #[test]
    fn a_whole_number_is_an_integer() {
        assert_eq!(value_kind(&json!(-1)), JsonKind::Integer);
        assert_eq!(value_kind(&json!(u64::MAX)), JsonKind::Integer);
        assert_eq!(value_kind(&json!(1.5)), JsonKind::Number);
    }

    #[test]
    fn registered_integer_formats_have_their_width() {
        for (format, int) in [("int64", Int::I64), ("double-int", Int::I64), ("uint64", Int::U64), ("uint", Int::U64)] {
            assert_eq!(int_format(format), Some(Ty::Leaf(Leaf::Int(int))), "{format}");
        }
    }

    /// An `enum` beside a `type` that refuses one of its values is no union of its values. An integer is a number.
    #[test]
    fn an_enum_is_a_union_of_its_values_when_its_type_allows_each() {
        assert!(values_union(obj(&json!({"type": "number", "enum": [1, 2.5]}))).is_some());
        assert!(values_union(obj(&json!({"type": "string", "enum": ["a", 1]}))).is_none());
        assert!(values_union(obj(&json!({"type": "integer", "enum": [1, 2.5]}))).is_none());
        assert!(values_union(obj(&json!({"enum": ["a", 1]}))).is_some());
        let union = values_union(obj(&json!({"enum": ["a", 1], "description": "A code"})));
        assert_eq!(
            union.map(Value::Object),
            Some(json!({"description": "A code", "anyOf": [{"const": "a"}, {"const": 1}]})),
            "the annotations stay, `enum` and `type` go"
        );
    }

    /// `narrow` implies `wide` when every value that it allows is of a type of `wide`.
    #[test]
    fn a_narrow_schema_implies_the_types_of_a_wide_one() {
        let implies = |wide: Value, narrow: Value| implied(&wide, &narrow);
        assert!(implies(json!({"type": "integer"}), json!({"const": -1})));
        assert!(implies(json!({"type": "number"}), json!({"const": 1.5})));
        assert!(implies(json!({"type": "boolean"}), json!({"enum": [true, false]})));
        assert!(implies(json!({"type": ["string", "null"]}), json!({"const": null})));
        assert!(implies(json!({"type": ["string", "null"]}), json!({"type": "string", "maxLength": 5})));
        assert!(!implies(json!({"type": "string"}), json!({"type": "integer"})));
        assert!(!implies(json!({"type": "string"}), json!({"maxLength": 5})));
        assert!(implies(json!({"type": "boolean"}), json!({"const": true})));
        assert!(!implies(json!({"type": "integer"}), json!({"enum": []})));
        assert!(!implies(json!({"type": "integer"}), json!({"enum": [1, "a"]})));
    }

    /// Keywords without `type` assert something unless an implied shape carries them.
    #[test]
    fn keywords_without_a_type_assert_unless_a_shape_carries_them() {
        assert!(typeless_assertions(&json!({"minimum": 1.1})));
        assert!(typeless_assertions(&json!({"enum": []})));
        assert!(!typeless_assertions(&json!({"description": "A price."})));
        assert!(!typeless_assertions(&json!({"additionalProperties": false, "minLength": 1})));
        assert!(!typeless_assertions(&json!({"type": "number", "minimum": 1.1})));
        assert!(!typeless_assertions(&json!({"enum": [{}], "properties": {"sku": {}}})));
    }

    /// The names that a schema evaluates: all of them with `additionalProperties`, or with `unevaluatedProperties`
    /// further in. The same for items.
    #[test]
    fn additional_or_inner_unevaluated_keywords_evaluate_everything() {
        let index = |_: &Value| 0;
        let names = |s: Value, depth: usize| Evaluated::own(obj(&s), depth, &index).all;
        assert!(names(json!({"additionalProperties": false}), 0));
        assert!(!names(json!({"unevaluatedProperties": false}), 0));
        assert!(names(json!({"unevaluatedProperties": false}), 1));
        let items = |s: Value, depth: usize| EvaluatedItems::own(obj(&s), depth, &index).all;
        assert!(items(json!({"items": false}), 0));
        assert!(!items(json!({"unevaluatedItems": false}), 0));
        assert!(items(json!({"unevaluatedItems": false}), 1));
        let mut all = Evaluated::default();
        all.merge(Evaluated { all: true, ..Evaluated::default() });
        assert!(all.all);
        let mut all = EvaluatedItems::default();
        all.merge(EvaluatedItems { all: true, ..EvaluatedItems::default() });
        assert!(all.all);
    }

    /// References in subschemas are collected, those in data or in `$defs` are not. A property may be named like a
    /// keyword.
    #[test]
    fn references_are_collected_from_subschemas_only() {
        let s = json!({"properties": {"enum": {"$ref": "#/a"}, "line": {"items": {"$ref": "#/b"}}},
            "enum": [{"$ref": "#/c"}], "$defs": {"d": {"$ref": "#/d"}}, "allOf": [{"$ref": "#/e"}]});
        let mut out = vec![];
        references(&s, &[Keyword::Ref], &mut out);
        out.sort_unstable();
        assert_eq!(out, ["#/a", "#/b", "#/e"]);
    }

    #[test]
    fn an_integer_enum_may_allow_null() {
        assert_eq!(int_enum_values(obj(&json!({"type": ["integer", "null"], "enum": [1, null]}))), Some(vec![1]));
    }

    /// `properties` or `additionalProperties` imply an object, and `enum: [null]` replaces only a `type` that has
    /// `null`.
    #[test]
    fn a_type_set_follows_the_keywords_without_type() {
        assert_eq!(type_set(obj(&json!({"properties": {}}))).0, ["object"]);
        assert_eq!(type_set(obj(&json!({"additionalProperties": {}}))).0, ["object"]);
        assert_eq!(type_set(obj(&json!({"items": {}}))).0, ["array"]);
        assert_eq!(type_set(obj(&json!({"prefixItems": []}))).0, ["array"]);
        assert_eq!(type_set(obj(&json!({"type": "string", "enum": [null]}))).0, ["string"]);
        assert_eq!(type_set(obj(&json!({"type": ["string", "null"], "enum": [null]}))).0, ["null"]);
    }
}
