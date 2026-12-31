//! SeShotRec v2.0 core library: settings, region math, hotkeys, annotations,
//! image export, GitHub auto-updater, and safe uninstaller.

pub mod annotations;
pub mod ffmpeg;
pub mod hotkeys;
pub mod image_export;
pub mod paths;
pub mod region;
pub mod settings;
pub mod uninstaller;
pub mod updater;

pub const APP_NAME: &str = "SeShotRec";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
