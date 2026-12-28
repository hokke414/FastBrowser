use url::Url;

pub const DEFAULT_SEARCH_ENGINE: &str = "https://duckduckgo.com/?q={query}";

pub fn percent_encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for byte in input.as_bytes() {
        let b = *byte;
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push_str(&format!("{:02X}", b));
        }
    }
    out
}

pub fn build_search_url(query: &str, template: &str) -> String {
    let encoded = percent_encode_query(query.trim());
    let template = if template.trim().is_empty() {
        DEFAULT_SEARCH_ENGINE
    } else {
        template.trim()
    };
    if template.contains("{query}") {
        template.replace("{query}", &encoded)
    } else if template.ends_with('=') || template.ends_with('?') {
        format!("{template}{encoded}")
    } else if template.contains('?') {
        format!("{template}&q={encoded}")
    } else {
        format!("{template}?q={encoded}")
    }
}

fn looks_like_host(input: &str) -> bool {
    if input.contains(char::is_whitespace) || input.contains('@') {
        return false;
    }
    let before_path = input.split(['/', '?', '#']).next().unwrap_or_default();
    if before_path.is_empty() {
        return false;
    }
    let host_port = before_path;
    let host = if host_port.starts_with('[') {
        // IPv6 literal, e.g. [::1]:8080
        match host_port.find(']') {
            Some(end) => &host_port[..=end],
            None => return false,
        }
    } else {
        host_port.split(':').next().unwrap_or_default()
    };
    if host.parse::<std::net::Ipv4Addr>().is_ok() {
        return true;
    }
    if host.starts_with('[') && host.ends_with(']') {
        let inner = &host[1..host.len() - 1];
        return inner.parse::<std::net::Ipv6Addr>().is_ok();
    }
    if host.is_empty() || host.contains(':') {
        return false;
    }
    let host = host.trim_end_matches('.');
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 {
        return false;
    }
    let tld = labels[labels.len() - 1];
    if tld.len() < 2 || !tld.chars().all(|c| c.is_ascii_alphabetic()) {
        return false;
    }
    labels.iter().all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            && !label.starts_with('-')
            && !label.ends_with('-')
    })
}

/// Normalize user input into a navigable URL.
/// Returns `Some("")` for the internal new-tab page, `None` for blank input.
pub fn normalize_input(input: &str, search_engine: &str) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower == "fastbrowser://newtab" || lower == "about:newtab" {
        return Some(String::new());
    }
    if lower.starts_with("http://") || lower.starts_with("https://") {
        if let Ok(url) = Url::parse(trimmed) {
            if url.host_str().is_some() {
                return Some(url.to_string());
            }
        }
    }
    // localhost / loopback hosts default to http.
    if lower.starts_with("localhost")
        || lower.starts_with("127.0.0.1")
        || lower.starts_with("[::1]")
        || lower.starts_with("0.0.0.0")
    {
        let candidate = format!("http://{trimmed}");
        if let Ok(url) = Url::parse(&candidate) {
            if url.host_str().is_some() {
                return Some(url.to_string());
            }
        }
    }
    if looks_like_host(trimmed) {
        let candidate = format!("https://{trimmed}");
        if let Ok(url) = Url::parse(&candidate) {
            if url.host_str().is_some() {
                return Some(url.to_string());
            }
        }
    }
    Some(build_search_url(trimmed, search_engine))
}

/// Normalize a side-panel URL (less strict than omnibox input: no search fallback).
pub fn normalize_panel_url(input: &str) -> Result<String, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(colon) = lower.find("://") {
        let scheme = &lower[..colon];
        if scheme != "http" && scheme != "https" {
            return Err("http/https のURLを指定してください".to_string());
        }
    }
    let candidate = if lower.starts_with("http://") || lower.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };
    let url = Url::parse(&candidate).map_err(|e| format!("URLが不正です: {e}"))?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err("http/https のURLを指定してください".to_string());
    }
    Ok(url.to_string())
}

pub fn is_web_url(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_query_utf8() {
        assert_eq!(percent_encode_query("a b&c"), "a%20b%26c");
        assert_eq!(
            percent_encode_query("日本語"),
            "%E6%97%A5%E6%9C%AC%E8%AA%9E"
        );
    }

    #[test]
    fn normalizes_urls_and_search() {
        let engine = DEFAULT_SEARCH_ENGINE;
        assert_eq!(
            normalize_input("example.com", engine).unwrap(),
            "https://example.com/"
        );
        assert_eq!(
            normalize_input("  https://example.com/a?b=1  ", engine).unwrap(),
            "https://example.com/a?b=1"
        );
        assert_eq!(
            normalize_input("localhost:1420", engine).unwrap(),
            "http://localhost:1420/"
        );
        assert_eq!(
            normalize_input("127.0.0.1:8080/x", engine).unwrap(),
            "http://127.0.0.1:8080/x"
        );
        let searched = normalize_input("rust tauri", engine).unwrap();
        assert_eq!(searched, "https://duckduckgo.com/?q=rust%20tauri");
        let stalled = normalize_input("javascript:alert(1)", engine).unwrap();
        assert!(stalled.starts_with("https://duckduckgo.com/?q=javascript"));
        assert_eq!(normalize_input("   ", engine), None);
        assert_eq!(normalize_input("fastbrowser://newtab", engine).unwrap(), "");
    }

    #[test]
    fn search_template_fallback() {
        assert_eq!(
            build_search_url("a b", "https://example.com/search?q="),
            "https://example.com/search?q=a%20b"
        );
        assert_eq!(
            build_search_url("a", "https://example.com/?x=1"),
            "https://example.com/?x=1&q=a"
        );
    }

    #[test]
    fn panel_url_validation() {
        assert_eq!(
            normalize_panel_url("notion.so").unwrap(),
            "https://notion.so/"
        );
        assert!(normalize_panel_url("ftp://example.com").is_err());
        assert_eq!(normalize_panel_url("  ").unwrap(), "");
    }
}
