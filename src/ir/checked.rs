//! Gives a checked type of its own to each value whose keywords its type does not carry.
//!
//! A field, a parameter, a body or a branch of a union can have keywords that its type does not carry: `minItems` on
//! a list, `uniqueItems`, `minProperties`, the length of a format, or keywords that no type expresses (`if`, `not`,
//! `contains` and so on, as a whole schema). The value then becomes a [`Kind::Checked`] newtype of its own whose
//! `try_from` and decoding run them. A named type already carries its own keywords, so a value of one needs nothing
//! more.

use std::collections::{BTreeMap, BTreeSet};

use super::http::Http;
use super::names::{Name, unique};
use super::types::{Checked, Constraints, Kind, Leaf, Ty, TypeDef, TypeSpace, XmlHint};

/// Wraps every value with checks that its type does not carry in a checked type of its own.
pub(crate) fn wrap(types: &mut TypeSpace, http: &mut Http) {
    checked_aliases(types);
    let mut taken = types.name_keys();
    // The shape of a split type gets the names of its fields' wrappers from the type itself: `ProductAttrs`, not
    // `ProductPropertiesAttrs`.
    let public = split_own_checks(types, &mut taken);
    let mut space = Wrapper { types, taken: &mut taken };
    for i in 0..space.types.defs.len() {
        let owner = public.get(&i).cloned().unwrap_or_else(|| space.types.defs[i].name.clone());
        let mut kind = std::mem::replace(&mut space.types.defs[i].kind, Kind::Pending);
        match &mut kind {
            Kind::Struct(s) => {
                for f in &mut s.fields {
                    let c = std::mem::take(&mut f.constraints);
                    f.ty = space.wrap(&f.ty, &c, &owner.and(&f.name));
                    f.constraints = c;
                }
                for (i, (_, t, c)) in s.patterns.iter_mut().enumerate() {
                    *t = space.wrap(t, c, &owner.and(&Name::new(&format!("pattern {}", i + 1))));
                }
                if let Some(t) = s.additional.as_mut().filter(|_| !s.additional_constraints.is_empty()) {
                    *t = space.wrap(t, &s.additional_constraints, &owner.and(&Name::new("value")));
                }
            }
            Kind::Union(u) => {
                for v in &mut u.variants {
                    let c = std::mem::take(&mut v.constraints);
                    v.ty = space.wrap(&v.ty, &c, &owner.and(&v.name));
                    v.constraints = c;
                }
            }
            Kind::StrEnum(_)
            | Kind::IntEnum(_)
            | Kind::Alias(_)
            | Kind::Newtype(_)
            | Kind::JsonText(_)
            | Kind::Const(_)
            | Kind::Checked(_)
            | Kind::Pending => {}
        }
        space.types.defs[i].kind = kind;
    }
    // The type of a schema that a check decodes the value as (`not`, `dependentSchemas`) checks all that the schema
    // says: a value that decodes as it is one that the schema allows.
    for n in 0..space.types.subschemas.len() {
        let (ty, c) = std::mem::replace(&mut space.types.subschemas[n], (Ty::Leaf(Leaf::Any), Constraints::default()));
        let name = space.types.subschema_names.get(n).cloned().unwrap_or_else(|| Name::new("Not"));
        let ty = space.wrap(&ty, &c, &name);
        space.types.subschemas[n] = (ty, Constraints::default());
    }
    for op in http.all_mut() {
        for p in &mut op.params {
            p.ty = space.wrap(&p.ty, &p.constraints, &op.name.and(&p.name));
        }
    }
}

/// Makes each component that refers to a type with keywords that the type does not carry (`Tags: {type: array,
/// maxItems: 3}`) a checked type of it: a value of the component meets them however it is made, not only where a field
/// uses it.
fn checked_aliases(types: &mut TypeSpace) {
    for i in 0..types.defs.len() {
        let def = &types.defs[i];
        let Kind::Alias(base) = &def.kind else { continue };
        if !def.component || def.rust_type.is_some() || !needs_checks(types, base, &def.own, 0) {
            continue;
        }
        let checked = Checked { base: base.clone(), constraints: def.own.clone() };
        types.defs[i].kind = Kind::Checked(Box::new(checked));
    }
}

