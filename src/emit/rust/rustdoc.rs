//! Spec prose (`CommonMark`, maybe with HTML) as rustdoc that passes the rustdoc lints.

/// Turns spec prose (`CommonMark`, maybe with HTML) into rustdoc that passes the rustdoc lints. HTML becomes Markdown,
/// bare URLs go in `<...>`, and `[` and `<` are escaped. Code blocks are marked `text` so that they never run as
/// doctests. Lazy list continuations are indented. The words stay as the description wrote them: `file_allow` allows
/// `clippy::doc_markdown`.
pub(crate) fn rustdoc(text: &str) -> String {
    let text = &html_to_markdown(text);
    // A link may break across lines, so its brackets are kept wherever the text has one.
    let has_links = text.contains("](");
    let mut out: Vec<String> = vec![];
    let mut fence: Option<String> = None;
    let mut indented_code = false;
    let mut prev_blank = true;
    let mut list_indent: Option<usize> = None;
    let mut quote: Option<String> = None;
    for raw in text.trim().lines() {
        let line = raw.trim_end().replace('\t', "    ");
        let t = line.trim_start();
        let indent = line.len() - t.len();
        if let Some(marker) = &fence {
            if t.starts_with(marker.as_str()) {
                out.push(marker.clone());
                fence = None;
            } else {
                out.push(line.clone());
            }
            continue;
        }
        if indented_code {
            if t.is_empty() || indent >= CODE_INDENT {
                out.push(line.get(CODE_INDENT..).unwrap_or("").to_owned());
                continue;
            }
            while out.last().is_some_and(String::is_empty) {
                out.pop();
            }
            out.push("```".to_owned());
            out.push(String::new());
            indented_code = false;
        }
        if let Some(marker) = fence_marker(t) {
            out.push(format!("{marker}{}", fence_language(t.get(marker.len()..).unwrap_or("").trim())));
            fence = Some(marker);
            prev_blank = false;
            quote = None;
            continue;
        }
        if t.is_empty() {
            // One blank line ends a paragraph: HTML blocks leave several.
            if !out.last().is_some_and(String::is_empty) {
                out.push(String::new());
            }
            prev_blank = true;
            list_indent = None;
            quote = None;
            continue;
        }
        if indent >= CODE_INDENT && prev_blank && list_indent.is_none() {
            out.push("```text".to_owned());
            out.push(line.get(CODE_INDENT..).unwrap_or("").to_owned());
            indented_code = true;
            continue;
        }
        // A `>` glued to its text (`>Permitted values`) is prose, not a quote that would take the next line in. A
        // quote of Markdown has a space after it, or is the next line of one.
        let glued =
            quote.is_none() && t.starts_with('>') && t.chars().nth(1).is_some_and(|c| !c.is_whitespace() && c != '>');
        let shown =
            if glued { format!("\\>{}", inline(t.get(1..).unwrap_or(""), has_links)) } else { inline(t, has_links) };
        let text_line = if let Some(marker_len) = list_marker(t) {
            list_indent = Some(indent + marker_len);
            format!("{}{shown}", " ".repeat(indent))
        } else if let Some(ci) = list_indent.filter(|_| !prev_blank) {
            // A lazy continuation of a list item: indent it under the item.
            format!("{}{shown}", " ".repeat(ci))
        } else if let Some(marker) = quote.as_ref().filter(|_| !starts_block(t)) {
            // A lazy continuation of a quote.
            format!("{marker}{shown}")
        } else {
            format!("{}{shown}", " ".repeat(indent.min(CODE_INDENT - 1)))
        };
        if quote.is_none() || starts_block(t) {
            quote = quote_marker(text_line.trim_start());
        }
        out.push(text_line);
        prev_blank = false;
    }
    if fence.is_some() || indented_code {
        out.push(fence.unwrap_or_else(|| "```".to_owned()));
    }
    out.join("\n")
}

/// `CommonMark`: four spaces of indent make a code block. A fence is three or more backticks or tildes. The number
/// of an ordered list has nine digits at most.
const CODE_INDENT: usize = 4;
const FENCE: usize = 3;
const MAX_LIST_DIGITS: usize = 9;

/// Returns the marker of the fence that the line `t` opens or closes. A line whose text has another backtick after the
/// marker is inline code and no fence (`CommonMark`).
fn fence_marker(t: &str) -> Option<String> {
    let first = t.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let n = t.chars().take_while(|c| *c == first).count();
    let inline = first == '`' && t.trim_start_matches(first).contains(first);
    (n >= FENCE && !inline).then(|| first.to_string().repeat(n))
}

