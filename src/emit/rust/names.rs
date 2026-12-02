//! Names in Rust: `PascalCase` for types and variants and `snake_case` for the rest. Keywords are escaped with a
//! trailing `_`. A [`Name`] never ends in `_`. So an escaped keyword cannot meet another name.

use crate::ir::names::{Name, Reserved, capitalize};
use crate::text::KEYWORDS;

/// Prelude names generated code uses unqualified. A shared response type avoids them: one named `string` would
/// otherwise declare a `String` that shadows the standard one in its module.
const PRELUDE: &[&str] = &[
    "Option",
    "Some",
    "None",
    "Result",
    "Ok",
    "Err",
    "String",
    "Vec",
    "Box",
    "From",
    "Into",
    "Default",
    "Send",
    "Sync",
    "Sized",
    "Copy",
    "Clone",
    "Eq",
    "PartialEq",
    "Ord",
    "PartialOrd",
    "Iterator",
    "ToString",
    "ToOwned",
    "Drop",
    "Fn",
    "FnMut",
    "FnOnce",
    "Future",
    "Debug",
];

/// What generated Rust keeps for itself. A plain alias with a prelude name is the type it aliases. No module of an
/// operation gets the name of one of the own modules of the generated module.
pub(crate) const RESERVED: Reserved<'static> = Reserved {
    types: PRELUDE,
    operations: &["types", "operations", "client", "server", "documented_examples", "responses", "tags"],
};

fn escape(s: String) -> String {
    if KEYWORDS.contains(&s.as_str()) { s + "_" } else { s }
}

/// Converts a name to keyword-safe `snake_case` for fields, parameters, functions and modules.
pub(crate) fn snake(n: &Name) -> String {
    escape(n.snake())
}

/// Returns `PascalCase` and keyword-safe for types and variants.
pub(crate) fn pascal(n: &Name) -> String {
    escape(n.words().iter().map(|w| capitalize(w)).collect())
}

/// Returns the `PascalCase` name of a type: [`pascal`], escaped with `_` when it is a [`PRELUDE`] name. So a schema
/// named `String` is `String_` and the standard type keeps its name. A variant is no type and keeps [`pascal`]
/// (`Price::String`).
pub(crate) fn type_name(n: &Name) -> String {
    let name = pascal(n);
    if PRELUDE.contains(&name.as_str()) { name + "_" } else { name }
}

/// Returns the `PascalCase` name of a helper of `n`: its words, then `suffix`. The keyword escape applies to the
/// whole, so `Self` gives `SelfLimits` and not `Self_Limits`.
pub(crate) fn pascal_with(n: &Name, suffix: &str) -> String {
    pascal(&n.and(&Name::new(suffix)))
}

/// Returns the `snake_case` name of a helper of `n`: its words, then `suffix`. `match` gives `match_stream`.
pub(crate) fn snake_with(n: &Name, suffix: &str) -> String {
    snake(&n.and(&Name::new(suffix)))
}

/// Returns [`pascal`] with `suffix` after a [`PRELUDE`] name.
pub(crate) fn off_prelude(n: &Name, suffix: &str) -> String {
    let name = pascal(n);
    if PRELUDE.contains(&name.as_str()) { name + suffix } else { name }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cases() {
        let (s, p) = (|x: &str| snake(&Name::new(x)), |x: &str| pascal(&Name::new(x)));
        assert_eq!(s("orderId"), "order_id");
        assert_eq!(s("X-Rate-Limit"), "x_rate_limit");
        assert_eq!(s("HTTPServer"), "http_server");
        assert_eq!(s("type"), "type_");
        assert_eq!(s("123abc"), "n123abc");
        assert_eq!(s("+1"), "plus1");
        assert_eq!(s("$ref"), "ref_");
        assert_eq!(s("s3Bucket"), "s3_bucket");
        assert_eq!(p("order_line"), "OrderLine");
        assert_eq!(p("KindVariant2Variant2"), "KindVariant2Variant2");
        assert_eq!(p("self"), "Self_");
        assert_eq!(p("2fa"), "N2fa");
        assert_eq!(p(""), "Empty");
        assert_eq!(off_prelude(&Name::new("string"), "Response"), "StringResponse");
        assert_eq!(type_name(&Name::new("string")), "String_");
        assert_eq!(type_name(&Name::new("string_list")), "StringList");
    }

    /// Letters of any script stay. Characters that no identifier contains split words as `-` does.
    #[test]
    fn names_keep_the_letters_of_every_script() {
        let (s, p) = (|x: &str| snake(&Name::new(x)), |x: &str| pascal(&Name::new(x)));
        assert_eq!(
            (s("Ar e Ventilação").as_str(), p("Ar e Ventilação").as_str()),
            ("ar_e_ventilação", "ArEVentilação")
        );
        assert_eq!(p("リクエストされたページが見つかりませんでした"), "リクエストされたページが見つかりませんでした");
        assert_eq!(s("在庫、出荷。"), "在庫_出荷");
        assert_eq!(s("²"), "value");
    }

    /// A helper is named after the words of its owner: the keyword escape applies to the whole name.
    #[test]
    fn helpers_of_a_keyword_are_named_before_its_escape() {
        assert_eq!(snake_with(&Name::new("match"), "stream"), "match_stream");
        assert_eq!(pascal_with(&Name::new("self"), "Limits"), "SelfLimits");
        assert_eq!(pascal_with(&Name::new("order"), "Limits"), "OrderLimits");
    }

    /// One capital at the start before a capitalized word joins it in snake case. Pascal case keeps both capitals. A
    /// separator, a lowercase start or a capital later in the name still splits.
    #[test]
    fn a_leading_capital_joins_the_next_word_in_snake_case() {
        let (s, p) = (|x: &str| snake(&Name::new(x)), |x: &str| pascal(&Name::new(x)));
        let names = [("ETag", "etag", "ETag"), ("OAuth2", "oauth2", "OAuth2"), ("IPv4", "ipv4", "IPv4")];
        let split = [("oAuth2", "o_auth2", "OAuth2"), ("xPosition", "x_position", "XPosition")];
        let more = [
            ("getAToB", "get_a_to_b", "GetAToB"),
            ("X-Next", "x_next", "XNext"),
            ("ETagValue", "etag_value", "ETagValue"),
        ];
        for (name, snake_case, pascal_case) in names.into_iter().chain(split).chain(more) {
            assert_eq!((s(name).as_str(), p(name).as_str()), (snake_case, pascal_case), "{name}");
        }
        assert_eq!(Name::new("ETag").key(), Name::new("etag").key(), "they collide in snake case");
    }
}
