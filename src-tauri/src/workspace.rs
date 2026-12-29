use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::tabs::Tab;
use crate::urlutil::DEFAULT_SEARCH_ENGINE;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Workspace {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub panel_url: String,
    #[serde(default)]
    pub panel_visible: bool,
    #[serde(default)]
    pub panel_plugin_id: Option<String>,
    #[serde(default)]
    pub active_tab_id: Option<String>,
    #[serde(default)]
    pub secondary_tab_id: Option<String>,
    #[serde(default)]
    pub tabs: Vec<Tab>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WorkspacesFile {
    pub active_workspace_id: String,
    #[serde(default)]
    pub workspaces: Vec<Workspace>,
}

impl WorkspacesFile {
    pub fn new_default(now: u64, tab_id: String, ws_id: String) -> Self {
        let tab = Tab::new(tab_id, "", now);
        Self {
            active_workspace_id: ws_id.clone(),
            workspaces: vec![Workspace {
                id: ws_id,
                name: "Default".to_string(),
                panel_url: String::new(),
                panel_visible: false,
                panel_plugin_id: None,
                active_tab_id: Some(tab.id.clone()),
                secondary_tab_id: None,
                tabs: vec![tab],
            }],
        }
    }

    pub fn load_or_default(path: &Path, now: u64, new_tab_id: &str, new_ws_id: &str) -> Self {
        let mut data = match fs::read_to_string(path) {
            Ok(text) => serde_json::from_str::<WorkspacesFile>(&text).unwrap_or_else(|err| {
                eprintln!(
                    "[fastbrowser] workspaces.json の読み込みに失敗したため初期化します: {err}"
                );
                Self::new_default(now, new_tab_id.to_string(), new_ws_id.to_string())
            }),
            Err(_) => Self::new_default(now, new_tab_id.to_string(), new_ws_id.to_string()),
        };
        data.normalize(now);
        data
    }

    pub fn normalize(&mut self, now: u64) {
        if self.workspaces.is_empty() {
            *self = Self::new_default(now, new_tab_id(), new_workspace_id());
            return;
        }
        if !self
            .workspaces
            .iter()
            .any(|w| w.id == self.active_workspace_id)
        {
            self.active_workspace_id = self.workspaces[0].id.clone();
        }
        let mut counter = 0u64;
        for ws in &mut self.workspaces {
            if ws.tabs.is_empty() {
                let id = format!("t-init-{counter}");
                counter += 1;
                ws.tabs.push(Tab::new(id, "", now));
            }
            let active_valid = ws
                .active_tab_id
                .as_ref()
                .is_some_and(|id| ws.tabs.iter().any(|t| &t.id == id));
            if !active_valid {
                ws.active_tab_id = ws.tabs.first().map(|t| t.id.clone());
            }
            if let Some(sec) = &ws.secondary_tab_id {
                if Some(sec) == ws.active_tab_id.as_ref() || !ws.tabs.iter().any(|t| &t.id == sec) {
                    ws.secondary_tab_id = None;
                }
            }
            // Every tab is suspended until the app explicitly wakes it.
            for tab in &mut ws.tabs {
                tab.asleep = true;
            }
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json).map_err(|e| e.to_string())?;
        fs::rename(&tmp, path).map_err(|e| e.to_string())
    }

    pub fn active_workspace(&self) -> Option<&Workspace> {
        self.workspaces
            .iter()
            .find(|w| w.id == self.active_workspace_id)
    }

    pub fn active_workspace_mut(&mut self) -> Option<&mut Workspace> {
        let id = self.active_workspace_id.clone();
        self.workspaces.iter_mut().find(|w| w.id == id)
    }

    pub fn workspace_mut(&mut self, id: &str) -> Option<&mut Workspace> {
        self.workspaces.iter_mut().find(|w| w.id == id)
    }

    pub fn workspace(&self, id: &str) -> Option<&Workspace> {
        self.workspaces.iter().find(|w| w.id == id)
    }

    pub fn workspace_index_of_tab(&self, tab_id: &str) -> Option<usize> {
        self.workspaces
            .iter()
            .position(|w| w.tabs.iter().any(|t| t.id == tab_id))
    }

    pub fn find_tab(&self, tab_id: &str) -> Option<(&Workspace, &Tab)> {
        for ws in &self.workspaces {
            if let Some(tab) = ws.tabs.iter().find(|t| t.id == tab_id) {
                return Some((ws, tab));
            }
        }
        None
    }

    pub fn find_tab_mut(&mut self, tab_id: &str) -> Option<&mut Tab> {
        for ws in &mut self.workspaces {
            if let Some(tab) = ws.tabs.iter_mut().find(|t| t.id == tab_id) {
                return Some(tab);
            }
        }
        None
    }
}

fn new_tab_id() -> String {
    format!("t-{}", uuid::Uuid::new_v4().simple())
}

fn new_workspace_id() -> String {
    format!("w-{}", uuid::Uuid::new_v4().simple())
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    #[serde(default = "default_sleep_timeout")]
    pub sleep_timeout_secs: u64,
    #[serde(default = "default_sleep_media_tabs")]
    pub sleep_media_tabs: bool,
    #[serde(default = "default_search_engine")]
    pub search_engine: String,
    #[serde(default = "default_shortcuts")]
    pub shortcuts: BTreeMap<String, String>,
}

fn default_sleep_timeout() -> u64 {
    300
}

fn default_sleep_media_tabs() -> bool {
    true
}

fn default_search_engine() -> String {
    DEFAULT_SEARCH_ENGINE.to_string()
}

pub fn default_shortcuts() -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    map.insert("newTab".to_string(), "Ctrl+T".to_string());
    map.insert("closeTab".to_string(), "Ctrl+W".to_string());
    map.insert("focusUrl".to_string(), "Ctrl+L".to_string());
    map.insert("quickCommand".to_string(), "Ctrl+K".to_string());
    map.insert("togglePanel".to_string(), "Ctrl+B".to_string());
    map.insert("toggleSplit".to_string(), "Ctrl+Shift+D".to_string());
    map.insert("reload".to_string(), "Ctrl+R".to_string());
    map
}

