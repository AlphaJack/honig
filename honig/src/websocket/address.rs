//! Channel addresses with `{parameter}` templates (AsyncAPI 3 Channel Object `address`).

/// Returns the path of the address `template` with each `{parameter}` replaced by the next of `values`. A value keeps
/// the characters that a path segment allows (RFC 3986 `pchar`), so `btcusdt@aggTrade` and `a,b` go out as written; `/`,
/// `?`, `#` and the rest are percent-encoded.
#[doc(hidden)]
#[must_use]
pub fn fill(template: &str, values: &[&str]) -> String {
    let mut values = values.iter();
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some((before, after)) = rest.split_once('{') {
        out.push_str(before);
        let Some((_, after)) = after.split_once('}') else { break };
        out.push_str(&crate::params::pct_path(values.next().copied().unwrap_or_default(), true));
        rest = after;
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::fill;

    /// A value stays in its segment: a `/` in it is percent-encoded.
    #[test]
    fn a_template_fills_each_parameter_with_its_value_encoded() {
        assert_eq!(fill("/{store}/orders/ws", &["north/east"]), "/north%2Feast/orders/ws");
    }

    /// The characters that a path segment allows stay as the description writes them: a server may split on them.
    #[test]
    fn a_value_keeps_the_characters_of_a_path_segment() {
        assert_eq!(fill("/ws/{stream}", &["btcusdt@aggTrade"]), "/ws/btcusdt@aggTrade");
        assert_eq!(fill("/{session}/live", &["account123:order-7"]), "/account123:order-7/live");
        assert_eq!(fill("/topics/{names}", &["orders,stock"]), "/topics/orders,stock");
        assert_eq!(fill("/topics/{names}", &["a b?c#d"]), "/topics/a%20b%3Fc%23d");
    }
}
