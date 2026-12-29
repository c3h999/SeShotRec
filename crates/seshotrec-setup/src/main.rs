#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let _ = (ssr_core::APP_NAME, ssr_core::APP_VERSION);
}
