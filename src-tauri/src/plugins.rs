use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use zip::ZipArchive;

pub const ALLOWED_PERMISSIONS: &[&str] = &[
    "inject_js",
    "inject_css",
    "block_rules",
    "commands",
    "panel",
];

const MAX_ARCHIVE_BYTES: usize = 10 * 1024 * 1024;
const MAX_TOTAL_UNCOMPRESSED: usize = 20 * 1024 * 1024;
const MAX_FILE_BYTES: usize = 5 * 1024 * 1024;
const MAX_FILES: usize = 200;
const MAX_RULES: usize = 5000;
const MAX_MATCHES: usize = 200;
const STATE_FILE: &str = ".state.json";
const STAGING_DIR: &str = ".staging";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct PluginEntry {
    #[serde(default)]
    pub js: Option<String>,
    #[serde(default)]
    pub css: Option<String>,
    #[serde(default)]
    pub rules: Option<String>,
    #[serde(default)]
    pub panel: Option<String>,
    #[serde(default)]
    pub commands: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PluginManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub matches: Vec<String>,
    #[serde(default)]
    pub entry: PluginEntry,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PluginCommandDef {
    pub id: String,
    pub title: String,
    pub script: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CommandSummary {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PluginInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub permissions: Vec<String>,
    pub matches: Vec<String>,
    pub enabled: bool,
    pub has_panel: bool,
    pub commands: Vec<CommandSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PluginPreview {
    pub token: String,
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub permissions: Vec<String>,
    pub matches: Vec<String>,
    pub commands: Vec<CommandSummary>,
}

#[derive(Debug, Clone)]
pub struct IndexedCommand {
    pub plugin_id: String,
    pub plugin_name: String,
    pub command_id: String,
    pub title: String,
    pub matches: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct LoadedPlugin {
    pub manifest: PluginManifest,
    pub css: Option<String>,
    pub js: Option<String>,
    pub rules: Vec<String>,
    pub commands: Vec<PluginCommandDef>,
    pub panel: Option<String>,
    pub enabled: bool,
}

impl LoadedPlugin {
    pub fn id(&self) -> &str {
        &self.manifest.id
    }

    pub fn has_permission(&self, permission: &str) -> bool {
        self.manifest.permissions.iter().any(|p| p == permission)
    }

    pub fn info(&self) -> PluginInfo {
        PluginInfo {
            id: self.manifest.id.clone(),
            name: self.manifest.name.clone(),
            version: self.manifest.version.clone(),
            description: self.manifest.description.clone(),
            permissions: self.manifest.permissions.clone(),
            matches: self.manifest.matches.clone(),
            enabled: self.enabled,
            has_panel: self.has_permission("panel") && self.panel.is_some(),
            commands: self
                .commands
                .iter()
                .map(|c| CommandSummary {
                    id: c.id.clone(),
                    title: c.title.clone(),
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct InspectedArchive {
    pub manifest: PluginManifest,
    pub css: Option<String>,
    pub js: Option<String>,
    pub rules: Vec<String>,
    pub commands: Vec<PluginCommandDef>,
    pub panel: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
struct PluginState {
    #[serde(default)]
    enabled: bool,
}

pub fn valid_plugin_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        && id.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
}

fn valid_command_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub fn valid_entry_path(path: &str) -> bool {
    if path.is_empty() || path.len() > 200 || path.starts_with('/') || path.contains('\\') {
        return false;
    }
    path.split('/').all(|part| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    })
}

fn parse_rules(text: &str) -> Result<Vec<String>, String> {
    let value: Value =
        serde_json::from_str(text).map_err(|e| format!("rules.json のJSONが不正です: {e}"))?;
    let array = match &value {
        Value::Array(items) => items,
        Value::Object(map) => map.get("rules").and_then(Value::as_array).ok_or_else(|| {
            "rules.json は文字列配列または {\"rules\": [...]} 形式にしてください".to_string()
        })?,
        _ => return Err("rules.json は配列またはオブジェクトにしてください".to_string()),
    };
    let mut rules = Vec::new();
    for item in array {
        let pattern = match item {
            Value::String(s) => s.clone(),
            Value::Object(map) => map
                .get("pattern")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    "rules.json のルールオブジェクトには pattern が必要です".to_string()
                })?
                .to_string(),
            _ => {
                return Err("rules.json の各要素は文字列または {pattern} にしてください".to_string())
            }
        };
        let pattern = pattern.trim().to_string();
        if pattern.is_empty() {
            return Err("rules.json に空のパターンがあります".to_string());
        }
        rules.push(pattern);
        if rules.len() > MAX_RULES {
            return Err(format!("ルールが多すぎます（最大 {MAX_RULES} 件）"));
        }
    }
    Ok(rules)
}

fn parse_commands(text: &str) -> Result<Vec<PluginCommandDef>, String> {
    let commands: Vec<PluginCommandDef> = serde_json::from_str(text)
        .map_err(|e| format!("commands ファイルのJSONが不正です: {e}"))?;
    if commands.is_empty() {
        return Err("commands には1件以上のコマンドが必要です".to_string());
    }
    let mut seen = std::collections::HashSet::new();
    for command in &commands {
        if !valid_command_id(&command.id) {
            return Err(format!("コマンドIDが不正です: {}", command.id));
        }
        if command.title.trim().is_empty() {
            return Err("コマンドの title が空です".to_string());
        }
        if command.script.trim().is_empty() {
            return Err(format!("コマンド {} の script が空です", command.id));
        }
        if !seen.insert(command.id.clone()) {
            return Err(format!("コマンドIDが重複しています: {}", command.id));
        }
    }
    Ok(commands)
}

fn validate_manifest_basic(manifest: &PluginManifest) -> Result<(), String> {
    if !valid_plugin_id(&manifest.id) {
        return Err(
            "plugin.json の id は英小文字・数字・-・_（64文字以内）にしてください".to_string(),
        );
    }
    if manifest.name.trim().is_empty() || manifest.name.len() > 100 {
        return Err("plugin.json の name が不正です".to_string());
    }
    if manifest.version.trim().is_empty() || manifest.version.len() > 64 {
        return Err("plugin.json の version が不正です".to_string());
    }
    if manifest.description.len() > 1000 {
        return Err("plugin.json の description が長すぎます".to_string());
    }
    if manifest.matches.len() > MAX_MATCHES {
        return Err(format!("matches が多すぎます（最大 {MAX_MATCHES} 件）"));
    }
    if manifest.matches.iter().any(|m| m.trim().is_empty()) {
        return Err("matches に空のパターンがあります".to_string());
    }
    let mut seen_perms = std::collections::HashSet::new();
    for perm in &manifest.permissions {
        if !ALLOWED_PERMISSIONS.contains(&perm.as_str()) {
            return Err(format!("未対応の権限です: {perm}"));
        }
        if !seen_perms.insert(perm.as_str()) {
            return Err(format!("権限が重複しています: {perm}"));
        }
    }
    let entry = &manifest.entry;
    let check_entry_declared = |present: bool, perm: &str, field: &str| -> Result<(), String> {
        let declared = manifest.permissions.iter().any(|p| p == perm);
        if present && !declared {
            return Err(format!(
                "entry.{field} を使うには permissions に \"{perm}\" の宣言が必要です"
            ));
        }
        if declared && !present {
            return Err(format!(
                "権限 \"{perm}\" を宣言していますが entry.{field} が指定されていません"
            ));
        }
        Ok(())
    };
    check_entry_declared(entry.js.is_some(), "inject_js", "js")?;
    check_entry_declared(entry.css.is_some(), "inject_css", "css")?;
    check_entry_declared(entry.rules.is_some(), "block_rules", "rules")?;
    check_entry_declared(entry.commands.is_some(), "commands", "commands")?;
    check_entry_declared(entry.panel.is_some(), "panel", "panel")?;
    for (field, path) in [
        ("js", &entry.js),
        ("css", &entry.css),
        ("rules", &entry.rules),
        ("panel", &entry.panel),
        ("commands", &entry.commands),
    ] {
        if let Some(path) = path {
            if !valid_entry_path(path) {
                return Err(format!("entry.{field} のパスが不正です: {path}"));
            }
        }
    }
    if (manifest.permissions.iter().any(|p| p == "inject_js")
        || manifest.permissions.iter().any(|p| p == "inject_css")
        || manifest.permissions.iter().any(|p| p == "commands"))
        && manifest.matches.is_empty()
    {
        return Err("inject_js / inject_css / commands には matches の指定が必要です".to_string());
    }
    Ok(())
}

fn build_inspected(
    manifest: PluginManifest,
    mut get_text: impl FnMut(&str) -> Result<String, String>,
    has_file: impl Fn(&str) -> bool,
) -> Result<InspectedArchive, String> {
    validate_manifest_basic(&manifest)?;
    let entry = &manifest.entry;
    let css = match &entry.css {
        Some(path) => Some(get_text(path)?),
        None => None,
    };
    let js = match &entry.js {
        Some(path) => Some(get_text(path)?),
        None => None,
    };
    let rules = match &entry.rules {
        Some(path) => parse_rules(&get_text(path)?)?,
        None => Vec::new(),
    };
    let commands = match &entry.commands {
        Some(path) => parse_commands(&get_text(path)?)?,
        None => Vec::new(),
    };
    let panel = match &entry.panel {
        Some(path) => {
            if !has_file(path) {
                return Err(format!("パネルファイルが見つかりません: {path}"));
            }
            Some(path.clone())
        }
        None => None,
    };
    Ok(InspectedArchive {
        manifest,
        css,
        js,
        rules,
        commands,
        panel,
    })
}

fn read_zip_files(bytes: &[u8]) -> Result<HashMap<String, Vec<u8>>, String> {
    if bytes.len() > MAX_ARCHIVE_BYTES {
        return Err("プラグインファイルが大きすぎます（最大10MB）".to_string());
    }
    let reader = Cursor::new(bytes);
    let mut zip =
        ZipArchive::new(reader).map_err(|e| format!("ZIPアーカイブとして読み込めません: {e}"))?;
    if zip.len() > MAX_FILES {
        return Err(format!("ファイル数が多すぎます（最大 {MAX_FILES} 件）"));
    }
    let mut files: HashMap<String, Vec<u8>> = HashMap::new();
    let mut total: usize = 0;
    for i in 0..zip.len() {
        let mut file = zip
            .by_index(i)
            .map_err(|e| format!("ZIPエントリを読み込めません: {e}"))?;
        if file.is_dir() {
            continue;
        }
        let enclosed = file
            .enclosed_name()
            .ok_or_else(|| "ZIP内に不正なパスが含まれています".to_string())?;
        if enclosed.to_string_lossy().contains('\\') {
            return Err("ZIP内のパスにバックスラッシュは使えません".to_string());
        }
        let name = enclosed.to_string_lossy().replace('\\', "/");
        if name.is_empty() {
            return Err("ZIP内に空のファイル名があります".to_string());
        }
        if file.size() > MAX_FILE_BYTES as u64 {
            return Err(format!("ファイルが大きすぎます: {name}（最大5MB）"));
        }
        let remaining = MAX_TOTAL_UNCOMPRESSED.saturating_sub(total);
        let mut data = Vec::new();
        let limit = (remaining.min(MAX_FILE_BYTES) + 1) as u64;
        file.by_ref()
            .take(limit)
            .read_to_end(&mut data)
            .map_err(|e| format!("ZIPエントリを展開できません: {e}"))?;
        if data.len() > MAX_FILE_BYTES || total + data.len() > MAX_TOTAL_UNCOMPRESSED {
            return Err("ZIPの展開サイズが上限を超えています".to_string());
        }
        total += data.len();
        if files.insert(name.clone(), data).is_some() {
            return Err(format!("ZIP内に重複するファイルがあります: {name}"));
        }
    }
    Ok(files)
}

pub fn inspect_archive(bytes: &[u8]) -> Result<InspectedArchive, String> {
    let files = read_zip_files(bytes)?;
    let manifest_bytes = files
        .get("plugin.json")
        .ok_or_else(|| "plugin.json がアーカイブ直下にありません".to_string())?;
    let manifest: PluginManifest = serde_json::from_slice(manifest_bytes)
        .map_err(|e| format!("plugin.json のJSONが不正です: {e}"))?;
    let get_text = |path: &str| -> Result<String, String> {
        let data = files
            .get(path)
            .ok_or_else(|| format!("entry で指定されたファイルが見つかりません: {path}"))?;
        String::from_utf8(data.clone())
            .map_err(|_| format!("ファイルがUTF-8テキストではありません: {path}"))
    };
    let has_file = |path: &str| files.contains_key(path);
    build_inspected(manifest, get_text, has_file)
}

pub fn preview_from_archive(
    bytes: &[u8],
    token: String,
) -> Result<(PluginPreview, InspectedArchive), String> {
    let inspected = inspect_archive(bytes)?;
    let preview = PluginPreview {
        token,
        id: inspected.manifest.id.clone(),
        name: inspected.manifest.name.clone(),
        version: inspected.manifest.version.clone(),
        description: inspected.manifest.description.clone(),
        permissions: inspected.manifest.permissions.clone(),
        matches: inspected.manifest.matches.clone(),
        commands: inspected
            .commands
            .iter()
            .map(|c| CommandSummary {
                id: c.id.clone(),
                title: c.title.clone(),
            })
            .collect(),
    };
    Ok((preview, inspected))
}

pub fn plugins_root(data_dir: &Path) -> PathBuf {
    data_dir.join("plugins")
}

pub fn staging_dir(data_dir: &Path) -> PathBuf {
    plugins_root(data_dir).join(STAGING_DIR)
}

pub fn valid_staging_token(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= 80
        && token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn load_plugin_dir(dir: &Path) -> Result<LoadedPlugin, String> {
    let manifest_text = fs::read_to_string(dir.join("plugin.json"))
        .map_err(|e| format!("plugin.json を読み込めません: {e}"))?;
    let manifest: PluginManifest = serde_json::from_str(&manifest_text)
        .map_err(|e| format!("plugin.json のJSONが不正です: {e}"))?;
    let get_text = |path: &str| -> Result<String, String> {
        let full = dir.join(path);
        if !full.is_file() {
            return Err(format!(
                "entry で指定されたファイルが見つかりません: {path}"
            ));
        }
        fs::read_to_string(&full).map_err(|e| format!("{path} を読み込めません: {e}"))
    };
    let has_file = |path: &str| dir.join(path).is_file();
    let inspected = build_inspected(manifest, get_text, has_file)?;
    let state = fs::read_to_string(dir.join(STATE_FILE))
        .ok()
        .and_then(|text| serde_json::from_str::<PluginState>(&text).ok())
        .unwrap_or_default();
    Ok(LoadedPlugin {
        manifest: inspected.manifest,
        css: inspected.css,
        js: inspected.js,
        rules: inspected.rules,
        commands: inspected.commands,
        panel: inspected.panel,
        enabled: state.enabled,
    })
}

pub fn load_all(data_dir: &Path) -> Vec<LoadedPlugin> {
    let root = plugins_root(data_dir);
    let mut plugins = Vec::new();
    let Ok(read_dir) = fs::read_dir(&root) else {
        return plugins;
    };
    for entry in read_dir.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        match load_plugin_dir(&path) {
            Ok(plugin) => {
                if valid_plugin_id(plugin.id()) {
                    plugins.push(plugin);
                } else {
                    eprintln!("[fastbrowser] プラグインIDが不正なため無視します: {name}");
                }
            }
            Err(err) => eprintln!("[fastbrowser] プラグイン {name} を読み込めません: {err}"),
        }
    }
    plugins.sort_by(|a, b| a.id().cmp(b.id()));
    plugins
}

pub fn install_archive(bytes: &[u8], data_dir: &Path) -> Result<LoadedPlugin, String> {
    let inspected = inspect_archive(bytes)?;
    let id = inspected.manifest.id.clone();
    let root = plugins_root(data_dir);
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let temp = root.join(format!(".tmp-{id}-{}", uuid::Uuid::new_v4().simple()));
    if temp.exists() {
        let _ = fs::remove_dir_all(&temp);
    }
    let extract_result = (|| -> Result<(), String> {
        fs::create_dir_all(&temp).map_err(|e| e.to_string())?;
        let files = read_zip_files(bytes)?;
        for (name, data) in &files {
            if !valid_entry_path(name) && name != "plugin.json" {
                // Non-entry assets may contain additional characters in general ZIPs;
                // still enforce strict relative paths without traversal.
                let path = Path::new(name);
                if path.is_absolute()
                    || path
                        .components()
                        .any(|c| !matches!(c, std::path::Component::Normal(_)))
                {
                    return Err(format!("不正なファイルパスです: {name}"));
                }
            }
            let dest = temp.join(name);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            fs::write(&dest, data).map_err(|e| format!("{name} を書き込めません: {e}"))?;
        }
        let state = PluginState { enabled: true };
        fs::write(
            temp.join(STATE_FILE),
            serde_json::to_string_pretty(&state).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    })();
    if let Err(err) = extract_result {
        let _ = fs::remove_dir_all(&temp);
        return Err(err);
    }
    let target = root.join(&id);
    if target.exists() {
        if let Err(err) = fs::remove_dir_all(&target) {
            let _ = fs::remove_dir_all(&temp);
            return Err(format!("既存プラグインを置き換えられません: {err}"));
        }
    }
    if let Err(err) = fs::rename(&temp, &target) {
        let _ = fs::remove_dir_all(&temp);
        return Err(format!("プラグインを配置できません: {err}"));
    }
    load_plugin_dir(&target)
}

pub fn set_plugin_enabled(data_dir: &Path, id: &str, enabled: bool) -> Result<(), String> {
    if !valid_plugin_id(id) {
        return Err("プラグインIDが不正です".to_string());
    }
    let dir = plugins_root(data_dir).join(id);
    if !dir.is_dir() {
        return Err("プラグインが見つかりません".to_string());
    }
    let state = PluginState { enabled };
    fs::write(
        dir.join(STATE_FILE),
        serde_json::to_string_pretty(&state).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())
}

pub fn remove_plugin_dir(data_dir: &Path, id: &str) -> Result<(), String> {
    if !valid_plugin_id(id) {
        return Err("プラグインIDが不正です".to_string());
    }
    let dir = plugins_root(data_dir).join(id);
    if !dir.exists() {
        return Err("プラグインが見つかりません".to_string());
    }
    fs::remove_dir_all(&dir).map_err(|e| e.to_string())
}

pub fn enabled_block_rules(plugins: &[LoadedPlugin]) -> Vec<String> {
    let mut rules = Vec::new();
    for plugin in plugins {
        if plugin.enabled && plugin.has_permission("block_rules") {
            rules.extend(plugin.rules.iter().cloned());
        }
    }
    rules
}

pub fn indexed_commands(plugins: &[LoadedPlugin]) -> Vec<IndexedCommand> {
    let mut out = Vec::new();
    for plugin in plugins {
        if plugin.enabled && plugin.has_permission("commands") {
            for command in &plugin.commands {
                out.push(IndexedCommand {
                    plugin_id: plugin.manifest.id.clone(),
                    plugin_name: plugin.manifest.name.clone(),
                    command_id: command.id.clone(),
                    title: command.title.clone(),
                    matches: plugin.manifest.matches.clone(),
                });
            }
        }
    }
    out
}

pub fn find_command<'a>(
    plugins: &'a [LoadedPlugin],
    plugin_id: &str,
    command_id: &str,
) -> Option<(&'a LoadedPlugin, &'a PluginCommandDef)> {
    let plugin = plugins
        .iter()
        .find(|p| p.manifest.id == plugin_id && p.enabled && p.has_permission("commands"))?;
    let command = plugin.commands.iter().find(|c| c.id == command_id)?;
    Some((plugin, command))
}

pub fn find_panel_plugin<'a>(
    plugins: &'a [LoadedPlugin],
    plugin_id: &str,
) -> Option<&'a LoadedPlugin> {
    plugins.iter().find(|p| {
        p.manifest.id == plugin_id && p.enabled && p.has_permission("panel") && p.panel.is_some()
    })
}

pub fn build_init_script(plugins: &[LoadedPlugin], shortcuts: &BTreeMap<String, String>) -> String {
    let mut css_items = Vec::new();
    let mut js_items = Vec::new();
    let mut block_rules: Vec<String> = Vec::new();
    for plugin in plugins {
        if !plugin.enabled {
            continue;
        }
        if plugin.has_permission("inject_css") {
            if let Some(css) = &plugin.css {
                css_items.push(serde_json::json!({
                    "id": plugin.manifest.id,
                    "matches": plugin.manifest.matches,
                    "css": css,
                }));
            }
        }
        if plugin.has_permission("inject_js") {
            if let Some(js) = &plugin.js {
                js_items.push(serde_json::json!({
                    "id": plugin.manifest.id,
                    "matches": plugin.manifest.matches,
                    "js": js,
                }));
            }
        }
        if plugin.has_permission("block_rules") {
            block_rules.extend(plugin.rules.iter().cloned());
        }
    }
    let shortcut_items: Vec<Value> = shortcuts
        .iter()
        .map(|(action, combo)| serde_json::json!({ "action": action, "combo": combo }))
        .collect();
    let css_json = serde_json::to_string(&css_items).unwrap_or_else(|_| "[]".to_string());
    let js_json = serde_json::to_string(&js_items).unwrap_or_else(|_| "[]".to_string());
    let rules_json = serde_json::to_string(&block_rules).unwrap_or_else(|_| "[]".to_string());
    let shortcuts_json =
        serde_json::to_string(&shortcut_items).unwrap_or_else(|_| "[]".to_string());
    INIT_SCRIPT_TEMPLATE
        .replace("__PLUGIN_CSS__", &css_json)
        .replace("__PLUGIN_JS__", &js_json)
        .replace("__BLOCK_RULES__", &rules_json)
        .replace("__SHORTCUTS__", &shortcuts_json)
}

const INIT_SCRIPT_TEMPLATE: &str = r#"(function () {
  'use strict';
  if (window.__fastbrowserInitInstalled) return;
  window.__fastbrowserInitInstalled = true;
  var PLUGIN_CSS = __PLUGIN_CSS__;
  var PLUGIN_JS = __PLUGIN_JS__;
  var BLOCK_RULES = __BLOCK_RULES__;
  var SHORTCUTS = __SHORTCUTS__;

  function globMatch(pattern, text) {
    var escaped = String(pattern).replace(/[.+^${}()|[\]\\]/g, '\\$&').replace(/\*/g, '.*').replace(/\?/g, '.');
    try { return new RegExp('^' + escaped + '$', 'i').test(text); } catch (e) { return false; }
  }
  function urlMatch(pattern, url) {
    pattern = String(pattern || '').trim();
    if (!pattern) return false;
    if (pattern.indexOf('||') === 0) {
      var rest = pattern.slice(2);
      var caret = rest.indexOf('^');
      var domain = (caret >= 0 ? rest.slice(0, caret) : rest).split('/')[0].toLowerCase();
      if (!domain) return false;
      var parsed;
      try { parsed = new URL(url); } catch (e) { return false; }
      var host = (parsed.hostname || '').toLowerCase();
      if (!(host === domain || host.slice(-(domain.length + 1)) === '.' + domain)) return false;
      if (caret >= 0 && rest.slice(caret + 1)) {
        var pp = rest.slice(caret + 1).replace(/^\//, '');
        var target = (parsed.pathname + (parsed.search || '')).replace(/^\//, '');
        return globMatch(pp, target);
      }
      return true;
    }
    return globMatch(pattern, String(url));
  }
  function matchesAny(patterns, url) {
    if (!patterns || !patterns.length) return false;
    for (var i = 0; i < patterns.length; i++) {
      if (urlMatch(patterns[i], url)) return true;
    }
    return false;
  }

  function injectCss(css, id) {
    try {
      var style = document.createElement('style');
      style.setAttribute('data-fastbrowser-plugin', id);
      style.textContent = css;
      var mount = function () {
        try { (document.head || document.documentElement).appendChild(style); } catch (e) {}
      };
      if (document.head || document.documentElement) {
        mount();
      } else {
        var obs = new MutationObserver(function () {
          if (document.head || document.documentElement) { mount(); obs.disconnect(); }
        });
        obs.observe(document, { childList: true, subtree: true });
      }
    } catch (e) { console.error('[FastBrowser plugin css]', id, e); }
  }
  function runJs(code, id) {
    try { (new Function(code))(); } catch (e) { console.error('[FastBrowser plugin js]', id, e); }
  }

  var here = location.href;
  for (var ci = 0; ci < PLUGIN_CSS.length; ci++) {
    var pc = PLUGIN_CSS[ci];
    if (matchesAny(pc.matches, here)) injectCss(pc.css, pc.id);
  }
  for (var ji = 0; ji < PLUGIN_JS.length; ji++) {
    var pj = PLUGIN_JS[ji];
    if (matchesAny(pj.matches, here)) runJs(pj.js, pj.id);
  }

  try {
  if (BLOCK_RULES.length) {
    function isBlocked(input) {
      try {
        var abs = new URL(String(input), location.href).href;
        for (var i = 0; i < BLOCK_RULES.length; i++) {
          if (urlMatch(BLOCK_RULES[i], abs)) return true;
        }
      } catch (e) {}
      return false;
    }
    if (window.fetch) {
      var origFetch = window.fetch;
      window.fetch = function (input, init) {
        var u = typeof input === 'string' ? input : (input && input.url) || '';
        if (isBlocked(u)) return Promise.reject(new TypeError('Blocked by FastBrowser'));
        return origFetch.call(this, input, init);
      };
    }
    if (window.XMLHttpRequest) {
      var xhrOpen = XMLHttpRequest.prototype.open;
      XMLHttpRequest.prototype.open = function (method, url) {
        try { this.__fbBlocked = isBlocked(url); } catch (e) { this.__fbBlocked = false; }
        return xhrOpen.apply(this, arguments);
      };
      var xhrSend = XMLHttpRequest.prototype.send;
      XMLHttpRequest.prototype.send = function () {
        if (this.__fbBlocked) return;
        return xhrSend.apply(this, arguments);
      };
    }
    if (navigator.sendBeacon) {
      var origBeacon = navigator.sendBeacon.bind(navigator);
      navigator.sendBeacon = function (url, data) {
        if (isBlocked(url)) return false;
        return origBeacon(url, data);
      };
    }
    if (window.WebSocket) {
      var OrigWS = window.WebSocket;
      var WrappedWS = function (url, protocols) {
        if (isBlocked(url)) throw new DOMException('Blocked by FastBrowser', 'SecurityError');
        if (protocols === undefined) return new OrigWS(url);
        return new OrigWS(url, protocols);
      };
      WrappedWS.prototype = OrigWS.prototype;
      try { Object.assign(WrappedWS, OrigWS); } catch (e) {}
      window.WebSocket = WrappedWS;
    }
  }
  } catch (e) { console.error('[FastBrowser blocker]', e); }

  try {
    var scrollKey = '__fastbrowser_scroll__:' + location.href.split('#')[0];
    var restoring = false;
    var saveScroll = function () {
      if (restoring) return;
      try { localStorage.setItem(scrollKey, String(Math.max(0, Math.round(window.scrollY || 0)))); } catch (e) {}
    };
    var scrollTimer = null;
    window.addEventListener('scroll', function () {
      if (restoring || scrollTimer) return;
      scrollTimer = setTimeout(function () { scrollTimer = null; saveScroll(); }, 250);
    }, { passive: true, capture: true });
    window.addEventListener('pagehide', saveScroll, true);
    var savedY = 0;
    try { savedY = Number(localStorage.getItem(scrollKey) || '0') || 0; } catch (e) {}
    if (savedY > 0) {
      restoring = true;
      var tries = 0;
      var applyScroll = function () {
        tries++;
        var max = Math.max(0, (document.documentElement ? document.documentElement.scrollHeight : 0) - window.innerHeight);
        if (max >= savedY - 2 || tries > 20) {
          try { window.scrollTo(0, savedY); } catch (e) {}
          restoring = false;
          return true;
        }
        return false;
      };
      var startRestore = function () {
        if (!applyScroll()) {
          var n = 0;
          var iv = setInterval(function () {
            if (applyScroll() || ++n > 20) { clearInterval(iv); restoring = false; }
          }, 100);
        }
      };
      if (document.readyState === 'complete') startRestore();
      else window.addEventListener('load', startRestore, { once: true });
      setTimeout(function () { restoring = false; }, 6000);
    }
  } catch (e) {}

  try {
    var mediaKey = function () {
      return '__fastbrowser_media__:' + location.href.split('#')[0];
    };
    var mediaTimer = null;
    document.addEventListener('timeupdate', function (e) {
      var m = e.target;
      if (!m || (m.tagName !== 'VIDEO' && m.tagName !== 'AUDIO')) return;
      if (!(m.currentTime > 1)) return;
      if (mediaTimer) return;
      mediaTimer = setTimeout(function () {
        mediaTimer = null;
        try {
          localStorage.setItem(mediaKey(), JSON.stringify({ t: m.currentTime }));
        } catch (err) {}
      }, 1000);
    }, true);
    document.addEventListener('loadedmetadata', function (e) {
      var m = e.target;
      if (!m || m.tagName !== 'VIDEO' || m.__fastbrowserRestored) return;
      try {
        var raw = localStorage.getItem(mediaKey());
        if (!raw) return;
        var saved = JSON.parse(raw);
        var t = Number(saved && saved.t);
        if (isFinite(t) && t > 2 && isFinite(m.duration) && t < m.duration - 2) {
          m.__fastbrowserRestored = true;
          m.currentTime = t;
        }
      } catch (err) {}
    }, true);
  } catch (e) {}

  function comboMatches(combo, e) {
    var parts = String(combo || '').split('+').map(function (s) { return s.trim(); }).filter(Boolean);
    if (!parts.length) return false;
    var key = parts[parts.length - 1];
    var wantCtrl = false, wantShift = false, wantAlt = false, wantMeta = false;
    for (var i = 0; i < parts.length - 1; i++) {
      var m = parts[i].toLowerCase();
      if (m === 'ctrl' || m === 'control') wantCtrl = true;
      else if (m === 'shift') wantShift = true;
      else if (m === 'alt' || m === 'option') wantAlt = true;
      else if (m === 'meta' || m === 'cmd' || m === 'command' || m === 'super') wantMeta = true;
    }
    if (!!e.ctrlKey !== wantCtrl || !!e.shiftKey !== wantShift || !!e.altKey !== wantAlt || !!e.metaKey !== wantMeta) return false;
    var actual = String(e.key || '');
    if (key.length === 1) return actual.toUpperCase() === key.toUpperCase();
    return actual.toLowerCase() === key.toLowerCase();
  }
  window.addEventListener('keydown', function (e) {
    if (e.isComposing) return;
    for (var i = 0; i < SHORTCUTS.length; i++) {
      var s = SHORTCUTS[i];
      if (comboMatches(s.combo, e)) {
        e.preventDefault();
        e.stopPropagation();
        try { location.href = 'https://fastbrowser-action.invalid/run/' + encodeURIComponent(s.action); } catch (err) {}
        break;
      }
    }
  }, true);
})();"#;

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn make_zip(files: &[(&str, &str)]) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut cursor);
            let options = zip::write::SimpleFileOptions::default();
            for (name, content) in files {
                zip.start_file(*name, options).unwrap();
                zip.write_all(content.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
        }
        cursor.into_inner()
    }

    fn sample_manifest() -> &'static str {
        r#"{
          "id": "simple-adblock",
          "name": "Simple Ad Blocker",
          "version": "0.1.0",
          "description": "blocks ads",
          "permissions": ["block_rules", "inject_css"],
          "matches": ["https://*/*"],
          "entry": { "rules": "rules.json", "css": "cosmetic.css" }
        }"#
    }

    #[test]
    fn validates_and_installs_plugin() {
        let bytes = make_zip(&[
            ("plugin.json", sample_manifest()),
            (
                "rules.json",
                r#"{"rules":["*://*.doubleclick.net/*","||google-analytics.com^"]}"#,
            ),
            ("cosmetic.css", ".ads { display: none; }"),
        ]);
        let inspected = inspect_archive(&bytes).unwrap();
        assert_eq!(inspected.manifest.id, "simple-adblock");
        assert_eq!(inspected.rules.len(), 2);
        assert_eq!(inspected.css.as_deref(), Some(".ads { display: none; }"));

        let dir = std::env::temp_dir().join(format!("fb-plugins-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let installed = install_archive(&bytes, &dir).unwrap();
        assert!(installed.enabled);
        assert_eq!(installed.rules.len(), 2);
        let loaded = load_all(&dir);
        assert_eq!(loaded.len(), 1);
        assert!(loaded[0].enabled);

        set_plugin_enabled(&dir, "simple-adblock", false).unwrap();
        let loaded = load_all(&dir);
        assert!(!loaded[0].enabled);
        assert!(enabled_block_rules(&loaded).is_empty());

        remove_plugin_dir(&dir, "simple-adblock").unwrap();
        assert!(load_all(&dir).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_traversal_and_missing_permissions() {
        let bad_zip = make_zip(&[
            ("plugin.json", sample_manifest()),
            ("../evil.txt", "x"),
            ("rules.json", "[]"),
            ("cosmetic.css", ""),
        ]);
        assert!(inspect_archive(&bad_zip).is_err());

        let no_perm = make_zip(&[
            (
                "plugin.json",
                r#"{"id":"x","name":"X","version":"1","permissions":[],"entry":{"css":"a.css"}}"#,
            ),
            ("a.css", ""),
        ]);
        assert!(inspect_archive(&no_perm).is_err());

        let unknown_perm = make_zip(&[(
            "plugin.json",
            r#"{"id":"x","name":"X","version":"1","permissions":["filesystem"],"entry":{}}"#,
        )]);
        assert!(inspect_archive(&unknown_perm).is_err());

        let missing = make_zip(&[("plugin.json", sample_manifest())]);
        assert!(inspect_archive(&missing).is_err());
    }

    #[test]
    fn commands_and_init_script() {
        let bytes = make_zip(&[
            (
                "plugin.json",
                r#"{
                  "id": "selection-tools",
                  "name": "Selection Tools",
                  "version": "0.1.0",
                  "permissions": ["inject_js", "commands", "panel"],
                  "matches": ["https://*/*"],
                  "entry": { "js": "content.js", "commands": "commands.json", "panel": "panel.html" }
                }"#,
            ),
            ("content.js", "console.log('hi');"),
            (
                "commands.json",
                r#"[{"id":"copy-md","title":"Copy as Markdown","script":"alert('ok')"}]"#,
            ),
            ("panel.html", "<!doctype html><p>hello</p>"),
        ]);
        let inspected = inspect_archive(&bytes).unwrap();
        assert_eq!(inspected.commands.len(), 1);
        assert_eq!(inspected.panel.as_deref(), Some("panel.html"));

        let dir = std::env::temp_dir().join(format!("fb-plugins-test-{}", uuid::Uuid::new_v4()));
        install_archive(&bytes, &dir).unwrap();
        let loaded = load_all(&dir);
        let indexed = indexed_commands(&loaded);
        assert_eq!(indexed.len(), 1);
        assert_eq!(indexed[0].command_id, "copy-md");
        let script = build_init_script(&loaded, &crate::workspace::default_shortcuts());
        assert!(script.contains("https://*/*"));
        assert!(script.contains("console.log('hi');"));
        assert!(script.contains("fastbrowser-action.invalid"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bundled_example_kplug_files_are_valid() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../plugins-examples");
        for name in ["simple-adblock.kplug", "page-tools.kplug"] {
            let bytes = fs::read(root.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
            let inspected = inspect_archive(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(!inspected.manifest.id.is_empty(), "{name}");
        }
        let page_tools =
            inspect_archive(&fs::read(root.join("page-tools.kplug")).unwrap()).unwrap();
        assert_eq!(page_tools.commands.len(), 2);
        assert_eq!(page_tools.panel.as_deref(), Some("panel.html"));
        assert!(content_has_command(&page_tools.commands[0].script));
    }

    fn content_has_command(script: &str) -> bool {
        script.contains("navigator.clipboard.writeText")
    }
}