/// Returns the language of a code block that the description marks with `lang`: `text` for what rustdoc would run.
fn fence_language(lang: &str) -> &str {
    let is_rust = lang.is_empty()
        || lang.split([',', ' ']).any(|w| {
            matches!(w.trim(), "rust" | "ignore" | "no_run" | "should_panic" | "compile_fail")
                || w.trim().starts_with("edition")
        });
    if is_rust { "text" } else { lang }
}

/// Returns what marks a lazy continuation of the quote line `t`: `> `, and the indent of the list item that `t` starts.
fn quote_marker(t: &str) -> Option<String> {
    let text = t.strip_prefix('>')?.trim_start();
    Some(format!("> {}", " ".repeat(list_marker(text).unwrap_or(0))))
}

/// Does `t` start a block of its own after a quote: a quote, a heading or a rule?
fn starts_block(t: &str) -> bool {
    t.starts_with(['>', '#']) || t.chars().all(|c| matches!(c, '-' | '*' | '_' | ' '))
}

/// Returns the length of a list marker with the spaces after it (`- `, `*   ` or `12. `): where the text of its item
/// starts. Past four spaces the text is code, one space after the marker (`CommonMark`).
fn list_marker(t: &str) -> Option<usize> {
    let marker = if t.starts_with(['-', '*', '+']) {
        1
    } else {
        let digits = t.chars().take_while(char::is_ascii_digit).count();
        if digits == 0 || digits > MAX_LIST_DIGITS || !t.get(digits..)?.starts_with(['.', ')']) {
            return None;
        }
        digits + 1
    };
    let spaces = t.chars().skip(marker).take_while(|c| *c == ' ').count();
    (spaces > 0).then_some(marker + if spaces > CODE_INDENT { 1 } else { spaces })
}

/// Returns one line of prose. Code spans are kept. Everything else is escaped for rustdoc.
fn inline(line: &str, has_links: bool) -> String {
    let line = if line.matches('`').count() % 2 == 1 { line.replace('`', "'") } else { line.to_owned() };
    let mut out = String::new();
    for (i, seg) in line.split('`').enumerate() {
        if i % 2 == 1 {
            out.push('`');
            out.push_str(seg);
            out.push('`');
        } else {
            out.push_str(&prose(seg, has_links));
        }
    }
    out
}

fn prose(seg: &str, has_links: bool) -> String {
    let mut out = String::new();
    for (i, token) in seg.split(' ').enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push_str(&word(token, has_links));
    }
    out
}

fn word(token: &str, has_links: bool) -> String {
    // URLs: bare ones become autolinks. Markdown link targets stay as they are.
    if let Some(start) = token.find("http://").or_else(|| token.find("https://")) {
        let (head, url) = token.split_at(start);
        if head.ends_with("](") || head.ends_with('<') {
            return token.to_owned();
        }
        let end = url.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '"', '\'', '*', '>']).len();
        let (url, tail) = url.split_at(end);
        return format!("{}<{url}>{}", escape(head, has_links), escape(tail, has_links));
    }
    escape(token, has_links)
}

fn escape(s: &str, has_links: bool) -> String {
    let s = s.replace('<', "&lt;");
    if has_links { s } else { s.replace('[', "\\[").replace(']', "\\]") }
}

/// The HTML elements that a description may use, as the Markdown that each opening and closing tag becomes. A block
/// becomes a blank line, an item a list item and inline markup its Markdown. A tag that is not listed stays text.
const HTML_TAGS: &[(&str, &str, &str)] = &[
    ("p", "\n\n", "\n\n"),
    ("pre", "\n```\n", "\n```\n"),
    ("div", "\n\n", "\n\n"),
    ("ul", "\n\n", "\n\n"),
    ("ol", "\n\n", "\n\n"),
    ("dl", "\n\n", "\n\n"),
    ("dt", "\n\n", ""),
    ("dd", "\n\n", ""),
    ("note", "\n\n", "\n\n"),
    ("important", "\n\n", "\n\n"),
    ("br", "\n\n", ""),
    ("li", "\n- ", ""),
    ("b", "**", "**"),
    ("strong", "**", "**"),
    ("i", "*", "*"),
    ("em", "*", "*"),
    ("code", "`", "`"),
    ("span", "", ""),
    ("u", "", ""),
    ("summary", "", ""),
    ("details", "", ""),
];

