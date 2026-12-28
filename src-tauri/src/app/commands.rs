use std::fs;
use std::time::Duration;

use tauri::{AppHandle, Manager, Url};

use crate::blocker;
use crate::db::{Bookmark, HistoryEntry, QuickItem};
use crate::plugins::{self, LoadedPlugin, PluginPreview};
use crate::tabs::Tab;
use crate::urlutil;
use crate::workspace::{now_secs, Config};

use super::state::{
    emit_state, invalidate_webviews, lock, normalize_and_validate_url, reconcile,
    reload_plugins_and_cache, AppSnapshot, AppState, Inner, LayoutRequest,
};

fn new_tab_id() -> String {
    format!("t-{}", uuid::Uuid::new_v4().simple())
}

fn new_ws_id() -> String {
    format!("w-{}", uuid::Uuid::new_v4().simple())
}

fn parse_web_url(value: &str) -> Result<Url, String> {
    let url = Url::parse(value).map_err(|e| format!("URLが不正です: {e}"))?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err("http/https のURLのみ開けます".to_string());
    }
    Ok(url)
}

#[tauri::command]
pub fn get_state(app: AppHandle) -> AppSnapshot {
    let state = app.state::<AppState>();
    state.snapshot()
}

#[tauri::command]
pub async fn bootstrap(app: AppHandle) -> Result<(), String> {
    {
        let state = app.state::<AppState>();
        let mut inner = lock(&state.inner);
        inner.started = true;
    }
    reconcile(&app);
    Ok(())
}

#[tauri::command]
pub async fn update_layout(app: AppHandle, layout: LayoutRequest) -> Result<(), String> {
    for rect in layout.panes.iter().chain(layout.panel.iter()) {
        if !rect.is_valid() {
            return Err("レイアウト矩形が不正です".to_string());
        }
    }
    {
        let state = app.state::<AppState>();
        let mut inner = lock(&state.inner);
        inner.layout = Some(layout);
    }
    reconcile(&app);
    Ok(())
}

#[tauri::command]
pub async fn set_content_visible(app: AppHandle, visible: bool) -> Result<(), String> {
    {
        let state = app.state::<AppState>();
        let mut inner = lock(&state.inner);
        inner.content_hidden = !visible;
    }
    reconcile(&app);
    Ok(())
}

#[tauri::command]
pub async fn add_tab(
    app: AppHandle,
    workspace_id: Option<String>,
    url: Option<String>,
) -> Result<String, String> {
    let state = app.state::<AppState>();
    let now = now_secs();
    let id = new_tab_id();
    let mut normalized = String::new();
    if let Some(raw) = url.as_ref().map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let engine = lock(&state.inner).config.search_engine.clone();
        let Some(value) = normalize_and_validate_url(raw, &engine) else {
            return Err("URLが不正です".to_string());
        };
        normalized = value;
    }
    {
        let mut inner = lock(&state.inner);
        let target_ws = workspace_id
            .as_deref()
            .filter(|id| inner.ws.workspace(id).is_some())
            .map(|s| s.to_string())
            .unwrap_or_else(|| inner.ws.active_workspace_id.clone());
        let is_active_ws = target_ws == inner.ws.active_workspace_id;
        let Some(ws) = inner.ws.workspace_mut(&target_ws) else {
            return Err("ワークスペースが見つかりません".to_string());
        };
        if is_active_ws {
            if let Some(old_id) = ws.active_tab_id.clone() {
                if let Some(old) = ws.tabs.iter_mut().find(|t| t.id == old_id) {
                    old.last_active_at = now;
                }
            }
        }
        let tab = Tab::new(id.clone(), normalized, now);
        ws.tabs.push(tab);
        if is_active_ws {
            ws.active_tab_id = Some(id.clone());
            if ws.secondary_tab_id.as_deref() == Some(id.as_str()) {
                ws.secondary_tab_id = None;
            }
        }
        inner.persist_ws();
    }
    reconcile(&app);
    Ok(id)
}

