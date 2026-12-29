use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use serde::{Deserialize, Serialize};
use tauri::http::{Request, Response};
use tauri::webview::{NewWindowResponse, PageLoadEvent};
use tauri::{
    AppHandle, Emitter, EventTarget, LogicalPosition, LogicalSize, Manager, Position, Rect,
    Runtime, Size, UriSchemeContext, Url, Webview, WebviewBuilder, WebviewUrl,
};

use crate::blocker;
use crate::db::Database;
use crate::plugins::{self, LoadedPlugin, PluginInfo, PluginPreview};
use crate::tabs::Tab;
use crate::urlutil;
use crate::workspace::{now_secs, Config, Workspace, WorkspacesFile};

pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|err| err.into_inner())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppSnapshot {
    pub workspaces: Vec<Workspace>,
    pub active_workspace_id: String,
    pub config: Config,
    pub plugins: Vec<PluginInfo>,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RectSpec {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl RectSpec {
    pub fn is_valid(&self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && self.width >= 0.0
            && self.height >= 0.0
    }

    pub fn to_tauri(self) -> Rect {
        Rect {
            position: Position::Logical(LogicalPosition::new(self.x, self.y)),
            size: Size::Logical(LogicalSize::new(self.width.max(1.0), self.height.max(1.0))),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LayoutRequest {
    #[serde(default)]
    pub panes: Vec<RectSpec>,
    #[serde(default)]
    pub panel: Option<RectSpec>,
}

pub struct PanelRuntime {
    pub webview: Webview,
    pub key: String,
}

pub struct Inner {
    pub data_dir: PathBuf,
    pub config_path: PathBuf,
    pub ws_path: PathBuf,
    pub config: Config,
    pub ws: WorkspacesFile,
    pub db: Database,
    pub plugins: Vec<LoadedPlugin>,
    /// tab_id -> live content webview
    pub awake: HashMap<String, Webview>,
    /// Monotonic generation per tab, used to invalidate stale callbacks.
    pub tab_generations: HashMap<String, u64>,
    pub panel: Option<PanelRuntime>,
    pub panel_generation: u64,
    pub layout: Option<LayoutRequest>,
    pub content_hidden: bool,
    pub started: bool,
    pub staged: HashMap<String, PluginPreview>,
    /// Awake tabs that were foreground (active/secondary) at the last reconcile.
    pub foreground_tabs: HashSet<String>,
    /// WebViews currently switched to WebView2's low memory usage target.
    pub low_memory_tabs: HashSet<String>,
}

impl Inner {
    pub fn persist_ws(&self) {
        if let Err(err) = self.ws.save(&self.ws_path) {
            eprintln!("[fastbrowser] workspaces.json の保存に失敗: {err}");
        }
    }

    pub fn persist_config(&self) {
        if let Err(err) = self.config.save(&self.config_path) {
            eprintln!("[fastbrowser] config.json の保存に失敗: {err}");
        }
    }

    pub fn active_tab_id(&self) -> Option<String> {
        self.ws
            .active_workspace()
            .and_then(|w| w.active_tab_id.clone())
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        let id = self.active_tab_id()?;
        self.ws.find_tab(&id).map(|(_, tab)| tab)
    }
}

pub struct AppState {
    pub inner: Mutex<Inner>,
    pub op_lock: Mutex<()>,
    pub data_dir: PathBuf,
    pub rules: Mutex<Vec<String>>,
}

impl AppState {
    pub fn new(data_dir: PathBuf) -> Result<Self, String> {
        fs::create_dir_all(&data_dir)
            .map_err(|e| format!("データディレクトリを作成できません: {e}"))?;
        let plugins_root = plugins::plugins_root(&data_dir);
        fs::create_dir_all(&plugins_root).map_err(|e| e.to_string())?;
        fs::create_dir_all(plugins::staging_dir(&data_dir)).map_err(|e| e.to_string())?;

        let config_path = data_dir.join("config.json");
        let ws_path = data_dir.join("workspaces.json");
        let db_path = data_dir.join("browser.db");

        let mut config = Config::load_or_default(&config_path);
        if config.validate().is_err() {
            config = Config::default();
        }
        let now = now_secs();
        let new_tab_id = format!("t-{}", uuid::Uuid::new_v4().simple());
        let new_ws_id = format!("w-{}", uuid::Uuid::new_v4().simple());
        let mut ws = WorkspacesFile::load_or_default(&ws_path, now, &new_tab_id, &new_ws_id);
        // Restore only the visible tabs of the active workspace on startup.
        let active_ws_id = ws.active_workspace_id.clone();
        if let Some(active_ws) = ws.workspace_mut(&active_ws_id) {
            let active = active_ws.active_tab_id.clone();
            let secondary = active_ws.secondary_tab_id.clone();
            for tab in &mut active_ws.tabs {
                let visible =
                    Some(&tab.id) == active.as_ref() || Some(&tab.id) == secondary.as_ref();
                tab.asleep = if visible { tab.url.is_empty() } else { true };
            }
        }

        let db = Database::open(&db_path)?;
        let plugins = plugins::load_all(&data_dir);
        let _ = db.sync_plugin_commands(&plugins::indexed_commands(&plugins), now as i64);
        let rules = plugins::enabled_block_rules(&plugins);

        let inner = Inner {
            data_dir: data_dir.clone(),
            config_path,
            ws_path,
            config,
            ws,
            db,
            plugins,
            awake: HashMap::new(),
            tab_generations: HashMap::new(),
            panel: None,
            panel_generation: 0,
            layout: None,
            content_hidden: false,
            started: false,
            staged: HashMap::new(),
            foreground_tabs: HashSet::new(),
            low_memory_tabs: HashSet::new(),
        };
        inner.persist_ws();
        inner.persist_config();
        Ok(Self {
            inner: Mutex::new(inner),
            op_lock: Mutex::new(()),
            data_dir,
            rules: Mutex::new(rules),
        })
    }

    pub fn snapshot(&self) -> AppSnapshot {
        let inner = lock(&self.inner);
        AppSnapshot {
            workspaces: inner.ws.workspaces.clone(),
            active_workspace_id: inner.ws.active_workspace_id.clone(),
            config: inner.config.clone(),
            plugins: inner.plugins.iter().map(|p| p.info()).collect(),
        }
    }

    pub fn set_rules(&self, rules: Vec<String>) {
        *lock(&self.rules) = rules;
    }
}

pub fn plugin_panel_url(plugin_id: &str, panel_path: &str) -> String {
    #[cfg(any(windows, target_os = "android"))]
    {
        format!("http://kplug.localhost/{plugin_id}/{panel_path}")
    }
    #[cfg(not(any(windows, target_os = "android")))]
    {
        format!("kplug://localhost/{plugin_id}/{panel_path}")
    }
}

fn is_plugin_panel_url(url: &Url, plugin_id: &str) -> bool {
    #[cfg(any(windows, target_os = "android"))]
    let host_ok = url.scheme() == "http" && url.host_str() == Some("kplug.localhost");
    #[cfg(not(any(windows, target_os = "android")))]
    let host_ok = url.scheme() == "kplug" && url.host_str() == Some("localhost");
    if !host_ok {
        return false;
    }
    let prefix = format!("/{plugin_id}/");
    url.path() == format!("/{plugin_id}") || url.path().starts_with(&prefix)
}

pub fn emit_state(app: &AppHandle) {
    let state = app.state::<AppState>();
    let snapshot = state.snapshot();
    let _ = app.emit_to(EventTarget::webview("ui"), "browser://state", snapshot);
}

pub fn emit_open_url(app: &AppHandle, url: String) {
    let _ = app.emit_to(EventTarget::webview("ui"), "browser://open-url", url);
}

/// Multi-webview children receive drag & drop as webview events, so attach
/// this to every webview (UI, content tabs, side panel).
pub fn attach_plugin_drop_handler(app: &AppHandle, webview: &Webview) {
    let app = app.clone();
    webview.on_webview_event(move |event| {
        if let tauri::WebviewEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. }) = event {
            for path in paths {
                if path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("kplug"))
                {
                    if let Some(path_str) = path.to_str() {
                        let _ = app.emit_to(
                            EventTarget::webview("ui"),
                            "browser://plugin-drop",
                            path_str.to_string(),
                        );
                    }
                    break;
                }
            }
        }
    });
}

fn tab_webview_label(tab_id: &str, generation: u64) -> String {
    format!("tab-{tab_id}-{generation}")
}

fn close_sleeping_webview(app: &AppHandle, tab_id: String, generation: u64, webview: Webview) {
    let app_cb = app.clone();
    let webview_cb = webview.clone();
    let eval_result = webview.eval_with_callback("window.scrollY", move |result| {
        let _ = webview_cb.close();
        let value = result.trim().trim_matches('"').parse::<f64>().ok();
        let Some(y) = value else { return };
        if !y.is_finite() || y < 0.0 {
            return;
        }
        let state = app_cb.state::<AppState>();
        let mut inner = lock(&state.inner);
        if inner.tab_generations.get(&tab_id).copied() != Some(generation) {
            return;
        }
        let mut dirty = false;
        if let Some(tab) = inner.ws.find_tab_mut(&tab_id) {
            if (tab.scroll_y - y).abs() > 0.5 {
                tab.scroll_y = y;
                dirty = true;
            }
        }
        if dirty {
            inner.persist_ws();
        }
    });
    if eval_result.is_err() {
        let _ = webview.close();
    } else {
        // Safety net in case the script callback never arrives.
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(2));
            let _ = webview.close();
        });
    }
}