impl Default for Config {
    fn default() -> Self {
        Self {
            sleep_timeout_secs: default_sleep_timeout(),
            sleep_media_tabs: default_sleep_media_tabs(),
            search_engine: default_search_engine(),
            shortcuts: default_shortcuts(),
        }
    }
}

impl Config {
    pub fn load_or_default(path: &Path) -> Self {
        match fs::read_to_string(path) {
            Ok(text) => serde_json::from_str::<Config>(&text).unwrap_or_else(|err| {
                eprintln!(
                    "[fastbrowser] config.json の読み込みに失敗したため既定値を使います: {err}"
                );
                Config::default()
            }),
            Err(_) => Config::default(),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json).map_err(|e| e.to_string())?;
        fs::rename(&tmp, path).map_err(|e| e.to_string())
    }

    pub fn validate(&mut self) -> Result<(), String> {
        if self.sleep_timeout_secs > 86_400 {
            return Err("休止タイマーは86400秒以下にしてください".to_string());
        }
        if self.search_engine.trim().is_empty() {
            self.search_engine = DEFAULT_SEARCH_ENGINE.to_string();
        }
        if !self.search_engine.contains("{query}") {
            return Err("検索エンジンURLには {query} を含めてください".to_string());
        }
        let allowed = [
            "newTab",
            "closeTab",
            "focusUrl",
            "quickCommand",
            "togglePanel",
            "toggleSplit",
            "reload",
        ];
        for (key, value) in &self.shortcuts {
            if !allowed.contains(&key.as_str()) {
                return Err(format!("不明なショートカットキーです: {key}"));
            }
            if value.trim().is_empty() {
                return Err(format!("ショートカットが空です: {key}"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_workspace_is_valid() {
        let mut ws = WorkspacesFile::new_default(10, "t1".into(), "w1".into());
        assert_eq!(ws.workspaces.len(), 1);
        assert_eq!(
            ws.active_workspace().unwrap().active_tab_id.as_deref(),
            Some("t1")
        );
        assert!(ws.find_tab("t1").unwrap().1.asleep);
        ws.normalize(20);
        assert_eq!(ws.active_workspace().unwrap().tabs.len(), 1);
    }

    #[test]
    fn normalize_repairs_invalid_references() {
        let mut ws = WorkspacesFile::new_default(10, "t1".into(), "w1".into());
        ws.active_workspace_mut().unwrap().active_tab_id = Some("missing".into());
        ws.active_workspace_mut().unwrap().secondary_tab_id = Some("missing".into());
        ws.active_workspace_mut().unwrap().tabs[0].asleep = false;
        ws.normalize(30);
        let w = ws.active_workspace().unwrap();
        assert_eq!(w.active_tab_id.as_deref(), Some("t1"));
        assert_eq!(w.secondary_tab_id, None);
        assert!(w.tabs[0].asleep);
    }

    #[test]
    fn find_tab_mut_returns_mutable_refs() {
        let mut ws = WorkspacesFile::new_default(10, "t1".into(), "w1".into());
        {
            let t = ws.find_tab_mut("t1").unwrap();
            t.title = "changed".into();
            assert_eq!(
                ws.active_workspace().unwrap().active_tab_id.as_deref(),
                Some("t1")
            );
        }
        assert_eq!(ws.find_tab("t1").unwrap().1.title, "changed");
    }

    #[test]
    fn config_roundtrip_and_validation() {
        let config = Config::default();
        assert_eq!(config.sleep_timeout_secs, 300);
        assert!(config.sleep_media_tabs);
        let legacy: Config = serde_json::from_str(
            r#"{"sleepTimeoutSecs":120,"searchEngine":"https://example.com/?q={query}"}"#,
        )
        .unwrap();
        assert!(legacy.sleep_media_tabs);
        assert_eq!(legacy.sleep_timeout_secs, 120);
        let mut bad = config.clone();
        bad.search_engine = "https://example.com/".into();
        assert!(bad.validate().is_err());
        let mut good = config.clone();
        good.sleep_timeout_secs = 60;
        assert!(good.validate().is_ok());
    }
}
