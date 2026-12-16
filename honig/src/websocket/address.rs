//! Channel addresses with `{parameter}` templates (AsyncAPI 3 Channel Object `address`).

/// Returns the path of the address `template` with each `{parameter}` replaced by the next of `values`,
/// percent-encoded.
#[doc(hidden)]
#[must_use]
pub fn fill(template: &str, values: &[&str]) -> String {
    let mut values = values.iter();
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some((before, after)) = rest.split_once('{') {
        out.push_str(before);
        let Some((_, after)) = after.split_once('}') else { break };
        out.push_str(&crate::params::percent_encode(values.next().copied().unwrap_or_default(), false));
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
}
