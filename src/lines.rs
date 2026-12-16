//! The lines of JSON pointers in the text of a description.

use serde::Deserialize;
use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde_saphyr::Spanned;

use crate::json::Pointer;
use crate::parse::yaml_options;

/// Returns the line, from 1, of what each of `pointers` refers to in `text`.
///
/// A key is on the line of its name, a list item on the line of its dash. A pointer to a part that `text` lacks, such as
/// a missing required key, gets the line of its deepest part that `text` has. `None` for every pointer of a text that
/// does not parse. JSON is YAML too, so one parser serves both.
#[must_use]
pub(crate) fn lines(text: &str, pointers: &[&Pointer]) -> Vec<Option<u64>> {
    let tree = serde_saphyr::from_str_with_options::<Node>(text.trim_start_matches('\u{feff}'), yaml_options()).ok();
    pointers.iter().map(|p| tree.as_ref().map(|t| t.line(p))).collect()
}

/// Returns the first and the last line, from 1, of what each of `pointers` refers to in `text`.
///
/// It runs from its key or dash to the line before the next key or dash of its parent, without the comments and blank
/// lines that lead the next one. `None` for a pointer to a part that `text` lacks.
#[must_use]
pub fn spans(text: &str, pointers: &[&Pointer]) -> Vec<Option<(u64, u64)>> {
    let tree = serde_saphyr::from_str_with_options::<Node>(text.trim_start_matches('\u{feff}'), yaml_options()).ok();
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let filler = |line: u64| {
        let at = usize::try_from(line).ok().and_then(|l| l.checked_sub(1));
        at.and_then(|at| lines.get(at)).is_some_and(|l| l.is_empty() || l.starts_with('#'))
    };
    let trimmed = |(start, mut end): (u64, u64)| {
        while end > start && filler(end) {
            end -= 1;
        }
        (start, end)
    };
    pointers.iter().map(|p| tree.as_ref().and_then(|t| t.span(p, lines.len() as u64)).map(trimmed)).collect()
}

/// The keys and the items of a text with their lines, without their values.
enum Node {
    Map(Vec<(String, u64, Self)>),
    Seq(Vec<(u64, Self)>),
    Scalar,
}

impl Node {
    /// The lines of `pointer` in a node that ends on line `last`.
    fn span(&self, pointer: &Pointer, last: u64) -> Option<(u64, u64)> {
        let (mut node, mut span) = (self, (1, last));
        for segment in pointer.tokens() {
            let starts: Vec<(u64, &Self)> = match node {
                Self::Map(entries) => entries.iter().map(|(_, l, n)| (*l, n)).collect(),
                Self::Seq(items) => items.iter().map(|(l, n)| (*l, n)).collect(),
                Self::Scalar => return None,
            };
            let at = match node {
                Self::Map(entries) => entries.iter().position(|(k, _, _)| *k == segment)?,
                Self::Seq(_) | Self::Scalar => segment.parse::<usize>().ok()?,
            };
            let (start, child) = *starts.get(at)?;
            let end = starts.get(at + 1).map_or(span.1, |(next, _)| next.saturating_sub(1));
            (span, node) = ((start, end.max(start)), child);
        }
        Some(span)
    }

    /// The line of `pointer`.
    fn line(&self, pointer: &Pointer) -> u64 {
        let (mut node, mut line) = (self, 1);
        for segment in pointer.tokens() {
            let next = match node {
                Self::Map(entries) => entries.iter().find(|(k, _, _)| *k == segment).map(|(_, l, n)| (*l, n)),
                Self::Seq(items) => segment.parse::<usize>().ok().and_then(|i| items.get(i)).map(|(l, n)| (*l, n)),
                Self::Scalar => None,
            };
            let Some(next) = next else { break };
            (line, node) = next;
        }
        line
    }
}

impl<'de> Deserialize<'de> for Node {
    fn deserialize<D: de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(NodeVisitor)
    }
}

struct NodeVisitor;

