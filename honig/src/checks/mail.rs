//! Mail addresses and host names: types only a valid value can be.

/// Does `value` have `format` (an email or host name format)?
pub(super) fn is(value: &str, format: &str) -> bool {
    match format {
        "email" => email(value, Charset::Ascii),
        "idn-email" => email(value, Charset::Unicode),
        "hostname" => hostname(value, Charset::Ascii),
        _ => hostname(value, Charset::Unicode),
    }
}

/// The characters a format accepts beyond ASCII: none for `email` and `hostname`, any for their `idn-` forms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Charset {
    Ascii,
    Unicode,
}

use idna::uts46::{AsciiDenyList, DnsLength, Hyphens, Uts46};

/// RFC 5321 section 4.5.3.1.1: the longest local part in octets.
const LOCAL: usize = 64;
/// RFC 5321 section 4.5.3.1.3: the longest path is 256 octets with its angle brackets.
const ADDRESS: usize = 254;

/// Returns a host name with RFC 1123 labels (`hostname`) or IDNA2008 labels (`idn-hostname`). In ASCII each label
/// contains 1 to 63 octets of letters, digits and inner hyphens. The name contains 253 in all. A punycode label
/// (`xn--`) must decode to a valid one.
fn hostname(value: &str, charset: Charset) -> bool {
    plain_name(value) || mapped_name(value, charset)
}

/// Returns a host name as [`hostname`] parses it, through UTS 46 mapping.
fn mapped_name(value: &str, charset: Charset) -> bool {
    // The labels as UTS 46 maps them: `\u{3002}` separates two labels and a zero width space is dropped.
    let (mapped, mapping) = Uts46::new().to_unicode(value.as_bytes(), AsciiDenyList::STD3, Hyphens::Check);
    (charset == Charset::Unicode || value.is_ascii())
        && !value.is_empty()
        && mapping.is_ok()
        && Uts46::new().to_ascii(value.as_bytes(), AsciiDenyList::STD3, Hyphens::Check, DnsLength::Verify).is_ok()
        && mapped.trim_end_matches('.').split('.').all(idna2008_label)
}

/// The most octets of a label (RFC 1035 section 2.3.4).
const LABEL: usize = 63;
/// The most octets of a host name without its root dot.
const NAME: usize = 253;

/// Returns a host name of plain ASCII labels that the full check accepts without parsing it again: letters, digits
/// and inner hyphens, no label an A-label or with `--` where UTS 46 reserves it. UTS 46 maps such a name to itself
/// and lower case. Any other name gets the full check, so a `false` here refuses nothing.
fn plain_name(value: &str) -> bool {
    (1..=NAME).contains(&value.len())
        && value.split('.').all(|label| {
            let b = label.as_bytes();
            (1..=LABEL).contains(&b.len())
                && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'-')
                && b.first() != Some(&b'-')
                && b.last() != Some(&b'-')
                && b.get(2..ACE.len()) != Some(b"--")
        })
}

/// The prefix of an A-label (RFC 5890 section 2.3.2.1).
const ACE: &str = "xn--";
/// The Greek script (RFC 5892 appendix A.4).
const GREEK: [(char, char); 2] = [('\u{370}', '\u{3FF}'), ('\u{1F00}', '\u{1FFF}')];
/// The Hebrew script (appendix A.5 and A.6).
const HEBREW: [(char, char); 2] = [('\u{590}', '\u{5FF}'), ('\u{FB1D}', '\u{FB4F}')];
/// Hiragana, Katakana and Han (appendix A.7).
const JAPANESE: [(char, char); 7] = [
    ('\u{3040}', '\u{309F}'),
    ('\u{30A0}', '\u{30FF}'),
    ('\u{31F0}', '\u{31FF}'),
    ('\u{3400}', '\u{4DBF}'),
    ('\u{4E00}', '\u{9FFF}'),
    ('\u{F900}', '\u{FAFF}'),
    ('\u{20000}', '\u{2A6DF}'),
];

