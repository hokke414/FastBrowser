pub mod commands;
pub mod state;

use std::time::Duration;

use tauri::{AppHandle, LogicalPosition, LogicalSize, Manager, WebviewBuilder, WebviewUrl};

use crate::workspace::now_secs;
use state::{lock, reconcile, AppState};

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .register_uri_scheme_protocol("kplug", |ctx, request| {
            state::handle_plugin_protocol(ctx, request)
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_state,
            commands::bootstrap,
            commands::update_layout,
            commands::set_content_visible,
            commands::add_tab,
            commands::close_tab,
            commands::activate_tab,
            commands::navigate,
            commands::tab_action,
            commands::sleep_tab,
            commands::wake_tab,
            commands::set_active_workspace,
            commands::create_workspace,
            commands::rename_workspace,
            commands::delete_workspace,
            commands::set_workspace_panel_url,
            commands::toggle_split,
            commands::set_panel_visible,
            commands::set_panel_source,
            commands::get_history,
            commands::get_bookmarks,
            commands::toggle_bookmark,
            commands::remove_bookmark,
            commands::set_config,
            commands::quick_search,
            commands::stage_plugin_path,
            commands::stage_plugin_url,
            commands::stage_plugin_bytes,
            commands::confirm_plugin_install,
            commands::cancel_plugin_stage,
            commands::set_plugin_enabled,
            commands::remove_plugin,
            commands::run_plugin_command,
        ])
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            let state = AppState::new(data_dir).map_err(|e| -> Box<dyn std::error::Error> {
                Box::new(std::io::Error::new(std::io::ErrorKind::Other, e))
            })?;
            app.manage(state);

            let window = tauri::window::WindowBuilder::new(app, "main")
                .title("FastBrowser")
                .inner_size(1280.0, 820.0)
                .min_inner_size(900.0, 560.0)
                .build()?;

            let ui = WebviewBuilder::new("ui", WebviewUrl::App("index.html".into()))
                .auto_resize()
                .browser_accelerator_keys(false);
            let ui_webview = window.add_child(
                ui,
                LogicalPosition::new(0.0, 0.0),
                LogicalSize::new(1280.0, 820.0),
            )?;
            state::attach_plugin_drop_handler(app.handle(), &ui_webview);

            start_timer(app.handle().clone());
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running FastBrowser");
}

fn start_timer(app: AppHandle) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(3));
        let state = app.state::<AppState>();
        let timeout = {
            let inner = lock(&state.inner);
            inner.config.sleep_timeout_secs
        };
        if timeout == 0 {
            continue;
        }
        let now = now_secs();
        let to_sleep: Vec<String> = {
            let inner = lock(&state.inner);
            let active_ws_id = inner.ws.active_workspace_id.clone();
            let mut ids = Vec::new();
            for ws in &inner.ws.workspaces {
                for tab in &ws.tabs {
                    if tab.asleep || tab.url.is_empty() {
                        continue;
                    }
                    if ws.id != active_ws_id {
                        ids.push(tab.id.clone());
                        continue;
                    }
                    let is_active = ws.active_tab_id.as_deref() == Some(tab.id.as_str());
                    let is_secondary = ws.secondary_tab_id.as_deref() == Some(tab.id.as_str());
                    if !is_active
                        && !is_secondary
                        && now.saturating_sub(tab.last_active_at) >= timeout
                    {
                        ids.push(tab.id.clone());
                    }
                }
            }
            ids
        };
        if to_sleep.is_empty() {
            continue;
        }
        {
            let mut inner = lock(&state.inner);
            let mut changed = false;
            for id in to_sleep {
                if let Some(tab) = inner.ws.find_tab_mut(&id) {
                    if !tab.asleep {
                        tab.asleep = true;
                        changed = true;
                    }
                }
            }
            if changed {
                inner.persist_ws();
            }
        }
        reconcile(&app);
    });
}
