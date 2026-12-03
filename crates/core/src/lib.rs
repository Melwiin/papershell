//! What the papershell programs share: configuration, theme, saved state and
//! wallpapers. The shell owns `state.json`; the settings app writes `config.toml`.

pub mod bluetooth;
pub mod bus;
pub mod config;
pub mod controller;
pub mod desktop;
pub mod displays;
pub mod hotreload;
pub mod icon;
pub mod network;
pub mod qr;
pub mod state;
pub mod storage;
pub mod theme;
pub mod util;
pub mod wallpaper;
pub mod workspaces;
