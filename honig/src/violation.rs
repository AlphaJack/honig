//! Where a value breaks its schema and why.

use std::cell::RefCell;

use serde::Serialize;

/// A constraint a value breaks: where (JSON pointer), which keyword and why. It encodes as a unit of JSON Schema's
/// output format.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Violation {
    /// JSON pointer into the request, e.g. `/body/tags/0`.
    #[serde(rename = "instanceLocation")]
    pub instance_location: String,
    /// The keyword of the schema that the value breaks. A value inside `then` or `oneOf` reports the keyword that
    /// failed inside it.
    #[serde(skip)]
    pub keyword: Keyword,
    /// What is wrong, for people. Match on [`keyword`](Self::keyword) instead.
    pub message: String,
}

impl Violation {
    /// Returns a violation of `keyword` at `instance_location`.
    #[must_use]
    pub fn new(instance_location: impl Into<String>, keyword: Keyword, message: impl Into<String>) -> Self {
        Self { instance_location: instance_location.into(), keyword, message: message.into() }
    }
}

/// A keyword of JSON Schema 2020-12 that a value can break.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Keyword {
    /// `type`, and a value that does not decode as the type that the schema describes.
    Type,
    /// `enum`.
    Enum,
    /// `const`.
    Const,
    /// `multipleOf`.
    MultipleOf,
    /// `maximum`.
    Maximum,
    /// `exclusiveMaximum`.
    ExclusiveMaximum,
    /// `minimum`.
    Minimum,
    /// `exclusiveMinimum`.
    ExclusiveMinimum,
    /// `maxLength`.
    MaxLength,
    /// `minLength`.
    MinLength,
    /// `pattern`.
    Pattern,
    /// `maxItems`.
    MaxItems,
    /// `minItems`.
    MinItems,
    /// `uniqueItems`.
    UniqueItems,
    /// `maxContains`.
    MaxContains,
    /// `minContains`.
    MinContains,
    /// `maxProperties`.
    MaxProperties,
    /// `minProperties`.
    MinProperties,
    /// `required`.
    Required,
    /// `dependentRequired`.
    DependentRequired,
    /// `format`, and the encoding of a value (`contentEncoding`, a decimal or a time).
    Format,
    /// `anyOf`.
    AnyOf,
    /// `oneOf`.
    OneOf,
    /// `not`.
    Not,
    /// `items` or `prefixItems`: an item where the schema allows none.
    Items,
    /// `additionalProperties`.
    AdditionalProperties,
    /// `propertyNames`.
    PropertyNames,
    /// `unevaluatedItems`.
    UnevaluatedItems,
    /// `unevaluatedProperties`.
    UnevaluatedProperties,
    /// The schema `false`: no value is allowed.
    False,
}

impl Keyword {
    /// Returns the keyword as JSON Schema spells it: `minLength`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Type => "type",
            Self::Enum => "enum",
            Self::Const => "const",
            Self::MultipleOf => "multipleOf",
            Self::Maximum => "maximum",
            Self::ExclusiveMaximum => "exclusiveMaximum",
            Self::Minimum => "minimum",
            Self::ExclusiveMinimum => "exclusiveMinimum",
            Self::MaxLength => "maxLength",
            Self::MinLength => "minLength",
            Self::Pattern => "pattern",
            Self::MaxItems => "maxItems",
            Self::MinItems => "minItems",
            Self::UniqueItems => "uniqueItems",
            Self::MaxContains => "maxContains",
            Self::MinContains => "minContains",
            Self::MaxProperties => "maxProperties",
            Self::MinProperties => "minProperties",
            Self::Required => "required",
            Self::DependentRequired => "dependentRequired",
            Self::Format => "format",
            Self::AnyOf => "anyOf",
            Self::OneOf => "oneOf",
            Self::Not => "not",
            Self::Items => "items",
            Self::AdditionalProperties => "additionalProperties",
            Self::PropertyNames => "propertyNames",
            Self::UnevaluatedItems => "unevaluatedItems",
            Self::UnevaluatedProperties => "unevaluatedProperties",
            Self::False => "false",
        }
    }
}

thread_local! {
    /// The keyword of the last error that this thread made, with the text that the error has. Serde carries an error
    /// as text alone: [`keyword_of`] finds its keyword again by that text.
    static LAST: RefCell<Option<(Keyword, String)>> = const { RefCell::new(None) };
}

/// Records that the error whose text is `text` breaks `keyword`.
pub(crate) fn record(keyword: Keyword, text: String) {
    LAST.set(Some((keyword, text)));
}

/// Returns the keyword that the error whose text is `text` breaks. Honig's own errors record theirs (the last one that
/// this thread made counts, if its text is `text`). Serde's own say it in their wording: a missing field breaks
/// `required`, an unknown field `additionalProperties`, an unknown variant `enum`, any other `type`.
pub(crate) fn keyword_of(text: &str) -> Keyword {
    let recorded = LAST.with_borrow(|last| last.as_ref().filter(|(_, t)| t == text).map(|(k, _)| *k));
    recorded.unwrap_or_else(|| {
        if text.starts_with("missing field") {
            Keyword::Required
        } else if text.starts_with("unknown field") {
            Keyword::AdditionalProperties
        } else if text.contains("unknown variant") {
            Keyword::Enum
        } else {
            Keyword::Type
        }
    })
}

/// Returns a serde error with `message` that breaks `keyword`.
pub fn fail<E: serde::de::Error>(keyword: Keyword, message: impl std::fmt::Display) -> E {
    recorded(keyword, E::custom(message))
}

/// Returns `e`, an error that breaks `keyword`, recorded so that its keyword is found again by its text.
pub(crate) fn recorded<E: std::fmt::Display>(keyword: Keyword, e: E) -> E {
    record(keyword, e.to_string());
    e
}

#[cfg(test)]
mod tests {
    use super::{Keyword, keyword_of, record};

    #[test]
    fn an_error_keeps_its_keyword_only_under_its_own_text() {
        record(Keyword::MinLength, "at least 2 characters required, found 1".to_owned());
        assert_eq!(keyword_of("at least 2 characters required, found 1"), Keyword::MinLength);
        assert_eq!(
            keyword_of("invalid type: integer `7`, expected a string"),
            Keyword::Type,
            "an older error is no answer"
        );
        assert_eq!(keyword_of("missing field `name`"), Keyword::Required);
        assert_eq!(keyword_of("unknown field `x`, expected `name`"), Keyword::AdditionalProperties);
        assert_eq!(keyword_of("unknown variant `silver`, expected `gold`"), Keyword::Enum);
    }
}
