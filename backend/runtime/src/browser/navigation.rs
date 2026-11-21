//! Navigable page schemes. Authorized browser work includes local development and
//! private network sites. Scheme validation does not pretend to be a network sandbox.
use url::Url;

pub fn allowed(address: &str) -> bool {
    if address == "about:blank" {
        return true;
    }
    let Ok(url) = Url::parse(address) else {
        return false;
    };
    if !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    url.host().is_some()
}

#[cfg(test)]
mod tests {
    use super::allowed;

    #[test]
    fn web_addresses_include_local_development_and_private_sites() {
        assert!(allowed("https://example.com/path?q=1"));
        assert!(allowed("http://8.8.8.8/"));
        assert!(allowed("about:blank"));
        assert!(!allowed("file:///etc/passwd"));
        assert!(!allowed("chrome://settings"));
        assert!(allowed("http://localhost:3000/"));
        assert!(allowed("http://printer.local/"));
        assert!(allowed("http://127.0.0.1:3000/"));
        assert!(allowed("http://10.1.2.3/"));
        assert!(allowed("http://192.168.1.1/"));
        assert!(allowed("http://100.64.0.1/"));
        assert!(allowed("https://[::1]/"));
        assert!(!allowed("not a url"));
    }
}
