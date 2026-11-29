//! URL redaction.
//!
//! Download URLs may carry an access token in the query string. Every string produced for logs,
//! errors or [`std::fmt::Debug`] output goes through [`url()`], which keeps only
//! `scheme://host[:port]/path` and replaces the whole query with `<redacted>`.

use url::Url;

/// Placeholder substituted for a query string.
pub const REDACTED: &str = "<redacted>";

/// Redacts credentials, query and fragment of `raw`.
pub fn url(raw: &Url) -> String {
    let mut out = String::new();
    out.push_str(raw.scheme());
    out.push_str("://");
    if let Some(host) = raw.host_str() {
        out.push_str(host);
    }
    if let Some(port) = raw.port() {
        out.push(':');
        out.push_str(&port.to_string());
    }
    out.push_str(raw.path());
    if raw.query().is_some() {
        out.push_str("?<redacted>");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_and_userinfo_are_removed() {
        let raw =
            Url::parse("https://user:pw@jelly.test:8096/Items/abc/Download?api_key=secret&x=1")
                .expect("valid url");
        let redacted = url(&raw);
        assert_eq!(
            redacted,
            "https://jelly.test:8096/Items/abc/Download?<redacted>"
        );
        assert!(!redacted.contains("secret"));
        assert!(!redacted.contains("pw"));
    }

    #[test]
    fn urls_without_query_are_unchanged() {
        let raw = Url::parse("http://127.0.0.1:1234/Items/1/Download").expect("valid url");
        assert_eq!(url(&raw), "http://127.0.0.1:1234/Items/1/Download");
    }

    #[test]
    fn fragments_are_dropped() {
        let raw = Url::parse("https://s.test/a#frag").expect("valid url");
        assert_eq!(url(&raw), "https://s.test/a");
    }
}