#[tauri::command]
pub async fn close_tab(app: AppHandle, tab_id: String) -> Result<(), String> {
    let now = now_secs();
    {
        let state = app.state::<AppState>();
        let mut inner = lock(&state.inner);
        let Some(ws_idx) = inner.ws.workspace_index_of_tab(&tab_id) else {
            return Ok(());
        };
        {
            let ws = &mut inner.ws.workspaces[ws_idx];
            let Some(pos) = ws.tabs.iter().position(|t| t.id == tab_id) else {
                return Ok(());
            };
            ws.tabs.remove(pos);
            let was_active = ws.active_tab_id.as_deref() == Some(tab_id.as_str());
            let was_secondary = ws.secondary_tab_id.as_deref() == Some(tab_id.as_str());
            if was_active {
                if let Some(sec) = ws.secondary_tab_id.take() {
                    if ws.tabs.iter().any(|t| t.id == sec) {
                        ws.active_tab_id = Some(sec.clone());
                        if let Some(tab) = ws.tabs.iter_mut().find(|t| t.id == sec) {
                            tab.last_active_at = now;
                            if !tab.url.is_empty() {
                                tab.asleep = false;
                            }
                        }
                    } else {
                        ws.active_tab_id = None;
                    }
                } else {
                    ws.active_tab_id = None;
                }
                if ws.active_tab_id.is_none() && !ws.tabs.is_empty() {
                    let next = if pos < ws.tabs.len() {
                        pos
                    } else {
                        ws.tabs.len() - 1
                    };
                    let next_id = ws.tabs[next].id.clone();
                    ws.active_tab_id = Some(next_id.clone());
                    if let Some(tab) = ws.tabs.iter_mut().find(|t| t.id == next_id) {
                        tab.last_active_at = now;
                        if !tab.url.is_empty() {
                            tab.asleep = false;
                        }
                    }
                }
            } else if was_secondary {
                ws.secondary_tab_id = None;
            }
            if ws.tabs.is_empty() {
                let new_id = new_tab_id();
                let tab = Tab::new(new_id.clone(), "", now);
                ws.tabs.push(tab);
                ws.active_tab_id = Some(new_id);
                ws.secondary_tab_id = None;
            }
        }
        inner.persist_ws();
    }
    reconcile(&app);
    Ok(())
}

#[tauri::command]
pub async fn activate_tab(app: AppHandle, tab_id: String) -> Result<(), String> {
    let now = now_secs();
    {
        let state = app.state::<AppState>();
        let mut inner = lock(&state.inner);
        let Some(ws_idx) = inner.ws.workspace_index_of_tab(&tab_id) else {
            return Err("タブが見つかりません".to_string());
        };
        let active_ws_id = inner.ws.active_workspace_id.clone();
        let target_ws_id = inner.ws.workspaces[ws_idx].id.clone();
        if target_ws_id != active_ws_id {
            // Suspend the old workspace completely.
            let old_idx = inner
                .ws
                .workspaces
                .iter()
                .position(|w| w.id == active_ws_id);
            if let Some(old_idx) = old_idx {
                for tab in &mut inner.ws.workspaces[old_idx].tabs {
                    tab.asleep = true;
                }
            }
            inner.ws.active_workspace_id = target_ws_id;
            let ws = &mut inner.ws.workspaces[ws_idx];
            ws.active_tab_id = Some(tab_id.clone());
            if ws.secondary_tab_id.as_deref() == Some(tab_id.as_str()) {
                ws.secondary_tab_id = None;
            }
            let secondary = ws.secondary_tab_id.clone();
            for tab in &mut ws.tabs {
                let is_visible = tab.id == tab_id || secondary.as_deref() == Some(tab.id.as_str());
                if is_visible {
                    tab.last_active_at = now;
                    tab.asleep = tab.url.is_empty();
                } else {
                    tab.asleep = true;
                }
            }
        } else {
            let ws = &mut inner.ws.workspaces[ws_idx];
            let previous_active = ws.active_tab_id.clone();
            if ws.secondary_tab_id.as_deref() == Some(tab_id.as_str()) {
                // Focus the secondary pane: swap panes.
                ws.secondary_tab_id = previous_active.clone();
                ws.active_tab_id = Some(tab_id.clone());
                if let Some(prev) = previous_active.as_deref() {
                    if let Some(tab) = ws.tabs.iter_mut().find(|t| t.id == prev) {
                        tab.last_active_at = now;
                    }
                }
            } else {
                if let Some(prev) = previous_active.as_deref() {
                    if let Some(tab) = ws.tabs.iter_mut().find(|t| t.id == prev) {
                        tab.last_active_at = now;
                    }
                }
                ws.active_tab_id = Some(tab_id.clone());
                if ws.secondary_tab_id.as_deref() == Some(tab_id.as_str()) {
                    ws.secondary_tab_id = None;
                }
            }
            if let Some(tab) = ws.tabs.iter_mut().find(|t| t.id == tab_id) {
                tab.last_active_at = now;
                tab.asleep = tab.url.is_empty();
            }
        }
        inner.persist_ws();
    }
    reconcile(&app);
    Ok(())
}