impl<'de> Visitor<'de> for NodeVisitor {
    type Value = Node;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a YAML or JSON value")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Node, A::Error> {
        let mut entries = vec![];
        while let Some(key) = map.next_key::<Spanned<String>>()? {
            entries.push((key.value, key.referenced.line(), map.next_value()?));
        }
        Ok(Node::Map(entries))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Node, A::Error> {
        let mut items = vec![];
        while let Some(item) = seq.next_element::<Spanned<Node>>()? {
            items.push((item.referenced.line(), item.value));
        }
        Ok(Node::Seq(items))
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> Result<Node, E> {
        Ok(Node::Scalar)
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> Result<Node, E> {
        Ok(Node::Scalar)
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> Result<Node, E> {
        Ok(Node::Scalar)
    }
    fn visit_i128<E: de::Error>(self, _: i128) -> Result<Node, E> {
        Ok(Node::Scalar)
    }
    fn visit_u128<E: de::Error>(self, _: u128) -> Result<Node, E> {
        Ok(Node::Scalar)
    }
    fn visit_f64<E: de::Error>(self, _: f64) -> Result<Node, E> {
        Ok(Node::Scalar)
    }
    fn visit_str<E: de::Error>(self, _: &str) -> Result<Node, E> {
        Ok(Node::Scalar)
    }
    fn visit_unit<E: de::Error>(self) -> Result<Node, E> {
        Ok(Node::Scalar)
    }
}

#[cfg(test)]
mod tests {
    use super::{lines, spans};
    use crate::json::Pointer;

    const YAML: &str = "openapi: 3.2.0\npaths:\n  /orders:\n    get:\n      parameters:\n        - name: id\n          in: query\n        - name: page\n          in: query\n";

    #[test]
    fn a_pointer_finds_the_line_of_its_key() {
        assert_eq!(
            lines(
                YAML,
                &[
                    &Pointer::from_escaped("/paths/~1orders/get"),
                    &Pointer::from_escaped("/paths/~1orders/get/parameters/1"),
                    &Pointer::from_escaped("/paths/~1orders/get/parameters/1/in")
                ]
            ),
            [Some(4), Some(8), Some(9)]
        );
    }

    /// A text of comments alone spans its first line.
    #[test]
    fn a_text_of_comments_spans_its_first_line() {
        assert_eq!(spans("# shop\n", &[&Pointer::from_escaped("")]), [Some((1, 1))]);
    }

    /// An integer past 64 bits is a value too: the lines of the rest stay found.
    #[test]
    fn an_integer_past_64_bits_keeps_the_lines() {
        assert_eq!(
            lines(
                "low: -10000000000000000000\nhigh: 20000000000000000000\nnext: 1\n",
                &[&Pointer::from_escaped("/next")]
            ),
            [Some(3)]
        );
    }

    #[test]
    fn a_pointer_into_json_finds_its_line() {
        let json = "{\n  \"paths\": {\n    \"/orders\": {\n      \"get\": {}\n    }\n  }\n}\n";
        assert_eq!(
            lines(json, &[&Pointer::from_escaped("/paths/~1orders/get"), &Pointer::from_escaped("/paths")]),
            [Some(4), Some(2)]
        );
    }

    #[test]
    fn an_item_of_a_flow_or_nested_list_has_its_own_line() {
        let yaml = "tags: [\n  {name: a},\n  {name: b}\n]\nx:\n- - a\n- - b\n  - c\n";
        assert_eq!(
            lines(yaml, &[&Pointer::from_escaped("/tags/1"), &Pointer::from_escaped("/x/1/1")]),
            [Some(3), Some(8)]
        );
    }

    #[test]
    fn a_missing_part_has_the_line_of_its_parent() {
        assert_eq!(
            lines(YAML, &[&Pointer::from_escaped("/paths/~1orders/post"), &Pointer::from_escaped("/openapi/0")]),
            [Some(3), Some(1)]
        );
    }

    #[test]
    fn a_pointer_spans_to_the_line_before_its_next_sibling() {
        let pointers = [
            &Pointer::from_escaped("/paths/~1orders/get/parameters/0"),
            &Pointer::from_escaped("/paths/~1orders/get/parameters/1"),
            &Pointer::from_escaped("/paths"),
            &Pointer::from_escaped("/openapi/0"),
        ];
        assert_eq!(spans(YAML, &pointers), [Some((6, 7)), Some((8, 9)), Some((2, 9)), None]);
        let commented = "a:\n  b: 1\n\n# The next one.\nc: 2\n";
        assert_eq!(
            spans(commented, &[&Pointer::from_escaped("/a"), &Pointer::from_escaped("/c")]),
            [Some((1, 2)), Some((5, 5))]
        );
        let json = "{\n  \"a\": {\n    \"b\": 1\n  },\n  \"c\": 2\n}\n";
        assert_eq!(
            spans(json, &[&Pointer::from_escaped("/a"), &Pointer::from_escaped("/c")]),
            [Some((2, 4)), Some((5, 6))]
        );
    }

    #[test]
    fn a_text_that_does_not_parse_has_no_lines() {
        assert_eq!(lines("paths: [", &[&Pointer::from_escaped("/paths")]), [None]);
    }
}