struct WakeSpec {
    tab_id: String,
    generation: u64,
    label: String,
    url: Url,
    init_script: String,
}

struct PanelSpec {
    key: String,
    url: Url,
    plugin_id: Option<String>,
    generation: u64,
}

struct WebviewAction {
    webview: Webview,
    rect: Option<RectSpec>,
    show: bool,
}

pub fn reconcile(app: &AppHandle) {
    let state = app.state::<AppState>();
    let _op_guard = lock(&state.op_lock);

    let mut wakes: Vec<WakeSpec> = Vec::new();
    let mut to_close: Vec<(String, u64, Webview)> = Vec::new();
    let mut panel_to_close: Option<Webview> = None;
    let mut panel_spec: Option<PanelSpec> = None;
    let mut dirty = false;

    {
        let mut inner = lock(&state.inner);
        let active_ws_id = inner.ws.active_workspace_id.clone();

        // Inactive workspaces are always fully suspended.
        for ws in &mut inner.ws.workspaces {
            if ws.id != active_ws_id {
                for tab in &mut ws.tabs {
                    if !tab.asleep {
                        tab.asleep = true;
                        dirty = true;
                    }
                }
            }
        }

        // 1. Close content webviews that are no longer supposed to be awake.
        let awake_ids: Vec<String> = inner.awake.keys().cloned().collect();
        for tab_id in awake_ids {
            let valid = inner
                .ws
                .find_tab(&tab_id)
                .map(|(ws, tab)| ws.id == active_ws_id && !tab.asleep && !tab.url.is_empty())
                .unwrap_or(false);
            if !valid {
                if let Some(wv) = inner.awake.remove(&tab_id) {
                    let generation = inner.tab_generations.get(&tab_id).copied().unwrap_or(0);
                    to_close.push((tab_id, generation, wv));
                }
            }
        }

        // 2. Plan wake-ups for active workspace tabs that should be awake.
        let mut candidates: Vec<(String, String)> = Vec::new();
        for ws in &inner.ws.workspaces {
            if ws.id != active_ws_id {
                continue;
            }
            for tab in &ws.tabs {
                if !tab.asleep && !tab.url.is_empty() && !inner.awake.contains_key(&tab.id) {
                    candidates.push((tab.id.clone(), tab.url.clone()));
                }
            }
        }
        if !candidates.is_empty() {
            let init_script = plugins::build_init_script(&inner.plugins, &inner.config.shortcuts);
            for (tab_id, raw_url) in candidates {
                match Url::parse(&raw_url) {
                    Ok(url) if matches!(url.scheme(), "http" | "https") => {
                        let generation =
                            inner.tab_generations.get(&tab_id).copied().unwrap_or(0) + 1;
                        inner.tab_generations.insert(tab_id.clone(), generation);
                        wakes.push(WakeSpec {
                            tab_id: tab_id.clone(),
                            generation,
                            label: tab_webview_label(&tab_id, generation),
                            url,
                            init_script: init_script.clone(),
                        });
                    }
                    _ => {
                        if let Some(tab) = inner.ws.find_tab_mut(&tab_id) {
                            if !tab.asleep {
                                tab.asleep = true;
                                dirty = true;
                            }
                        }
                    }
                }
            }
        }

        // 3. Plan side panel webview lifecycle.
        let desired_panel = desired_panel_target(&inner);
        let keep_panel = match (&inner.panel, &desired_panel) {
            (Some(panel), Some((key, _, _))) if &panel.key == key => true,
            _ => false,
        };
        if !keep_panel {
            if let Some(panel) = inner.panel.take() {
                panel_to_close = Some(panel.webview);
            }
            if let Some((key, url_string, plugin_id)) = desired_panel {
                if let Some(parsed) = Url::parse(&url_string).ok() {
                    let generation = inner.panel_generation + 1;
                    inner.panel_generation = generation;
                    panel_spec = Some(PanelSpec {
                        key,
                        url: parsed,
                        plugin_id,
                        generation,
                    });
                }
            }
        }

        if dirty {
            inner.persist_ws();
        }
    }

    // 4. Close obsolete webviews outside the state lock.
    for (tab_id, generation, webview) in to_close {
        close_sleeping_webview(app, tab_id, generation, webview);
    }
    if let Some(panel) = panel_to_close {
        let _ = panel.close();
    }

    // 5. Create new content webviews outside the state lock.
    let window = match app.get_window("main") {
        Some(window) => window,
        None => return,
    };
    let mut created: Vec<(String, u64, Webview)> = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    for spec in wakes {
        let app_nav = app.clone();
        let tab_id_nav = spec.tab_id.clone();
        let gen_nav = spec.generation;
        let app_title = app.clone();
        let tab_id_title = spec.tab_id.clone();
        let gen_title = spec.generation;
        let app_page = app.clone();
        let tab_id_page = spec.tab_id.clone();
        let gen_page = spec.generation;
        let app_new = app.clone();
        let builder = WebviewBuilder::new(&spec.label, WebviewUrl::External(spec.url))
            .initialization_script(spec.init_script)
            .browser_accelerator_keys(false)
            .focused(false)
            .on_navigation(move |url| {
                if url.host_str() == Some("fastbrowser-action.invalid") {
                    if let Some(action) = url.path().strip_prefix("/run/") {
                        if !action.is_empty() {
                            let _ = app_nav.emit_to(
                                EventTarget::webview("ui"),
                                "browser://shortcut",
                                action.to_string(),
                            );
                        }
                    }
                    return false;
                }
                if !matches!(url.scheme(), "http" | "https") {
                    return false;
                }
                let state = app_nav.state::<AppState>();
                {
                    let rules = lock(&state.rules);
                    if blocker::is_blocked(url.as_str(), &rules) {
                        return false;
                    }
                }
                let mut inner = lock(&state.inner);
                if inner.tab_generations.get(&tab_id_nav).copied() == Some(gen_nav) {
                    let new_url = url.to_string();
                    if let Some(tab) = inner.ws.find_tab_mut(&tab_id_nav) {
                        if tab.url != new_url {
                            tab.url = new_url;
                        }
                    }
                }
                true
            })
            .on_document_title_changed(move |_webview, title| {
                let state = app_title.state::<AppState>();
                let mut changed = false;
                {
                    let mut inner = lock(&state.inner);
                    if inner.tab_generations.get(&tab_id_title).copied() == Some(gen_title) {
                        let url = inner
                            .ws
                            .find_tab(&tab_id_title)
                            .map(|(_, t)| t.url.clone())
                            .unwrap_or_default();
                        let now = now_secs() as i64;
                        if let Some(tab) = inner.ws.find_tab_mut(&tab_id_title) {
                            if tab.title != title {
                                tab.title = title.clone();
                                changed = true;
                            }
                        }
                        if changed && !url.is_empty() {
                            let _ = inner.db.update_history_title(&url, &title, now);
                            inner.persist_ws();
                        }
                    }
                }
                if changed {
                    emit_state(&app_title);
                }
            })
            .on_page_load(move |_webview, payload| {
                if payload.event() != PageLoadEvent::Finished {
                    return;
                }
                let state = app_page.state::<AppState>();
                let url = payload.url().to_string();
                let now = now_secs() as i64;
                let mut should_emit = false;
                {
                    let mut inner = lock(&state.inner);
                    if inner.tab_generations.get(&tab_id_page).copied() == Some(gen_page) {
                        let title = inner
                            .ws
                            .find_tab_mut(&tab_id_page)
                            .map(|tab| {
                                if tab.url != url {
                                    tab.url = url.clone();
                                }
                                tab.title.clone()
                            })
                            .unwrap_or_default();
                        if title.is_empty() {
                            if let Some((_, tab)) = inner.ws.find_tab(&tab_id_page) {
                                if !tab.url.is_empty() {
                                    let _ =
                                        inner.db.record_visit(&tab.url.clone(), &tab.title, now);
                                }
                            }
                        } else {
                            let _ = inner.db.record_visit(&url, &title, now);
                        }
                        should_emit = true;
                    }
                }
                if should_emit {
                    emit_state(&app_page);
                }
            })
            .on_new_window(move |url, _features| {
                if matches!(url.scheme(), "http" | "https") {
                    let state = app_new.state::<AppState>();
                    let blocked = {
                        let rules = lock(&state.rules);
                        blocker::is_blocked(url.as_str(), &rules)
                    };
                    if !blocked {
                        emit_open_url(&app_new, url.to_string());
                    }
                }
                NewWindowResponse::Deny
            });
        match window.add_child(
            builder,
            LogicalPosition::new(0.0, 0.0),
            LogicalSize::new(100.0, 100.0),
        ) {
            Ok(webview) => {
                attach_plugin_drop_handler(app, &webview);
                created.push((spec.tab_id, spec.generation, webview));
            }
            Err(err) => {
                eprintln!("[fastbrowser] WebViewの作成に失敗しました: {err}");
                failed.push(spec.tab_id);
            }
        }
    }

    // 6. Create the panel webview if needed.
    let mut created_panel: Option<(PanelSpec, Webview)> = None;
    if let Some(spec) = panel_spec {
        let app_nav = app.clone();
        let plugin_guard = spec.plugin_id.clone();
        let app_new = app.clone();
        let builder = WebviewBuilder::new(
            format!("panel-{}", spec.generation),
            WebviewUrl::External(spec.url.clone()),
        )
        .focused(false)
        .on_navigation(move |url| {
            if let Some(plugin_id) = &plugin_guard {
                if is_plugin_panel_url(url, plugin_id) {
                    return true;
                }
                if matches!(url.scheme(), "http" | "https") {
                    emit_open_url(&app_nav, url.to_string());
                }
                return false;
            }
            if !matches!(url.scheme(), "http" | "https") {
                return false;
            }
            let state = app_nav.state::<AppState>();
            let rules = lock(&state.rules);
            !blocker::is_blocked(url.as_str(), &rules)
        })
        .on_new_window(move |url, _features| {
            if matches!(url.scheme(), "http" | "https") {
                emit_open_url(&app_new, url.to_string());
            }
            NewWindowResponse::Deny
        });
        match window.add_child(
            builder,
            LogicalPosition::new(0.0, 0.0),
            LogicalSize::new(100.0, 100.0),
        ) {
            Ok(webview) => {
                attach_plugin_drop_handler(app, &webview);
                created_panel = Some((spec, webview));
            }
            Err(err) => {
                eprintln!("[fastbrowser] パネルWebViewの作成に失敗しました: {err}");
            }
        }
    }

    // 7. Apply bounds and visibility, then register handles.
    let mut actions: Vec<WebviewAction> = Vec::new();
    let mut memory_changes: Vec<(Webview, bool)> = Vec::new();
    let mut media_checks: Vec<(String, u64, Webview)> = Vec::new();
    {
        let mut inner = lock(&state.inner);
        for (tab_id, generation, webview) in created {
            let still_valid = inner.tab_generations.get(&tab_id).copied() == Some(generation)
                && inner
                    .ws
                    .find_tab(&tab_id)
                    .map(|(ws, tab)| {
                        ws.id == inner.ws.active_workspace_id && !tab.asleep && !tab.url.is_empty()
                    })
                    .unwrap_or(false);
            if still_valid {
                inner.awake.insert(tab_id, webview);
            } else {
                let _ = webview.close();
            }
        }
        for tab_id in failed {
            if let Some(tab) = inner.ws.find_tab_mut(&tab_id) {
                if !tab.asleep {
                    tab.asleep = true;
                    inner.persist_ws();
                }
            }
        }
        if let Some((spec, webview)) = created_panel {
            let still_valid = desired_panel_target(&inner)
                .map(|(key, _, _)| key == spec.key)
                .unwrap_or(false);
            if still_valid {
                inner.panel = Some(PanelRuntime {
                    webview,
                    key: spec.key,
                });
            } else {
                let _ = webview.close();
            }
        }

        // Compute bounds/visibility for all live webviews.
        let layout = inner.layout.clone();
        let active_ws_id = inner.ws.active_workspace_id.clone();
        let active_tab = inner
            .ws
            .workspace(&active_ws_id)
            .and_then(|w| w.active_tab_id.clone());
        let secondary_tab = inner
            .ws
            .workspace(&active_ws_id)
            .and_then(|w| w.secondary_tab_id.clone());
        let panel_visible = inner
            .ws
            .workspace(&active_ws_id)
            .map(|w| w.panel_visible)
            .unwrap_or(false);
        let content_hidden = inner.content_hidden;

        // Foreground / low-memory tracking for awake content webviews.
        let awake_keys: HashSet<String> = inner.awake.keys().cloned().collect();
        inner.low_memory_tabs.retain(|id| awake_keys.contains(id));
        let live_tabs: Vec<(String, Webview)> = inner
            .awake
            .iter()
            .map(|(id, webview)| (id.clone(), webview.clone()))
            .collect();
        for (tab_id, webview) in live_tabs {
            let is_foreground = active_tab.as_deref() == Some(tab_id.as_str())
                || secondary_tab.as_deref() == Some(tab_id.as_str());
            let desired_low = !is_foreground;
            let is_low = inner.low_memory_tabs.contains(&tab_id);
            if desired_low && !is_low {
                inner.low_memory_tabs.insert(tab_id.clone());
                memory_changes.push((webview, true));
            } else if !desired_low && is_low {
                inner.low_memory_tabs.remove(&tab_id);
                memory_changes.push((webview, false));
            }
        }
        let desired_foreground: HashSet<String> = inner
            .awake
            .keys()
            .filter(|id| {
                active_tab.as_deref() == Some(id.as_str())
                    || secondary_tab.as_deref() == Some(id.as_str())
            })
            .cloned()
            .collect();
        let previous_foreground =
            std::mem::replace(&mut inner.foreground_tabs, desired_foreground.clone());
        let media_saver_enabled = inner.config.sleep_media_tabs;
        if media_saver_enabled {
            for id in previous_foreground.difference(&desired_foreground) {
                if let Some(webview) = inner.awake.get(id) {
                    let generation = inner.tab_generations.get(id).copied().unwrap_or(0);
                    media_checks.push((id.clone(), generation, webview.clone()));
                }
            }
        }

        if let Some(layout) = &layout {
            let pane0 = layout.panes.first().copied();
            let pane1 = layout.panes.get(1).copied();
            let awake_snapshot: Vec<(String, Webview)> = inner
                .awake
                .iter()
                .map(|(id, wv)| (id.clone(), wv.clone()))
                .collect();
            for (tab_id, webview) in awake_snapshot {
                let is_active = active_tab.as_deref() == Some(tab_id.as_str()) && !content_hidden;
                let is_secondary =
                    secondary_tab.as_deref() == Some(tab_id.as_str()) && !content_hidden;
                if is_active {
                    actions.push(WebviewAction {
                        webview,
                        rect: pane0,
                        show: true,
                    });
                } else if is_secondary {
                    actions.push(WebviewAction {
                        webview,
                        rect: pane1,
                        show: true,
                    });
                } else {
                    actions.push(WebviewAction {
                        webview,
                        rect: None,
                        show: false,
                    });
                }
            }
            if let Some(panel) = &inner.panel {
                let show = panel_visible && !content_hidden;
                actions.push(WebviewAction {
                    webview: panel.webview.clone(),
                    rect: layout.panel,
                    show,
                });
            }
        } else {
            for webview in inner.awake.values() {
                actions.push(WebviewAction {
                    webview: webview.clone(),
                    rect: None,
                    show: false,
                });
            }
            if let Some(panel) = &inner.panel {
                actions.push(WebviewAction {
                    webview: panel.webview.clone(),
                    rect: None,
                    show: false,
                });
            }
        }
    }

    for action in actions {
        if let Some(rect) = action.rect {
            if rect.is_valid() && rect.width > 0.5 && rect.height > 0.5 {
                let _ = action.webview.set_bounds(rect.to_tauri());
            }
        }
        if action.show {
            let _ = action.webview.show();
        } else {
            let _ = action.webview.hide();
        }
    }

    for (webview, low) in memory_changes {
        set_webview_memory_level(&webview, low);
    }
    for (tab_id, generation, webview) in media_checks {
        schedule_background_media_check(app, tab_id, generation, webview);
    }

    emit_state(app);
}

