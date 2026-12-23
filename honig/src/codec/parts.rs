//! The parts of any `multipart/*` body: its delimiters, the headers of each part and its transfer encoding.

use std::borrow::Cow;
use std::sync::LazyLock;

use bytes::Bytes;
use memchr::memmem::Finder;

use crate::base64::unbase64_mime;

/// Returns the first parameter of each of `keys` in a header value, such as `boundary` or `name`, without its quotes.
/// Spaces may surround the `=`. A `;` inside quotes belongs to the value. A backslash is a plain character: a browser
/// escapes no byte of a name but LF, CR and `"`, and those as `%0A`, `%0D` and `%22` (WHATWG HTML, multipart/form-data
/// encoding algorithm).
fn parameters<'v, const N: usize>(value: &'v str, keys: [&str; N]) -> [Option<&'v str>; N] {
    let mut quoted = false;
    let ends = memchr::memchr2_iter(b';', b'"', value.as_bytes()).filter(|at| {
        let semicolon = value.as_bytes().get(*at) == Some(&b';');
        quoted ^= !semicolon;
        semicolon && !quoted
    });
    let mut start = 0;
    let params = ends.chain([value.len()]).map(|end| {
        let param = value.get(start..end).unwrap_or_default();
        start = end + 1;
        param
    });
    let pairs = params.filter_map(|p| p.split_once('=')).map(|(k, v)| (k.trim(), v));
    first_of(pairs, keys).map(|v| {
        v.map(|v| {
            let v = v.trim();
            v.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(v)
        })
    })
}

/// Returns the value of the first pair of each of `keys`, compared without case.
fn first_of<'v, const N: usize>(
    pairs: impl Iterator<Item = (&'v str, &'v str)>,
    keys: [&str; N],
) -> [Option<&'v str>; N] {
    let mut found = [None; N];
    for (k, v) in pairs {
        if let Some((_, slot)) = keys.iter().zip(&mut found).find(|(key, _)| k.eq_ignore_ascii_case(key)) {
            slot.get_or_insert(v);
        }
    }
    found
}

/// The most characters of a boundary (RFC 2046 section 5.1.1).
const MAX_BOUNDARY: usize = 70;

/// Returns the `boundary` parameter of a `multipart/*` content type. Errors: it is missing, or it is not one that RFC
/// 2046 section 5.1.1 allows.
pub(crate) fn boundary_of(content_type: &str) -> Result<&str, &'static str> {
    let [boundary] = parameters(content_type, ["boundary"]);
    let boundary = boundary.ok_or("multipart body without boundary")?;
    let allowed = |b: u8| b.is_ascii_alphanumeric() || b"'()+_,-./:=? ".contains(&b);
    if matches!(boundary.len(), 1..=MAX_BOUNDARY) && boundary.bytes().all(allowed) && !boundary.ends_with(' ') {
        Ok(boundary)
    } else {
        Err("the boundary of the multipart body is not one of RFC 2046")
    }
}

/// One part of a multipart body. Its headers and names are slices of the body.
pub(super) struct Part<'a> {
    /// Its header lines.
    head: &'a str,
    /// Its `Content-Type`.
    pub(super) content_type: Option<&'a str>,
    /// Its `Content-Transfer-Encoding`.
    encoding: Option<&'a str>,
    /// The `name` of its `Content-Disposition`.
    pub(super) name: Option<Cow<'a, str>>,
    /// The `filename` of its `Content-Disposition`.
    pub(super) filename: Option<Cow<'a, str>>,
    pub(super) data: Bytes,
}

impl<'a> Part<'a> {
    /// Returns the value of the first header `key`, compared without case.
    pub(super) fn header(&self, key: &str) -> Option<&'a str> {
        let [value] = first_of(headers(self.head), [key]);
        value
    }
}

/// Returns each header line of `head` as its name and its value, both trimmed.
fn headers(head: &str) -> impl Iterator<Item = (&str, &str)> {
    head.lines().filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim(), v.trim()))
}