/// Splits each struct or union whose own schema has keywords that no type carries (`if`, `not`, the one match of a
/// `oneOf`, ...) or that its fields share (`dependentRequired`, `propertyNames`). Its shape moves to a type of its own,
/// `<Name>Properties` or `<Name>Variants`. Its name becomes a checked type of that shape. So every value of it is
/// checked once, by its type, and no use of it needs a wrapper.
///
/// Returns the name of the checked type of each shape, by the index of the shape.
fn split_own_checks(types: &mut TypeSpace, taken: &mut BTreeSet<String>) -> BTreeMap<usize, Name> {
    let mut public = BTreeMap::new();
    for i in 0..types.defs.len() {
        let def = &types.defs[i];
        let suffix = match &def.kind {
            Kind::Struct(_) => "Properties",
            Kind::Union(_) => "Variants",
            Kind::StrEnum(_)
            | Kind::IntEnum(_)
            | Kind::Alias(_)
            | Kind::Newtype(_)
            | Kind::JsonText(_)
            | Kind::Const(_)
            | Kind::Checked(_)
            | Kind::Pending => continue,
        };
        let own = &def.own;
        // The keywords that the struct or union carries as a whole, not each field or branch.
        let constraints = Constraints {
            dependent_required: own.dependent_required.clone(),
            property_names: own.property_names.clone(),
            min_properties: own.min_properties,
            max_properties: own.max_properties,
            not: own.not.clone(),
            dependent_schemas: own.dependent_schemas.clone(),
            conditions: own.conditions.clone(),
            one_of: own.one_of.clone(),
            any_of: own.any_of.clone(),
            closed_to: own.closed_to.clone(),
            pattern_properties: own.pattern_properties.clone(),
            tuple: own.tuple.clone(),
            also: own.also.clone(),
            const_value: own.const_value.clone(),
            unevaluated: own.unevaluated.clone(),
            unevaluated_items: own.unevaluated_items.clone(),
            names_schema: own.names_schema,
            json_dependents: own.json_dependents.clone(),
            ..Constraints::default()
        };
        // The union of an implied shape also checks the keywords of one kind beside the shape.
        let implied = matches!(&def.kind, Kind::Union(u) if u.rest);
        let constraints = if implied { Constraints { items: None, values: None, ..own.clone() } } else { constraints };
        if def.rust_type.is_some() || constraints.is_empty() {
            continue;
        }
        let name = unique(def.name.and(&Name::new(suffix)), taken);
        let (doc, xml) = (def.doc.clone(), def.xml.clone());
        let shape = TypeDef {
            name,
            pointer: None,
            doc,
            kind: std::mem::replace(&mut types.defs[i].kind, Kind::Pending),
            xml,
            rust_type: None,
            examples: vec![],
            deprecated: false,
            component: false,
            own: Constraints::default(),
            // The shape of a lenient response type accepts what the server added, as the type did.
            lenient: types.defs[i].lenient,
        };
        let raw = types.push(shape);
        public.insert(raw.index(), types.defs[i].name.clone());
        types.defs[i].kind = Kind::Checked(Box::new(Checked { base: Ty::Named(raw), constraints }));
    }
    public
}

struct Wrapper<'a> {
    types: &'a mut TypeSpace,
    taken: &'a mut BTreeSet<String>,
}

impl Wrapper<'_> {
    /// Returns `t` with the value inside any `Option` in a checked type named `name` when `c` asks something that `t`
    /// does not carry. Otherwise `t` as it is.
    fn wrap(&mut self, t: &Ty, c: &Constraints, name: &Name) -> Ty {
        if let Ty::Option(x) = t {
            return Ty::Option(Box::new(self.wrap(x, c, name)));
        }
        if !needs_checks(self.types, t, c, 0) {
            return t.clone();
        }
        // An inline type of the value often has its name already (`EventCharge` for `charge` of `Event`): the checked
        // one says what it adds.
        let name = if self.taken.contains(&name.key()) { name.and(&Name::new("Checked")) } else { name.clone() };
        let id = self.types.push(TypeDef {
            name: unique(name, self.taken),
            pointer: None,
            doc: None,
            kind: Kind::Checked(Box::new(Checked { base: t.clone(), constraints: c.clone() })),
            xml: XmlHint::default(),
            rust_type: None,
            examples: vec![],
            deprecated: false,
            component: false,
            own: Constraints::default(),
            lenient: false,
        });
        Ty::Named(id)
    }
}

/// Is `t` a type of yours (`x-rust-type`), maybe optional or boxed?
fn yours(types: &TypeSpace, t: &Ty) -> bool {
    match t {
        Ty::Option(x) | Ty::Indirect(x) => yours(types, x),
        Ty::Named(id) => types.get(*id).rust_type.is_some(),
        Ty::Leaf(_) | Ty::Vec(_) | Ty::Array(..) | Ty::Tuple(_) | Ty::Map(_) => false,
    }
}