/// Returns `text` with its HTML as Markdown: the tags of [`HTML_TAGS`], and `<a href>` as a link. A description that
/// escapes its HTML (`&lt;li&gt;`) means it as HTML too. Code, fenced or in backticks, stays as it is.
fn html_to_markdown(text: &str) -> String {
    if !text.contains(['<', '&']) {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut fence: Option<String> = None;
    for line in text.lines() {
        let t = line.trim_start();
        match &fence {
            Some(marker) if t.starts_with(marker.as_str()) => fence = None,
            Some(_) => {}
            None => fence = fence_marker(t),
        }
        if fence.is_some() || fence_marker(t).is_some() {
            out.push_str(line);
        } else {
            for (i, seg) in line.split('`').enumerate() {
                if i > 0 {
                    out.push('`');
                }
                if i % 2 == 1 { out.push_str(seg) } else { out.push_str(&html_line(seg)) }
            }
        }
        out.push('\n');
    }
    // An item whose text starts on the next line (`<li>` and a line break) gets its text on the line of its marker.
    while let Some(at) = out.find("\n- \n") {
        let rest = out.get(at + "\n- \n".len()..).unwrap_or("").trim_start().to_owned();
        out.truncate(at + "\n- ".len());
        out.push_str(&rest);
    }
    out
}

/// The HTML entities that descriptions use, with their characters. Markdown would end a word at each, so they are
/// decoded first. `&amp;` comes last: `&amp;lt;` is the text `&lt;`.
const ENTITIES: [(&str, &str); 10] = [
    ("&lt;", "<"),
    ("&gt;", ">"),
    ("&quot;", "\""),
    ("&#39;", "'"),
    ("&nbsp;", " "),
    ("&reg;", "\u{ae}"),
    ("&copy;", "\u{a9}"),
    ("&trade;", "\u{2122}"),
    ("&mdash;", "\u{2014}"),
    ("&amp;", "&"),
];

/// Returns one line of prose with its HTML tags as Markdown.
fn html_line(seg: &str) -> String {
    let decoded = ENTITIES.iter().fold(seg.to_owned(), |text, (entity, c)| text.replace(entity, c));
    let seg = decoded.as_str();
    let mut out = String::with_capacity(seg.len());
    let mut href: Option<String> = None;
    let mut rest = seg;
    while let Some(open) = rest.find('<') {
        let (before, tag) = rest.split_at(open);
        out.push_str(before);
        let Some(close) = tag.find('>') else {
            rest = tag;
            break;
        };
        let inner = tag.get(1..close).unwrap_or("");
        let closing = inner.starts_with('/');
        let name = inner.trim_start_matches('/').split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("");
        let name = name.to_ascii_lowercase();
        if name == "a" {
            if closing {
                out.push_str(&href.take().map_or_else(String::new, |h| format!("]({h})")));
            } else if let Some(h) = attribute(inner, "href") {
                out.push('[');
                href = Some(h.to_owned());
            }
        } else if let Some((_, opening, closed)) = HTML_TAGS.iter().find(|(n, ..)| *n == name) {
            out.push_str(if closing { closed } else { opening });
        } else {
            out.push_str(tag.get(..=close).unwrap_or(""));
        }
        rest = tag.get(close + 1..).unwrap_or("");
    }
    out.push_str(rest);
    out
}

/// Returns the quoted value of attribute `name` in the inside of a tag.
fn attribute<'a>(inner: &'a str, name: &str) -> Option<&'a str> {
    let after = inner.split_once(&format!("{name}="))?.1;
    let quote = after.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    after.get(1..)?.split(quote).next()
}

#[cfg(test)]
mod tests {
    use super::rustdoc;

    /// The words of the description stay as it wrote them, `snake_case` and `CamelCase` too. Only what rustdoc would
    /// read another way changes: bare URLs, `[`, `<` and code fences.
    #[test]
    fn prose_keeps_its_words_and_becomes_lint_clean_rustdoc() {
        assert_eq!(rustdoc("Uses OpenAPI and user_id."), "Uses OpenAPI and user_id.");
        assert_eq!(
            rustdoc("See a::b, geo.distance() and 'CccCampaign'."),
            "See a::b, geo.distance() and 'CccCampaign'."
        );
        assert_eq!(rustdoc("See https://example.com/x."), "See <https://example.com/x>.");
        assert_eq!(rustdoc("RFC (https://a.b/c)"), "RFC (<https://a.b/c>)");
        assert_eq!(rustdoc("[docs](https://a.b) and `x_y`"), "[docs](https://a.b) and `x_y`");
        assert_eq!(rustdoc("a [b] c<d"), "a \\[b\\] c&lt;d");
        assert_eq!(rustdoc("a < b"), "a &lt; b");
        assert_eq!(rustdoc("```\nlet x = 1;\n```"), "```text\nlet x = 1;\n```");
        assert_eq!(rustdoc("```json\n{}\n```"), "```json\n{}\n```");
        assert_eq!(rustdoc("text\n\n    code\n\nmore"), "text\n\n```text\ncode\n```\n\nmore");
        assert_eq!(rustdoc("- item\ncontinued"), "- item\n  continued");
        assert_eq!(rustdoc("12. item\ncontinued"), "12. item\n    continued");
        assert_eq!(rustdoc(". no item\nnext"), ". no item\nnext");
        assert_eq!(rustdoc(">Permitted values: a\nnext"), "\\>Permitted values: a\nnext");
    }

