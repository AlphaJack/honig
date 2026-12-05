//! A build without remote `$ref`s: the `remote-refs` feature is off, or graviola does not build for the target.

use crate::error::Error;

/// This build fetches no `http(s)` refs.
pub(super) const REMOTE_REFS: bool = false;

/// Fails: this build cannot fetch.
pub(super) fn download(url: &str) -> Result<String, Error> {
    Err(Error::Fetch {
        url: url.to_owned(),
        problem: "this build cannot fetch remote references: it was installed without the default `remote-refs` \
            feature, or for an architecture other than x86_64 and aarch64"
            .to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::{Base, bundle_with};
    use crate::diag::Diagnostics;

    #[test]
    fn remote_refs_fail_without_the_feature() {
        let root =
            json!({"openapi": "3.2.0", "components": {"schemas": {"A": {"$ref": "https://example.invalid/a.yaml"}}}});
        let mut d = Diagnostics::default();
        bundle_with(root, Base::new(None), &mut d);
        assert!(d.has_errors(), "{d:?}");
        assert!(d.iter().any(|x| x.message.contains("`remote-refs` feature for `x86_64` or `aarch64`")), "{d:?}");
    }
}
