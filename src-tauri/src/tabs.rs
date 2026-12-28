use serde::{Deserialize, Serialize};

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Tab {
    pub id: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub title: String,
    /// True when the content WebView is destroyed (suspended).
    #[serde(default = "default_true")]
    pub asleep: bool,
    #[serde(default)]
    pub scroll_y: f64,
    #[serde(default)]
    pub last_active_at: u64,
}

impl Tab {
    pub fn new(id: impl Into<String>, url: impl Into<String>, now: u64) -> Self {
        let url = url.into();
        let asleep = url.is_empty();
        Self {
            id: id.into(),
            url,
            title: String::new(),
            asleep,
            scroll_y: 0.0,
            last_active_at: now,
        }
    }

    pub fn display_title(&self) -> String {
        if !self.title.trim().is_empty() {
            self.title.clone()
        } else if self.url.is_empty() {
            "New Tab".to_string()
        } else {
            url::Url::parse(&self.url)
                .ok()
                .and_then(|u| u.host_str().map(|h| h.to_string()))
                .unwrap_or_else(|| self.url.clone())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_tab_is_asleep_without_url() {
        let t = Tab::new("t1", "", 100);
        assert!(t.asleep);
        assert_eq!(t.display_title(), "New Tab");

        let t2 = Tab::new("t2", "https://example.com/", 100);
        assert!(!t2.asleep);
        assert_eq!(t2.display_title(), "example.com");
    }
}