#[tauri::command]
pub async fn navigate(app: AppHandle, tab_id: Option<String>, input: String) -> Result<(), String> {
    let state = app.state::<AppState>();
    let now = now_secs();
    let mut existing_webview = None;
    let mut parsed_to_navigate: Option<Url> = None;
    let target_id: String;
    let mut newtab = false;
    {
        let mut inner = lock(&state.inner);
        let engine = inner.config.search_engine.clone();
        let id = match tab_id {
            Some(id) if !id.is_empty() => id,
            _ => inner
                .active_tab_id()
                .ok_or_else(|| "アクティブタブがありません".to_string())?,
        };
        if inner.ws.find_tab(&id).is_none() {
            return Err("タブが見つかりません".to_string());
        }
        let normalized = urlutil::normalize_input(&input, &engine)
            .ok_or_else(|| "URLまたは検索語を入力してください".to_string())?;
        target_id = id.clone();
        if normalized.is_empty() {
            newtab = true;
        } else {
            let parsed = parse_web_url(&normalized)?;
            parsed_to_navigate = Some(parsed);
        }
        if let Some(tab) = inner.ws.find_tab_mut(&id) {
            if newtab {
                tab.url.clear();
                tab.title.clear();
                tab.asleep = true;
            } else {
                tab.url = normalized;
                tab.title.clear();
                tab.asleep = false;
                tab.last_active_at = now;
            }
        }
        if !newtab {
            existing_webview = inner.awake.get(&id).cloned();
        }
        inner.persist_ws();
    }
    if let Some(url) = parsed_to_navigate {
        if let Some(webview) = existing_webview {
            if let Err(err) = webview.navigate(url) {
                eprintln!("[fastbrowser] ナビゲーションに失敗したためWebViewを再作成します: {err}");
                let mut inner = lock(&state.inner);
                if let Some(tab) = inner.ws.find_tab_mut(&target_id) {
                    tab.asleep = true;
                }
            }
        }
    }
    reconcile(&app);
    Ok(())
}