const MEDIA_PAUSE_SCRIPT: &str = r#"(function () {
  try {
    var media = document.querySelectorAll('video,audio');
    var playing = false;
    var key = '__fastbrowser_media__:' + location.href.split('#')[0];
    for (var i = 0; i < media.length; i++) {
      var item = media[i];
      if (!item.paused && !item.ended) {
        playing = true;
        try {
          if (item.currentTime > 1) {
            localStorage.setItem(key, JSON.stringify({ t: item.currentTime }));
          }
        } catch (e) {}
      }
      try { item.pause(); } catch (e) {}
    }
    return playing ? '1' : '0';
  } catch (e) {
    return '0';
  }
})()"#;

fn schedule_background_media_check(
    app: &AppHandle,
    tab_id: String,
    generation: u64,
    webview: Webview,
) {
    let app_cb = app.clone();
    let _ = webview.eval_with_callback(MEDIA_PAUSE_SCRIPT, move |result| {
        let value = result.trim().trim_matches('"');
        let was_playing = value == "1" || value == "true";
        if !was_playing {
            return;
        }
        let state = app_cb.state::<AppState>();
        let should_sleep = {
            let inner = lock(&state.inner);
            if !inner.config.sleep_media_tabs {
                false
            } else if inner.tab_generations.get(&tab_id).copied() != Some(generation) {
                false
            } else {
                inner.ws.find_tab(&tab_id).is_some_and(|(ws, tab)| {
                    let in_active_ws = ws.id == inner.ws.active_workspace_id;
                    let is_foreground = in_active_ws
                        && (Some(&tab.id) == ws.active_tab_id.as_ref()
                            || Some(&tab.id) == ws.secondary_tab_id.as_ref());
                    !is_foreground
                })
            }
        };
        if !should_sleep {
            return;
        }
        let mut changed = false;
        {
            let mut inner = lock(&state.inner);
            if inner.tab_generations.get(&tab_id).copied() == Some(generation) {
                let mut mark = false;
                if let Some(tab) = inner.ws.find_tab_mut(&tab_id) {
                    if !tab.asleep {
                        tab.asleep = true;
                        mark = true;
                    }
                }
                if mark {
                    inner.persist_ws();
                    changed = true;
                }
            }
        }
        if changed {
            let app_reconcile = app_cb.clone();
            std::thread::spawn(move || reconcile(&app_reconcile));
        }
    });
}

