const COMMANDS: &[&str] = &[
    "get_state",
    "bootstrap",
    "update_layout",
    "set_content_visible",
    "add_tab",
    "close_tab",
    "activate_tab",
    "navigate",
    "tab_action",
    "sleep_tab",
    "wake_tab",
    "set_active_workspace",
    "create_workspace",
    "rename_workspace",
    "delete_workspace",
    "set_workspace_panel_url",
    "toggle_split",
    "set_panel_visible",
    "set_panel_source",
    "get_history",
    "get_bookmarks",
    "toggle_bookmark",
    "remove_bookmark",
    "set_config",
    "quick_search",
    "stage_plugin_path",
    "stage_plugin_url",
    "stage_plugin_bytes",
    "confirm_plugin_install",
    "cancel_plugin_stage",
    "set_plugin_enabled",
    "remove_plugin",
    "run_plugin_command",
];

fn main() {
    if std::env::var_os("CARGO_FEATURE_TAURI_APP").is_none() {
        return;
    }
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("failed to run tauri-build");
}