#[tauri::command]
pub async fn tab_action(
    app: AppHandle,
    tab_id: Option<String>,
    action: String,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    let id = {
        let inner = lock(&state.inner);
        match tab_id {
            Some(id) if !id.is_empty() => id,
            _ => inner
                .active_tab_id()
                .ok_or_else(|| "アクティブタブがありません".to_string())?,
        }
    };
    let now = now_secs();
    let (webview, asleep, url_empty) = {
        let inner = lock(&state.inner);
        let Some((_, tab)) = inner.ws.find_tab(&id) else {
            return Err("タブが見つかりません".to_string());
        };
        (
            inner.awake.get(&id).cloned(),
            tab.asleep,
            tab.url.is_empty(),
        )
    };
    match action.as_str() {
        "back" | "forward" | "stop" => {
            let Some(webview) = webview else {
                return Ok(());
            };
            let js = match action.as_str() {
                "back" => "history.back()",
                "forward" => "history.forward()",
                _ => "window.stop()",
            };
            webview.eval(js).map_err(|e| e.to_string())?;
        }
        "reload" => {
            if url_empty {
                return Ok(());
            }
            if let Some(webview) = webview {
                webview.reload().map_err(|e| e.to_string())?;
            } else if asleep {
                let mut inner = lock(&state.inner);
                if let Some(tab) = inner.ws.find_tab_mut(&id) {
                    tab.asleep = false;
                    tab.last_active_at = now;
                }
                drop(inner);
                reconcile(&app);
            }
        }
        other => return Err(format!("未対応の操作です: {other}")),
    }
    Ok(())
}

#[tauri::command]
pub async fn sleep_tab(app: AppHandle, tab_id: String) -> Result<(), String> {
    {
        let state = app.state::<AppState>();
        let mut inner = lock(&state.inner);
        if let Some(tab) = inner.ws.find_tab_mut(&tab_id) {
            tab.asleep = true;
        }
        inner.persist_ws();
    }
    reconcile(&app);
    Ok(())
}

#[tauri::command]
pub async fn wake_tab(app: AppHandle, tab_id: String) -> Result<(), String> {
    let now = now_secs();
    {
        let state = app.state::<AppState>();
        let mut inner = lock(&state.inner);
        if let Some(tab) = inner.ws.find_tab_mut(&tab_id) {
            tab.asleep = tab.url.is_empty();
            tab.last_active_at = now;
        }
        inner.persist_ws();
    }
    reconcile(&app);
    Ok(())
}

#[tauri::command]
pub async fn set_active_workspace(app: AppHandle, workspace_id: String) -> Result<(), String> {
    let now = now_secs();
    {
        let state = app.state::<AppState>();
        let mut inner = lock(&state.inner);
        if inner.ws.workspace(&workspace_id).is_none() {
            return Err("ワークスペースが見つかりません".to_string());
        }
        if inner.ws.active_workspace_id == workspace_id {
            return Ok(());
        }
        let old_id = inner.ws.active_workspace_id.clone();
        if let Some(old) = inner.ws.workspace_mut(&old_id) {
            for tab in &mut old.tabs {
                tab.asleep = true;
            }
        }
        inner.ws.active_workspace_id = workspace_id.clone();
        if let Some(ws) = inner.ws.workspace_mut(&workspace_id) {
            if ws.active_tab_id.is_none() {
                let new_id = new_tab_id();
                let tab = Tab::new(new_id.clone(), "", now);
                ws.tabs.push(tab);
                ws.active_tab_id = Some(new_id);
            }
            let active = ws.active_tab_id.clone();
            let secondary = ws.secondary_tab_id.clone();
            for tab in &mut ws.tabs {
                let is_visible =
                    Some(&tab.id) == active.as_ref() || Some(&tab.id) == secondary.as_ref();
                if is_visible {
                    tab.last_active_at = now;
                    tab.asleep = tab.url.is_empty();
                } else {
                    tab.asleep = true;
                }
            }
        }
        inner.persist_ws();
    }
    reconcile(&app);
    Ok(())
}

#[tauri::command]
pub async fn create_workspace(app: AppHandle, name: String) -> Result<String, String> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("ワークスペース名を入力してください".to_string());
    }
    if name.len() > 60 {
        return Err("ワークスペース名が長すぎます".to_string());
    }
    let now = now_secs();
    let id = new_ws_id();
    {
        let state = app.state::<AppState>();
        let mut inner = lock(&state.inner);
        let old_id = inner.ws.active_workspace_id.clone();
        if let Some(old) = inner.ws.workspace_mut(&old_id) {
            for tab in &mut old.tabs {
                tab.asleep = true;
            }
        }
        let tab_id = new_tab_id();
        let tab = Tab::new(tab_id.clone(), "", now);
        inner.ws.workspaces.push(crate::workspace::Workspace {
            id: id.clone(),
            name,
            panel_url: String::new(),
            panel_visible: false,
            panel_plugin_id: None,
            active_tab_id: Some(tab_id),
            secondary_tab_id: None,
            tabs: vec![tab],
        });
        inner.ws.active_workspace_id = id.clone();
        inner.persist_ws();
    }
    reconcile(&app);
    Ok(id)
}