#[cfg(windows)]
fn set_webview_memory_level(webview: &Webview, low: bool) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_19, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL,
    };
    use windows_core::Interface;
    let level: i32 = if low { 1 } else { 0 };
    let _ = webview.with_webview(move |platform| unsafe {
        let controller = platform.controller();
        if let Ok(core) = controller.CoreWebView2() {
            if let Ok(view) = core.cast::<ICoreWebView2_19>() {
                let _ =
                    view.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL(level));
            }
        }
    });
}

#[cfg(not(windows))]
fn set_webview_memory_level(_webview: &Webview, _low: bool) {}

fn desired_panel_target(inner: &Inner) -> Option<(String, String, Option<String>)> {
    if !inner.started {
        return None;
    }
    let ws = inner.ws.workspace(&inner.ws.active_workspace_id)?;
    if !ws.panel_visible {
        return None;
    }
    let layout = inner.layout.as_ref()?;
    if layout.panel.is_none() {
        return None;
    }
    if let Some(plugin_id) = &ws.panel_plugin_id {
        let plugin = plugins::find_panel_plugin(&inner.plugins, plugin_id)?;
        let panel_path = plugin.panel.as_ref()?;
        let url = plugin_panel_url(&plugin.manifest.id, panel_path);
        return Some((
            format!("plugin:{}:{panel_path}", plugin.manifest.id),
            url,
            Some(plugin.manifest.id.clone()),
        ));
    }
    if ws.panel_url.is_empty() {
        return None;
    }
    Some((format!("web:{}", ws.panel_url), ws.panel_url.clone(), None))
}