/// Returns every part of a multipart body. A part may have no headers at all. Then it is `text/plain` (RFC 2046 section
/// 5.1.1). Errors: the body does not end with the closing delimiter of this boundary.
pub(super) fn parts<'a>(body: &'a Bytes, boundary: &str) -> Result<Vec<Part<'a>>, String> {
    let mut parts = positional_parts(body, boundary)?;
    for part in &mut parts {
        transfer_decode(part)?;
    }
    Ok(parts)
}

/// Returns the bytes of a part sent with `Content-Transfer-Encoding: base64` or `quoted-printable`, decoded. In 3.2
/// `contentEncoding` on a multipart field means that header. `7bit`, `8bit` and `binary` are as sent.
pub(super) fn transfer_decode(part: &mut Part<'_>) -> Result<(), String> {
    let Some(cte) = part.encoding else {
        return Ok(());
    };
    part.data = if cte.eq_ignore_ascii_case("base64") {
        unbase64_mime(&part.data).ok_or("a base64 part is not base64")?.into()
    } else if cte.eq_ignore_ascii_case("quoted-printable") {
        match encodify::qp::BODY
            .decode(&part.data)
            .map_err(|e| format!("a quoted-printable part is not quoted-printable: {e}"))?
        {
            Cow::Borrowed(_) => return Ok(()),
            Cow::Owned(data) => data.into(),
        }
    } else {
        return Ok(());
    };
    Ok(())
}

/// Returns the parts between each `--boundary` line and the next up to the closing `--boundary--`. Spaces and tabs may
/// follow a delimiter (RFC 2046 section 5.1.1). Errors: a line starts with `--boundary` and something else, or the
/// closing delimiter is missing.
fn positional_parts<'a>(body: &'a Bytes, boundary: &str) -> Result<Vec<Part<'a>>, String> {
    let delim = ["--", boundary].concat();
    // A delimiter starts the body or a line.
    let starts: Vec<usize> = memchr::memmem::find_iter(body, delim.as_bytes())
        .filter(|at| *at == 0 || at.checked_sub(2).is_some_and(|start| body.get(start..*at) == Some(b"\r\n")))
        .collect();
    let mut out = Vec::with_capacity(starts.len());
    for (i, at) in starts.iter().enumerate() {
        let after = body.get(at + delim.len()..).unwrap_or_default();
        if after.starts_with(b"--") {
            return Ok(out);
        }
        let Some(next) = starts.get(i + 1) else { break };
        let chunk = body.get(at + delim.len()..*next).unwrap_or_default();
        let Some(chunk) = unpad(chunk).strip_prefix(b"\r\n") else {
            return Err(format!("a line starts with `--{boundary}` but is not a delimiter"));
        };
        // The line ending before the next delimiter belongs to it.
        out.push(positional_part(body, chunk.strip_suffix(b"\r\n").unwrap_or(chunk))?);
    }
    Err(format!("the body does not end with `--{boundary}--`"))
}

/// Returns `text` without the spaces and tabs that start it: the transport padding after a delimiter.
fn unpad(text: &[u8]) -> &[u8] {
    let padding = text.iter().take_while(|b| matches!(b, b' ' | b'\t')).count();
    text.get(padding..).unwrap_or_default()
}

/// Finds the blank line that ends the headers of a part.
static BLANK_LINE: LazyLock<Finder<'static>> = LazyLock::new(|| Finder::new(b"\r\n\r\n"));