#[tauri::command]
pub async fn rename_workspace(
    app: AppHandle,
    workspace_id: String,
    name: String,
) -> Result<(), String> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("ワークスペース名を入力してください".to_string());
    }
    {
        let state = app.state::<AppState>();
        let mut inner = lock(&state.inner);
        let Some(ws) = inner.ws.workspace_mut(&workspace_id) else {
            return Err("ワークスペースが見つかりません".to_string());
        };
        ws.name = name;
        inner.persist_ws();
    }
    emit_state(&app);
    Ok(())
}

#[tauri::command]
pub async fn delete_workspace(app: AppHandle, workspace_id: String) -> Result<(), String> {
    let now = now_secs();
    {
        let state = app.state::<AppState>();
        let mut inner = lock(&state.inner);
        if inner.ws.workspaces.len() <= 1 {
            return Err("最後のワークスペースは削除できません".to_string());
        }
        let Some(pos) = inner
            .ws
            .workspaces
            .iter()
            .position(|w| w.id == workspace_id)
        else {
            return Err("ワークスペースが見つかりません".to_string());
        };
        let was_active = inner.ws.active_workspace_id == workspace_id;
        inner.ws.workspaces.remove(pos);
        if was_active {
            let next_idx = if pos < inner.ws.workspaces.len() {
                pos
            } else {
                inner.ws.workspaces.len() - 1
            };
            let next_id = inner.ws.workspaces[next_idx].id.clone();
            inner.ws.active_workspace_id = next_id;
            let ws = &mut inner.ws.workspaces[next_idx];
            let active = ws.active_tab_id.clone();
            let secondary = ws.secondary_tab_id.clone();
            for tab in &mut ws.tabs {
                let is_visible =
                    Some(&tab.id) == active.as_ref() || Some(&tab.id) == secondary.as_ref();
                if is_visible {
                    tab.last_active_at = now;
                    tab.asleep = tab.url.is_empty();
                } else {
                    tab.asleep = true;
                }
            }
        }
        inner.persist_ws();
    }
    reconcile(&app);
    Ok(())
}

#[tauri::command]
pub async fn set_workspace_panel_url(
    app: AppHandle,
    workspace_id: String,
    url: String,
) -> Result<(), String> {
    let normalized = urlutil::normalize_panel_url(&url)?;
    {
        let state = app.state::<AppState>();
        let mut inner = lock(&state.inner);
        let Some(ws) = inner.ws.workspace_mut(&workspace_id) else {
            return Err("ワークスペースが見つかりません".to_string());
        };
        ws.panel_url = normalized;
        if !ws.panel_url.is_empty() {
            ws.panel_plugin_id = None;
        }
        inner.persist_ws();
    }
    reconcile(&app);
    Ok(())
}