/// Does the named type `t` check `json` (the checks of [`Constraints::json_checks`]) itself? A checked type of the same
/// schema does: a value of it needs them checked no second time.
pub(crate) fn json_held_by_type(types: &TypeSpace, t: &Ty, json: &Constraints) -> bool {
    let t = types.unalias(t);
    if let Ty::Option(x) | Ty::Indirect(x) = t {
        return json_held_by_type(types, x, json);
    }
    matches!(t, Ty::Named(id) if matches!(&types.get(*id).kind, Kind::Checked(c) if c.constraints.json_checks() == *json))
}

/// Is `t` a Rust tuple, maybe through aliases? It carries the rules of the items of a `prefixItems` tuple in their types.
pub(crate) fn rust_tuple(types: &TypeSpace, t: &Ty) -> bool {
    matches!(types.unalias(t), Ty::Tuple(_))
}

/// Does `c` contain a keyword of one kind that a `serde_json::Value` checks by its kind (`minimum`, `maxLength`,
/// `required`, ...)?
fn checked_by_kind(c: &Constraints) -> bool {
    [&c.minimum, &c.maximum, &c.exclusive_minimum, &c.exclusive_maximum, &c.multiple_of].iter().any(|b| b.is_some())
        || [c.min_length, c.max_length, c.min_items, c.max_items, c.min_properties, c.max_properties]
            .iter()
            .any(Option::is_some)
        || c.pattern.is_some()
        || c.unique_items
        || !c.required.is_empty()
        || c.format.is_some()
}

use crate::ir::types::MAX_ALIAS_HOPS;

