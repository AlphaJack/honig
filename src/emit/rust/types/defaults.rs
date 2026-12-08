//! Spec defaults: their Rust expressions and the `Default` of a struct.

use proc_macro2::TokenStream;
use quote::quote;

use super::super::syntax::{ident, lit, ty};

use crate::emit::rust::names::pascal;
use crate::emit::rust::space::Space;
use crate::ir::types::{Checked, Field, Int, Kind, Leaf, Struct, Ty};

/// Returns the literal `v` as an expression of type `t` (`qualify`: `types::` paths)
/// if it fits. That is scalars and string/integer enums through aliases. A default that its schema refuses never gets
/// here: it fails generation.
pub(crate) fn default_expr(space: &Space<'_>, t: &Ty, v: &serde_json::Value, qualify: bool) -> Option<TokenStream> {
    literal_expr(space, t, v, qualify)
}

/// Returns [`default_expr`] when the default is a literal of `t`.
pub(super) fn literal_expr(space: &Space<'_>, t: &Ty, v: &serde_json::Value, qualify: bool) -> Option<TokenStream> {
    use proc_macro2::Literal;
    let t = space.types.unalias(t);
    Some(match (t, v) {
        (Ty::Leaf(Leaf::String), serde_json::Value::String(x)) if x.is_empty() => quote!(String::new()),
        (Ty::Leaf(Leaf::String), serde_json::Value::String(x)) => {
            let x = lit(x);
            quote!(#x.to_owned())
        }
        (Ty::Leaf(Leaf::Bool), serde_json::Value::Bool(b)) => quote!(#b),
        (Ty::Leaf(Leaf::Int(Int::I8)), serde_json::Value::Number(n)) => {
            let l = Literal::i8_suffixed(i8::try_from(n.as_i64()?).ok()?);
            quote!(#l)
        }
        (Ty::Leaf(Leaf::Int(Int::I16)), serde_json::Value::Number(n)) => {
            let l = Literal::i16_suffixed(i16::try_from(n.as_i64()?).ok()?);
            quote!(#l)
        }
        (Ty::Leaf(Leaf::Int(Int::I32)), serde_json::Value::Number(n)) => {
            let l = Literal::i32_suffixed(i32::try_from(n.as_i64()?).ok()?);
            quote!(#l)
        }
        (Ty::Leaf(Leaf::Int(Int::I64)), serde_json::Value::Number(n)) => {
            let l = Literal::i64_suffixed(n.as_i64()?);
            quote!(#l)
        }
        (Ty::Leaf(Leaf::Int(Int::U8)), serde_json::Value::Number(n)) => {
            let l = Literal::u8_suffixed(u8::try_from(n.as_u64()?).ok()?);
            quote!(#l)
        }
        (Ty::Leaf(Leaf::Int(Int::U16)), serde_json::Value::Number(n)) => {
            let l = Literal::u16_suffixed(u16::try_from(n.as_u64()?).ok()?);
            quote!(#l)
        }
        (Ty::Leaf(Leaf::Int(Int::U32)), serde_json::Value::Number(n)) => {
            let l = Literal::u32_suffixed(u32::try_from(n.as_u64()?).ok()?);
            quote!(#l)
        }
        (Ty::Leaf(Leaf::Int(Int::U64)), serde_json::Value::Number(n)) => {
            let l = Literal::u64_suffixed(n.as_u64()?);
            quote!(#l)
        }
        (Ty::Leaf(Leaf::F64), serde_json::Value::Number(n)) => {
            let l = Literal::f64_suffixed(n.as_f64()?);
            quote!(#l)
        }
        (Ty::Leaf(Leaf::F32), serde_json::Value::Number(n)) => {
            #[expect(clippy::cast_possible_truncation, reason = "an f32 field's default is written as f32")]
            let l = Literal::f32_suffixed(n.as_f64()? as f32);
            quote!(#l)
        }
        (Ty::Option(inner), _) if !v.is_null() => {
            let inner = literal_expr(space, inner, v, qualify)?;
            quote!(Some(#inner))
        }
        (Ty::Named(id), _) => {
            let kind = &space.types.get(*id).kind;
            if let Kind::Const(value) = kind {
                return (value == v).then(|| ty(space, t, qualify));
            }
            if let Kind::Checked(c) = kind {
                // Built without the checks: the test of the documented examples checks the default. A string checked
                // by its length alone borrows the literal.
                let inner = if let (serde_json::Value::String(x), true) = (v, length_only(c)) {
                    let x = lit(x);
                    quote!(::std::borrow::Cow::Borrowed(#x))
                } else {
                    literal_expr(space, &c.base, v, qualify)?
                };
                let t = ty(space, t, qualify);
                // Brace syntax: a twin of the type is declared as an alias of it, and no alias is a tuple constructor.
                return Some(quote!(#t { 0: #inner }));
            }
            return enum_default(kind, &ty(space, t, qualify), v);
        }
        _ => return None,
    })
}

/// Is `c` a string checked by its length alone? It holds a `Cow`, so that `from_static` and a default borrow a
/// literal. A `pattern` or a `format` cannot run in a `const fn`.
pub(super) fn length_only(c: &Checked) -> bool {
    let mut rest = c.constraints.clone();
    let (min, max) = (rest.min_length.take(), rest.max_length.take());
    c.base == Ty::Leaf(Leaf::String)
        && rest == crate::ir::types::Constraints::default()
        && (min.is_some() || max.is_some())
}

/// Returns the default of an enum: the variant of a listed value. So a `const fn` can set it. A value the enum does not
/// list has no default.
pub(super) fn enum_default(kind: &Kind, t: &TokenStream, v: &serde_json::Value) -> Option<TokenStream> {
    let name = match (kind, v) {
        (Kind::StrEnum(values), serde_json::Value::String(x)) => {
            values.iter().find(|e| e.wire == *x).map(|e| pascal(&e.name))
        }
        (Kind::IntEnum(values), serde_json::Value::Number(n)) => {
            let wanted = n.as_i64()?;
            values.iter().find(|(_, value)| *value == wanted).map(|(name, _)| pascal(name))
        }
        _ => None,
    }?;
    let name = ident(&name);
    Some(quote!(#t::#name))
}

/// Returns the spec default of a field as an expression when it has one that fits. An object or a list decodes from
/// its JSON text: generation checked that it does.
pub(super) fn field_default(space: &Space<'_>, f: &Field) -> Option<TokenStream> {
    let v = f.default.as_ref()?;
    if !decoded_default(f) {
        return default_expr(space, &f.ty, v, false);
    }
    let text = proc_macro2::Literal::byte_string(v.to_string().as_bytes());
    Some(quote!(::honig::__private::json_decode(None, #text).expect("generation checked the default")))
}

/// Is the default of `f` an object or a list? It decodes from its JSON text.
fn decoded_default(f: &Field) -> bool {
    f.default.as_ref().is_some_and(|v| v.is_array() || v.is_object())
}

/// Returns whether `f`'s `default_<field>` can be a `const fn`. A literal is; `to_owned`, an enum's `From` and
/// decoding are not.
pub(super) fn const_default(space: &Space<'_>, f: &Field) -> bool {
    let t = space.types.unalias(&f.ty);
    let t = if let Ty::Option(inner) = t { space.types.unalias(inner) } else { t };
    !matches!(t, Ty::Leaf(Leaf::String) | Ty::Named(_)) && !decoded_default(f)
}

/// Does `s` take no required argument? Then it has a `Default`. With one it has none: `..Default::default()` would
/// still compile after the description adds a required field, and the new field would start as an empty value.
pub(super) fn struct_default(space: &Space<'_>, s: &Struct) -> bool {
    !s.fields.iter().any(|f| is_arg(space, f))
}

/// Is `f` required with no spec default and more than one value? Then `new` accepts it as an argument.
pub(super) fn is_arg(space: &Space<'_>, f: &Field) -> bool {
    f.required && field_default(space, f).is_none() && !is_unit(space, f)
}

/// Is `f` a required `const`: a unit struct whose one value `new` and `Default` fill in?
pub(super) fn is_unit(space: &Space<'_>, f: &Field) -> bool {
    f.required
        && matches!(space.types.unalias(&f.ty), Ty::Named(c) if matches!(space.types.get(*c).kind, Kind::Const(_)))
}