#[tauri::command]
pub async fn toggle_split(app: AppHandle, _tab_id: Option<String>) -> Result<(), String> {
    let now = now_secs();
    {
        let state = app.state::<AppState>();
        let mut inner = lock(&state.inner);
        let active_ws_id = inner.ws.active_workspace_id.clone();
        let Some(ws) = inner.ws.workspace_mut(&active_ws_id) else {
            return Err("ワークスペースが見つかりません".to_string());
        };
        if let Some(sec) = ws.secondary_tab_id.take() {
            if let Some(tab) = ws.tabs.iter_mut().find(|t| t.id == sec) {
                tab.last_active_at = now;
                if !tab.url.is_empty() {
                    tab.asleep = true;
                }
            }
        } else {
            let active_id = ws.active_tab_id.clone();
            let candidate = ws
                .tabs
                .iter()
                .filter(|t| Some(&t.id) != active_id.as_ref())
                .max_by_key(|t| t.last_active_at)
                .map(|t| t.id.clone());
            let secondary_id = match candidate {
                Some(id) => id,
                None => {
                    let new_id = new_tab_id();
                    let tab = Tab::new(new_id.clone(), "", now);
                    ws.tabs.push(tab);
                    new_id
                }
            };
            ws.secondary_tab_id = Some(secondary_id.clone());
            if let Some(tab) = ws.tabs.iter_mut().find(|t| t.id == secondary_id) {
                tab.last_active_at = now;
                tab.asleep = tab.url.is_empty();
            }
        }
        inner.persist_ws();
    }
    reconcile(&app);
    Ok(())
}

#[tauri::command]
pub async fn set_panel_visible(app: AppHandle, visible: bool) -> Result<(), String> {
    {
        let state = app.state::<AppState>();
        let mut inner = lock(&state.inner);
        let active_id = inner.ws.active_workspace_id.clone();
        if let Some(ws) = inner.ws.workspace_mut(&active_id) {
            ws.panel_visible = visible;
        }
        inner.persist_ws();
    }
    reconcile(&app);
    Ok(())
}

#[tauri::command]
pub async fn set_panel_source(app: AppHandle, plugin_id: Option<String>) -> Result<(), String> {
    {
        let state = app.state::<AppState>();
        let mut inner = lock(&state.inner);
        if let Some(pid) = &plugin_id {
            if plugins::find_panel_plugin(&inner.plugins, pid).is_none() {
                return Err("このプラグインには利用可能なパネルがありません".to_string());
            }
        }
        let active_id = inner.ws.active_workspace_id.clone();
        if let Some(ws) = inner.ws.workspace_mut(&active_id) {
            ws.panel_plugin_id = plugin_id;
            ws.panel_visible = true;
        }
        inner.persist_ws();
    }
    reconcile(&app);
    Ok(())
}

#[tauri::command]
pub fn get_history(app: AppHandle, limit: Option<u32>) -> Result<Vec<HistoryEntry>, String> {
    let state = app.state::<AppState>();
    let inner = lock(&state.inner);
    inner.db.history(limit.unwrap_or(100))
}

#[tauri::command]
pub fn get_bookmarks(app: AppHandle) -> Result<Vec<Bookmark>, String> {
    let state = app.state::<AppState>();
    let inner = lock(&state.inner);
    inner.db.bookmarks()
}

#[tauri::command]
pub fn toggle_bookmark(app: AppHandle, url: String, title: String) -> Result<bool, String> {
    let parsed = parse_web_url(&url)?;
    let state = app.state::<AppState>();
    let inner = lock(&state.inner);
    inner
        .db
        .toggle_bookmark(parsed.as_str(), &title, now_secs() as i64)
}

#[tauri::command]
pub fn remove_bookmark(app: AppHandle, id: i64) -> Result<bool, String> {
    let state = app.state::<AppState>();
    let inner = lock(&state.inner);
    inner.db.remove_bookmark(id)
}

#[tauri::command]
pub async fn set_config(app: AppHandle, mut config: Config) -> Result<(), String> {
    config.validate()?;
    let shortcuts_changed;
    {
        let state = app.state::<AppState>();
        let mut inner = lock(&state.inner);
        shortcuts_changed = inner.config.shortcuts != config.shortcuts;
        inner.config = config;
        inner.persist_config();
    }
    if shortcuts_changed {
        invalidate_webviews(&app);
    }
    reconcile(&app);
    Ok(())
}