/// Does `c` ask something of a value of `t` that `t` does not carry? A named type carries its own keywords. A
/// `pattern` on a format stays unchecked as on its library type.
pub(crate) fn needs_checks(types: &TypeSpace, t: &Ty, c: &Constraints, hops: usize) -> bool {
    // A type of yours (`x-rust-type`) keeps its own invariants: nothing is checked for it.
    if yours(types, t) {
        return false;
    }
    if c.never {
        return true;
    }
    let mut json = c.json_checks();
    // A Rust tuple carries the rules of its items in their types.
    if rust_tuple(types, t) {
        json.tuple = None;
    }
    if !json.is_empty() && !json_held_by_type(types, t, &json) {
        return true;
    }
    let c = &c.without_json();
    let range = [&c.minimum, &c.maximum, &c.exclusive_minimum, &c.exclusive_maximum, &c.multiple_of]
        .iter()
        .any(|b| b.is_some());
    let length = c.min_length.is_some() || c.max_length.is_some();
    match t {
        Ty::Option(x) | Ty::Indirect(x) => needs_checks(types, x, c, hops),
        Ty::Leaf(Leaf::String | Leaf::Format(_) | Leaf::Binary) => length || c.pattern.is_some(),
        // `Decimal128` holds the limits of decimal128 itself.
        Ty::Leaf(Leaf::Int(_) | Leaf::F32 | Leaf::F64 | Leaf::Decimal128) => range,
        Ty::Leaf(Leaf::Decimal) => range || c.decimal128,
        Ty::Vec(x) => {
            c.min_items.is_some()
                || c.max_items.is_some()
                || c.unique_items
                || c.contains.is_some()
                || needs_checks(types, x, &c.item_constraints(), hops)
        }
        // The length is the type's.
        Ty::Array(x, _) => {
            c.unique_items || c.contains.is_some() || needs_checks(types, x, &c.item_constraints(), hops)
        }
        Ty::Map(x) => {
            c.min_properties.is_some()
                || c.max_properties.is_some()
                || c.property_names.is_some()
                || !c.dependent_required.is_empty()
                || !c.required.is_empty()
                || needs_checks(types, x, &c.value_constraints(), hops)
        }
        Ty::Named(id) => match &types.get(*id).kind {
            Kind::Alias(x) if hops < MAX_ALIAS_HOPS => needs_checks(types, x, c, hops + 1),
            // The union of an implied shape (`Object` or `Array`, and `Other`): keywords of one kind beside the shape.
            Kind::Union(u) if u.rest => checked_by_kind(c),
            // A checked type carries its own keywords: any other beside them is checked on its base.
            Kind::Checked(own) if hops < MAX_ALIAS_HOPS && own.constraints != *c => {
                needs_checks(types, &own.base, c, hops + 1)
            }
            Kind::Alias(_)
            | Kind::Struct(_)
            | Kind::StrEnum(_)
            | Kind::IntEnum(_)
            | Kind::Union(_)
            | Kind::Newtype(_)
            | Kind::JsonText(_)
            | Kind::Const(_)
            | Kind::Checked(_)
            | Kind::Pending => false,
        },
        Ty::Leaf(Leaf::Any) => checked_by_kind(c),
        Ty::Leaf(_) | Ty::Tuple(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::diag::Diagnostics;
    use crate::ir::names::Reserved;
    use crate::ir::types::Builder;
    use crate::json::Doc;

    /// Returns the types of the components `schemas` after the checks are wrapped.
    fn wrapped(schemas: &Value) -> TypeSpace {
        let doc = Doc::new(json!({"openapi": "3.2.0", "paths": {}, "components": {"schemas": schemas}}));
        crate::ir::build_with(&doc, &mut Diagnostics::default(), &crate::ir::BuildOptions::default()).types
    }

    /// Returns the types of the components `schemas` as the builder leaves them.
    fn built(schemas: &Value) -> TypeSpace {
        let doc = Doc::new(json!({"openapi": "3.2.0", "components": {"schemas": schemas}}));
        let mut d = Diagnostics::default();
        let mut b = Builder::new(&doc, &mut d, Reserved::default());
        b.components();
        b.finish()
    }

    /// Returns the type `name` of `types`.
    fn named(types: &TypeSpace, name: &str) -> Ty {
        let (id, _) = types.iter().find(|(_, d)| d.name == Name::new(name)).unwrap_or_else(|| panic!("no {name}"));
        Ty::Named(id)
    }

    /// The keywords of the values of an open struct are a checked type of their own.
    #[test]
    fn checked_additional_values_are_a_type_of_their_own() {
        let types = wrapped(&json!({"Order": {"type": "object", "properties": {"sku": {}},
            "additionalProperties": {"type": "string", "maxLength": 3}}}));
        let Ty::Named(order) = named(&types, "Order") else { panic!("a named type") };
        let Kind::Struct(s) = &types.get(order).kind else { panic!("a struct") };
        assert_eq!(s.additional, Some(named(&types, "OrderValue")));
    }

    /// The tuple of a schema with an implied shape stays with the checks of the whole value.
    #[test]
    fn a_tuple_stays_with_the_checks_of_the_whole_value() {
        let types = wrapped(&json!({"Pair": {"prefixItems": [{"type": "string"}], "properties": {"sku": {}}}}));
        let Ty::Named(pair) = named(&types, "Pair") else { panic!("a named type") };
        let Kind::Checked(c) = &types.get(pair).kind else { panic!("a checked type") };
        assert!(c.constraints.tuple.is_some(), "{:?}", c.constraints);
    }

    /// A type of yours keeps its own invariants: nothing beside it is checked.
    #[test]
    fn a_type_of_yours_needs_no_checks() {
        let types = built(&json!({"Sku": {"type": "string", "x-rust-type": "crate::Sku"}}));
        let c = Constraints { max_length: Some(3), ..Constraints::default() };
        assert!(!needs_checks(&types, &named(&types, "Sku"), &c, 0));
        assert!(needs_checks(&types, &Ty::Leaf(Leaf::String), &c, 0));
    }

    /// A string needs a check for either length or a pattern.
    #[test]
    fn a_string_needs_a_check_for_each_of_its_keywords() {
        let types = built(&json!({}));
        let text = Ty::Leaf(Leaf::String);
        for c in [
            Constraints { min_length: Some(1), ..Constraints::default() },
            Constraints { max_length: Some(1), ..Constraints::default() },
            Constraints { pattern: Some("^a".to_owned()), ..Constraints::default() },
        ] {
            assert!(needs_checks(&types, &text, &c, 0), "{c:?}");
        }
        assert!(!needs_checks(&types, &text, &Constraints::default(), 0));
    }

    /// A list of a fixed length needs a check for the keywords of its items.
    #[test]
    fn a_fixed_length_list_needs_the_checks_of_its_items() {
        let types = built(&json!({}));
        let pair = Ty::Array(Box::new(Ty::Leaf(Leaf::String)), 2);
        let sku = Constraints { max_length: Some(8), ..Constraints::default() };
        assert!(needs_checks(&types, &pair, &Constraints { items: Some(Box::new(sku)), ..Constraints::default() }, 0));
        assert!(!needs_checks(&types, &pair, &Constraints::default(), 0));
    }

    /// Beside an implied shape, keywords of one kind are checked on the value by its kind.
    #[test]
    fn keywords_of_one_kind_beside_an_implied_shape_need_checks() {
        let types = built(&json!({"Line": {"properties": {"sku": {}}}}));
        let shape = named(&types, "Line");
        assert!(needs_checks(&types, &shape, &Constraints { min_length: Some(1), ..Constraints::default() }, 0));
        assert!(needs_checks(&types, &shape, &Constraints { max_items: Some(1), ..Constraints::default() }, 0));
        assert!(!needs_checks(&types, &shape, &Constraints::default(), 0));
    }
}
