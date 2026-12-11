//! The lines of JSON pointers in the text of a description.

use serde::Deserialize;
use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde_saphyr::Spanned;

use crate::parse::yaml_options;

/// Returns the line, from 1, of what each of `pointers` refers to in `text`.
///
/// A key is on the line of its name, a list item on the line of its dash. A pointer to a part that `text` lacks, such as
/// a missing required key, gets the line of its deepest part that `text` has. `None` for every pointer of a text that
/// does not parse. JSON is YAML too, so one parser serves both.
#[must_use]
pub(crate) fn lines(text: &str, pointers: &[&str]) -> Vec<Option<u64>> {
    let tree = serde_saphyr::from_str_with_options::<Node>(text.trim_start_matches('\u{feff}'), yaml_options()).ok();
    pointers.iter().map(|p| tree.as_ref().map(|t| t.line(p))).collect()
}

/// The keys and the items of a text with their lines, without their values.
enum Node {
    Map(Vec<(String, u64, Self)>),
    Seq(Vec<(u64, Self)>),
    Scalar,
}

impl Node {
    /// The line of `pointer`, an RFC 6901 pointer that may follow a file name and `#`.
    fn line(&self, pointer: &str) -> u64 {
        let pointer = pointer.split_once('#').map_or(pointer, |(_, p)| p);
        let (mut node, mut line) = (self, 1);
        for segment in pointer.split('/').skip(1) {
            let segment = segment.replace("~1", "/").replace("~0", "~");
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
    use super::lines;

    const YAML: &str = "openapi: 3.2.0\npaths:\n  /orders:\n    get:\n      parameters:\n        - name: id\n          in: query\n        - name: page\n          in: query\n";

    #[test]
    fn a_pointer_finds_the_line_of_its_key() {
        assert_eq!(
            lines(
                YAML,
                &["/paths/~1orders/get", "/paths/~1orders/get/parameters/1", "/paths/~1orders/get/parameters/1/in"]
            ),
            [Some(4), Some(8), Some(9)]
        );
    }

    #[test]
    fn a_pointer_into_json_finds_its_line() {
        let json = "{\n  \"paths\": {\n    \"/orders\": {\n      \"get\": {}\n    }\n  }\n}\n";
        assert_eq!(lines(json, &["/paths/~1orders/get", "openapi.json#/paths"]), [Some(4), Some(2)]);
    }

    #[test]
    fn an_item_of_a_flow_or_nested_list_has_its_own_line() {
        let yaml = "tags: [\n  {name: a},\n  {name: b}\n]\nx:\n- - a\n- - b\n  - c\n";
        assert_eq!(lines(yaml, &["/tags/1", "/x/1/1"]), [Some(3), Some(8)]);
    }

    #[test]
    fn a_missing_part_has_the_line_of_its_parent() {
        assert_eq!(lines(YAML, &["/paths/~1orders/post", "/openapi/0"]), [Some(3), Some(1)]);
    }

    #[test]
    fn a_text_that_does_not_parse_has_no_lines() {
        assert_eq!(lines("paths: [", &["/paths"]), [None]);
    }
}
