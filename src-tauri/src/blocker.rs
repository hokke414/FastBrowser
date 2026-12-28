/// URL pattern matching used by plugin `matches` and `rules.json` block rules.
///
/// Supported patterns:
/// - glob patterns with `*` (any sequence) and `?` (single char), e.g. `https://*/*`
/// - Adblock-style domain anchors: `||example.com^` (matches the domain and its subdomains)
///
/// Matching is case-insensitive.

fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().flat_map(char::to_lowercase).collect();
    let t: Vec<char> = text.chars().flat_map(char::to_lowercase).collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star: Option<usize> = None;
    let mut match_idx = 0usize;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            match_idx = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            match_idx += 1;
            ti = match_idx;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn domain_anchor_match(pattern: &str, url: &str) -> Option<bool> {
    let rest = pattern.strip_prefix("||")?;
    let (domain, path_part) = if let Some(idx) = rest.find('^') {
        (&rest[..idx], rest[idx + 1..].trim_start_matches('/'))
    } else if let Some(idx) = rest.find('/') {
        (&rest[..idx], &rest[idx + 1..])
    } else {
        (rest, "")
    };
    let domain = domain.trim().to_ascii_lowercase();
    if domain.is_empty() {
        return Some(false);
    }
    let parsed = url::Url::parse(url).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    let host_matches = host == domain || host.ends_with(&format!(".{domain}"));
    if !host_matches {
        return Some(false);
    }
    if path_part.is_empty() {
        return Some(true);
    }
    // `||example.com/ads*` style: match the path (including query) with glob.
    let target = format!(
        "{}{}",
        parsed.path(),
        parsed.query().map(|q| format!("?{q}")).unwrap_or_default()
    );
    let path_pattern = path_part.trim_start_matches('/');
    let target = target.trim_start_matches('/');
    Some(wildcard_match(path_pattern, target))
}

pub fn url_matches_pattern(pattern: &str, url: &str) -> bool {
    let pattern = pattern.trim();
    if pattern.is_empty() {
        return false;
    }
    if let Some(result) = domain_anchor_match(pattern, url) {
        return result;
    }
    wildcard_match(pattern, url)
}

pub fn url_matches_any(patterns: &[String], url: &str) -> bool {
    patterns
        .iter()
        .any(|pattern| url_matches_pattern(pattern, url))
}

pub fn is_blocked(url: &str, rules: &[String]) -> bool {
    url_matches_any(rules, url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcard_basics() {
        assert!(url_matches_pattern("https://*/*", "https://example.com/"));
        assert!(url_matches_pattern(
            "https://*/*",
            "https://example.com/a/b?c=1"
        ));
        assert!(!url_matches_pattern("https://*/*", "http://example.com/"));
        assert!(url_matches_pattern(
            "*://*.doubleclick.net/*",
            "https://ad.doubleclick.net/path/x.js"
        ));
        assert!(!url_matches_pattern(
            "*://*.doubleclick.net/*",
            "https://doubleclick.net.evil.com/"
        ));
        assert!(url_matches_pattern(
            "https://example.com/?",
            "https://example.com/x"
        ));
        assert!(url_matches_pattern(
            "https://example.com/a",
            "https://example.com/A"
        ));
        assert!(!url_matches_pattern(
            "https://example.com/a?c",
            "https://example.com/ab"
        ));
    }

    #[test]
    fn domain_anchors() {
        assert!(url_matches_pattern(
            "||doubleclick.net^",
            "https://ad.doubleclick.net/x"
        ));
        assert!(url_matches_pattern(
            "||doubleclick.net^",
            "https://doubleclick.net/x"
        ));
        assert!(!url_matches_pattern(
            "||doubleclick.net^",
            "https://notdoubleclick.net/x"
        ));
        assert!(url_matches_pattern(
            "||example.com/ads*",
            "https://example.com/ads/banner.js"
        ));
        assert!(!url_matches_pattern(
            "||example.com/ads*",
            "https://example.com/content/banner.js"
        ));
    }

    #[test]
    fn blocks_rules() {
        let rules = vec![
            "*://*.doubleclick.net/*".to_string(),
            "||google-analytics.com^".to_string(),
        ];
        assert!(is_blocked("https://stats.g.doubleclick.net/a", &rules));
        assert!(is_blocked(
            "https://www.google-analytics.com/analytics.js",
            &rules
        ));
        assert!(!is_blocked("https://example.com/", &rules));
    }
}