/// Force all awake content webviews (and the panel) to be recreated with the
/// latest plugin/config initialization scripts on the next reconcile.
pub fn invalidate_webviews(app: &AppHandle) {
    let state = app.state::<AppState>();
    let mut to_close = Vec::new();
    {
        let mut inner = lock(&state.inner);
        let ids: Vec<String> = inner.awake.keys().cloned().collect();
        for id in ids {
            if let Some(webview) = inner.awake.remove(&id) {
                // Invalidate stale callbacks from the old webview.
                let gen = inner.tab_generations.get(&id).copied().unwrap_or(0);
                inner.tab_generations.insert(id, gen + 1);
                to_close.push(webview);
            }
        }
        if let Some(panel) = inner.panel.take() {
            to_close.push(panel.webview);
        }
        inner.foreground_tabs.clear();
        inner.low_memory_tabs.clear();
    }
    for webview in to_close {
        let _ = webview.close();
    }
}

pub fn reload_plugins_and_cache(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    let now = now_secs() as i64;
    let mut inner = lock(&state.inner);
    let loaded = plugins::load_all(&inner.data_dir);
    let rules = plugins::enabled_block_rules(&loaded);
    inner
        .db
        .sync_plugin_commands(&plugins::indexed_commands(&loaded), now)?;
    inner.plugins = loaded;
    state.set_rules(rules);
    Ok(())
}

