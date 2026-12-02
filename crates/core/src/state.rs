//! Persistent state (~/.local/state/papershell/state.json).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::theme::Theme;
use crate::util::home;

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub theme: Theme,
    /// Chosen wallpaper per theme, per monitor (connector name → file).
    pub wallpapers: Wallpapers,
    /// Was Bluetooth on, last time it was switched?
    pub bluetooth_on: Option<bool>,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Wallpapers {
    pub paper: BTreeMap<String, PathBuf>,
    pub ink: BTreeMap<String, PathBuf>,
}

impl Wallpapers {
    pub fn for_theme(&self, t: Theme) -> &BTreeMap<String, PathBuf> {
        match t {
            Theme::Paper => &self.paper,
            Theme::Ink => &self.ink,
        }
    }
    pub fn for_theme_mut(&mut self, t: Theme) -> &mut BTreeMap<String, PathBuf> {
        match t {
            Theme::Paper => &mut self.paper,
            Theme::Ink => &mut self.ink,
        }
    }
}

pub fn path() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local/state"))
        .join("papershell/state.json")
}

impl State {
    pub fn load() -> Self {
        std::fs::read_to_string(path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let p = path();
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        match serde_json::to_string_pretty(self) {
            Ok(s) => {
                if let Err(e) = std::fs::write(&p, s) {
                    eprintln!("papershell: saving state: {e}");
                }
            }
            Err(e) => eprintln!("papershell: serializing state: {e}"),
        }
    }
}
