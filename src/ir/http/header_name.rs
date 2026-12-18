//! Header field names, which ignore ASCII case.

/// The name of a header field. Two names are equal when they differ only in ASCII case (RFC 9110 section 5.1).
#[derive(Debug, Clone)]
pub(crate) struct HeaderName(String);

impl HeaderName {
    /// Creates the name `name`, as the description spells it.
    pub(crate) fn new(name: &str) -> Self {
        Self(name.to_owned())
    }
}

impl std::ops::Deref for HeaderName {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

impl PartialEq for HeaderName {
    fn eq(&self, other: &Self) -> bool {
        self.0.eq_ignore_ascii_case(&other.0)
    }
}

impl Eq for HeaderName {}

impl PartialEq<str> for HeaderName {
    fn eq(&self, other: &str) -> bool {
        self.0.eq_ignore_ascii_case(other)
    }
}

impl PartialEq<&str> for HeaderName {
    fn eq(&self, other: &&str) -> bool {
        *self == **other
    }
}

#[cfg(test)]
mod tests {
    use super::HeaderName;

    /// Two spellings of a header name that differ only in ASCII case are one name.
    #[test]
    fn header_names_ignore_ascii_case() {
        assert_eq!(HeaderName::new("X-Request-Id"), HeaderName::new("x-request-id"));
        assert_ne!(HeaderName::new("X-Request-Id"), HeaderName::new("X-Order-Id"));
    }
}