/// Returns the part of `chunk`, a slice of `body`: its headers, a blank line and its bytes, or its bytes alone after a
/// blank line.
pub(super) fn positional_part<'a>(body: &Bytes, chunk: &'a [u8]) -> Result<Part<'a>, String> {
    let (head, data) = match chunk.strip_prefix(b"\r\n") {
        Some(data) => (&b""[..], data),
        None => match BLANK_LINE.find(chunk) {
            Some(end) => {
                (chunk.get(..end).unwrap_or_default(), chunk.get(end + "\r\n\r\n".len()..).unwrap_or_default())
            }
            None => (chunk, &b""[..]),
        },
    };
    let head = std::str::from_utf8(head).map_err(|e| format!("the headers of a part are not UTF-8: {e}"))?;
    let [disposition, content_type, encoding] =
        first_of(headers(head), ["content-disposition", "content-type", "content-transfer-encoding"]);
    let [name, filename] =
        disposition.map_or([None; 2], |d| parameters(d, ["name", "filename"])).map(|p| p.map(unquote));
    Ok(Part { head, content_type, encoding, name, filename, data: body.slice_ref(data) })
}

/// Returns a `name` or `filename` that the encoder escaped as it was given.
fn unquote(n: &str) -> Cow<'_, str> {
    if n.contains('%') { n.replace("%22", "\"").replace("%0D", "\r").replace("%0A", "\n").into() } else { n.into() }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use bytes::Bytes;

    use super::{MAX_BOUNDARY, Part, boundary_of, headers, parameters, parts, positional_parts, unquote};

    /// A part as both parsers see it: name, file name, headers and bytes.
    type Seen = (Option<String>, Option<String>, Vec<(String, String)>, Vec<u8>);

    /// The parts of a `form-data` body as `multer` reads them. It parsed them before.
    fn multer_parts(body: &[u8], boundary: &str) -> Option<Vec<Seen>> {
        let chunk = futures_util::stream::iter([Ok::<_, std::convert::Infallible>(Bytes::copy_from_slice(body))]);
        let mut form = multer::Multipart::new(chunk, boundary);
        crate::block_on(async {
            let mut out = vec![];
            while let Some(field) = form.next_field().await.ok()? {
                let name = field.name().map(|n| unquote(n).into_owned());
                let filename = field.file_name().map(|n| unquote(n).into_owned());
                let headers = field
                    .headers()
                    .iter()
                    .map(|(k, v)| (k.as_str().to_owned(), String::from_utf8_lossy(v.as_bytes()).trim().to_owned()))
                    .collect();
                out.push((name, filename, headers, field.bytes().await.ok()?.to_vec()));
            }
            Some(out)
        })
    }

    fn own_parts(body: &[u8], boundary: &str) -> Option<Vec<Seen>> {
        let body = Bytes::copy_from_slice(body);
        let parts = positional_parts(&body, boundary).ok()?;
        let seen = |p: Part<'_>| {
            let headers = headers(p.head).map(|(k, v)| (k.to_ascii_lowercase(), v.to_owned())).collect();
            (p.name.map(Cow::into_owned), p.filename.map(Cow::into_owned), headers, p.data.to_vec())
        };
        Some(parts.into_iter().map(seen).collect())
    }

    /// A quoted parameter as a browser sends it, or a bare token.
    fn param_value() -> impl proptest::strategy::Strategy<Value = String> {
        use proptest::prelude::*;
        prop_oneof![
            // A browser sends `"` as `%22`. `multer` reads a quote after a backslash as escaped and looks for `name`
            // inside other quoted values: neither a trailing backslash nor `name` is generated.
            "[a-zA-Z0-9 ;=\\\\é你_.-]{0,8}"
                .prop_filter("no trailing backslash, no `name`", |v| !v.ends_with('\\') && !v.contains("name"))
                .prop_map(|v| format!("\"{v}\"")),
            "[a-zA-Z0-9_.-]{1,8}",
        ]
    }

    fn form_part() -> impl proptest::strategy::Strategy<Value = Vec<u8>> {
        use proptest::prelude::*;
        let content_type =
            prop::option::of(prop::sample::select(vec!["text/plain", "application/octet-stream", "image/png"]));
        let data = prop::collection::vec(prop::sample::select(b"ab-\r\n \t=\"".to_vec()), 0..40);
        (param_value(), prop::option::of(param_value()), content_type, data).prop_map(|(name, file, ct, data)| {
            let mut part = format!("Content-Disposition: form-data; name={name}").into_bytes();
            if let Some(file) = file {
                part.extend(format!("; filename={file}").into_bytes());
            }
            if let Some(ct) = ct {
                part.extend(format!("\r\nContent-Type: {ct}").into_bytes());
            }
            part.extend(b"\r\n\r\n");
            part.extend(data);
            part
        })
    }

    proptest::proptest! {
        /// Random `form-data` bodies, padded, with a preamble, cut short or with a line that only starts with the
        /// boundary: the own parser and `multer` give the same parts or both an error.
        #[test]
        fn form_data_parts_match_multer(
            boundary in "[a-zA-Z0-9'()+_,./:=?-]{1,20}",
            parts in proptest::collection::vec(form_part(), 0..4),
            padding in proptest::sample::select(vec!["", " ", "\t ", "  \t"]),
            preamble in proptest::sample::select(vec!["", "\r\n", "ignored\r\n"]),
            lookalike in proptest::bool::weighted(0.1),
            cut in proptest::option::weighted(0.2, 0..400_usize),
        ) {
            // RFC 2046 section 5.1.1: the boundary appears in no part. Where it does, the two parsers may split it
            // differently and both be right.
            let delimiter = format!("--{boundary}");
            proptest::prop_assume!(parts.iter().all(|p| memchr::memmem::find(p, delimiter.as_bytes()).is_none()));
            let mut body = preamble.as_bytes().to_vec();
            for part in &parts {
                body.extend(format!("--{boundary}{padding}\r\n").into_bytes());
                body.extend(part);
                body.extend(b"\r\n");
            }
            if lookalike {
                body.extend(format!("--{boundary}zz\r\n\r\nx\r\n").into_bytes());
            }
            body.extend(format!("--{boundary}--{padding}\r\n").into_bytes());
            if let Some(cut) = cut {
                body.truncate(cut);
            }
            proptest::prop_assert_eq!(own_parts(&body, &boundary), multer_parts(&body, &boundary), "{}", String::from_utf8_lossy(&body));
        }
    }

    /// The `Content-Disposition` cases of the tests of `multer`, which parsed `form-data` before. Its `\"` escapes are
    /// replaced by names that end in a backslash: a browser sends a backslash as it is.
    #[test]
    fn disposition_parameters_match_multer() {
        let cases: [(&str, Option<&str>, Option<&str>); 22] = [
            (r#"form-data; name="my_field""#, Some("my_field"), None),
            ("form-data; name=my_field  ", Some("my_field"), None),
            ("form-data; name  =  my_field  ", Some("my_field"), None),
            ("form-data; name  =  ", Some(""), None),
            (r#"form-data; name="my_field"; filename="file abc.txt""#, Some("my_field"), Some("file abc.txt")),
            ("form-data; name=\"你好\"; filename=\"file abc.txt\"", Some("你好"), Some("file abc.txt")),
            ("form-data; name=\"কখগ\"; filename=\"你好.txt\"", Some("কখগ"), Some("你好.txt")),
            (r#"form-data; filename="file-name.txt""#, None, Some("file-name.txt")),
            ("form-data; filename=\"কখগ-你好.txt\"", None, Some("কখগ-你好.txt")),
            ("form-data; filename=file-name.txt; name=file", Some("file"), Some("file-name.txt")),
            (r#"form-data; filename="file-name.txt"; name="file""#, Some("file"), Some("file-name.txt")),
            ("form-data; filename=\"你好.txt\"; name=\"কখগ\"", Some("কখগ"), Some("你好.txt")),
            ("form-data; name=my_field", Some("my_field"), None),
            ("form-data; name=my_field; filename=file-name.txt", Some("my_field"), Some("file-name.txt")),
            (r#"form-data; name="my;f;ield""#, Some("my;f;ield"), None),
            (r#"form-data; name=my_field; filename = "file;name.txt""#, Some("my_field"), Some("file;name.txt")),
            ("form-data; name=; filename=filename.txt", Some(""), Some("filename.txt")),
            (r#"form-data; name=";"; filename=";""#, Some(";"), Some(";")),
            (r#"form-data; name="f"; filename="a\""#, Some("f"), Some(r"a\")),
            (r#"form-data; filename="a\"; name="f""#, Some("f"), Some(r"a\")),
            (r#"form-data; name="f"; filename="a;b.txt""#, Some("f"), Some("a;b.txt")),
            (r#"form-data; NAME="f""#, Some("f"), None),
        ];
        for (disposition, name, filename) in cases {
            assert_eq!(parameters(disposition, ["name", "filename"]), [name, filename], "{disposition}");
        }
    }

    #[test]
    fn a_boundary_has_the_characters_and_length_of_rfc_2046() {
        let of = |boundary: &str| boundary_of(&format!("multipart/form-data; boundary={boundary}")).is_ok();
        let longest = "b".repeat(MAX_BOUNDARY);
        for valid in ["b", "\"a b\"", "\"gc0pJq0M:08jU534c0p\"", "\"'()+_,-./:=?\"", &longest] {
            assert!(of(valid), "{valid}");
        }
        for invalid in ["", "\"\"", "a@b", "\"a@b\"", "\"a;b\"", "\"a \"", "é", &format!("{longest}b")] {
            assert!(!of(invalid), "{invalid}");
        }
    }

    /// The bodies of the tests of `multer`: preambles, transport padding and a line that only starts with the boundary.
    #[test]
    fn bodies_match_multer() {
        let two = "--X-BOUNDARY\r\nContent-Disposition: form-data; name=\"my_text_field\"\r\n\r\nabcd\r\n--X-BOUNDARY\r\n\
                   Content-Disposition: form-data; name=\"my_file_field\"; filename=\"a-text-file.txt\"\r\n\
                   Content-Type: text/plain\r\n\r\nHello world\nHello\r\nWorld\rAgain\r\n--X-BOUNDARY--\r\n";
        let body = two.into();
        let parsed = parts(&body, "X-BOUNDARY").unwrap();
        assert_eq!(
            parsed.iter().map(|p| p.name.as_deref()).collect::<Vec<_>>(),
            [Some("my_text_field"), Some("my_file_field")]
        );
        assert_eq!(parsed[1].filename.as_deref(), Some("a-text-file.txt"));
        assert_eq!(parsed[1].header("content-type"), Some("text/plain"));
        assert_eq!(&parsed[1].data[..], b"Hello world\nHello\r\nWorld\rAgain");
        assert_eq!(parts(&Bytes::from_static(b"--X-BOUNDARY--\r\n"), "X-BOUNDARY").unwrap().len(), 0);
        let padded = two
            .replacen("--X-BOUNDARY\r\n", "--X-BOUNDARY \t \r\n", 1)
            .replace("--X-BOUNDARY--\r\n", "--X-BOUNDARY--\t\t\r\n");
        assert_eq!(parts(&padded.clone().into(), "X-BOUNDARY").unwrap().len(), 2);
        let lookalike = padded.replacen("\r\n--X-BOUNDARY\r\n", "\r\n--X-BOUNDARYzz     \r\n", 1);
        assert!(parts(&lookalike.into(), "X-BOUNDARY").err().is_some_and(|e| e.contains("not a delimiter")));
        let one =
            "--X-BOUNDARY\r\nContent-Disposition: form-data; name=\"my_text_field\"\r\n\r\nabcd\r\n--X-BOUNDARY--\r\n";
        for preamble in ["ignored header\r\n", "\r\nignored header\r\n", "\r\n", "\r\n\r\n"] {
            let body = format!("{preamble}{one}").into();
            let parsed = parts(&body, "X-BOUNDARY").unwrap();
            assert_eq!(&parsed[0].data[..], b"abcd", "{preamble:?}");
        }
    }
}