/// Returns RFC 5892 beyond UTS 46: the code points it makes DISALLOWED (section 2.6) and the CONTEXTO rules of its
/// appendix A. An A-label (`xn--...`) is checked as the label it decodes to.
fn idna2008_label(label: &str) -> bool {
    let decoded;
    let label = match label.get(..ACE.len()).filter(|p| p.eq_ignore_ascii_case(ACE)) {
        Some(_) => match label.get(ACE.len()..).and_then(idna::punycode::decode_to_string) {
            Some(d) => {
                decoded = d;
                decoded.as_str()
            }
            None => return false,
        },
        None => label,
    };
    let chars: Vec<char> = label.chars().collect();
    let within = |ranges: &[(char, char)], c: char| ranges.iter().any(|(lo, hi)| (*lo..=*hi).contains(&c));
    let greek = |c: char| within(&GREEK, c) && c != '\u{375}';
    let hebrew = |c: char| within(&HEBREW, c);
    let japanese = |c: char| c != '\u{30FB}' && within(&JAPANESE, c);
    chars.iter().enumerate().all(|(i, &c)| {
        let (before, after) = (i.checked_sub(1).and_then(|j| chars.get(j)), chars.get(i + 1));
        match c {
            // Section 2.6: DISALLOWED exceptions.
            '\u{640}' | '\u{7FA}' | '\u{302E}' | '\u{302F}' | '\u{3031}'..='\u{3035}' | '\u{303B}' => false,
            // Appendix A.3 MIDDLE DOT: between two `l`.
            '\u{B7}' => before == Some(&'l') && after == Some(&'l'),
            // A.4 GREEK LOWER NUMERAL SIGN (KERAIA): followed by Greek.
            '\u{375}' => after.is_some_and(|&a| greek(a)),
            // A.5 and A.6 HEBREW GERESH and GERSHAYIM: preceded by Hebrew.
            '\u{5F3}' | '\u{5F4}' => before.is_some_and(|&b| hebrew(b)),
            // A.7 KATAKANA MIDDLE DOT: the label has Hiragana, Katakana or Han.
            '\u{30FB}' => chars.iter().any(|&x| japanese(x)),
            c => letter_digit(c),
        }
    })
}

/// Returns RFC 5892 section 2.1 `LetterDigits` (letters, decimal digits and marks), the hyphen and the PVALID
/// exceptions of section 2.6. The joiners of appendix A.1 and A.2 stay to UTS 46. Punctuation, symbols and spaces
/// are DISALLOWED: `xn--7a` decodes to an inverted exclamation mark.
fn letter_digit(c: char) -> bool {
    use icu_properties::props::GeneralCategory as Gc;
    let category = icu_properties::CodePointMapData::<Gc>::new().get(c);
    matches!(c, '-' | '\u{200C}' | '\u{200D}' | '\u{6FD}' | '\u{6FE}' | '\u{F0B}' | '\u{3007}')
        || matches!(
            category,
            Gc::LowercaseLetter
                | Gc::UppercaseLetter
                | Gc::OtherLetter
                | Gc::ModifierLetter
                | Gc::DecimalNumber
                | Gc::NonspacingMark
                | Gc::SpacingMark
        )
}

/// Returns an RFC 5321 Mailbox (`email`) or an RFC 6531 one that may contain UTF-8 (`idn-email`). It is a dot-atom
/// or a quoted local part, then `@`, then a host name or an address literal (`[192.0.2.1]` or `[IPv6:::1]`).
fn email(value: &str, charset: Charset) -> bool {
    // A quoted local part may contain `@`; the domain cannot.
    let Some((local, domain)) = value.rsplit_once('@') else { return false };
    (charset == Charset::Unicode || value.is_ascii())
        && local.len() <= LOCAL
        && value.len() <= ADDRESS
        && local_part(local, charset)
        && (address_literal(domain) || hostname(domain, charset))
}

/// Returns a dot-atom (atoms of `atext` between single dots) or a quoted string.
fn local_part(local: &str, charset: Charset) -> bool {
    match local.strip_prefix('"').and_then(|l| l.strip_suffix('"')) {
        Some(quoted) => quoted_string(quoted, charset),
        None => local.split('.').all(|atom| !atom.is_empty() && atom.chars().all(|c| atext(c, charset))),
    }
}

