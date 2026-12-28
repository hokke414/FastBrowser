pub mod blocker;
pub mod db;
pub mod plugins;
pub mod tabs;
pub mod urlutil;
pub mod workspace;

#[cfg(feature = "tauri-app")]
mod app;

#[cfg(feature = "tauri-app")]
pub fn run() {
    app::run();
}
