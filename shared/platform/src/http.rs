/// A native HTTP client with system trust. Minimal Linux installations without a
/// CA store use the bundled Mozilla roots instead. An explicitly configured
/// trust store takes precedence, even when empty or unreadable.
pub fn client_builder() -> reqwest::ClientBuilder {
    let builder = reqwest::Client::builder();
    #[cfg(target_os = "linux")]
    if ["SSL_CERT_FILE", "SSL_CERT_DIR"]
        .iter()
        .all(|key| std::env::var_os(key).is_none_or(|value| value.is_empty()))
        && rustls_native_certs::load_native_certs().certs.is_empty()
    {
        let roots = webpki_root_certs::TLS_SERVER_ROOT_CERTS.iter().map(|root| {
            reqwest::Certificate::from_der(root.as_ref()).expect("bundled Mozilla root certificate")
        });
        return builder.tls_certs_merge(roots);
    }
    builder
}