/// Returns RFC 5321 `atext`: letters, digits and ``!#$%&'*+-/=?^_`{|}~``. RFC 6531 adds any non-ASCII character.
fn atext(c: char, charset: Charset) -> bool {
    c.is_ascii_alphanumeric() || "!#$%&'*+-/=?^_`{|}~".contains(c) || (charset == Charset::Unicode && !c.is_ascii())
}

/// Returns the inside of a quoted string. That is printable ASCII except `"` and `\`. Or `\` before a printable
/// character.
fn quoted_string(inner: &str, charset: Charset) -> bool {
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        let ok = match c {
            '\\' => chars.next().is_some_and(|q| (' '..='~').contains(&q)),
            '"' => false,
            c => (' '..='~').contains(&c) || (charset == Charset::Unicode && !c.is_ascii()),
        };
        if !ok {
            return false;
        }
    }
    true
}

/// Returns RFC 5321 section 4.1.3: `[IPv4]` or `[IPv6:address]`.
fn address_literal(domain: &str) -> bool {
    domain.strip_prefix('[').and_then(|d| d.strip_suffix(']')).is_some_and(|inner| {
        // ABNF literal text is case-insensitive (RFC 5234 section 2.3): `ipv6:` is the same tag.
        const TAG: &str = "IPv6:";
        match inner.get(..TAG.len()).filter(|t| t.eq_ignore_ascii_case(TAG)).and_then(|_| inner.get(TAG.len()..)) {
            Some(v6) => v6.parse::<std::net::Ipv6Addr>().is_ok(),
            None => inner.parse::<std::net::Ipv4Addr>().is_ok(),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::Charset::{Ascii, Unicode};
    use super::{LABEL, email, hostname, mapped_name, plain_name};
    use crate::{EmailStr, IdnHostnameStr};

    #[test]
    fn only_a_valid_value_is_one() {
        assert_eq!(EmailStr::try_from("ann@example.com").map(EmailStr::into_inner), Ok("ann@example.com".to_owned()));
        assert_eq!(
            EmailStr::try_from("x"),
            Err(crate::BuildError::value(crate::Keyword::Format, "is not a valid email".to_owned()))
        );
        let decoded: Result<EmailStr, _> = serde_json::from_str("\"x\"");
        assert!(decoded.unwrap_err().to_string().contains("is not a valid email"));
        let site: IdnHostnameStr = serde_json::from_str("\"bücher.example\"").unwrap();
        assert_eq!(serde_json::to_string(&site).unwrap(), "\"bücher.example\"", "the value as written");
    }

    /// JSON Schema Test Suite, draft 2020-12, `optional/format/email.json` and `idn-email.json`.
    #[test]
    fn email_follows_the_test_suite() {
        let valid = [
            "joe.bloggs@example.com",
            "te~st@example.com",
            "~test@example.com",
            "test~@example.com",
            "\"joe bloggs\"@example.com",
            "\"joe..bloggs\"@example.com",
            "\"joe@bloggs\"@example.com",
            "joe.bloggs@[127.0.0.1]",
            "joe.bloggs@[IPv6:::1]",
            "te.s.t@example.com",
            "user@localhost",
        ];
        let invalid = [
            "2962",
            ".test@example.com",
            "test.@example.com",
            "te..st@example.com",
            "joe.bloggs@invalid=domain.com",
            "joe.bloggs@[127.0.0.300]",
            "user@-leading-hyphen.com",
            "\"unterminated@example.com",
            "실례@실례.테스트",
        ];
        for v in valid {
            assert!(email(v, Ascii), "valid email: {v}");
        }
        for v in invalid {
            assert!(!email(v, Ascii), "invalid email: {v}");
        }
        assert!(email("실례@실례.테스트", Unicode), "idn-email allows UTF-8");
        assert!(!email("2962", Unicode));
        assert!(!email(&format!("{}@example.com", "a".repeat(65)), Ascii), "a local part over 64 octets");
    }

    /// Every name the plain path accepts, the mapped path accepts too: names of up to six octets of letters,
    /// digits, hyphens and dots, and labels and names at their longest.
    #[test]
    fn a_plain_name_is_one_that_mapping_takes() {
        const ALPHABET: [u8; 5] = *b"aZ0-.";
        let mut names: Vec<String> = vec![];
        for len in 1..=6_u32 {
            for i in 0..ALPHABET.len().pow(len) {
                let mut i = i;
                let name = (0..len).map(|_| {
                    let c = ALPHABET[i % ALPHABET.len()];
                    i /= ALPHABET.len();
                    char::from(c)
                });
                names.push(name.collect());
            }
        }
        let label = "a".repeat(LABEL);
        names.extend([label.clone(), format!("{label}a"), format!("{label}.{label}.{label}.{}", "a".repeat(61))]);
        names.extend([
            "xn--4gbwdl".to_owned(),
            "ab--c".to_owned(),
            "abc--d".to_owned(),
            format!("{label}.{label}.{label}.{label}"),
        ]);
        let mut plain = 0;
        for name in &names {
            if plain_name(name) {
                plain += 1;
                assert!(mapped_name(name, Ascii) && mapped_name(name, Unicode), "plain but not mapped: {name}");
            }
        }
        assert!(plain > 1000, "the plain path accepted {plain} names");
    }

    /// JSON Schema Test Suite, draft 2020-12, `optional/format/hostname.json` and `idn-hostname.json`.
    #[test]
    fn hostname_follows_the_test_suite() {
        let label = "a".repeat(63);
        for v in ["www.example.com", "xn--4gbwdl.xn--wgbh1c", "hostname", &label] {
            assert!(hostname(v, Ascii), "valid hostname: {v}");
        }
        for v in [
            "",
            "-a-host-name-that-starts-with--",
            "not_a_valid_host_name",
            "a-vvvvvvvvvvvvvvvveeeeeeeeeeeeeeeerrrrrrrrrrrrrrrryyyyyyyyyyyyyyyy-long-host-name-component",
            "xn--X",
            "XN--aa---o47jg78q",
            "실례.테스트",
        ] {
            assert!(!hostname(v, Ascii), "invalid hostname: {v}");
        }
        assert!(hostname("실례.테스트", Unicode), "idn-hostname allows Unicode labels");
        assert!(!hostname("〮실례.테스트", Unicode), "a combining mark cannot start a label");
    }

    /// The local part of `email` is ASCII. `idn-email` adds any non-ASCII character but no more ASCII.
    #[test]
    fn only_idn_email_allows_non_ascii_local_parts() {
        assert!(!email("ü@example.com", Ascii) && email("ü@example.com", Unicode));
        assert!(!email("a(b@example.com", Unicode));
        assert!(!email("\"ü\"@example.com", Ascii) && email("\"ü\"@example.com", Unicode));
        assert!(!email("\"a\tb\"@example.com", Unicode));
    }

    /// RFC 5892 appendix A: a middle dot stands between two `l`, a keraia before a Greek letter. A katakana middle
    /// dot needs Japanese in its label.
    #[test]
    fn idn_hostname_follows_the_context_rules() {
        assert!(hostname("l\u{B7}l", Unicode) && !hostname("a\u{B7}b", Unicode) && !hostname("l\u{B7}a", Unicode));
        assert!(hostname("\u{3B1}\u{375}\u{3B2}", Unicode) && !hostname("\u{3B1}\u{375}\u{375}\u{3B2}", Unicode));
        assert!(hostname("\u{30A2}\u{30FB}\u{30A2}", Unicode) && !hostname("a\u{30FB}b", Unicode));
    }

    /// RFC 5892 section 2.1: a label contains letters, digits and marks. `xn--7a` is an inverted exclamation mark.
    #[test]
    fn an_idn_label_holds_letters_digits_and_marks() {
        assert!(!hostname("xn--7a", Unicode) && !hostname("a\u{A1}b", Unicode));
        assert!(hostname("b\u{FC}cher", Unicode) && hostname("xn--bcher-kva", Unicode) && hostname("a-b", Unicode));
        assert!(hostname("\u{915}\u{94D}\u{200D}", Unicode), "a joiner after a virama stays valid");
        assert!(hostname("a\u{3002}b", Unicode) && hostname("a\u{200B}b", Unicode), "UTS 46 maps these first");
    }
}
