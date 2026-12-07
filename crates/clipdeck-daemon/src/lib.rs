//! ClipDeck runtime without UI. `AppState` (state.rs) is the single owner of
//! mutable state; producers (capture worker, hotkey, tray, control socket)
//! only send `AppEvent`s through `events::channel`, and the UI applies them on
//! its main thread through one dispatcher. Nothing here depends on GPUI.

pub mod autostart;
pub mod desktop;
pub mod events;
pub mod favicon;
pub mod hotkey;
pub mod page_loader;
pub mod platform;
pub mod security;
pub mod sounds;
pub mod state;
pub mod worker;
pub mod profile;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const APP_ID: &str = "io.github.mhosseinab.clipdeck";