#[tauri::command]
pub fn quick_search(
    app: AppHandle,
    query: String,
    limit: Option<u32>,
) -> Result<Vec<QuickItem>, String> {
    let state = app.state::<AppState>();
    let inner = lock(&state.inner);
    let limit = limit.unwrap_or(30).clamp(1, 100) as usize;
    let active_url = inner
        .active_tab()
        .map(|t| t.url.clone())
        .unwrap_or_default();
    let raw = inner.db.quick_search(&query, (limit * 3) as u32)?;
    let mut out = Vec::new();
    for item in raw {
        if item.kind == "plugin_command" {
            if active_url.is_empty() {
                continue;
            }
            let Some((plugin_id, command_id)) = item.id.split_once(':') else {
                continue;
            };
            let Some((plugin, _)) = plugins::find_command(&inner.plugins, plugin_id, command_id)
            else {
                continue;
            };
            if !blocker::url_matches_any(&plugin.manifest.matches, &active_url) {
                continue;
            }
        }
        out.push(item);
        if out.len() >= limit {
            break;
        }
    }
    Ok(out)
}

#[tauri::command]
pub async fn run_plugin_command(
    app: AppHandle,
    plugin_id: String,
    command_id: String,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    let (script, webview) = {
        let inner = lock(&state.inner);
        let Some((plugin, command)) =
            plugins::find_command(&inner.plugins, &plugin_id, &command_id)
        else {
            return Err("プラグインコマンドが見つかりません".to_string());
        };
        let tab_id = inner
            .active_tab_id()
            .ok_or_else(|| "アクティブタブがありません".to_string())?;
        let (_, tab) = inner
            .ws
            .find_tab(&tab_id)
            .ok_or_else(|| "アクティブタブが見つかりません".to_string())?;
        if tab.url.is_empty() {
            return Err("アクティブタブにページが読み込まれていません".to_string());
        }
        if !blocker::url_matches_any(&plugin.manifest.matches, &tab.url) {
            return Err("このプラグインは現在のページでは実行できません".to_string());
        }
        let webview = inner
            .awake
            .get(&tab_id)
            .cloned()
            .ok_or_else(|| "アクティブタブが休止中です".to_string())?;
        (command.script.clone(), webview)
    };
    webview.eval(script).map_err(|e| e.to_string())?;
    Ok(())
}

fn stage_archive_bytes(state: &AppState, bytes: Vec<u8>) -> Result<PluginPreview, String> {
    if bytes.len() > 10 * 1024 * 1024 {
        return Err("プラグインファイルが大きすぎます（最大10MB）".to_string());
    }
    let token = uuid::Uuid::new_v4().simple().to_string();
    let (preview, _inspected) = plugins::preview_from_archive(&bytes, token.clone())?;
    let staging = plugins::staging_dir(&state.data_dir);
    fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    let path = staging.join(format!("{token}.kplug"));
    fs::write(&path, &bytes).map_err(|e| format!("ステージングに保存できません: {e}"))?;
    let mut inner = lock(&state.inner);
    inner.staged.insert(token, preview.clone());
    Ok(preview)
}

#[tauri::command]
pub fn stage_plugin_path(app: AppHandle, path: String) -> Result<PluginPreview, String> {
    let state = app.state::<AppState>();
    let meta = fs::metadata(&path).map_err(|e| format!("ファイルを読み込めません: {e}"))?;
    if !meta.is_file() {
        return Err("ファイルではありません".to_string());
    }
    if meta.len() > 10 * 1024 * 1024 {
        return Err("プラグインファイルが大きすぎます（最大10MB）".to_string());
    }
    let bytes = fs::read(&path).map_err(|e| format!("ファイルを読み込めません: {e}"))?;
    stage_archive_bytes(&state, bytes)
}

#[tauri::command]
pub fn stage_plugin_bytes(
    app: AppHandle,
    request: tauri::ipc::Request<'_>,
) -> Result<PluginPreview, String> {
    let bytes = match request.body() {
        tauri::ipc::InvokeBody::Raw(data) => data.clone(),
        _ => return Err("プラグインデータをバイナリ形式で送信してください".to_string()),
    };
    let state = app.state::<AppState>();
    stage_archive_bytes(&state, bytes)
}

