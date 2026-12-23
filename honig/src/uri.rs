//! `uri-reference`, `iri` and `iri-reference`: the grammars of RFC 3986 and RFC 3987, and its percent-encoding (RFC
//! 3986 section 2.1).

/// Which characters a reference may contain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Chars {
    /// ASCII only (RFC 3986).
    Uri,
    /// ASCII and the non-ASCII characters of RFC 3987 (`ucschar`, and `iprivate` in a query).
    Iri,
}

/// How many values a byte has.
const BYTES: usize = 1 << u8::BITS;
/// The bytes that a text contains as they are: `true` at each of them.
pub(crate) type ByteSet = [bool; BYTES];

/// `unreserved` and `sub-delims` without the letters and digits.
pub(crate) const PLAIN: &str = "-._~!$&'()*+,;=";
/// The ASCII characters of a path: `PLAIN`, `pchar`'s `:` and `@`, and the `/` between segments.
static PATH: ByteSet = ascii(PLAIN, ":@/");
/// The ASCII characters of a query and a fragment.
pub(crate) static QUERY: ByteSet = ascii(PLAIN, ":@/?");
/// The ASCII characters of a user name, and of the text of a future IP literal.
static USERINFO: ByteSet = ascii(PLAIN, ":");
/// The ASCII characters of a host name.
static HOST: ByteSet = ascii(PLAIN, "");

/// Returns the set of letters, digits, `plain` and `extra`.
pub(crate) const fn ascii(plain: &str, extra: &str) -> ByteSet {
    let mut set = [false; BYTES];
    let mut b: u8 = 0;
    while b.is_ascii() {
        set[b as usize] = b.is_ascii_alphanumeric();
        b += 1;
    }
    with(with(set, plain), extra)
}

/// Returns `set` with the bytes of `chars`.
const fn with(mut set: ByteSet, chars: &str) -> ByteSet {
    let (bytes, mut i) = (chars.as_bytes(), 0);
    while i < bytes.len() {
        set[bytes[i] as usize] = true;
        i += 1;
    }
    set
}

/// The digits of a percent-encoded octet.
pub(crate) const PCT_DIGITS: usize = 2;

/// The radix of a hexadecimal digit as in a percent escape or a character reference.
pub const HEX: u32 = 16;

/// Returns the value of a hexadecimal digit byte as in a percent escape.
#[cfg(feature = "server")]
pub(crate) fn hex_digit(b: u8) -> Option<u32> {
    char::from(b).to_digit(HEX)
}

/// A percent escape's length: `%` and two hexadecimal digits.
#[cfg(feature = "server")]
pub(crate) const PCT_ESCAPE: usize = "%XX".len();

