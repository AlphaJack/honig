//! Remote `$ref`s fetched over HTTPS with graviola, which needs no C compiler.

use crate::error::Error;

/// This build fetches `http(s)` refs.
pub(super) const REMOTE_REFS: bool = true;

/// How long a remote `$ref` may last to download.
const FETCH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// Returns an HTTP client that gives up after `timeout`. It checks certificates against the store of the OS with
/// graviola as its cryptography. There are no bundled root certificates.
fn agent(timeout: std::time::Duration) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .unversioned_rustls_crypto_provider(std::sync::Arc::new(rustls_graviola::default_provider()))
        .build();
    ureq::Agent::config_builder().timeout_global(Some(timeout)).tls_config(tls).build().into()
}

/// Downloads a URL with the built-in client: called only when [`super::Base::remote`] is set.
pub(super) fn download(url: &str) -> Result<String, Error> {
    let fetch = |e: ureq::Error| Error::Fetch { url: url.to_owned(), message: e.to_string() };
    agent(FETCH_TIMEOUT).get(url).call().map_err(fetch)?.body_mut().read_to_string().map_err(fetch)
}