    /// HTML in a description becomes Markdown, escaped HTML and entities too, so rustdoc shows it as the author meant
    /// and not as literal tags.
    #[test]
    fn html_in_spec_prose_becomes_markdown() {
        let cases = [
            (
                "<p>See <a href=\"https://a.b/API_ListBuckets.html\">ListBuckets</a>.</p> <p>Next.</p>",
                "See [ListBuckets](https://a.b/API_ListBuckets.html).\n\nNext.",
            ),
            ("<ul><li>one</li><li>\n two</li></ul>", "- one\n- two"),
            ("<pre class='x'>curl -X GET 'https://a.b/c'</pre>", "```text\ncurl -X GET 'https://a.b/c'\n```"),
            ("A <b>bold</b> and <code>coded</code> word", "A **bold** and `coded` word"),
            ("Lists &lt;li&gt;ReadBalances&lt;/li&gt;", "Lists\n- ReadBalances"),
            ("SmarTrip&reg; card", "SmarTrip\u{ae} card"),
        ];
        for (prose, doc) in cases {
            assert_eq!(rustdoc(prose), doc, "{prose}");
        }
    }

    /// Code blocks keep their blank lines, `~~~` fences and `edition` tags, and close at the end of the text.
    #[test]
    fn code_blocks_stay_whole() {
        let cases = [
            ("text\n\n    one\n\n    two\n\nmore", "text\n\n```text\none\n\ntwo\n```\n\nmore"),
            ("text\n\n    open", "text\n\n```text\nopen\n```"),
            ("```\nlet x = 1;", "```text\nlet x = 1;\n```"),
            ("~~~\nlet x = 1;\n~~~", "~~~text\nlet x = 1;\n~~~"),
            ("```edition2021\nlet x = 1;\n```", "```text\nlet x = 1;\n```"),
            ("a\n---\nb", "a\n---\nb"),
        ];
        for (prose, doc) in cases {
            assert_eq!(rustdoc(prose), doc, "{prose}");
        }
    }

    /// Each list marker indents its lazy continuation by its own width, and a quote marks it. A nested quote is no glued
    /// `>`, an odd backtick is a quote, and inline code in three backticks opens no fence.
    #[test]
    fn lists_quotes_and_backticks_read_as_written() {
        let cases = [
            ("* item\ncontinued", "* item\n  continued"),
            ("+ item\ncontinued", "+ item\n  continued"),
            ("1. item\ncontinued", "1. item\n   continued"),
            ("*   item\ncontinued", "*   item\n    continued"),
            ("1.  item\ncontinued", "1.  item\n    continued"),
            ("-     code\ncontinued", "-     code\n  continued"),
            (">> nested", ">> nested"),
            ("> quote\ncontinued\n>next\n\nafter", "> quote\n> continued\n>next\n\nafter"),
            ("> quote\n# Title\nnext", "> quote\n# Title\nnext"),
            ("> quote\n---", "> quote\n---"),
            ("> - item\ncontinued\nnext", "> - item\n>   continued\n>   next"),
            ("a `b", "a 'b"),
            ("- item\n``` key: [KEY] ```\n\n```\n[x]\n```", "- item\n  ``` key: [KEY] ```\n\n```text\n[x]\n```"),
        ];
        for (prose, doc) in cases {
            assert_eq!(rustdoc(prose), doc, "{prose}");
        }
    }

    /// HTML inside a fence or a code span stays as it is; after them it becomes Markdown. A single-quoted `href` is a
    /// link too.
    #[test]
    fn html_in_code_stays() {
        let cases = [
            ("```\n<b>x</b>\n```\n<b>y</b>", "```text\n<b>x</b>\n```\n**y**"),
            ("`<b>` and <b>x</b> `c`", "`<b>` and **x** `c`"),
            ("<a href='https://a.b'>docs</a>", "[docs](https://a.b)"),
        ];
        for (prose, doc) in cases {
            assert_eq!(rustdoc(prose), doc, "{prose}");
        }
    }
}