/// Returns whether each of `digits` is a hexadecimal digit.
#[must_use]
pub fn is_hex(digits: &str) -> bool {
    digits.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Returns whether a URI path contains `c` as it is: a `pchar` or `/`.
#[must_use]
pub fn is_path_char(c: char) -> bool {
    u8::try_from(c).is_ok_and(|b| PATH[usize::from(b)])
}

/// The ranges of RFC 3987's `ucschar`.
const UCSCHAR: [(u32, u32); 17] = [
    (0xA0, 0xD7FF),
    (0xF900, 0xFDCF),
    (0xFDF0, 0xFFEF),
    (0x1_0000, 0x1_FFFD),
    (0x2_0000, 0x2_FFFD),
    (0x3_0000, 0x3_FFFD),
    (0x4_0000, 0x4_FFFD),
    (0x5_0000, 0x5_FFFD),
    (0x6_0000, 0x6_FFFD),
    (0x7_0000, 0x7_FFFD),
    (0x8_0000, 0x8_FFFD),
    (0x9_0000, 0x9_FFFD),
    (0xA_0000, 0xA_FFFD),
    (0xB_0000, 0xB_FFFD),
    (0xC_0000, 0xC_FFFD),
    (0xD_0000, 0xD_FFFD),
    (0xE_1000, 0xE_FFFD),
];
/// The ranges of RFC 3987's `iprivate`.
const IPRIVATE: [(u32, u32); 3] = [(0xE000, 0xF8FF), (0xF_0000, 0xF_FFFD), (0x10_0000, 0x10_FFFD)];

/// Is `text` a reference (`URI-reference` or `IRI-reference`) or, when `absolute`, a URI or IRI with a scheme?
pub(crate) fn is_reference(text: &str, chars: Chars, absolute: bool) -> bool {
    let (rest, fragment) = text.split_once('#').map_or((text, None), |(r, f)| (r, Some(f)));
    let (rest, query) = rest.split_once('?').map_or((rest, None), |(r, q)| (r, Some(q)));
    if fragment.is_some_and(|f| !all(f, chars, &QUERY, false)) || query.is_some_and(|q| !all(q, chars, &QUERY, true)) {
        return false;
    }
    let (scheme, rest) = rest.split_once(':').filter(|(s, _)| is_scheme(s)).map_or((None, rest), |(s, r)| (Some(s), r));
    if absolute && scheme.is_none() {
        return false;
    }
    if let Some(after) = rest.strip_prefix("//") {
        let (authority, path) = after.find('/').map_or((after, ""), |end| after.split_at(end));
        return is_authority(authority, chars) && all(path, chars, &PATH, false);
    }
    // Without a scheme the first segment contains no `:`: it would parse as one (`path-noscheme`).
    let first_has_colon = rest.split('/').next().is_some_and(|s| s.contains(':'));
    (scheme.is_some() || !first_has_colon) && all(rest, chars, &PATH, false)
}

/// Returns whether `s` is a scheme: `ALPHA *( ALPHA / DIGIT / "+" / "-" / "." )`.
#[must_use]
pub fn is_scheme(s: &str) -> bool {
    s.bytes().next().is_some_and(|b| b.is_ascii_alphabetic())
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
}

/// Checks the grammar `[ userinfo "@" ] host [ ":" port ]`.
fn is_authority(authority: &str, chars: Chars) -> bool {
    let (userinfo, host_port) = authority.split_once('@').map_or((None, authority), |(u, h)| (Some(u), h));
    if userinfo.is_some_and(|u| !all(u, chars, &USERINFO, false)) {
        return false;
    }
    let (host, port) = match host_port.strip_prefix('[') {
        Some(literal) => match literal.split_once(']') {
            Some((ip, port)) if is_ip_literal(ip) => ("", port),
            _ => return false,
        },
        None => host_port.rsplit_once(':').map_or((host_port, ""), |(h, p)| (h, p)),
    };
    let port = port.strip_prefix(':').unwrap_or(port);
    let port_ok = port.bytes().all(|b| b.is_ascii_digit()) && (port.is_empty() || host_port.contains(':'));
    port_ok && all(host, chars, &HOST, false)
}

/// Returns an IPv6 address or `IPvFuture` (`v` hex digits `.` and then text).
fn is_ip_literal(ip: &str) -> bool {
    if let Some(future) = ip.strip_prefix(['v', 'V']) {
        return future.split_once('.').is_some_and(|(version, rest)| {
            !version.is_empty()
                && version.bytes().all(|b| b.is_ascii_hexdigit())
                && !rest.is_empty()
                && all(rest, Chars::Uri, &USERINFO, false)
        });
    }
    ip.parse::<std::net::Ipv6Addr>().is_ok()
}

/// Does every character of `text` belong: an ASCII character of `allowed`, a percent-encoded octet, and for an IRI
/// `ucschar` (and `iprivate` when `private`)?
fn all(text: &str, chars: Chars, allowed: &ByteSet, private: bool) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        i += if allowed[usize::from(b)] {
            1
        } else if b == b'%' {
            let digits = bytes.get(i + 1..=i + PCT_DIGITS);
            if !digits.is_some_and(|d| d.iter().all(u8::is_ascii_hexdigit)) {
                return false;
            }
            1 + PCT_DIGITS
        } else {
            let c = text.get(i..).and_then(|rest| rest.chars().next());
            match c.filter(|&c| chars == Chars::Iri && (is_ucschar(c) || (private && in_ranges(c, &IPRIVATE)))) {
                Some(c) => c.len_utf8(),
                None => return false,
            }
        };
    }
    true
}

/// Returns a non-ASCII character that an IRI may contain anywhere.
pub(crate) fn is_ucschar(c: char) -> bool {
    in_ranges(c, &UCSCHAR)
}

