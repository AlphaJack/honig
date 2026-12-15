//! The cookies of a `Set-Cookie` response header, which a browser hides from the code of the page.

use serde::de::{self, SeqAccess, Visitor};
use serde::ser::SerializeSeq;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The cookies of a `Set-Cookie` response header, each on a header line of its own (RFC 6265 section 3 forbids
/// joining them: an `Expires` date contains a comma).
///
/// A browser hides `Set-Cookie` from every response that a page reads, of its own origin too (the Fetch standard),
/// while it stores the cookies. So a client in a browser decodes the header as hidden, never as missing. A server
/// cannot answer with a hidden header: only the decoding of a response in a browser makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetCookie(Option<Vec<String>>);

impl SetCookie {
    /// One cookie: `session=abc; HttpOnly; Secure`.
    #[must_use]
    pub fn new(cookie: impl Into<String>) -> Self {
        Self(Some(vec![cookie.into()]))
    }

    /// Adds a cookie on a header line of its own.
    #[must_use]
    pub fn and(mut self, cookie: impl Into<String>) -> Self {
        self.0.get_or_insert_with(Vec::new).push(cookie.into());
        self
    }

    /// Returns the cookies, one per header line. `None` when the browser hid the header.
    #[must_use]
    pub fn cookies(&self) -> Option<&[String]> {
        self.0.as_deref()
    }

    /// Returns whether the browser hid the header. It stored the cookies all the same.
    #[must_use]
    pub const fn is_hidden(&self) -> bool {
        self.0.is_none()
    }

    /// The header of a response that a browser read.
    pub(crate) const fn hidden() -> Self {
        Self(None)
    }
}

impl FromIterator<String> for SetCookie {
    fn from_iter<I: IntoIterator<Item = String>>(cookies: I) -> Self {
        Self(Some(cookies.into_iter().collect()))
    }
}

/// The cookies as an array: one header line each. A hidden header has none.
impl Serialize for SetCookie {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let cookies = self.cookies().unwrap_or_default();
        let mut seq = s.serialize_seq(Some(cookies.len()))?;
        for cookie in cookies {
            seq.serialize_element(cookie)?;
        }
        seq.end()
    }
}

/// One cookie from a string, or several from an array of strings.
impl<'de> Deserialize<'de> for SetCookie {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Cookies;
        impl<'de> Visitor<'de> for Cookies {
            type Value = SetCookie;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a cookie or an array of cookies")
            }
            fn visit_str<E: de::Error>(self, cookie: &str) -> Result<SetCookie, E> {
                Ok(SetCookie::new(cookie))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<SetCookie, A::Error> {
                let mut cookies = vec![];
                while let Some(cookie) = seq.next_element::<String>()? {
                    cookies.push(cookie);
                }
                Ok(SetCookie(Some(cookies)))
            }
        }
        d.deserialize_any(Cookies)
    }
}

#[cfg(test)]
mod tests {
    use super::SetCookie;

    #[test]
    fn each_cookie_is_a_line_of_its_own() {
        let two = SetCookie::new("a=1; Expires=Wed, 21 Oct 2026 07:28:00 GMT").and("b=2");
        assert_eq!(
            serde_json::to_value(&two).unwrap(),
            serde_json::json!(["a=1; Expires=Wed, 21 Oct 2026 07:28:00 GMT", "b=2"])
        );
        assert_eq!(serde_json::from_value::<SetCookie>(serde_json::json!("a=1")).unwrap(), SetCookie::new("a=1"));
        assert!(SetCookie::hidden().is_hidden() && SetCookie::hidden().cookies().is_none());
    }

    #[test]
    fn cookies_that_arrived_are_not_hidden() {
        assert!(!SetCookie::new("a=1").is_hidden());
        assert!(SetCookie(None).is_hidden());
    }
}