fn content_type_for(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("html") | Some("htm") => "text/html; charset=utf-8",
        Some("js") | Some("mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("ico") => "image/x-icon",
        Some("txt") | Some("md") => "text/plain; charset=utf-8",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    }
}

fn not_found() -> Response<Vec<u8>> {
    Response::builder()
        .status(404)
        .header("Content-Type", "text/plain; charset=utf-8")
        .body(b"Not Found".to_vec())
        .unwrap_or_else(|_| Response::new(Vec::new()))
}

pub fn handle_plugin_protocol<R: Runtime>(
    ctx: UriSchemeContext<'_, R>,
    request: Request<Vec<u8>>,
) -> Response<Vec<u8>> {
    let raw_path = request.uri().path();
    let decoded = percent_encoding::percent_decode_str(raw_path).decode_utf8_lossy();
    let trimmed = decoded.trim_start_matches('/');
    let Some((plugin_id, rest)) = trimmed.split_once('/') else {
        return not_found();
    };
    if !plugins::valid_plugin_id(plugin_id) || rest.is_empty() {
        return not_found();
    }
    if rest.contains('\\')
        || rest
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return not_found();
    }
    let state = ctx.app_handle().state::<AppState>();
    let plugin_root = plugins::plugins_root(&state.data_dir).join(plugin_id);
    let root_canon = match plugin_root.canonicalize() {
        Ok(path) => path,
        Err(_) => return not_found(),
    };
    let target = plugin_root.join(rest);
    let target_canon = match target.canonicalize() {
        Ok(path) => path,
        Err(_) => return not_found(),
    };
    if !target_canon.starts_with(&root_canon) || !target_canon.is_file() {
        return not_found();
    }
    let data = match fs::read(&target_canon) {
        Ok(data) if data.len() <= 20 * 1024 * 1024 => data,
        _ => return not_found(),
    };
    Response::builder()
        .status(200)
        .header("Content-Type", content_type_for(&target_canon))
        .header("Cache-Control", "no-store")
        .header("X-Content-Type-Options", "nosniff")
        .body(data)
        .unwrap_or_else(|_| not_found())
}

/// Used by the `browser://open-url` event to normalize URLs before adding a tab.
pub fn normalize_and_validate_url(input: &str, search_engine: &str) -> Option<String> {
    let normalized = urlutil::normalize_input(input, search_engine)?;
    if normalized.is_empty() {
        return Some(String::new());
    }
    let parsed = Url::parse(&normalized).ok()?;
    if matches!(parsed.scheme(), "http" | "https") {
        Some(parsed.to_string())
    } else {
        None
    }
}