#[tauri::command]
pub async fn stage_plugin_url(app: AppHandle, url: String) -> Result<PluginPreview, String> {
    let parsed = parse_web_url(&url)?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| format!("HTTPクライアントを作成できません: {e}"))?;
    let response = client
        .get(parsed)
        .send()
        .await
        .map_err(|e| format!("プラグインをダウンロードできません: {e}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "ダウンロードに失敗しました（HTTP {}）",
            response.status()
        ));
    }
    if let Some(len) = response.content_length() {
        if len > 10 * 1024 * 1024 {
            return Err("プラグインファイルが大きすぎます（最大10MB）".to_string());
        }
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|e| format!("ダウンロードを読み込めません: {e}"))?
        .to_vec();
    let state = app.state::<AppState>();
    stage_archive_bytes(&state, bytes)
}

#[tauri::command]
pub async fn confirm_plugin_install(app: AppHandle, token: String) -> Result<(), String> {
    if !plugins::valid_staging_token(&token) {
        return Err("不正なトークンです".to_string());
    }
    let state = app.state::<AppState>();
    {
        let inner = lock(&state.inner);
        if !inner.staged.contains_key(&token) {
            return Err("ステージ済みプラグインが見つかりません".to_string());
        }
    }
    let path = plugins::staging_dir(&state.data_dir).join(format!("{token}.kplug"));
    if !path.is_file() {
        return Err("ステージ済みプラグインが見つかりません".to_string());
    }
    let bytes = fs::read(&path).map_err(|e| format!("プラグインファイルを読み込めません: {e}"))?;
    let _installed = plugins::install_archive(&bytes, &state.data_dir)?;
    let _ = fs::remove_file(&path);
    {
        let mut inner = lock(&state.inner);
        inner.staged.remove(&token);
    }
    reload_plugins_and_cache(&app)?;
    invalidate_webviews(&app);
    reconcile(&app);
    Ok(())
}

#[tauri::command]
pub fn cancel_plugin_stage(app: AppHandle, token: String) -> Result<(), String> {
    if !plugins::valid_staging_token(&token) {
        return Ok(());
    }
    let state = app.state::<AppState>();
    let path = plugins::staging_dir(&state.data_dir).join(format!("{token}.kplug"));
    let _ = fs::remove_file(&path);
    let mut inner = lock(&state.inner);
    inner.staged.remove(&token);
    Ok(())
}

#[tauri::command]
pub async fn set_plugin_enabled(
    app: AppHandle,
    plugin_id: String,
    enabled: bool,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    let data_dir = state.data_dir.clone();
    plugins::set_plugin_enabled(&data_dir, &plugin_id, enabled)?;
    if !enabled {
        let mut inner = lock(&state.inner);
        let mut changed = false;
        for ws in &mut inner.ws.workspaces {
            if ws.panel_plugin_id.as_deref() == Some(plugin_id.as_str()) {
                ws.panel_plugin_id = None;
                changed = true;
            }
        }
        if changed {
            inner.persist_ws();
        }
    }
    reload_plugins_and_cache(&app)?;
    invalidate_webviews(&app);
    reconcile(&app);
    Ok(())
}

#[tauri::command]
pub async fn remove_plugin(app: AppHandle, plugin_id: String) -> Result<(), String> {
    let state = app.state::<AppState>();
    let data_dir = state.data_dir.clone();
    plugins::remove_plugin_dir(&data_dir, &plugin_id)?;
    {
        let mut inner = lock(&state.inner);
        let mut changed = false;
        for ws in &mut inner.ws.workspaces {
            if ws.panel_plugin_id.as_deref() == Some(plugin_id.as_str()) {
                ws.panel_plugin_id = None;
                changed = true;
            }
        }
        if changed {
            inner.persist_ws();
        }
    }
    reload_plugins_and_cache(&app)?;
    invalidate_webviews(&app);
    reconcile(&app);
    Ok(())
}

#[allow(dead_code)]
fn _type_checks(_: &Inner, _: &LoadedPlugin) {}
