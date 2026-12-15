//! String literals as raw strings. `proc_macro2` writes every string literal with escapes, so a JSON example reads as
//! `"{\"id\":7}"`. A raw string, `r#"{"id":7}"#`, reads as the text itself.

/// Returns `code` with each string or byte string literal whose text has a `"` or `\` and no control character written
/// as a raw one, with as few `#` as its text needs. Comments, characters, C strings and raw strings stay as they are.
pub(crate) fn raw_strings(code: &str) -> String {
    let mut out = String::with_capacity(code.len());
    let mut rest = code;
    while let Some(at) = rest.bytes().position(|b| matches!(b, b'/' | b'\'' | b'"' | b'b' | b'r' | b'c')) {
        let (before, from) = rest.split_at(at);
        out.push_str(before);
        let len = match from.as_bytes() {
            [b'/', b'/', ..] => from.find('\n').unwrap_or(from.len()),
            [b'\'', b'\\', _, tail @ ..] => {
                tail.iter().position(|b| *b == b'\'').map_or(from.len(), |end| from.len() - tail.len() + end + 1)
            }
            [b'\'', ..] => from.char_indices().nth(2).filter(|(_, c)| *c == '\'').map_or(1, |(i, _)| i + 1),
            [b'"', ..] => quoted(from),
            [b'b' | b'c', b'"', ..] => 1 + quoted(from.split_at(1).1),
            [b'r', b'#' | b'"', ..] | [b'b' | b'c', b'r', b'#' | b'"', ..] if opens_raw(from) => raw_len(from),
            _ => 1,
        };
        let (literal, after) = from.split_at(len);
        let (prefix, text) =
            literal.strip_prefix('b').filter(|t| t.starts_with('"')).map_or(("", literal), |t| ("b", t));
        match raw(text).filter(|_| text.starts_with('"')) {
            Some(raw) => {
                out.push_str(prefix);
                out.push_str(&raw);
            }
            None => out.push_str(literal),
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

/// The base of the digits of a `\u{..}` escape.
const HEX: u32 = 16;

/// The length of the escaped literal at the start of `from`, its quotes included.
fn quoted(from: &str) -> usize {
    let mut escaped = false;
    for (i, c) in from.char_indices().skip(1) {
        match (escaped, c) {
            (true, _) => escaped = false,
            (false, '\\') => escaped = true,
            (false, '"') => return i + 1,
            (false, _) => {}
        }
    }
    from.len()
}

/// Whether `from` opens a raw literal: its prefix and `#` come before a `"`, which a raw identifier (`r#type`) lacks.
fn opens_raw(from: &str) -> bool {
    from.trim_start_matches(['b', 'c', 'r']).trim_start_matches('#').starts_with('"')
}

/// The length of the raw literal at the start of `from`, its prefix, quotes and `#` included.
fn raw_len(from: &str) -> usize {
    let open = from.find('"').unwrap_or(from.len());
    let (prefix, body) = from.split_at(open);
    let close = format!("\"{}", "#".repeat(prefix.matches('#').count()));
    body.get(1..).and_then(|text| text.find(&close)).map_or(from.len(), |end| open + 1 + end + close.len())
}

/// The raw string of `literal`, an escaped literal. `None` when its text has no `"` or `\`, or has a control
/// character, or an escape that is no quote, backslash or `\u{..}`.
fn raw(literal: &str) -> Option<String> {
    let mut text = String::with_capacity(literal.len());
    let mut chars = literal.strip_prefix('"')?.strip_suffix('"')?.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            text.push(c);
            continue;
        }
        match chars.next()? {
            c @ ('"' | '\\' | '\'') => text.push(c),
            'u' => {
                let hex: String = chars.by_ref().skip(1).take_while(|c| *c != '}').collect();
                let code = u32::from_str_radix(&hex, HEX).ok()?;
                text.push(char::from_u32(code)?);
            }
            _ => return None,
        }
    }
    if !text.contains(['"', '\\']) || text.chars().any(char::is_control) {
        return None;
    }
    let hashes = "#".repeat((0..=text.len()).find(|n| !text.contains(&format!("\"{}", "#".repeat(*n))))?);
    Some(format!("r{hashes}\"{text}\"{hashes}"))
}

#[cfg(test)]
mod tests {
    use super::raw_strings;

    #[test]
    fn json_bytes_become_a_raw_byte_string() {
        assert_eq!(raw_strings(r#"f(b"{\"id\":7}")"#), r##"f(br#"{"id":7}"#)"##);
        assert_eq!(raw_strings(r#"f(b"\xff\"")"#), r#"f(b"\xff\"")"#);
    }

    #[test]
    fn json_text_becomes_a_raw_string() {
        assert_eq!(raw_strings(r#"f("{\"id\":7}")"#), r##"f(r#"{"id":7}"#)"##);
        assert_eq!(raw_strings(r#"f("C:\\shop")"#), r#"f(r"C:\shop")"#);
        assert_eq!(raw_strings(r##"f("say \"#1\"")"##), "f(r##\"say \"#1\"\"##)");
    }

    #[test]
    fn a_raw_identifier_leaves_the_strings_after_it_raw() {
        assert_eq!(raw_strings(r#"let r#type = "{\"id\":7}";"#), r##"let r#type = r#"{"id":7}"#;"##);
    }

    #[test]
    fn other_text_stays_as_it_is() {
        let kept = [
            r#"f("plain")"#,
            r#"f("line\n\"quoted\"")"#,
            r#"// a "comment\" ends here"#,
            r##"f('"', c"\"", br#"\"#, r"\")"##,
            r"fn f<'a>(x: &'a str) -> char { '\'' }",
            "for",
        ];
        for code in kept {
            assert_eq!(raw_strings(code), code);
        }
    }

    /// A character or a raw string is read whole: a `"` inside it starts no string.
    #[test]
    fn characters_and_raw_strings_are_read_whole() {
        let converted = [
            (r#"f('\"', "a\"b")"#, r##"f('\"', r#"a"b"#)"##),
            (r#"f('"', "a\"b")"#, r##"f('"', r#"a"b"#)"##),
            (r#"m!('"' '"', "a\"b")"#, r##"m!('"' '"', r#"a"b"#)"##),
            (r##"f(r#"a"#, "b\"c")"##, r##"f(r#"a"#, r#"b"c"#)"##),
            (r##"f(br#"a"#, b"b\"c")"##, r##"f(br#"a"#, br#"b"c"#)"##),
            (r#"f(bar, "a\"b")"#, r##"f(bar, r#"a"b"#)"##),
            (r#"['\u{41}','"', "a\"b"]"#, r##"['\u{41}','"', r#"a"b"#]"##),
            ("m!('a'\"'\\\"\")", "m!('a'r#\"'\"\"#)"),
            (r#"f(r"a", "b\"c")"#, r##"f(r"a", r#"b"c"#)"##),
            ("f(r#\"\"#, \"b\\\"c\")", "f(r#\"\"#, r#\"b\"c\"#)"),
        ];
        for (code, raw) in converted {
            assert_eq!(raw_strings(code), raw, "{code}");
        }
        let commented = "// f(\"{\\\"id\\\":7}\")\nf()";
        assert_eq!(raw_strings(commented), commented);
    }
}