/// Returns a character of a private-use range.
pub(crate) fn is_iprivate(c: char) -> bool {
    in_ranges(c, &IPRIVATE)
}

fn in_ranges(c: char, ranges: &[(u32, u32)]) -> bool {
    ranges.iter().any(|(lo, hi)| (*lo..=*hi).contains(&u32::from(c)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_set_holds_letters_digits_plain_and_its_own_characters() {
        for (set, own) in [(&PATH, ":@/"), (&QUERY, ":@/?"), (&USERINFO, ":"), (&HOST, "")] {
            for b in 0..=u8::MAX {
                let c = char::from(b);
                assert_eq!(
                    set[usize::from(b)],
                    c.is_ascii_alphanumeric() || PLAIN.contains(c) || own.contains(c),
                    "{own}: {c:?}"
                );
            }
        }
    }

    #[test]
    fn a_uri_reference_is_a_uri_or_a_relative_reference() {
        for valid in [
            "http://foo.bar/?baz=qux#quux",
            "//foo.bar/?baz=qux#quux",
            "/abc",
            "abc",
            "#fragment",
            "",
            "?q",
            "../a/b",
            "mailto:user@example.com",
            "http://[2001:db8::7]:8080/c=GB?objectClass?one",
            "http://[v1.fe80::a+en1]/",
            "http://user:pass@host:80/p%20q",
            "urn:oasis:names:specification:docbook:dtd:xml:4.1.2",
        ] {
            assert!(is_reference(valid, Chars::Uri, false), "{valid}");
        }
        for invalid in [
            "\\\\WINDOWS\\fileshare",
            "abc\\def",
            "#frag\\ment",
            "a b",
            "1a:b",
            "http://host:8a/",
            "http://[::1/",
            "http://[zz]/",
            "%2",
            "%g0",
            "%0g",
            "%\u{00e9}",
            "http://\u{00e9}.example/",
            "#a#b",
        ] {
            assert!(!is_reference(invalid, Chars::Uri, false), "{invalid}");
        }
    }

    #[test]
    fn an_iri_takes_non_ascii_characters_and_needs_a_scheme() {
        assert!(is_reference(
            "http://\u{0192}\u{00f8}\u{00f8}.\u{00df}\u{00e5}r/?\u{2202}\u{00e9}\u{0153}=\u{03c0}\u{00ee}x#\u{03c0}\u{00ee}\u{00fc}x",
            Chars::Iri,
            true
        ));
        assert!(is_reference("http://example.com/?\u{e000}", Chars::Iri, true), "iprivate in a query");
        assert!(!is_reference("http://example.com/\u{e000}", Chars::Iri, true), "iprivate outside a query");
        assert!(!is_reference("/abc", Chars::Iri, true), "no scheme");
        assert!(is_reference("/\u{00e2}\u{00e8}c", Chars::Iri, false));
        assert!(is_reference("/%20\u{00e2}%C3%A8c", Chars::Iri, false), "escapes beside a non-ASCII character");
        assert!(!is_reference("http://example.com/\u{fffe}", Chars::Iri, false), "a noncharacter");
    }

    /// RFC 3986 `IPvFuture`: `v`, hex digits, `.` and at least one more character.
    #[test]
    fn a_future_ip_literal_needs_text_after_its_version() {
        assert!(is_reference("http://[v1.x]/", Chars::Uri, true));
        assert!(!is_reference("http://[v1.]/", Chars::Uri, true));
    }

    /// RFC 3986 `authority`: the userinfo has no `@` or `/` of its own, the host may be empty and so may the port after
    /// its `:`.
    #[test]
    fn an_authority_may_have_an_empty_host_or_port() {
        for valid in ["file:///etc/hosts", "http://", "http://host:/", "http://:8080/", "http://u:p;w@[::1]:/"] {
            assert!(is_reference(valid, Chars::Uri, true), "{valid}");
        }
        for invalid in ["http://a b@host/", "http://u@v@host/", "http://u[x]@host/", "http://host:80:81/"] {
            assert!(!is_reference(invalid, Chars::Uri, true), "{invalid}");
        }
    }
}
